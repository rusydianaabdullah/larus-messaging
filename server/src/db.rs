use rusqlite::{params, Connection, OptionalExtension};

use crate::{fatal, util, App, Config};

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS users (
  id INTEGER PRIMARY KEY,
  username TEXT NOT NULL UNIQUE COLLATE NOCASE,
  is_root INTEGER NOT NULL DEFAULT 0,
  password_hash TEXT NOT NULL DEFAULT '',
  created_at INTEGER NOT NULL,
  updated_at INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS sessions (
  id TEXT PRIMARY KEY,
  user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
  token_hash TEXT NOT NULL UNIQUE,
  device TEXT NOT NULL,
  ip TEXT NOT NULL,
  remember INTEGER NOT NULL,
  created_at INTEGER NOT NULL,
  last_used_at INTEGER NOT NULL,
  expires_at INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_sessions_user ON sessions(user_id);
CREATE TABLE IF NOT EXISTS audit (
  id INTEGER PRIMARY KEY,
  user_id INTEGER,
  username TEXT NOT NULL,
  action TEXT NOT NULL,
  ip TEXT NOT NULL,
  detail TEXT NOT NULL DEFAULT '',
  created_at INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_audit_user ON audit(user_id, created_at);
CREATE TABLE IF NOT EXISTS firebase (
  id INTEGER PRIMARY KEY,
  name TEXT NOT NULL UNIQUE COLLATE NOCASE,
  project_id TEXT NOT NULL,
  client_email TEXT NOT NULL,
  sa_json TEXT NOT NULL,
  is_default INTEGER NOT NULL DEFAULT 0,
  created_at INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS clients (
  id INTEGER PRIMARY KEY,
  username TEXT NOT NULL UNIQUE,
  secret_hash TEXT NOT NULL,
  ws INTEGER NOT NULL DEFAULT 0,
  fcm INTEGER NOT NULL DEFAULT 0,
  firebase_id INTEGER REFERENCES firebase(id) ON DELETE SET NULL,
  enabled INTEGER NOT NULL DEFAULT 1,
  note TEXT NOT NULL DEFAULT '',
  created_at INTEGER NOT NULL,
  last_used_at INTEGER
);
CREATE TABLE IF NOT EXISTS events (
  id INTEGER PRIMARY KEY,
  ts INTEGER NOT NULL,
  client TEXT NOT NULL,
  channel TEXT NOT NULL,
  action TEXT NOT NULL,
  topic TEXT NOT NULL DEFAULT '',
  ok INTEGER NOT NULL,
  ms INTEGER NOT NULL DEFAULT 0,
  ip TEXT NOT NULL DEFAULT '',
  detail TEXT NOT NULL DEFAULT ''
);
CREATE INDEX IF NOT EXISTS idx_events_ts ON events(ts);
";

pub fn open(cfg: &Config) -> Connection {
    if let Some(dir) = std::path::Path::new(&cfg.db_path).parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let conn = Connection::open(&cfg.db_path).unwrap_or_else(|e| fatal(&format!("open database: {e}")));
    // Raw 256-bit SQLCipher key; db_key was validated as hex, so it is safe to inline.
    let setup = || -> rusqlite::Result<()> {
        conn.execute_batch(&format!("PRAGMA key = \"x'{}'\";", cfg.db_key))?;
        conn.query_row("SELECT count(*) FROM sqlite_master", [], |_| Ok(()))?;
        conn.query_row("PRAGMA journal_mode = WAL", [], |_| Ok(()))?;
        conn.execute_batch("PRAGMA foreign_keys = ON; PRAGMA synchronous = NORMAL; PRAGMA busy_timeout = 5000; PRAGMA secure_delete = ON;")?;
        conn.execute_batch(SCHEMA)?;
        // v2: client password kept (inside the encrypted DB) so admins can copy it later.
        if conn.prepare("SELECT secret FROM clients LIMIT 0").is_err() {
            conn.execute_batch("ALTER TABLE clients ADD COLUMN secret TEXT NOT NULL DEFAULT ''")?;
        }
        Ok(())
    };
    if let Err(e) = setup() {
        fatal(&format!("cannot open database (wrong DB_KEY?): {e}"));
    }
    conn
}

pub fn ensure_root(app: &App) {
    let now = util::now();
    let db = app.db();
    let existing: Option<(i64, String)> = db
        .query_row("SELECT id, password_hash FROM users WHERE is_root = 1", [], |r| Ok((r.get(0)?, r.get(1)?)))
        .optional()
        .unwrap_or_else(|e| fatal(&format!("root user: {e}")));
    let result = match &existing {
        None => db.execute("INSERT INTO users (username, is_root, created_at, updated_at) VALUES (?1, 1, ?2, ?2)", params![app.cfg.root_user, now]),
        Some((id, _)) => db.execute("UPDATE users SET username = ?1 WHERE id = ?2", params![app.cfg.root_user, id]),
    };
    if let Err(e) = result {
        fatal(&format!("root user: {e}"));
    }
    if existing.map(|(_, h)| h.is_empty()).unwrap_or(true) {
        let code = util::base32(&util::random_bytes(10));
        println!("==============================================================");
        println!(" FIRST-TIME SETUP: log in as {:?} with setup code: {code}", app.cfg.root_user);
        println!("==============================================================");
        *app.setup_code.lock().unwrap() = code;
    }
}

/// One-time import of the legacy `RFID_USERS` / `FCM_USERS` ("user:pass,user2:pass2"), so
/// devices keep working through the switch. Runs only while the clients table is empty.
pub fn seed_clients(app: &App) {
    let db = app.db();
    let count: i64 = db.query_row("SELECT count(*) FROM clients", [], |r| r.get(0)).unwrap_or(1);
    if count > 0 {
        return;
    }
    let mut imported = 0;
    for (var, column) in [("RFID_USERS", "ws"), ("FCM_USERS", "fcm")] {
        let raw = std::env::var(var).unwrap_or_default();
        for pair in raw.split(',').map(str::trim).filter(|p| !p.is_empty()) {
            let Some((user, pass)) = pair.split_once(':').filter(|(u, p)| !u.is_empty() && !p.is_empty()) else {
                eprintln!("{var}: skipping malformed entry");
                continue;
            };
            let hash = util::client_secret_hash(&app.cfg.secret, pass);
            let existing: Option<String> = db.query_row("SELECT secret_hash FROM clients WHERE username = ?1", [user], |r| r.get(0)).optional().ok().flatten();
            let res = match existing {
                // Same name in both lists: one client with both channels (only if the password matches).
                Some(h) if h == hash => db.execute(&format!("UPDATE clients SET {column} = 1 WHERE username = ?1"), [user]),
                Some(_) => db.execute(
                    &format!("INSERT INTO clients (username, secret_hash, secret, {column}, note, created_at) VALUES (?1, ?2, ?5, 1, ?3, ?4)"),
                    params![format!("{user}-{column}"), hash, format!("imported from {var}"), util::now(), pass],
                ),
                None => db.execute(
                    &format!("INSERT INTO clients (username, secret_hash, secret, {column}, note, created_at) VALUES (?1, ?2, ?5, 1, ?3, ?4)"),
                    params![user, hash, format!("imported from {var}"), util::now(), pass],
                ),
            };
            if res.is_ok() {
                imported += 1;
            }
        }
    }
    if imported > 0 {
        println!("imported {imported} legacy client credential(s); remove RFID_USERS / FCM_USERS from .env");
    }
}

impl App {
    pub fn audit(&self, user_id: i64, username: &str, action: &str, ip: &str, detail: &str) {
        let uid = (user_id != 0).then_some(user_id);
        let _ = self.db().execute(
            "INSERT INTO audit (user_id, username, action, ip, detail, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![uid, username, action, ip, detail, util::now()],
        );
    }
}
