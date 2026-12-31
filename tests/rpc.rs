//! The Effect RPC wire format, against an in-process WebSocket peer. Frames below were
//! captured from `t3 v0.1.19`; `tests/live_t3.rs` checks the same client against the real one.
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio::net::{TcpListener, TcpStream};
use tokio::time::timeout;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::handshake::server::{Request, Response};
use tokio_tungstenite::{WebSocketStream, accept_hdr_async};
use tucci::rpc::{RpcClient, RpcError};

struct Peer {
    socket: WebSocketStream<TcpStream>,
    path: String,
    auth: String,
}
impl Peer {
    async fn read(&mut self) -> Value {
        loop {
            let frame = timeout(Duration::from_secs(5), self.socket.next()).await;
            let frame = frame
                .expect("peer timed out")
                .expect("open")
                .expect("frame");
            if let Message::Text(text) = frame {
                let value: Value = serde_json::from_str(&text).unwrap();
                if value["_tag"] != "Ping" {
                    return value;
                }
            }
        }
    }
    async fn send(&mut self, value: Value) {
        self.socket
            .send(Message::text(value.to_string()))
            .await
            .unwrap();
    }
}

async fn pair() -> (RpcClient, Peer) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    let accept = tokio::spawn(async move {
        let (stream, _) = listener.accept().await.unwrap();
        let (mut path, mut auth) = (String::new(), String::new());
        #[allow(clippy::result_large_err)]
        let inspect = |request: &Request, response: Response| {
            path = request.uri().to_string();
            auth = request.headers()["authorization"]
                .to_str()
                .unwrap()
                .to_string();
            Ok(response)
        };
        let socket = accept_hdr_async(stream, inspect).await.unwrap();
        Peer { socket, path, auth }
    });
    let client = RpcClient::connect(&origin, "segredo").await.unwrap();
    let peer = timeout(Duration::from_secs(5), accept)
        .await
        .expect("no connection")
        .unwrap();
    (client, peer)
}

#[tokio::test]
async fn authenticates_with_a_header_and_never_in_the_url() {
    let (_client, peer) = pair().await;
    assert_eq!(peer.path, "/ws?orchestrationProtocol=2");
    assert_eq!(peer.auth, "Bearer segredo");
}

#[tokio::test]
async fn refuses_to_send_the_token_outside_loopback() {
    let error = RpcClient::connect("http://192.0.2.10:3773", "segredo")
        .await
        .err()
        .unwrap();
    assert!(error.to_string().contains("loopback"), "{error}");
    assert!(
        RpcClient::connect("http://127.0.0.1.evil.test:1", "segredo")
            .await
            .is_err()
    );
}

#[tokio::test]
async fn unary_calls_match_replies_by_id_and_surface_typed_errors() {
    let (client, mut peer) = pair().await;
    let first = tokio::spawn({
        let c = client.clone();
        async move { c.call("a", json!({"x": 1})).await }
    });
    let a = peer.read().await;
    assert_eq!(
        (&a["_tag"], &a["tag"], &a["payload"], &a["headers"]),
        (&json!("Request"), &json!("a"), &json!({"x": 1}), &json!([]))
    );
    let second = tokio::spawn({
        let c = client.clone();
        async move { c.call("b", json!({})).await }
    });
    let b = peer.read().await;
    assert_ne!(a["id"], b["id"]);
    peer.send(json!({"_tag": "Exit", "requestId": b["id"], "exit": {"_tag": "Failure", "cause": [{"_tag": "Fail", "error": {"_tag": "TerminalNotRunningError", "message": "x\u{1b}[31my"}}]}})).await;
    // Batched frames are arrays.
    peer.send(json!([{"_tag": "Pong"}, {"_tag": "Exit", "requestId": a["id"], "exit": {"_tag": "Success", "value": {"sequence": 7}}}])).await;
    assert_eq!(first.await.unwrap().unwrap(), json!({"sequence": 7}));
    assert_eq!(
        second.await.unwrap().unwrap_err(),
        RpcError::Remote {
            tag: "TerminalNotRunningError".into(),
            message: "xy".into()
        }
    );
}

#[tokio::test]
async fn streams_acknowledge_each_chunk_only_once_it_is_consumed() {
    let (client, mut peer) = pair().await;
    let mut stream = client.subscribe("s", json!({}));
    let request = peer.read().await;
    peer.send(json!({"_tag": "Chunk", "requestId": request["id"], "values": [1, 2]}))
        .await;
    assert_eq!(stream.next().await.unwrap().unwrap(), json!(1));
    let early = timeout(Duration::from_millis(150), peer.read()).await;
    assert!(
        early.is_err(),
        "acknowledged before the chunk was consumed: {early:?}"
    );
    assert_eq!(stream.next().await.unwrap().unwrap(), json!(2));
    let wait = tokio::spawn(async move {
        let end = stream.next().await;
        (end, stream.next().await)
    });
    assert_eq!(
        peer.read().await,
        json!({"_tag": "Ack", "requestId": request["id"]})
    );
    peer.send(json!({"_tag": "Exit", "requestId": request["id"], "exit": {"_tag": "Success", "value": null}})).await;
    assert_eq!(wait.await.unwrap(), (None, None));
}

#[tokio::test]
async fn dropping_a_stream_interrupts_it_on_the_server() {
    let (client, mut peer) = pair().await;
    let stream = client.subscribe("s", json!({}));
    let request = peer.read().await;
    drop(stream);
    assert_eq!(
        peer.read().await,
        json!({"_tag": "Interrupt", "requestId": request["id"]})
    );
}

#[tokio::test]
async fn a_lost_socket_fails_everything_in_flight() {
    let (client, mut peer) = pair().await;
    let call = tokio::spawn({
        let c = client.clone();
        async move { c.call("a", json!({})).await }
    });
    peer.read().await;
    let mut stream = client.subscribe("s", json!({}));
    peer.read().await;
    drop(peer);
    assert_eq!(call.await.unwrap().unwrap_err(), RpcError::Closed);
    assert_eq!(stream.next().await, Some(Err(RpcError::Closed)));
    timeout(Duration::from_secs(2), client.closed())
        .await
        .expect("closed() must resolve");
    assert_eq!(
        client.call("late", json!({})).await.unwrap_err(),
        RpcError::Closed
    );
}
