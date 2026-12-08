mod auth;
mod clients;
mod db;
mod fcm;
mod stats;
mod util;
mod ws;

use std::{net::SocketAddr, sync::Arc, time::Duration};

use axum::{
    body::Body,
    extract::{DefaultBodyLimit, Request},
    http::{header, HeaderValue, StatusCode, Uri},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{delete, get, post, put},
    Router,
};
use tower_http::cors::{AllowOrigin, CorsLayer};
use rust_embed::RustEmbed;

use crate::util::{err, Limiter};

#[derive(RustEmbed)]
#[folder = "dist/"]
struct Dist;

pub struct Config {
    pub port: String,
    pub app_url: String,
    pub db_path: String,
    pub db_key: String,
    pub secret: Vec<u8>,
    pub root_user: String,
    pub trust_proxy: bool,
    pub allowed_origins: Vec<String>,
}

pub struct App {
    pub cfg: Config,
    pub db: std::sync::Mutex<rusqlite::Connection>,
    pub limiter: Limiter,
    pub client_limiter: Limiter,
    pub setup_code: std::sync::Mutex<String>,
    pub hub: ws::Hub,
    pub tokens: fcm::Tokens,
    pub events: stats::Recorder,
    pub http: reqwest::Client,
}

pub type AppState = Arc<App>;

fn env(key: &str, fallback: &str) -> String {
    std::env::var(key).ok().map(|v| v.trim().to_string()).filter(|v| !v.is_empty()).unwrap_or_else(|| fallback.to_string())
}

fn fatal(msg: &str) -> ! {
    eprintln!("{msg}");
    std::process::exit(1)
}

fn load_config() -> Config {
    let cfg = Config {
        port: env("PORT", "8080"),
        app_url: env("APP_URL", "http://localhost:8080").trim_end_matches('/').to_string(),
        db_path: env("DB_PATH", "/data/messaging.db"),
        db_key: env("DB_KEY", ""),
        secret: env("SECRET_KEY", "").into_bytes(),
        root_user: env("ROOT_USERNAME", ""),
        trust_proxy: env("TRUST_PROXY", "true") == "true",
        // Browser origins allowed to call the public endpoints (the family-group PWA, Vite dev).
        allowed_origins: env("ALLOWED_ORIGINS", "https://family-group.larus.id,http://localhost:5173,http://localhost:4173")
            .split(',')
            .map(|o| o.trim().trim_end_matches('/').to_string())
            .filter(|o| !o.is_empty())
            .collect(),
    };
    if cfg.db_key.len() != 64 || hex::decode(&cfg.db_key).is_err() {
        fatal("DB_KEY must be 64 hex characters (generate: openssl rand -hex 32)");
    }
    if cfg.secret.len() < 32 {
        fatal("SECRET_KEY must be at least 32 characters (generate: openssl rand -hex 32)");
    }
    if cfg.root_user.is_empty() {
        fatal("ROOT_USERNAME is required");
    }
    cfg
}

#[tokio::main]
async fn main() {
    if std::env::args().nth(1).as_deref() == Some("-healthcheck") {
        std::process::exit(healthcheck());
    }
    let cfg = load_config();
    let conn = db::open(&cfg);
    let app: AppState = Arc::new(App {
        cfg,
        db: std::sync::Mutex::new(conn),
        limiter: Limiter::default(),
        client_limiter: Limiter::default(),
        setup_code: std::sync::Mutex::new(String::new()),
        hub: ws::Hub::default(),
        tokens: fcm::Tokens::default(),
        events: stats::Recorder::default(),
        http: reqwest::Client::builder().timeout(Duration::from_secs(20)).build().expect("http client"),
    });
    db::ensure_root(&app);
    db::seed_clients(&app);

    let router = routes(app.clone()).layer(middleware::from_fn_with_state(app.clone(), security_headers));

    tokio::spawn(cleanup_loop(app.clone()));
    tokio::spawn(stats::flush_loop(app.clone()));
    let addr: SocketAddr = format!("0.0.0.0:{}", app.cfg.port).parse().expect("PORT");
    let listener = tokio::net::TcpListener::bind(addr).await.expect("bind");
    println!("larus-messaging listening on {addr}");
    axum::serve(listener, router.into_make_service_with_connect_info::<SocketAddr>())
        .with_graceful_shutdown(shutdown(app.clone()))
        .await
        .expect("server");
}

fn healthcheck() -> i32 {
    use std::io::{Read, Write};
    let port = env("PORT", "8080");
    let Ok(mut s) = std::net::TcpStream::connect_timeout(&format!("127.0.0.1:{port}").parse().unwrap(), Duration::from_secs(2)) else {
        return 1;
    };
    let _ = s.set_read_timeout(Some(Duration::from_secs(2)));
    let _ = s.write_all(b"GET /api/health HTTP/1.0\r\nHost: localhost\r\n\r\n");
    let mut buf = [0u8; 16];
    let n = s.read(&mut buf).unwrap_or(0);
    if String::from_utf8_lossy(&buf[..n]).contains(" 200") { 0 } else { 1 }
}

fn routes(app: AppState) -> Router {
    // "*" allows any origin (safe: these endpoints authenticate with a header, never a cookie).
    let origins = if app.cfg.allowed_origins.iter().any(|o| o == "*") {
        AllowOrigin::any()
    } else {
        AllowOrigin::list(app.cfg.allowed_origins.iter().filter_map(|o| o.parse::<HeaderValue>().ok()))
    };
    // Public messaging endpoints: HTTP Basic with a client's credentials, never a cookie.
    let public = Router::new()
        .route("/ws", get(ws::upgrade))
        .route("/publish", post(ws::publish_http))
        .route("/notify", post(fcm::notify))
        .route("/subscribe", post(fcm::subscribe))
        .route("/unsubscribe", post(fcm::unsubscribe))
        .route("/send", post(fcm::send_both))
        .route("/health", get(|| async { axum::Json(serde_json::json!({ "status": "ok" })) }))
        .layer(
            CorsLayer::new()
                .allow_origin(origins)
                .allow_methods([axum::http::Method::GET, axum::http::Method::POST, axum::http::Method::OPTIONS])
                .allow_headers([header::AUTHORIZATION, header::CONTENT_TYPE])
                .max_age(Duration::from_secs(86400)),
        )
        .layer(middleware::from_fn_with_state(app.clone(), access_log));
    Router::new()
        .route("/api/health", get(|| async { axum::Json(serde_json::json!({ "ok": true })) }))
        .route("/api/auth/status", get(auth::status))
        .route("/api/auth/setup", post(auth::setup))
        .route("/api/auth/login", post(auth::login))
        .route("/api/auth/refresh", post(auth::refresh))
        .route("/api/auth/logout", post(auth::logout))
        .route("/api/me", get(auth::me))
        .route("/api/me/password", post(auth::change_password))
        .route("/api/sessions", get(auth::sessions))
        .route("/api/sessions/{id}", delete(auth::revoke_session))
        .route("/api/audit", get(auth::audit_list))
        .route("/api/users", get(auth::users).post(auth::user_create))
        .route("/api/users/{id}/password", post(auth::user_reset))
        .route("/api/users/{id}", delete(auth::user_delete))
        .route("/api/clients", get(clients::list).post(clients::create))
        .route("/api/clients/{id}", put(clients::update).delete(clients::delete))
        .route("/api/clients/{id}/secret", get(clients::secret))
        .route("/api/firebase", get(fcm::list).post(fcm::create))
        .route("/api/firebase/{id}", put(fcm::update).delete(fcm::delete))
        .route("/api/firebase/{id}/check", post(fcm::check))
        .route("/api/test/notify", post(fcm::test_send))
        .route("/api/stats", get(stats::stats))
        .route("/api/{*rest}", axum::routing::any(|| async { err(StatusCode::NOT_FOUND, "not found") }))
        .merge(public)
        .fallback(static_file)
        .layer(DefaultBodyLimit::max(util::MAX_BODY))
        .with_state(app)
}

/// Uvicorn-style access line on stdout for the public endpoints, as the old Python services
/// printed: `INFO:     1.2.3.4:0 - "POST /notify HTTP/1.1" 200 OK`. Outermost layer, so CORS
/// preflights are logged too, as they were.
async fn access_log(axum::extract::State(app): axum::extract::State<AppState>, req: Request, next: Next) -> Response {
    use axum::extract::FromRequestParts;
    let (mut parts, body) = req.into_parts();
    let ip = util::ClientIp::from_request_parts(&mut parts, &app).await.map(|c| c.0).unwrap_or_default();
    let line = format!("{} {} {:?}", parts.method, parts.uri.path(), parts.version);
    let res = next.run(Request::from_parts(parts, body)).await;
    let st = res.status();
    println!("INFO:     {ip}:0 - \"{line}\" {} {}", st.as_u16(), st.canonical_reason().unwrap_or(""));
    res
}

/// Ctrl-C or `docker stop` (SIGTERM): flush the buffered analytics, then stop.
async fn shutdown(app: AppState) {
    let mut term = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()).expect("signal handler");
    tokio::select! {
        _ = tokio::signal::ctrl_c() => {}
        _ = term.recv() => {}
    }
    app.flush_events();
}

async fn static_file(uri: Uri) -> Response {
    let mut path = uri.path().trim_start_matches('/').to_string();
    if path.is_empty() || Dist::get(&path).is_none() {
        path = "index.html".into();
    }
    let Some(file) = Dist::get(&path) else {
        return (StatusCode::NOT_FOUND, "frontend not built").into_response();
    };
    let cache = if path.starts_with("assets/") { "public, max-age=31536000, immutable" } else { "no-cache" };
    let mime = mime_guess::from_path(&path).first_or_octet_stream();
    Response::builder()
        .header(header::CONTENT_TYPE, mime.as_ref())
        .header(header::CACHE_CONTROL, cache)
        .body(Body::from(file.data.into_owned()))
        .unwrap()
}

const CSP: &str = "default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data:; connect-src 'self' ws: wss:; font-src 'self'; manifest-src 'self'; worker-src 'self'; frame-ancestors 'none'; base-uri 'none'; form-action 'self'; object-src 'none'";

async fn security_headers(axum::extract::State(app): axum::extract::State<AppState>, req: Request, next: Next) -> Response {
    let is_api = req.uri().path().starts_with("/api/");
    let mut res = next.run(req).await;
    let h = res.headers_mut();
    h.insert(header::CONTENT_SECURITY_POLICY, HeaderValue::from_static(CSP));
    h.insert(header::X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    h.insert(header::X_FRAME_OPTIONS, HeaderValue::from_static("DENY"));
    h.insert(header::REFERRER_POLICY, HeaderValue::from_static("no-referrer"));
    h.insert("permissions-policy", HeaderValue::from_static("camera=(), microphone=(), geolocation=()"));
    h.insert("cross-origin-opener-policy", HeaderValue::from_static("same-origin"));
    if app.cfg.app_url.starts_with("https://") {
        h.insert(header::STRICT_TRANSPORT_SECURITY, HeaderValue::from_static("max-age=63072000"));
    }
    if is_api {
        h.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    }
    res
}

async fn cleanup_loop(app: AppState) {
    loop {
        {
            let now = util::now();
            let db = app.db();
            let _ = db.execute("DELETE FROM sessions WHERE expires_at < ?1", [now]);
            let _ = db.execute("DELETE FROM audit WHERE created_at < ?1", [now - 180 * 86400]);
            stats::prune(&db);
        }
        app.limiter.sweep();
        app.client_limiter.sweep();
        tokio::time::sleep(Duration::from_secs(600)).await;
    }
}

impl App {
    pub fn db(&self) -> std::sync::MutexGuard<'_, rusqlite::Connection> {
        self.db.lock().unwrap_or_else(|e| e.into_inner())
    }
}
