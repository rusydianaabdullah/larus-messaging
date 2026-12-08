use std::{
    collections::HashMap,
    net::SocketAddr,
    sync::Mutex,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use argon2::{Algorithm, Argon2, Params, Version};
use axum::{
    extract::{ConnectInfo, FromRequestParts},
    http::{request::Parts, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use base64::{
    engine::general_purpose::{STANDARD_NO_PAD, URL_SAFE_NO_PAD},
    Engine,
};
use hmac::{Hmac, Mac};
use rand::RngCore;
use serde::de::DeserializeOwned;
use serde_json::Value;
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;

use crate::{App, AppState};

pub const MAX_BODY: usize = 1 << 20;
pub const ACCESS_TTL: i64 = 600;

pub type Res = Result<Response, Response>;

pub fn now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs() as i64
}

pub fn err(status: StatusCode, msg: &str) -> Response {
    (status, Json(serde_json::json!({ "error": msg }))).into_response()
}

pub fn ok_json(status: StatusCode, v: Value) -> Res {
    Ok((status, Json(v)).into_response())
}

pub fn no_content() -> Res {
    Ok(StatusCode::NO_CONTENT.into_response())
}

pub fn db_err<E>(_: E) -> Response {
    err(StatusCode::INTERNAL_SERVER_ERROR, "database error")
}

/// Strict JSON body parsing with our own error shape.
pub fn parse<T: DeserializeOwned>(body: &[u8]) -> Result<T, Response> {
    serde_json::from_slice(body).map_err(|_| err(StatusCode::BAD_REQUEST, "invalid request body"))
}

pub fn random_bytes(n: usize) -> Vec<u8> {
    let mut buf = vec![0u8; n];
    rand::rngs::OsRng.fill_bytes(&mut buf);
    buf
}

pub fn rand_token(n: usize) -> String {
    URL_SAFE_NO_PAD.encode(random_bytes(n))
}

pub fn base32(bytes: &[u8]) -> String {
    const A: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";
    let (mut out, mut buf, mut bits) = (String::new(), 0u32, 0);
    for &b in bytes {
        buf = (buf << 8) | b as u32;
        bits += 8;
        while bits >= 5 {
            bits -= 5;
            out.push(A[((buf >> bits) & 31) as usize] as char);
        }
    }
    if bits > 0 {
        out.push(A[((buf << (5 - bits)) & 31) as usize] as char);
    }
    out
}

pub fn sha256hex(s: &str) -> String {
    hex::encode(Sha256::digest(s.as_bytes()))
}

pub fn ct_eq(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && bool::from(a.ct_eq(b))
}

fn argon(input: &str, salt: &[u8]) -> [u8; 32] {
    let params = Params::new(19 * 1024, 2, 1, Some(32)).unwrap();
    let mut out = [0u8; 32];
    // Argon2 is deliberately slow: keep it off the async scheduler.
    tokio::task::block_in_place(|| {
        Argon2::new(Algorithm::Argon2id, Version::V0x13, params).hash_password_into(input.as_bytes(), salt, &mut out).unwrap()
    });
    out
}

/// Argon2id hash of an admin password.
pub fn hash_password(auth_key: &str) -> String {
    let salt = random_bytes(16);
    format!("argon2id${}${}", STANDARD_NO_PAD.encode(&salt), STANDARD_NO_PAD.encode(argon(auth_key, &salt)))
}

pub fn verify_password(stored: &str, auth_key: &str) -> bool {
    let parts: Vec<&str> = stored.split('$').collect();
    if parts.len() != 3 || parts[0] != "argon2id" {
        return false;
    }
    match (STANDARD_NO_PAD.decode(parts[1]), STANDARD_NO_PAD.decode(parts[2])) {
        (Ok(salt), Ok(want)) => ct_eq(&argon(auth_key, &salt), &want),
        _ => false,
    }
}

/// Same cost as a real check, so unknown usernames are not revealed by timing.
pub fn dummy_verify(auth_key: &str) {
    let _ = argon(auth_key, b"0123456789abcdef");
}

pub fn hmac_b64(secret: &[u8], data: &[u8]) -> Vec<u8> {
    let mut mac = Hmac::<Sha256>::new_from_slice(secret).unwrap();
    mac.update(data);
    mac.finalize().into_bytes().to_vec()
}

/// Keyed hash of a messaging client's password. Fast on purpose: it runs on every
/// /notify call and WebSocket handshake, and the secret is a random server key.
pub fn client_secret_hash(secret: &[u8], password: &str) -> String {
    hex::encode(hmac_b64(secret, format!("client:{password}").as_bytes()))
}

impl App {
    fn sign(&self, payload: &str) -> String {
        URL_SAFE_NO_PAD.encode(hmac_b64(&self.cfg.secret, payload.as_bytes()))
    }

    pub fn issue_access(&self, user_id: i64, sid: &str) -> String {
        let enc = URL_SAFE_NO_PAD.encode(format!("{user_id}|{sid}|{}", now() + ACCESS_TTL));
        let sig = self.sign(&enc);
        format!("{enc}.{sig}")
    }

    pub fn parse_access(&self, token: &str) -> Option<(i64, String)> {
        let (enc, sig) = token.split_once('.')?;
        if !ct_eq(sig.as_bytes(), self.sign(enc).as_bytes()) {
            return None;
        }
        let raw = String::from_utf8(URL_SAFE_NO_PAD.decode(enc).ok()?).ok()?;
        let parts: Vec<&str> = raw.split('|').collect();
        if parts.len() != 3 || parts[2].parse::<i64>().ok()? < now() {
            return None;
        }
        Some((parts[0].parse().ok()?, parts[1].to_string()))
    }
}

/// Client IP: the proxy-supplied header when TRUST_PROXY=true, else the socket address.
pub struct ClientIp(pub String);

impl FromRequestParts<AppState> for ClientIp {
    type Rejection = Response;
    async fn from_request_parts(parts: &mut Parts, app: &AppState) -> Result<Self, Response> {
        if app.cfg.trust_proxy {
            if let Some(ip) = parts.headers.get("x-real-ip").and_then(|v| v.to_str().ok()).filter(|v| !v.is_empty()) {
                return Ok(ClientIp(ip.trim().to_string()));
            }
            if let Some(xff) = parts.headers.get("x-forwarded-for").and_then(|v| v.to_str().ok()) {
                if let Some(last) = xff.rsplit(',').next() {
                    return Ok(ClientIp(last.trim().to_string()));
                }
            }
        }
        let ip = parts.extensions.get::<ConnectInfo<SocketAddr>>().map(|c| c.0.ip().to_string()).unwrap_or_default();
        Ok(ClientIp(ip))
    }
}

/// Blocks a key after too many failures inside a window.
#[derive(Default)]
pub struct Limiter(Mutex<HashMap<String, (u32, Instant)>>);

const LIMIT_MAX: u32 = 5;
const LIMIT_WINDOW: Duration = Duration::from_secs(15 * 60);

impl Limiter {
    pub fn blocked(&self, keys: &[String]) -> bool {
        let map = self.0.lock().unwrap();
        keys.iter().any(|k| map.get(k).is_some_and(|(n, t)| t.elapsed() < LIMIT_WINDOW && *n >= LIMIT_MAX))
    }

    pub fn fail(&self, keys: &[String]) {
        let mut map = self.0.lock().unwrap();
        for k in keys {
            let e = map.entry(k.clone()).or_insert((0, Instant::now()));
            if e.1.elapsed() >= LIMIT_WINDOW {
                *e = (0, Instant::now());
            }
            e.0 += 1;
        }
    }

    pub fn reset(&self, keys: &[String]) {
        let mut map = self.0.lock().unwrap();
        for k in keys {
            map.remove(k);
        }
    }

    pub fn sweep(&self) {
        self.0.lock().unwrap().retain(|_, (_, t)| t.elapsed() < LIMIT_WINDOW);
    }
}

pub fn device_name(ua: &str) -> String {
    let ua = ua.to_lowercase();
    let os = [("android", "Android"), ("iphone", "iPhone"), ("ipad", "iPad"), ("windows", "Windows"), ("mac os", "macOS"), ("linux", "Linux")]
        .iter()
        .find(|(k, _)| ua.contains(k))
        .map_or("Unknown OS", |(_, v)| v);
    let browser = [("edg/", "Edge"), ("firefox", "Firefox"), ("chrome", "Chrome"), ("safari", "Safari")]
        .iter()
        .find(|(k, _)| ua.contains(k))
        .map_or("Browser", |(_, v)| v);
    format!("{browser} on {os}")
}
