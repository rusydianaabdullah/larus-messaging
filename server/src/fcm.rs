//! Firebase Cloud Messaging relay (formerly fcm-service), talking to the FCM HTTP v1 API with
//! service-account keys stored in the encrypted database instead of a mounted JSON file.
use std::{collections::HashMap, time::Instant};

use axum::{
    body::Bytes,
    extract::{Path, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    Json,
};
use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

use crate::{
    auth::User,
    clients::Client,
    util::{self, err, no_content, now, ok_json, parse, ClientIp, Res},
    AppState,
};

/// A chat doorbell older than an hour is noise; FCM's default is four weeks.
const MESSAGE_TTL: i64 = 3600;
/// A ring is stale once the caller has given up.
const CALL_TTL: i64 = 45;
const SCOPES: &str = "https://www.googleapis.com/auth/firebase.messaging https://www.googleapis.com/auth/cloud-platform";

/// Error body for the public endpoints: `detail` keeps old FastAPI callers working.
pub fn pub_err(status: StatusCode, msg: &str) -> Response {
    (status, Json(json!({ "detail": msg, "error": msg }))).into_response()
}

pub fn pub_parse<T: serde::de::DeserializeOwned>(body: &[u8]) -> Result<T, Response> {
    serde_json::from_slice(body).map_err(|e| pub_err(StatusCode::UNPROCESSABLE_ENTITY, &format!("invalid request body: {e}")))
}

#[derive(Deserialize)]
struct ServiceAccount {
    project_id: String,
    client_email: String,
    private_key: String,
    #[serde(default)]
    private_key_id: String,
    #[serde(default = "default_token_uri")]
    token_uri: String,
}

fn default_token_uri() -> String {
    "https://oauth2.googleapis.com/token".into()
}

/// Cached OAuth access tokens, per firebase config.
#[derive(Default)]
pub struct Tokens(tokio::sync::Mutex<HashMap<i64, (String, i64)>>);

impl Tokens {
    pub async fn forget(&self, id: i64) {
        self.0.lock().await.remove(&id);
    }
}

fn load_account(app: &AppState, id: Option<i64>) -> Result<(i64, ServiceAccount), String> {
    let row: Option<(i64, String)> = {
        let db = app.db();
        let q = match id {
            Some(id) => db.query_row("SELECT id, sa_json FROM firebase WHERE id = ?1", [id], |r| Ok((r.get(0)?, r.get(1)?))),
            None => db.query_row("SELECT id, sa_json FROM firebase ORDER BY is_default DESC, id LIMIT 1", [], |r| Ok((r.get(0)?, r.get(1)?))),
        };
        q.optional().map_err(|e| e.to_string())?
    };
    let (id, raw) = row.ok_or("no Firebase project is configured; add one in Admin › Firebase")?;
    let sa: ServiceAccount = serde_json::from_str(&raw).map_err(|e| format!("stored service account is invalid: {e}"))?;
    Ok((id, sa))
}

async fn access_token(app: &AppState, id: i64, sa: &ServiceAccount) -> Result<String, String> {
    let mut cache = app.tokens.0.lock().await;
    if let Some((tok, exp)) = cache.get(&id) {
        if *exp > now() + 120 {
            return Ok(tok.clone());
        }
    }
    #[derive(Serialize)]
    struct Claims<'a> {
        iss: &'a str,
        scope: &'a str,
        aud: &'a str,
        iat: i64,
        exp: i64,
    }
    let iat = now();
    let mut header = jsonwebtoken::Header::new(jsonwebtoken::Algorithm::RS256);
    if !sa.private_key_id.is_empty() {
        header.kid = Some(sa.private_key_id.clone());
    }
    let key = jsonwebtoken::EncodingKey::from_rsa_pem(sa.private_key.as_bytes()).map_err(|e| format!("private_key: {e}"))?;
    let assertion = jsonwebtoken::encode(&header, &Claims { iss: &sa.client_email, scope: SCOPES, aud: &sa.token_uri, iat, exp: iat + 3600 }, &key)
        .map_err(|e| format!("sign: {e}"))?;
    let res = app
        .http
        .post(&sa.token_uri)
        .header("content-type", "application/x-www-form-urlencoded")
        .body(format!("grant_type=urn%3Aietf%3Aparams%3Aoauth%3Agrant-type%3Ajwt-bearer&assertion={assertion}"))
        .send()
        .await
        .map_err(|e| format!("token request: {e}"))?;
    let status = res.status();
    let body: Value = res.json().await.unwrap_or_default();
    let Some(tok) = body["access_token"].as_str() else {
        return Err(format!("token request {status}: {}", body["error_description"].as_str().or(body["error"].as_str()).unwrap_or("no access_token")));
    };
    let exp = iat + body["expires_in"].as_i64().unwrap_or(3600);
    cache.insert(id, (tok.to_string(), exp));
    Ok(tok.to_string())
}

#[derive(Deserialize, Clone)]
#[serde(deny_unknown_fields)]
pub struct NotifyReq {
    pub token: Option<String>,
    pub topic: Option<String>,
    #[serde(default = "default_kind")]
    pub kind: String,
    pub title: Option<String>,
    pub body: Option<String>,
    pub data: Option<HashMap<String, String>>,
}

fn default_kind() -> String {
    "message".into()
}

impl NotifyReq {
    /// Same rules as the old service: exactly one target; title/body required for a message
    /// and refused for a call (a call is data-only so the app's own code wakes up to ring).
    fn validate(&self) -> Result<(), String> {
        let has = |v: &Option<String>| v.as_deref().is_some_and(|s| !s.is_empty());
        if has(&self.token) == has(&self.topic) {
            return Err("Provide exactly one of \"token\" or \"topic\".".into());
        }
        match self.kind.as_str() {
            "call" if self.title.is_some() || self.body.is_some() => Err("\"title\" and \"body\" are not sent for kind=\"call\"; omit them.".into()),
            "call" => Ok(()),
            "message" if !has(&self.title) || !has(&self.body) => Err("\"title\" and \"body\" are required for kind=\"message\".".into()),
            "message" => Ok(()),
            _ => Err("\"kind\" must be \"message\" or \"call\".".into()),
        }
    }

    fn message(&self) -> Value {
        let is_call = self.kind == "call";
        let ttl = if is_call { CALL_TTL } else { MESSAGE_TTL };
        let mut data: Map<String, Value> = self.data.clone().unwrap_or_default().into_iter().map(|(k, v)| (k, Value::String(v))).collect();
        data.insert("kind".into(), Value::String(self.kind.clone()));
        let mut webpush = json!({ "headers": { "TTL": ttl.to_string(), "Urgency": "high" } });
        let mut msg = json!({
            "data": data,
            "android": { "priority": "HIGH", "ttl": format!("{ttl}s") },
        });
        if !is_call {
            msg["notification"] = json!({ "title": self.title, "body": self.body });
            let mut n = json!({ "title": self.title, "body": self.body, "icon": "./icons/icon-192.png" });
            if let Some(g) = self.data.as_ref().and_then(|d| d.get("groupId")) {
                n["tag"] = json!(format!("group:{g}"));
            }
            webpush["notification"] = n;
        }
        msg["webpush"] = webpush;
        match (&self.token, &self.topic) {
            (Some(t), _) if !t.is_empty() => msg["token"] = json!(t),
            (_, Some(t)) => msg["topic"] = json!(t),
            _ => {}
        }
        json!({ "message": msg })
    }

    fn target(&self) -> String {
        self.topic.clone().filter(|t| !t.is_empty()).unwrap_or_else(|| "(token)".into())
    }
}

async fn send(app: &AppState, firebase_id: Option<i64>, req: &NotifyReq) -> Result<String, String> {
    let (id, sa) = load_account(app, firebase_id)?;
    let tok = access_token(app, id, &sa).await?;
    let url = format!("https://fcm.googleapis.com/v1/projects/{}/messages:send", sa.project_id);
    let res = app.http.post(url).bearer_auth(tok).json(&req.message()).send().await.map_err(|e| e.to_string())?;
    let status = res.status();
    let body: Value = res.json().await.unwrap_or_default();
    if status.is_success() {
        return Ok(body["name"].as_str().unwrap_or_default().to_string());
    }
    if status == reqwest::StatusCode::UNAUTHORIZED {
        app.tokens.forget(id).await;
    }
    Err(body["error"]["message"].as_str().map(str::to_string).unwrap_or_else(|| format!("HTTP {status}")))
}

/// Sends and records (the request must already be validated).
async fn notify_raw(app: &AppState, who: &str, firebase_id: Option<i64>, req: &NotifyReq, ip: &str) -> Result<String, String> {
    let t0 = Instant::now();
    let result = send(app, firebase_id, req).await;
    let detail = match &result {
        Ok(_) => req.kind.clone(),
        Err(e) => e.clone(),
    };
    app.record(who, "fcm", "notify", &req.target(), result.is_ok(), t0.elapsed().as_millis() as i64, ip, &detail);
    result
}

/// Validates, sends and records; shared by /notify and the admin test button.
pub async fn notify_checked(app: &AppState, who: &str, firebase_id: Option<i64>, req: &NotifyReq, ip: &str) -> Result<String, Response> {
    req.validate().map_err(|e| pub_err(StatusCode::UNPROCESSABLE_ENTITY, &e))?;
    notify_raw(app, who, firebase_id, req, ip).await.map_err(|e| pub_err(StatusCode::BAD_GATEWAY, &format!("FCM send failed: {e}")))
}

fn need_fcm(client: &Client) -> Result<(), Response> {
    if client.fcm {
        Ok(())
    } else {
        Err(pub_err(StatusCode::FORBIDDEN, "this client is not allowed to use FCM"))
    }
}

pub async fn notify(State(app): State<AppState>, ClientIp(ip): ClientIp, client: Client, body: Bytes) -> Res {
    need_fcm(&client)?;
    let req: NotifyReq = pub_parse(&body)?;
    let id = notify_checked(&app, &client.username, client.firebase_id, &req, &ip).await?;
    ok_json(StatusCode::OK, json!({ "message_id": id }))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TopicReq {
    token: String,
    topic: String,
}

/// Web clients cannot subscribe their own token to a topic; only the server-side IID API can.
/// A refused token comes back as 200 with success_count 0 and the reason in `errors`.
async fn manage_topic(app: &AppState, client: &Client, req: &TopicReq, add: bool, ip: &str) -> Result<Value, Response> {
    if req.token.is_empty() || req.topic.is_empty() {
        return Err(pub_err(StatusCode::UNPROCESSABLE_ENTITY, "\"token\" and \"topic\" are required"));
    }
    let action = if add { "subscribe" } else { "unsubscribe" };
    let t0 = Instant::now();
    let result: Result<Value, String> = async {
        let (id, sa) = load_account(app, client.firebase_id)?;
        let tok = access_token(app, id, &sa).await?;
        let url = format!("https://iid.googleapis.com/iii/v1:{}", if add { "batchAdd" } else { "batchRemove" });
        let topic = req.topic.trim_start_matches("/topics/");
        let res = app
            .http
            .post(url)
            .bearer_auth(tok)
            .header("access_token_auth", "true")
            .json(&json!({ "to": format!("/topics/{topic}"), "registration_tokens": [req.token] }))
            .send()
            .await
            .map_err(|e| e.to_string())?;
        let status = res.status();
        let body: Value = res.json().await.unwrap_or_default();
        if !status.is_success() {
            return Err(body["error"].as_str().map(str::to_string).unwrap_or_else(|| format!("HTTP {status}")));
        }
        let errors: Vec<String> = body["results"].as_array().into_iter().flatten().filter_map(|r| r["error"].as_str().map(str::to_string)).collect();
        let fails = errors.len();
        Ok(json!({ "success_count": 1 - fails.min(1), "failure_count": fails, "errors": errors }))
    }
    .await;
    let ok = result.as_ref().is_ok_and(|v| v["failure_count"] == 0);
    let detail = match &result {
        Ok(v) => v["errors"].as_array().map(|e| e.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(", ")).unwrap_or_default(),
        Err(e) => e.clone(),
    };
    app.record(&client.username, "fcm", action, &req.topic, ok, t0.elapsed().as_millis() as i64, ip, &detail);
    result.map_err(|e| pub_err(StatusCode::BAD_GATEWAY, &format!("FCM {action} failed: {e}")))
}

pub async fn subscribe(State(app): State<AppState>, ClientIp(ip): ClientIp, client: Client, body: Bytes) -> Res {
    need_fcm(&client)?;
    let req: TopicReq = pub_parse(&body)?;
    ok_json(StatusCode::OK, manage_topic(&app, &client, &req, true, &ip).await?)
}

pub async fn unsubscribe(State(app): State<AppState>, ClientIp(ip): ClientIp, client: Client, body: Bytes) -> Res {
    need_fcm(&client)?;
    let req: TopicReq = pub_parse(&body)?;
    ok_json(StatusCode::OK, manage_topic(&app, &client, &req, false, &ip).await?)
}

/// POST /send: WebSocket and/or FCM in one call.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SendReq {
    ws: Option<crate::ws::PublishReq>,
    fcm: Option<NotifyReq>,
}

pub async fn send_both(State(app): State<AppState>, ClientIp(ip): ClientIp, client: Client, body: Bytes) -> Res {
    let req: SendReq = pub_parse(&body)?;
    if req.ws.is_none() && req.fcm.is_none() {
        return Err(pub_err(StatusCode::UNPROCESSABLE_ENTITY, "provide \"ws\", \"fcm\" or both"));
    }
    if req.ws.is_some() && !client.ws {
        return Err(pub_err(StatusCode::FORBIDDEN, "this client is not allowed to use WebSocket"));
    }
    if let Some(f) = &req.fcm {
        need_fcm(&client)?;
        f.validate().map_err(|e| pub_err(StatusCode::UNPROCESSABLE_ENTITY, &e))?;
    }
    let mut out = json!({});
    if let Some(w) = &req.ws {
        out["ws"] = match crate::ws::publish_checked(&app, &client, w, &ip) {
            Ok(n) => json!({ "delivered": n }),
            Err(_) => json!({ "error": "\"topic\" and \"message\" are required" }),
        };
    }
    if let Some(f) = &req.fcm {
        out["fcm"] = match notify_raw(&app, &client.username, client.firebase_id, f, &ip).await {
            Ok(id) => json!({ "message_id": id }),
            Err(e) => json!({ "error": format!("FCM send failed: {e}") }),
        };
    }
    ok_json(StatusCode::OK, out)
}

// ---- admin: Firebase projects ----

pub async fn list(State(app): State<AppState>, _u: User) -> Res {
    let db = app.db();
    let mut stmt = db
        .prepare(
            "SELECT f.id, f.name, f.project_id, f.client_email, f.is_default, f.created_at, (SELECT count(*) FROM clients c WHERE c.firebase_id = f.id)
             FROM firebase f ORDER BY f.is_default DESC, f.name",
        )
        .map_err(util::db_err)?;
    let list: Vec<_> = stmt
        .query_map([], |r| {
            Ok(json!({
                "id": r.get::<_, i64>(0)?, "name": r.get::<_, String>(1)?, "projectId": r.get::<_, String>(2)?,
                "clientEmail": r.get::<_, String>(3)?, "isDefault": r.get::<_, bool>(4)?, "createdAt": r.get::<_, i64>(5)?,
                "clients": r.get::<_, i64>(6)?,
            }))
        })
        .map_err(util::db_err)?
        .filter_map(Result::ok)
        .collect();
    ok_json(StatusCode::OK, json!(list))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct FirebaseReq {
    name: String,
    #[serde(default)]
    json: String,
    #[serde(default)]
    is_default: bool,
}

fn check_json(raw: &str) -> Result<ServiceAccount, Response> {
    let sa: ServiceAccount = serde_json::from_str(raw).map_err(|_| err(StatusCode::BAD_REQUEST, "not a service-account JSON (needs project_id, client_email, private_key)"))?;
    jsonwebtoken::EncodingKey::from_rsa_pem(sa.private_key.as_bytes()).map_err(|_| err(StatusCode::BAD_REQUEST, "private_key is not a valid RSA key"))?;
    Ok(sa)
}

fn set_default(app: &AppState, id: i64) {
    let _ = app.db().execute("UPDATE firebase SET is_default = (id = ?1)", [id]);
}

pub async fn create(State(app): State<AppState>, ClientIp(ip): ClientIp, u: User, body: Bytes) -> Res {
    let req: FirebaseReq = parse(&body)?;
    let name = req.name.trim();
    if name.is_empty() || name.len() > 64 {
        return Err(err(StatusCode::BAD_REQUEST, "name is required (max 64 characters)"));
    }
    let sa = check_json(&req.json)?;
    let id = {
        let db = app.db();
        let first: i64 = db.query_row("SELECT count(*) FROM firebase", [], |r| r.get(0)).map_err(util::db_err)?;
        db.execute(
            "INSERT INTO firebase (name, project_id, client_email, sa_json, is_default, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![name, sa.project_id, sa.client_email, req.json.trim(), req.is_default || first == 0, now()],
        )
        .map_err(|_| err(StatusCode::CONFLICT, "a project with this name already exists"))?;
        db.last_insert_rowid()
    };
    if req.is_default {
        set_default(&app, id);
    }
    app.audit(u.id, &u.username, "firebase_added", &ip, &format!("{name} ({})", sa.project_id));
    ok_json(StatusCode::CREATED, json!({ "id": id }))
}

pub async fn update(State(app): State<AppState>, ClientIp(ip): ClientIp, u: User, Path(id): Path<i64>, body: Bytes) -> Res {
    let req: FirebaseReq = parse(&body)?;
    let name = req.name.trim();
    if name.is_empty() || name.len() > 64 {
        return Err(err(StatusCode::BAD_REQUEST, "name is required (max 64 characters)"));
    }
    {
        let db = app.db();
        let n = db.execute("UPDATE firebase SET name = ?1 WHERE id = ?2", params![name, id]).map_err(|_| err(StatusCode::CONFLICT, "a project with this name already exists"))?;
        if n == 0 {
            return Err(err(StatusCode::NOT_FOUND, "project not found"));
        }
        if !req.json.trim().is_empty() {
            let sa = check_json(&req.json)?;
            db.execute("UPDATE firebase SET project_id = ?1, client_email = ?2, sa_json = ?3 WHERE id = ?4", params![sa.project_id, sa.client_email, req.json.trim(), id])
                .map_err(util::db_err)?;
        }
    }
    if req.is_default {
        set_default(&app, id);
    }
    app.tokens.forget(id).await;
    app.audit(u.id, &u.username, "firebase_updated", &ip, name);
    no_content()
}

pub async fn delete(State(app): State<AppState>, ClientIp(ip): ClientIp, u: User, Path(id): Path<i64>) -> Res {
    let name: Option<String> = {
        let db = app.db();
        let name = db.query_row("SELECT name FROM firebase WHERE id = ?1", [id], |r| r.get(0)).optional().map_err(util::db_err)?;
        db.execute("DELETE FROM firebase WHERE id = ?1", [id]).map_err(util::db_err)?;
        // Keep exactly one default while any project remains.
        let _ = db.execute("UPDATE firebase SET is_default = 1 WHERE id = (SELECT min(id) FROM firebase) AND NOT EXISTS (SELECT 1 FROM firebase WHERE is_default = 1)", []);
        name
    };
    let Some(name) = name else {
        return Err(err(StatusCode::NOT_FOUND, "project not found"));
    };
    app.tokens.forget(id).await;
    app.audit(u.id, &u.username, "firebase_deleted", &ip, &name);
    no_content()
}

/// Checks that Google accepts the key, without sending anything to a device.
pub async fn check(State(app): State<AppState>, _u: User, Path(id): Path<i64>) -> Res {
    let (id, sa) = load_account(&app, Some(id)).map_err(|e| err(StatusCode::NOT_FOUND, &e))?;
    app.tokens.forget(id).await;
    access_token(&app, id, &sa).await.map_err(|e| err(StatusCode::BAD_GATEWAY, &e))?;
    ok_json(StatusCode::OK, json!({ "ok": true, "projectId": sa.project_id }))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TestReq {
    firebase_id: Option<i64>,
    notify: NotifyReq,
}

/// Admin "send test push" from the Examples page.
pub async fn test_send(State(app): State<AppState>, ClientIp(ip): ClientIp, u: User, body: Bytes) -> Res {
    let req: TestReq = parse(&body)?;
    let id = notify_checked(&app, &format!("admin:{}", u.username), req.firebase_id, &req.notify, &ip).await?;
    ok_json(StatusCode::OK, json!({ "message_id": id }))
}
