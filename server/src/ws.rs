//! The WebSocket topic bus (formerly rfid-service), wire-compatible with it:
//! the first frame is `{username, password, subscribe}`, then `{topic, message}` frames are
//! broadcast to every subscriber of `topic` as `{topic, from, message}`.
use std::{
    collections::HashMap,
    sync::Mutex,
    time::{Duration, Instant},
};

use axum::{
    body::Bytes,
    extract::{
        ws::{CloseFrame, Message, Utf8Bytes, WebSocket, WebSocketUpgrade},
        State,
    },
    http::StatusCode,
    response::Response,
};
use futures_util::{SinkExt, StreamExt};
use serde::Deserialize;
use serde_json::{json, Value};
use tokio::sync::mpsc::{unbounded_channel, UnboundedSender};

use crate::{
    clients::Client,
    util::{ok_json, ClientIp, Res},
    AppState,
};

const POLICY_VIOLATION: u16 = 1008;
const AUTH_TIMEOUT: Duration = Duration::from_secs(15);
const MAX_FRAME: usize = 256 * 1024;

struct Conn {
    client: String,
    tx: UnboundedSender<Message>,
}

#[derive(Default)]
struct HubInner {
    next_id: u64,
    topics: HashMap<String, HashMap<u64, Conn>>,
}

#[derive(Default)]
pub struct Hub(Mutex<HubInner>);

fn text(v: Value) -> Message {
    Message::Text(Utf8Bytes::from(v.to_string()))
}

fn close(reason: &'static str) -> Message {
    Message::Close(Some(CloseFrame { code: POLICY_VIOLATION, reason: Utf8Bytes::from_static(reason) }))
}

impl Hub {
    fn lock(&self) -> std::sync::MutexGuard<'_, HubInner> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn join(&self, topic: &str, client: &str, tx: UnboundedSender<Message>) -> u64 {
        let mut h = self.lock();
        h.next_id += 1;
        let id = h.next_id;
        h.topics.entry(topic.to_string()).or_default().insert(id, Conn { client: client.to_string(), tx });
        id
    }

    fn leave(&self, topic: &str, id: u64) {
        let mut h = self.lock();
        if let Some(subs) = h.topics.get_mut(topic) {
            subs.remove(&id);
            if subs.is_empty() {
                h.topics.remove(topic);
            }
        }
    }

    /// Sends to every subscriber of `topic`; returns how many received it.
    pub fn publish(&self, topic: &str, from: &str, message: &Value) -> usize {
        let frame = text(json!({ "topic": topic, "from": from, "message": message }));
        let h = self.lock();
        h.topics.get(topic).map_or(0, |subs| subs.values().filter(|c| c.tx.send(frame.clone()).is_ok()).count())
    }

    /// Closes every socket a client has open (after it is disabled, deleted or re-keyed).
    pub fn kick(&self, client: &str) {
        for subs in self.lock().topics.values() {
            for c in subs.values().filter(|c| c.client == client) {
                let _ = c.tx.send(close("credentials changed"));
            }
        }
    }

    /// (open connections, subscribers per topic)
    pub fn snapshot(&self) -> (usize, Vec<(String, usize)>) {
        let h = self.lock();
        let mut topics: Vec<_> = h.topics.iter().map(|(t, s)| (t.clone(), s.len())).collect();
        topics.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
        (topics.iter().map(|t| t.1).sum(), topics)
    }
}

pub async fn upgrade(State(app): State<AppState>, ClientIp(ip): ClientIp, ws: WebSocketUpgrade) -> Response {
    ws.max_message_size(MAX_FRAME).on_upgrade(move |socket| session(app, socket, ip))
}

#[derive(Deserialize)]
struct Hello {
    username: Option<String>,
    password: Option<String>,
    subscribe: Option<String>,
}

#[derive(Deserialize)]
struct Frame {
    topic: Option<String>,
    message: Option<Value>,
}

fn is_blank(v: &Option<Value>) -> bool {
    match v {
        None | Some(Value::Null) => true,
        Some(Value::String(s)) => s.is_empty(),
        _ => false,
    }
}

async fn session(app: AppState, socket: WebSocket, ip: String) {
    let (mut sink, mut stream) = socket.split();
    let (tx, mut rx) = unbounded_channel::<Message>();
    // One writer per socket: broadcasts from other tasks queue here instead of contending for the sink.
    let writer = tokio::spawn(async move {
        while let Some(msg) = rx.recv().await {
            let closing = matches!(msg, Message::Close(_));
            if sink.send(msg).await.is_err() || closing {
                break;
            }
        }
    });

    let hello = match tokio::time::timeout(AUTH_TIMEOUT, stream.next()).await {
        Ok(Some(Ok(Message::Text(t)))) => serde_json::from_str::<Hello>(&t).ok(),
        _ => None,
    };
    let Some(Hello { username: Some(user), password: Some(pass), subscribe: Some(topic) }) = hello.filter(|h| {
        h.username.as_deref().is_some_and(|s| !s.is_empty()) && h.password.as_deref().is_some_and(|s| !s.is_empty()) && h.subscribe.as_deref().is_some_and(|s| !s.is_empty())
    }) else {
        let _ = tx.send(text(json!({ "error": "Username, password, and topic required" })));
        let _ = tx.send(close("bad handshake"));
        drop(tx);
        let _ = writer.await;
        return;
    };
    let client = app.verify_client(&user, &pass, &ip).filter(|c| c.ws);
    let Some(client) = client else {
        let _ = tx.send(text(json!({ "error": "Invalid credentials" })));
        let _ = tx.send(close("invalid credentials"));
        drop(tx);
        let _ = writer.await;
        return;
    };

    let started = Instant::now();
    let id = app.hub.join(&topic, &client.username, tx.clone());
    app.record(&client.username, "ws", "connect", &topic, true, 0, &ip, "");
    let _ = tx.send(text(json!({ "message": format!("Subscribed to topic '{topic}' as {}", client.username) })));

    while let Some(Ok(msg)) = stream.next().await {
        let raw = match msg {
            Message::Text(t) => t.to_string(),
            Message::Binary(b) => String::from_utf8_lossy(&b).into_owned(),
            Message::Close(_) => break,
            _ => continue,
        };
        let frame = serde_json::from_str::<Frame>(&raw).ok();
        let Some(Frame { topic: Some(msg_topic), message }) = frame.filter(|f| f.topic.as_deref().is_some_and(|t| !t.is_empty()) && !is_blank(&f.message)) else {
            let _ = tx.send(text(json!({ "error": "Message and topic required" })));
            continue;
        };
        let t0 = Instant::now();
        let delivered = app.hub.publish(&msg_topic, &client.username, message.as_ref().unwrap());
        app.record(&client.username, "ws", "publish", &msg_topic, true, t0.elapsed().as_millis() as i64, &ip, &format!("delivered {delivered}"));
    }

    app.hub.leave(&topic, id);
    app.record(&client.username, "ws", "disconnect", &topic, true, started.elapsed().as_millis() as i64, &ip, "");
    drop(tx);
    writer.abort();
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PublishReq {
    pub topic: String,
    pub message: Value,
}

/// Validates and publishes; shared by /publish and /send.
pub fn publish_checked(app: &AppState, client: &Client, req: &PublishReq, ip: &str) -> Result<usize, Response> {
    if !client.ws {
        return Err(crate::fcm::pub_err(StatusCode::FORBIDDEN, "this client is not allowed to use WebSocket"));
    }
    if req.topic.is_empty() || is_blank(&Some(req.message.clone())) {
        return Err(crate::fcm::pub_err(StatusCode::UNPROCESSABLE_ENTITY, "\"topic\" and \"message\" are required"));
    }
    let t0 = Instant::now();
    let n = app.hub.publish(&req.topic, &client.username, &req.message);
    app.record(&client.username, "ws", "publish", &req.topic, true, t0.elapsed().as_millis() as i64, ip, &format!("http, delivered {n}"));
    Ok(n)
}

pub async fn publish_http(State(app): State<AppState>, ClientIp(ip): ClientIp, client: Client, body: Bytes) -> Res {
    let req: PublishReq = crate::fcm::pub_parse(&body)?;
    let delivered = publish_checked(&app, &client, &req, &ip)?;
    ok_json(StatusCode::OK, json!({ "delivered": delivered }))
}
