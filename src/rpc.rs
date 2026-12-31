//! Client for T3's WebSocket RPC (Effect RPC, JSON serialization, orchestration protocol 2).

use std::collections::{HashMap, VecDeque};
use std::fmt;
use std::net::IpAddr;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use anyhow::{Context, anyhow, bail};
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio::net::TcpStream;
use tokio::sync::{mpsc, oneshot, watch};
use tokio::time::{Instant, MissedTickBehavior, interval, timeout};
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::http::{HeaderValue, Uri, header::AUTHORIZATION};
use tokio_tungstenite::tungstenite::protocol::WebSocketConfig;
use tokio_tungstenite::tungstenite::{Error as WsError, Message};
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream, connect_async_with_config};

use crate::sanitize::clean_line;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const PING_EVERY: Duration = Duration::from_secs(10);
/// The server writes at least every 20 seconds, and answers our pings.
const SILENCE_LIMIT: Duration = Duration::from_secs(45);
/// Thread snapshots arrive as one frame and can be larger than the library's 16 MiB default.
const MAX_FRAME: usize = 256 << 20;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RpcError {
    /// The socket went away. Whether the server handled the request is unknown.
    Closed,
    /// The server answered with an error. Both fields are safe to draw.
    Remote { tag: String, message: String },
}

impl fmt::Display for RpcError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Closed => f.write_str("conexão com o T3 perdida; resultado desconhecido"),
            Self::Remote { tag, message } if message.is_empty() => f.write_str(tag),
            Self::Remote { tag, message } => write!(f, "{tag}: {message}"),
        }
    }
}

/// T3 does not accept the token, for example because the session expired.
#[derive(Debug)]
pub struct Unauthorized;

impl fmt::Display for Unauthorized {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("o T3 recusou o token")
    }
}

impl std::error::Error for Unauthorized {}

enum Sink {
    Unary(oneshot::Sender<Result<Value, RpcError>>),
    Stream(mpsc::UnboundedSender<Chunk>),
}

enum Chunk {
    Values(Vec<Value>),
    End(Option<RpcError>),
}

enum Command {
    Request {
        id: u64,
        tag: String,
        payload: Value,
        sink: Sink,
    },
    Ack(u64),
    Interrupt(u64),
}

#[derive(Clone)]
pub struct RpcClient {
    commands: mpsc::UnboundedSender<Command>,
    next_id: Arc<AtomicU64>,
    closed: watch::Receiver<bool>,
}

/// The bearer token is only ever sent in clear text to this machine.
pub fn require_loopback(origin: &str) -> anyhow::Result<String> {
    let uri: Uri = origin
        .parse()
        .with_context(|| format!("endereço inválido: {origin}"))?;
    let authority = uri
        .authority()
        .ok_or_else(|| anyhow!("endereço sem host: {origin}"))?;
    let host = authority
        .host()
        .trim_start_matches('[')
        .trim_end_matches(']');
    let local = host == "localhost" || host.parse::<IpAddr>().is_ok_and(|ip| ip.is_loopback());
    if uri.scheme_str() != Some("http") || !local || authority.as_str().contains('@') {
        bail!("só conexões http:// de loopback são aceitas (use um túnel SSH): {origin}");
    }
    Ok(authority.to_string())
}

impl RpcClient {
    pub async fn connect(origin: &str, token: &str) -> anyhow::Result<Self> {
        let authority = require_loopback(origin)?;
        let mut request =
            format!("ws://{authority}/ws?orchestrationProtocol=2").into_client_request()?;
        let mut bearer = HeaderValue::from_str(&format!("Bearer {token}"))
            .map_err(|_| anyhow!("token com caracteres inválidos"))?;
        bearer.set_sensitive(true);
        request.headers_mut().insert(AUTHORIZATION, bearer);
        let config = WebSocketConfig::default()
            .max_message_size(Some(MAX_FRAME))
            .max_frame_size(Some(MAX_FRAME));
        let connecting = connect_async_with_config(request, Some(config), true);
        let (socket, _) = timeout(CONNECT_TIMEOUT, connecting)
            .await
            .map_err(|_| anyhow!("o servidor T3 em {origin} não respondeu"))?
            .map_err(|error| describe_connect_error(origin, error))?;

        let (commands, inbox) = mpsc::unbounded_channel();
        let (closing, closed) = watch::channel(false);
        tokio::spawn(async move {
            run(socket, inbox).await;
            let _ = closing.send(true);
        });
        Ok(Self {
            commands,
            next_id: Arc::default(),
            closed,
        })
    }

    pub async fn call(&self, tag: &str, payload: Value) -> Result<Value, RpcError> {
        let (sink, reply) = oneshot::channel();
        self.request(tag, payload, Sink::Unary(sink));
        reply.await.unwrap_or(Err(RpcError::Closed))
    }

    pub fn subscribe(&self, tag: &str, payload: Value) -> Subscription {
        let (sink, chunks) = mpsc::unbounded_channel();
        let id = self.request(tag, payload, Sink::Stream(sink));
        Subscription {
            id,
            chunks,
            commands: self.commands.clone(),
            buffer: VecDeque::new(),
            unacknowledged: false,
            ended: false,
        }
    }

    pub async fn closed(&self) {
        let mut closed = self.closed.clone();
        let _ = closed.wait_for(|closed| *closed).await;
    }

    fn request(&self, tag: &str, payload: Value, sink: Sink) -> u64 {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed) + 1;
        // With the actor gone the sink is dropped here, which the caller sees as `Closed`.
        let _ = self.commands.send(Command::Request {
            id,
            tag: tag.into(),
            payload,
            sink,
        });
        id
    }
}

/// A server stream. A chunk is acknowledged when the next one is asked for, so a slow
/// consumer slows the server down instead of filling memory.
pub struct Subscription {
    id: u64,
    chunks: mpsc::UnboundedReceiver<Chunk>,
    commands: mpsc::UnboundedSender<Command>,
    buffer: VecDeque<Value>,
    unacknowledged: bool,
    ended: bool,
}

impl Subscription {
    pub async fn next(&mut self) -> Option<Result<Value, RpcError>> {
        loop {
            if let Some(value) = self.buffer.pop_front() {
                return Some(Ok(value));
            }
            if self.ended {
                return None;
            }
            if std::mem::take(&mut self.unacknowledged) {
                let _ = self.commands.send(Command::Ack(self.id));
            }
            match self.chunks.recv().await {
                Some(Chunk::Values(values)) => {
                    self.buffer.extend(values);
                    self.unacknowledged = true;
                }
                Some(Chunk::End(error)) => {
                    self.ended = true;
                    return error.map(Err);
                }
                None => {
                    self.ended = true;
                    return Some(Err(RpcError::Closed));
                }
            }
        }
    }
}

impl Drop for Subscription {
    fn drop(&mut self) {
        if !self.ended {
            let _ = self.commands.send(Command::Interrupt(self.id));
        }
    }
}

type Socket = WebSocketStream<MaybeTlsStream<TcpStream>>;

async fn run(mut socket: Socket, mut inbox: mpsc::UnboundedReceiver<Command>) {
    let mut sinks: HashMap<u64, Sink> = HashMap::new();
    let mut ping = interval(PING_EVERY);
    ping.set_missed_tick_behavior(MissedTickBehavior::Delay);
    ping.reset();
    let mut last_frame = Instant::now();
    loop {
        let outgoing = tokio::select! {
            frame = socket.next() => {
                last_frame = Instant::now();
                match frame {
                    Some(Ok(Message::Text(text))) => receive(&text, &mut sinks),
                    Some(Ok(Message::Close(_)) | Err(_)) | None => return,
                    Some(Ok(_)) => {}
                }
                continue;
            }
            command = inbox.recv() => match command {
                Some(Command::Request { id, tag, payload, sink }) => {
                    sinks.insert(id, sink);
                    json!({"_tag": "Request", "id": id.to_string(), "tag": tag, "payload": payload, "headers": []})
                }
                Some(Command::Ack(id)) if sinks.contains_key(&id) => {
                    json!({"_tag": "Ack", "requestId": id.to_string()})
                }
                Some(Command::Interrupt(id)) if sinks.remove(&id).is_some() => {
                    json!({"_tag": "Interrupt", "requestId": id.to_string()})
                }
                Some(_) => continue,
                None => {
                    let _ = timeout(Duration::from_secs(1), socket.close(None)).await;
                    return;
                }
            },
            _ = ping.tick() => {
                if last_frame.elapsed() > SILENCE_LIMIT {
                    return;
                }
                json!({"_tag": "Ping"})
            }
        };
        if socket
            .send(Message::text(outgoing.to_string()))
            .await
            .is_err()
        {
            return;
        }
    }
}

fn receive(text: &str, sinks: &mut HashMap<u64, Sink>) {
    let messages = match serde_json::from_str(text) {
        Ok(Value::Array(messages)) => messages,
        Ok(message) => vec![message],
        Err(_) => return,
    };
    for mut message in messages {
        let id = match &message["requestId"] {
            Value::String(id) => id.parse().ok(),
            id => id.as_u64(),
        };
        match (message["_tag"].as_str(), id) {
            (Some("Chunk"), Some(id)) => {
                if let (Some(Sink::Stream(sink)), Value::Array(values)) =
                    (sinks.get(&id), message["values"].take())
                {
                    let _ = sink.send(Chunk::Values(values));
                }
            }
            (Some("Exit"), Some(id)) => {
                let exit = &mut message["exit"];
                let result = match exit["_tag"].as_str() {
                    Some("Success") => Ok(exit["value"].take()),
                    _ => Err(remote_error(&exit["cause"])),
                };
                finish(sinks.remove(&id), result);
            }
            // The server could not even decode what we sent, so no request can be trusted.
            (Some("Defect"), _) => {
                let error = remote_error(&json!([{"_tag": "Die", "defect": message["defect"]}]));
                for (_, sink) in sinks.drain() {
                    finish(Some(sink), Err(error.clone()));
                }
            }
            _ => {}
        }
    }
}

fn finish(sink: Option<Sink>, result: Result<Value, RpcError>) {
    match sink {
        Some(Sink::Unary(sink)) => drop(sink.send(result)),
        Some(Sink::Stream(sink)) => drop(sink.send(Chunk::End(result.err()))),
        None => {}
    }
}

fn remote_error(cause: &Value) -> RpcError {
    let reason = cause
        .as_array()
        .and_then(|reasons| reasons.first())
        .unwrap_or(&Value::Null);
    let error = if reason["_tag"] == "Fail" {
        &reason["error"]
    } else {
        &reason["defect"]
    };
    let tag = error["_tag"]
        .as_str()
        .or(reason["_tag"].as_str())
        .unwrap_or("Erro");
    let message = ["message", "detail"]
        .iter()
        .find_map(|key| error[key].as_str());
    let message = message.or(error.as_str()).unwrap_or_default();
    RpcError::Remote {
        tag: clean_line(tag),
        message: clean_line(message),
    }
}

fn describe_connect_error(origin: &str, error: WsError) -> anyhow::Error {
    match error {
        WsError::Http(response) => match response.status().as_u16() {
            401 | 403 => Unauthorized.into(),
            426 => anyhow!("versão do T3 incompatível: este cliente fala o protocolo 2"),
            status => anyhow!("o T3 respondeu HTTP {status}"),
        },
        error => anyhow!("não foi possível conectar a {origin}: {error}"),
    }
}
