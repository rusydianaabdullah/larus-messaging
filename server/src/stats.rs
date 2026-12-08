//! Access analytics: every connect, publish, push and failed login lands in `events`.
//! Writes are buffered in memory and flushed in one transaction, so the hot path never waits on disk.
use std::sync::Mutex;

use axum::{
    extract::{Query, State},
    http::StatusCode,
};
use rusqlite::params;
use serde::Deserialize;
use serde_json::{json, Value};

use crate::{
    auth::User,
    util::{self, now, ok_json, Res},
    App, AppState,
};

pub const RETENTION_DAYS: i64 = 30;
const MAX_BUFFER: usize = 10_000;

pub struct Event {
    ts: i64,
    client: String,
    channel: &'static str,
    action: &'static str,
    topic: String,
    ok: bool,
    ms: i64,
    ip: String,
    detail: String,
}

#[derive(Default)]
pub struct Recorder(Mutex<Vec<Event>>);

impl App {
    #[allow(clippy::too_many_arguments)]
    pub fn record(&self, client: &str, channel: &'static str, action: &'static str, topic: &str, ok: bool, ms: i64, ip: &str, detail: &str) {
        let mut buf = self.events.0.lock().unwrap_or_else(|e| e.into_inner());
        if buf.len() < MAX_BUFFER {
            let cut = |s: &str, n: usize| s.chars().take(n).collect::<String>();
            buf.push(Event { ts: now(), client: cut(client, 64), channel, action, topic: cut(topic, 128), ok, ms, ip: cut(ip, 64), detail: cut(detail, 300) });
        }
    }

    pub fn flush_events(&self) {
        let batch = std::mem::take(&mut *self.events.0.lock().unwrap_or_else(|e| e.into_inner()));
        if batch.is_empty() {
            return;
        }
        let mut db = self.db();
        let Ok(tx) = db.transaction() else { return };
        {
            let Ok(mut stmt) = tx.prepare_cached("INSERT INTO events (ts, client, channel, action, topic, ok, ms, ip, detail) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)") else {
                return;
            };
            for e in &batch {
                let _ = stmt.execute(params![e.ts, e.client, e.channel, e.action, e.topic, e.ok, e.ms, e.ip, e.detail]);
            }
        }
        let _ = tx.commit();
    }
}

pub async fn flush_loop(app: AppState) {
    loop {
        tokio::time::sleep(std::time::Duration::from_secs(2)).await;
        app.flush_events();
    }
}

#[derive(Deserialize)]
pub struct StatsQuery {
    range: Option<String>,
}

fn rows(db: &rusqlite::Connection, sql: &str, args: &[&dyn rusqlite::ToSql], cols: &[&str]) -> Vec<Value> {
    let Ok(mut stmt) = db.prepare(sql) else { return vec![] };
    stmt.query_map(args, |r| {
        let mut o = serde_json::Map::new();
        for (i, c) in cols.iter().enumerate() {
            let v: rusqlite::types::Value = r.get(i)?;
            o.insert((*c).to_string(), match v {
                rusqlite::types::Value::Integer(n) => json!(n),
                rusqlite::types::Value::Real(f) => json!(f),
                rusqlite::types::Value::Text(t) => json!(t),
                _ => Value::Null,
            });
        }
        Ok(Value::Object(o))
    })
    .map(|it| it.filter_map(Result::ok).collect())
    .unwrap_or_default()
}

pub async fn stats(State(app): State<AppState>, _u: User, Query(q): Query<StatsQuery>) -> Res {
    app.flush_events();
    let (span, bucket) = match q.range.as_deref() {
        Some("7d") => (7 * 86400, 6 * 3600),
        Some("30d") => (30 * 86400, 86400),
        _ => (86400, 3600),
    };
    let t = now();
    let since = (t - span) / bucket * bucket + bucket;
    let (connections, topics) = app.hub.snapshot();
    let db = app.db();
    let totals = rows(&db, "SELECT channel, action, sum(ok), sum(1 - ok), CAST(avg(ms) AS INTEGER) FROM events WHERE ts >= ?1 GROUP BY channel, action", &[&since], &["channel", "action", "ok", "failed", "avgMs"]);
    let series = rows(
        &db,
        "SELECT (ts / ?2) * ?2 AS b, channel, sum(ok), sum(1 - ok) FROM events WHERE ts >= ?1 AND action IN ('publish', 'notify') GROUP BY b, channel ORDER BY b",
        &[&since, &bucket],
        &["t", "channel", "ok", "failed"],
    );
    let top_clients = rows(&db, "SELECT client, count(*) AS n, sum(1 - ok) FROM events WHERE ts >= ?1 GROUP BY client ORDER BY n DESC LIMIT 10", &[&since], &["client", "count", "failed"]);
    let top_topics = rows(
        &db,
        "SELECT topic, channel, count(*) AS n FROM events WHERE ts >= ?1 AND topic != '' AND topic != '(token)' AND action IN ('publish', 'notify', 'subscribe') GROUP BY topic, channel ORDER BY n DESC LIMIT 10",
        &[&since],
        &["topic", "channel", "count"],
    );
    let recent = rows(&db, "SELECT ts, client, channel, action, topic, ok, ms, ip, detail FROM events ORDER BY id DESC LIMIT 100", &[], &["ts", "client", "channel", "action", "topic", "ok", "ms", "ip", "detail"]);
    let clients: i64 = db.query_row("SELECT count(*) FROM clients WHERE enabled = 1", [], |r| r.get(0)).map_err(util::db_err)?;
    ok_json(
        StatusCode::OK,
        json!({
            "now": t, "since": since, "bucket": bucket, "totals": totals, "series": series, "topClients": top_clients,
            "topTopics": top_topics, "recent": recent, "clients": clients,
            "live": { "connections": connections, "topics": topics.into_iter().take(20).map(|(t, n)| json!({ "topic": t, "subscribers": n })).collect::<Vec<_>>() },
        }),
    )
}

pub fn prune(db: &rusqlite::Connection) {
    let _ = db.execute("DELETE FROM events WHERE ts < ?1", params![now() - RETENTION_DAYS * 86400]);
}
