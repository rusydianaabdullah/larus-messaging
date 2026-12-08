//! Messaging clients: the devices and services that use /ws, /publish, /notify and friends.
//! They replace the old RFID_USERS / FCM_USERS lists in .env.
use axum::{
    body::Bytes,
    extract::{FromRequestParts, Path, State},
    http::{header, request::Parts, StatusCode},
    response::Response,
};
use base64::{engine::general_purpose::STANDARD, Engine};
use rusqlite::{params, OptionalExtension};
use serde::Deserialize;
use serde_json::json;

use crate::{
    auth::User,
    util::{self, err, no_content, now, ok_json, parse, ClientIp, Res},
    AppState,
};

#[derive(Clone)]
pub struct Client {
    pub username: String,
    pub ws: bool,
    pub fcm: bool,
    pub firebase_id: Option<i64>,
}

impl crate::App {
    /// Checks a client's username/password. `None` means unknown, wrong, disabled or rate limited.
    pub fn verify_client(&self, username: &str, password: &str, ip: &str) -> Option<Client> {
        let key = [format!("client:{ip}:{username}")];
        if self.client_limiter.blocked(&key) {
            return None;
        }
        let found: Option<(Client, String, bool)> = self
            .db()
            .query_row(
                "SELECT username, ws, fcm, firebase_id, secret_hash, enabled FROM clients WHERE username = ?1",
                [username],
                |r| Ok((Client { username: r.get(0)?, ws: r.get(1)?, fcm: r.get(2)?, firebase_id: r.get(3)? }, r.get(4)?, r.get(5)?)),
            )
            .optional()
            .ok()
            .flatten();
        let hash = util::client_secret_hash(&self.cfg.secret, password);
        match found {
            Some((c, stored, true)) if util::ct_eq(stored.as_bytes(), hash.as_bytes()) => {
                self.client_limiter.reset(&key);
                let t = now();
                let _ = self.db().execute(
                    "UPDATE clients SET last_used_at = ?1 WHERE username = ?2 AND (last_used_at IS NULL OR last_used_at < ?3)",
                    params![t, c.username, t - 60],
                );
                Some(c)
            }
            _ => {
                self.client_limiter.fail(&key);
                self.record(username, "auth", "auth_failed", "", false, 0, ip, "invalid credentials");
                None
            }
        }
    }
}

/// HTTP Basic credentials of a messaging client, for the public endpoints.
impl FromRequestParts<AppState> for Client {
    type Rejection = Response;
    async fn from_request_parts(parts: &mut Parts, app: &AppState) -> Result<Self, Response> {
        let denied = || {
            let mut r = crate::fcm::pub_err(StatusCode::UNAUTHORIZED, "Invalid credentials");
            r.headers_mut().insert(header::WWW_AUTHENTICATE, "Basic".parse().unwrap());
            r
        };
        let ClientIp(ip) = ClientIp::from_request_parts(parts, app).await?;
        let raw = parts
            .headers
            .get(header::AUTHORIZATION)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.strip_prefix("Basic "))
            .and_then(|v| STANDARD.decode(v.trim()).ok())
            .and_then(|v| String::from_utf8(v).ok())
            .ok_or_else(denied)?;
        let (user, pass) = raw.split_once(':').ok_or_else(denied)?;
        app.verify_client(user, pass, &ip).ok_or_else(denied)
    }
}

pub async fn list(State(app): State<AppState>, _u: User) -> Res {
    let db = app.db();
    let mut stmt = db
        .prepare("SELECT id, username, ws, fcm, firebase_id, enabled, note, created_at, last_used_at, secret != '' FROM clients ORDER BY username")
        .map_err(util::db_err)?;
    let list: Vec<_> = stmt
        .query_map([], |r| {
            Ok(json!({
                "id": r.get::<_, i64>(0)?, "username": r.get::<_, String>(1)?, "ws": r.get::<_, bool>(2)?, "fcm": r.get::<_, bool>(3)?,
                "firebaseId": r.get::<_, Option<i64>>(4)?, "enabled": r.get::<_, bool>(5)?, "note": r.get::<_, String>(6)?,
                "createdAt": r.get::<_, i64>(7)?, "lastUsedAt": r.get::<_, Option<i64>>(8)?, "hasSecret": r.get::<_, bool>(9)?,
            }))
        })
        .map_err(util::db_err)?
        .filter_map(Result::ok)
        .collect();
    ok_json(StatusCode::OK, json!(list))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ClientReq {
    #[serde(default)]
    username: String,
    #[serde(default)]
    password: String,
    ws: bool,
    fcm: bool,
    firebase_id: Option<i64>,
    #[serde(default = "yes")]
    enabled: bool,
    #[serde(default)]
    note: String,
}

fn yes() -> bool {
    true
}

fn check(req: &ClientReq, creating: bool) -> Result<(), Response> {
    if creating && !crate::auth::valid_username(req.username.trim()) {
        return Err(err(StatusCode::BAD_REQUEST, "username must be 2-32 characters: letters, digits, dot, dash, underscore or @"));
    }
    if !req.password.is_empty() && (req.password.len() < 6 || req.password.len() > 256 || req.password.contains(':')) {
        return Err(err(StatusCode::BAD_REQUEST, "password must be 6-256 characters and cannot contain ':'"));
    }
    if !req.ws && !req.fcm {
        return Err(err(StatusCode::BAD_REQUEST, "enable at least one channel: WebSocket or FCM"));
    }
    if req.note.len() > 200 {
        return Err(err(StatusCode::BAD_REQUEST, "note is too long"));
    }
    Ok(())
}

pub async fn create(State(app): State<AppState>, ClientIp(ip): ClientIp, u: User, body: Bytes) -> Res {
    let req: ClientReq = parse(&body)?;
    check(&req, true)?;
    // No password given: generate one and show it once.
    let password = if req.password.is_empty() { util::rand_token(18) } else { req.password.clone() };
    let username = req.username.trim();
    app.db()
        .execute(
            "INSERT INTO clients (username, secret_hash, secret, ws, fcm, firebase_id, enabled, note, created_at) VALUES (?1, ?2, ?9, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![username, util::client_secret_hash(&app.cfg.secret, &password), req.ws, req.fcm, req.firebase_id, req.enabled, req.note.trim(), now(), password],
        )
        .map_err(|_| err(StatusCode::CONFLICT, "username already exists"))?;
    app.audit(u.id, &u.username, "client_created", &ip, username);
    ok_json(StatusCode::CREATED, json!({ "username": username, "password": password }))
}

pub async fn update(State(app): State<AppState>, ClientIp(ip): ClientIp, u: User, Path(id): Path<i64>, body: Bytes) -> Res {
    let req: ClientReq = parse(&body)?;
    check(&req, false)?;
    let name: String = {
        let db = app.db();
        let name: String = db.query_row("SELECT username FROM clients WHERE id = ?1", [id], |r| r.get(0)).optional().map_err(util::db_err)?.ok_or_else(|| err(StatusCode::NOT_FOUND, "client not found"))?;
        db.execute(
            "UPDATE clients SET ws = ?1, fcm = ?2, firebase_id = ?3, enabled = ?4, note = ?5 WHERE id = ?6",
            params![req.ws, req.fcm, req.firebase_id, req.enabled, req.note.trim(), id],
        )
        .map_err(util::db_err)?;
        if !req.password.is_empty() {
            db.execute("UPDATE clients SET secret_hash = ?1, secret = ?3 WHERE id = ?2", params![util::client_secret_hash(&app.cfg.secret, &req.password), id, req.password])
                .map_err(util::db_err)?;
        }
        name
    };
    // Open sockets were authorised under the old settings: drop them so they reconnect under the new ones.
    if !req.password.is_empty() || !req.enabled || !req.ws {
        app.hub.kick(&name);
    }
    app.audit(u.id, &u.username, "client_updated", &ip, &name);
    no_content()
}

pub async fn delete(State(app): State<AppState>, ClientIp(ip): ClientIp, u: User, Path(id): Path<i64>) -> Res {
    let name: Option<String> = {
        let db = app.db();
        let name = db.query_row("SELECT username FROM clients WHERE id = ?1", [id], |r| r.get(0)).optional().map_err(util::db_err)?;
        db.execute("DELETE FROM clients WHERE id = ?1", [id]).map_err(util::db_err)?;
        name
    };
    let Some(name) = name else {
        return Err(err(StatusCode::NOT_FOUND, "client not found"));
    };
    app.hub.kick(&name);
    app.audit(u.id, &u.username, "client_deleted", &ip, &name);
    no_content()
}

/// The stored password, for the admin's copy button. Audited.
pub async fn secret(State(app): State<AppState>, ClientIp(ip): ClientIp, u: User, Path(id): Path<i64>) -> Res {
    let found: Option<(String, String)> =
        app.db().query_row("SELECT username, secret FROM clients WHERE id = ?1", [id], |r| Ok((r.get(0)?, r.get(1)?))).optional().map_err(util::db_err)?;
    let Some((username, secret)) = found else {
        return Err(err(StatusCode::NOT_FOUND, "client not found"));
    };
    if secret.is_empty() {
        return Err(err(StatusCode::CONFLICT, "password was saved before it could be stored; set a new one to copy it"));
    }
    app.audit(u.id, &u.username, "client_password_viewed", &ip, &username);
    ok_json(StatusCode::OK, json!({ "username": username, "password": secret }))
}
