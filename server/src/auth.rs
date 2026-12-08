//! Admin accounts: the people who sign in to this console. Adapted from larus-vault,
//! minus the zero-knowledge key handling — here the server checks an Argon2id hash.
use axum::{
    body::Bytes,
    extract::{FromRequestParts, Path, State},
    http::{header, request::Parts, HeaderMap, HeaderValue, StatusCode},
    response::{IntoResponse, Response},
};
use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::{
    util::{self, err, no_content, now, ok_json, parse, sha256hex, ClientIp, Res},
    AppState,
};

const REFRESH_COOKIE: &str = "lm_rt";
const REMEMBER_TTL: i64 = 3 * 86400;
const IDLE_TTL: i64 = 3600;
const MAX_SESSIONS: i64 = 5;
const MIN_PASSWORD: usize = 10;

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct User {
    pub id: i64,
    pub username: String,
    pub is_root: bool,
    #[serde(skip)]
    pub sid: String,
}

impl FromRequestParts<AppState> for User {
    type Rejection = Response;
    async fn from_request_parts(parts: &mut Parts, app: &AppState) -> Result<Self, Response> {
        let unauthorized = || err(StatusCode::UNAUTHORIZED, "unauthorized");
        let token = parts
            .headers
            .get(header::AUTHORIZATION)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.strip_prefix("Bearer "))
            .ok_or_else(unauthorized)?;
        let (uid, sid) = app.parse_access(token).ok_or_else(unauthorized)?;
        app.db()
            .query_row(
                "SELECT u.id, u.username, u.is_root FROM sessions s JOIN users u ON u.id = s.user_id
                 WHERE s.id = ?1 AND s.user_id = ?2 AND s.expires_at > ?3",
                params![sid, uid, now()],
                |r| Ok(User { id: r.get(0)?, username: r.get(1)?, is_root: r.get(2)?, sid: sid.clone() }),
            )
            .map_err(|_| unauthorized())
    }
}

/// Root-only guard.
pub struct Root(pub User);

impl FromRequestParts<AppState> for Root {
    type Rejection = Response;
    async fn from_request_parts(parts: &mut Parts, app: &AppState) -> Result<Self, Response> {
        let u = User::from_request_parts(parts, app).await?;
        if !u.is_root {
            return Err(err(StatusCode::FORBIDDEN, "forbidden"));
        }
        Ok(Root(u))
    }
}

fn too_many(msg: &str) -> Response {
    err(StatusCode::TOO_MANY_REQUESTS, msg)
}

fn check_password(pw: &str) -> Result<(), Response> {
    if pw.chars().count() < MIN_PASSWORD || pw.len() > 256 {
        return Err(err(StatusCode::BAD_REQUEST, "password must be 10-256 characters"));
    }
    Ok(())
}

pub async fn status(State(app): State<AppState>) -> Res {
    let needs_setup = !app.setup_code.lock().unwrap().is_empty();
    ok_json(StatusCode::OK, json!({ "needsSetup": needs_setup }))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SetupReq {
    code: String,
    username: String,
    password: String,
}

pub async fn setup(State(app): State<AppState>, ClientIp(ip): ClientIp, body: Bytes) -> Res {
    let req: SetupReq = parse(&body)?;
    let key = [format!("setup:{ip}")];
    if app.limiter.blocked(&key) {
        return Err(too_many("too many attempts, try again later"));
    }
    check_password(&req.password)?;
    let mut setup_code = app.setup_code.lock().unwrap();
    let code: String = req.code.trim().replace(' ', "").to_uppercase();
    if setup_code.is_empty() || !util::ct_eq(code.as_bytes(), setup_code.as_bytes()) || !req.username.eq_ignore_ascii_case(&app.cfg.root_user) {
        app.limiter.fail(&key);
        return Err(err(StatusCode::BAD_REQUEST, "invalid username or setup code"));
    }
    let n = app
        .db()
        .execute(
            "UPDATE users SET password_hash = ?1, updated_at = ?2 WHERE is_root = 1 AND password_hash = ''",
            params![util::hash_password(&req.password), now()],
        )
        .map_err(util::db_err)?;
    if n != 1 {
        return Err(err(StatusCode::CONFLICT, "already set up"));
    }
    setup_code.clear();
    drop(setup_code);
    app.audit(0, &app.cfg.root_user, "setup", &ip, "");
    no_content()
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct LoginReq {
    username: String,
    password: String,
    #[serde(default)]
    remember: bool,
}

fn user_agent(headers: &HeaderMap) -> String {
    headers.get(header::USER_AGENT).and_then(|v| v.to_str().ok()).unwrap_or("").to_string()
}

pub async fn login(State(app): State<AppState>, ClientIp(ip): ClientIp, headers: HeaderMap, body: Bytes) -> Res {
    let req: LoginReq = parse(&body)?;
    let keys = [format!("ip:{ip}"), format!("user:{}", req.username.to_lowercase())];
    if app.limiter.blocked(&keys) {
        app.audit(0, &req.username, "login_blocked", &ip, "");
        return Err(too_many("too many failed attempts, try again in 15 minutes"));
    }
    let found: Option<(User, String)> = app
        .db()
        .query_row(
            "SELECT id, username, is_root, password_hash FROM users WHERE username = ?1 AND password_hash != ''",
            [&req.username],
            |r| Ok((User { id: r.get(0)?, username: r.get(1)?, is_root: r.get(2)?, sid: String::new() }, r.get(3)?)),
        )
        .optional()
        .map_err(util::db_err)?;
    let user = match found {
        Some((u, stored)) if util::verify_password(&stored, &req.password) => u,
        other => {
            if other.is_none() {
                util::dummy_verify(&req.password);
            }
            app.limiter.fail(&keys);
            app.audit(other.map_or(0, |(u, _)| u.id), &req.username, "login_failed", &ip, "");
            return Err(err(StatusCode::UNAUTHORIZED, "invalid username or password"));
        }
    };
    app.limiter.reset(&keys);
    let ua = user_agent(&headers);
    let (sid, cookie) = create_session(&app, user.id, req.remember, &ip, &ua)?;
    app.audit(user.id, &user.username, "login", &ip, &util::device_name(&ua));
    auth_response(&app, &user, &sid, cookie)
}

fn create_session(app: &AppState, user_id: i64, remember: bool, ip: &str, ua: &str) -> Result<(String, HeaderValue), Response> {
    let (sid, secret) = (util::rand_token(16), util::rand_token(32));
    let t = now();
    let ttl = if remember { REMEMBER_TTL } else { IDLE_TTL };
    let db = app.db();
    db.execute(
        "INSERT INTO sessions (id, user_id, token_hash, device, ip, remember, created_at, last_used_at, expires_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?7, ?8)",
        params![sid, user_id, sha256hex(&format!("{sid}.{secret}")), util::device_name(ua), ip, remember, t, t + ttl],
    )
    .map_err(util::db_err)?;
    // Keep only the newest sessions; the oldest devices are signed out.
    db.execute(
        "DELETE FROM sessions WHERE user_id = ?1 AND id NOT IN
         (SELECT id FROM sessions WHERE user_id = ?1 ORDER BY last_used_at DESC, created_at DESC LIMIT ?2)",
        params![user_id, MAX_SESSIONS],
    )
    .map_err(util::db_err)?;
    let cookie = refresh_cookie(app, &format!("{sid}.{secret}"), remember);
    Ok((sid, cookie))
}

fn refresh_cookie(app: &AppState, value: &str, remember: bool) -> HeaderValue {
    let mut c = format!("{REFRESH_COOKIE}={value}; Path=/api/auth; HttpOnly; SameSite=Strict");
    if app.cfg.app_url.starts_with("https://") {
        c.push_str("; Secure");
    }
    if value.is_empty() {
        c.push_str("; Max-Age=0");
    } else if remember {
        c.push_str(&format!("; Max-Age={REMEMBER_TTL}"));
    }
    HeaderValue::from_str(&c).unwrap()
}

fn auth_response(app: &AppState, user: &User, sid: &str, cookie: HeaderValue) -> Res {
    let body = json!({ "accessToken": app.issue_access(user.id, sid), "expiresIn": util::ACCESS_TTL, "user": user });
    Ok(([(header::SET_COOKIE, cookie)], axum::Json(body)).into_response())
}

fn read_cookie(headers: &HeaderMap) -> Option<String> {
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(';'))
        .find_map(|p| p.trim().strip_prefix(&format!("{REFRESH_COOKIE}=")).map(str::to_string))
}

pub async fn refresh(State(app): State<AppState>, ClientIp(ip): ClientIp, headers: HeaderMap) -> Res {
    let expired = |app: &AppState| ([(header::SET_COOKIE, refresh_cookie(app, "", false))], err(StatusCode::UNAUTHORIZED, "session expired")).into_response();
    let Some(cookie) = read_cookie(&headers) else {
        return Err(err(StatusCode::UNAUTHORIZED, "no session"));
    };
    let t = now();
    let found: Option<(String, bool, User)> = app
        .db()
        .query_row(
            "SELECT s.id, s.remember, u.id, u.username, u.is_root FROM sessions s JOIN users u ON u.id = s.user_id
             WHERE s.token_hash = ?1 AND s.expires_at > ?2",
            params![sha256hex(&cookie), t],
            |r| Ok((r.get(0)?, r.get(1)?, User { id: r.get(2)?, username: r.get(3)?, is_root: r.get(4)?, sid: String::new() })),
        )
        .optional()
        .map_err(util::db_err)?;
    let Some((sid, remember, user)) = found else {
        return Err(expired(&app));
    };
    let ttl = if remember { REMEMBER_TTL } else { IDLE_TTL };
    let secret = util::rand_token(32);
    app.db()
        .execute(
            "UPDATE sessions SET token_hash = ?1, last_used_at = ?2, expires_at = ?3, ip = ?4 WHERE id = ?5",
            params![sha256hex(&format!("{sid}.{secret}")), t, t + ttl, ip, sid],
        )
        .map_err(util::db_err)?;
    let cookie = refresh_cookie(&app, &format!("{sid}.{secret}"), remember);
    auth_response(&app, &user, &sid, cookie)
}

pub async fn logout(State(app): State<AppState>, headers: HeaderMap) -> Res {
    if let Some(c) = read_cookie(&headers) {
        let _ = app.db().execute("DELETE FROM sessions WHERE token_hash = ?1", [sha256hex(&c)]);
    }
    Ok(([(header::SET_COOKIE, refresh_cookie(&app, "", false))], StatusCode::NO_CONTENT).into_response())
}

pub async fn me(u: User) -> Res {
    ok_json(StatusCode::OK, json!({ "user": u }))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ChangePasswordReq {
    current: String,
    password: String,
}

pub async fn change_password(State(app): State<AppState>, ClientIp(ip): ClientIp, u: User, body: Bytes) -> Res {
    let req: ChangePasswordReq = parse(&body)?;
    check_password(&req.password)?;
    let key = [format!("pw:{}", u.username)];
    if app.limiter.blocked(&key) {
        return Err(too_many("too many failed attempts, try again later"));
    }
    let stored: String = app.db().query_row("SELECT password_hash FROM users WHERE id = ?1", [u.id], |r| r.get(0)).map_err(util::db_err)?;
    if !util::verify_password(&stored, &req.current) {
        app.limiter.fail(&key);
        app.audit(u.id, &u.username, "password_check_failed", &ip, "");
        return Err(err(StatusCode::BAD_REQUEST, "current password is wrong"));
    }
    {
        let db = app.db();
        db.execute("UPDATE users SET password_hash = ?1, updated_at = ?2 WHERE id = ?3", params![util::hash_password(&req.password), now(), u.id])
            .map_err(util::db_err)?;
        let _ = db.execute("DELETE FROM sessions WHERE user_id = ?1 AND id != ?2", params![u.id, u.sid]);
    }
    app.audit(u.id, &u.username, "password_changed", &ip, "other sessions signed out");
    no_content()
}

pub async fn sessions(State(app): State<AppState>, u: User) -> Res {
    let db = app.db();
    let mut stmt = db
        .prepare("SELECT id, device, ip, remember, created_at, last_used_at, expires_at FROM sessions WHERE user_id = ?1 AND expires_at > ?2 ORDER BY last_used_at DESC")
        .map_err(util::db_err)?;
    let list: Vec<_> = stmt
        .query_map(params![u.id, now()], |r| {
            let id: String = r.get(0)?;
            Ok(json!({
                "current": id == u.sid, "id": id, "device": r.get::<_, String>(1)?, "ip": r.get::<_, String>(2)?,
                "remember": r.get::<_, bool>(3)?, "createdAt": r.get::<_, i64>(4)?, "lastUsedAt": r.get::<_, i64>(5)?, "expiresAt": r.get::<_, i64>(6)?,
            }))
        })
        .map_err(util::db_err)?
        .filter_map(Result::ok)
        .collect();
    ok_json(StatusCode::OK, json!(list))
}

pub async fn revoke_session(State(app): State<AppState>, ClientIp(ip): ClientIp, u: User, Path(id): Path<String>) -> Res {
    let _ = app.db().execute("DELETE FROM sessions WHERE id = ?1 AND user_id = ?2", params![id, u.id]);
    app.audit(u.id, &u.username, "session_revoked", &ip, "");
    no_content()
}

pub async fn audit_list(State(app): State<AppState>, u: User) -> Res {
    let db = app.db();
    let (sql, uid) = if u.is_root {
        ("SELECT username, action, ip, detail, created_at FROM audit WHERE ?1 = ?1 ORDER BY id DESC LIMIT 300", 0)
    } else {
        ("SELECT username, action, ip, detail, created_at FROM audit WHERE user_id = ?1 ORDER BY id DESC LIMIT 300", u.id)
    };
    let mut stmt = db.prepare(sql).map_err(util::db_err)?;
    let list: Vec<_> = stmt
        .query_map([uid], |r| {
            Ok(json!({
                "username": r.get::<_, String>(0)?, "action": r.get::<_, String>(1)?, "ip": r.get::<_, String>(2)?,
                "detail": r.get::<_, String>(3)?, "createdAt": r.get::<_, i64>(4)?,
            }))
        })
        .map_err(util::db_err)?
        .filter_map(Result::ok)
        .collect();
    ok_json(StatusCode::OK, json!(list))
}

pub async fn users(State(app): State<AppState>, _root: Root) -> Res {
    let db = app.db();
    let mut stmt = db
        .prepare("SELECT id, username, is_root, password_hash != '', created_at FROM users ORDER BY is_root DESC, username")
        .map_err(util::db_err)?;
    let list: Vec<_> = stmt
        .query_map([], |r| {
            Ok(json!({
                "id": r.get::<_, i64>(0)?, "username": r.get::<_, String>(1)?, "isRoot": r.get::<_, bool>(2)?,
                "active": r.get::<_, bool>(3)?, "createdAt": r.get::<_, i64>(4)?,
            }))
        })
        .map_err(util::db_err)?
        .filter_map(Result::ok)
        .collect();
    ok_json(StatusCode::OK, json!(list))
}

pub fn valid_username(s: &str) -> bool {
    (2..=32).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-@".contains(&b))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct UserReq {
    username: String,
    password: String,
}

pub async fn user_create(State(app): State<AppState>, ClientIp(ip): ClientIp, Root(u): Root, body: Bytes) -> Res {
    let req: UserReq = parse(&body)?;
    let username = req.username.trim();
    if !valid_username(username) {
        return Err(err(StatusCode::BAD_REQUEST, "username must be 2-32 characters: letters, digits, dot, dash, underscore or @"));
    }
    check_password(&req.password)?;
    let t = now();
    app.db()
        .execute(
            "INSERT INTO users (username, password_hash, created_at, updated_at) VALUES (?1, ?2, ?3, ?3)",
            params![username, util::hash_password(&req.password), t],
        )
        .map_err(|_| err(StatusCode::CONFLICT, "username already exists"))?;
    app.audit(u.id, &u.username, "admin_created", &ip, username);
    ok_json(StatusCode::CREATED, json!({}))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ResetReq {
    password: String,
}

pub async fn user_reset(State(app): State<AppState>, ClientIp(ip): ClientIp, Root(u): Root, Path(id): Path<i64>, body: Bytes) -> Res {
    let req: ResetReq = parse(&body)?;
    check_password(&req.password)?;
    let name: Option<String> = {
        let db = app.db();
        let name = db.query_row("SELECT username FROM users WHERE id = ?1 AND is_root = 0", [id], |r| r.get(0)).optional().map_err(util::db_err)?;
        if name.is_some() {
            db.execute("UPDATE users SET password_hash = ?1, updated_at = ?2 WHERE id = ?3", params![util::hash_password(&req.password), now(), id])
                .map_err(util::db_err)?;
            db.execute("DELETE FROM sessions WHERE user_id = ?1", [id]).map_err(util::db_err)?;
        }
        name
    };
    let Some(name) = name else {
        return Err(err(StatusCode::NOT_FOUND, "user not found"));
    };
    app.audit(u.id, &u.username, "admin_password_reset", &ip, &name);
    no_content()
}

pub async fn user_delete(State(app): State<AppState>, ClientIp(ip): ClientIp, Root(u): Root, Path(id): Path<i64>) -> Res {
    let username: Option<String> = {
        let db = app.db();
        let name = db.query_row("SELECT username FROM users WHERE id = ?1 AND is_root = 0", [id], |r| r.get(0)).optional().map_err(util::db_err)?;
        if name.is_some() {
            db.execute("DELETE FROM users WHERE id = ?1 AND is_root = 0", [id]).map_err(util::db_err)?;
        }
        name
    };
    let Some(username) = username else {
        return Err(err(StatusCode::NOT_FOUND, "user not found"));
    };
    app.audit(u.id, &u.username, "admin_deleted", &ip, &username);
    no_content()
}
