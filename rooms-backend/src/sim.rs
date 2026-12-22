//! End-to-end simulation of a room: one host and three listeners over real
//! WebSockets against the real handlers.
//!
//! The unit tests in `room.rs` drive the registry directly; this file exists
//! because the bugs that hurt are in the wiring between the registry, the
//! socket task and the frames on the wire — a budget that defers a frame
//! nobody flushes, a member list sent to a socket that left, an id clipped on
//! publish but not on edit. None of that shows up without a socket.
//!
//! The scenario mirrors what a session does: join, play a track, publish the
//! queue, edit the queue from a listener, skip to the next track, then lose
//! and reclaim the host.

use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio::net::TcpStream;
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream, connect_async};

use crate::room::{PROTOCOL_VERSION, ServerMsg, frame};

type Socket = WebSocketStream<MaybeTlsStream<TcpStream>>;

/// Generous because the room's broadcast budget (2/s, burst 6) defers frames
/// on purpose; `flush_loop` releases them as tokens refill.
const PATIENCE: Duration = Duration::from_secs(10);

struct Sim {
    addr: String,
    _state: std::sync::Arc<super::AppState>,
}

/// One simulated client. It speaks the same JSON the app does, nothing more.
struct Guest {
    ws: Socket,
    name: String,
}

impl Guest {
    async fn connect(sim: &Sim, hello: Value) -> Self {
        let (mut ws, _) = connect_async(format!("ws://{}/ws", sim.addr))
            .await
            .expect("websocket connect");
        ws.send(tokio_tungstenite::tungstenite::Message::Text(
            hello.to_string().into(),
        ))
        .await
        .expect("hello");
        let name = hello
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        Self { ws, name }
    }

    async fn send(&mut self, value: Value) {
        self.ws
            .send(tokio_tungstenite::tungstenite::Message::Text(
                value.to_string().into(),
            ))
            .await
            .expect("send");
    }

    /// Next frame of the given kind, skipping the ones another member caused.
    /// Panics on timeout: a room that stops delivering is the failure under
    /// test, so the timeout is the assertion.
    async fn expect(&mut self, kind: &str) -> Value {
        let deadline = tokio::time::Instant::now() + PATIENCE;
        loop {
            let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
            let next = tokio::time::timeout(remaining, self.ws.next())
                .await
                .unwrap_or_else(|_| {
                    panic!("{} waited {PATIENCE:?} for a `{kind}` frame", self.name)
                });
            match next {
                Some(Ok(message)) => {
                    let text = message.into_text().expect("text frame");
                    let value: Value = serde_json::from_str(&text).expect("json frame");
                    if value["t"] == kind {
                        return value;
                    }
                }
                Some(Err(error)) => panic!("{} socket error: {error}", self.name),
                None => panic!("{} socket closed while waiting for `{kind}`", self.name),
            }
        }
    }

    /// Sends `close` and drops the socket, like an app that was killed.
    async fn vanish(self) {
        drop(self.ws);
    }
}

async fn start() -> Sim {
    let state = super::build_state().await;
    // Only these two matter here: `flush_loop` releases frames the budget
    // deferred, and without it the sim would look like a bug.
    tokio::spawn(super::flush_loop(state.clone()));
    tokio::spawn(super::memory_loop(state.clone()));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let addr = listener.local_addr().expect("addr").to_string();
    let app = super::router(state.clone());
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    Sim {
        addr,
        _state: state,
    }
}

fn hello(code: &str, name: &str, token: &str) -> Value {
    json!({
        "t": "hello",
        "v": PROTOCOL_VERSION,
        "code": code,
        "name": name,
        "host_token": token,
        "avatar_id": "",
    })
}

fn track(id: &str, title: &str, playing: bool, position_ms: u64) -> Value {
    json!({
        "t": "control",
        "state": {
            "track_id": id,
            "title": title,
            "artists": "Исполнитель",
            "duration_ms": 200_000,
            "playing": playing,
            "position_ms": position_ms,
            // The host's overlap: a listener applies it to its own player so
            // the room transitions together.
            "fade_ms": 6_000,
        },
    })
}

fn queue(items: &[(&str, &str)], index: usize) -> Value {
    json!({
        "t": "queue",
        "queue": {
            "items": items.iter().map(|(id, title)| json!({
                "track_id": id,
                "title": title,
                "artists": "Исполнитель",
                "duration_ms": 200_000,
                "cover": format!("https://avatars.yandex.net/get-music-content/{id}/a/600x600"),
            })).collect::<Vec<_>>(),
            "index": index,
            "start": 0,
            "total": items.len(),
            "open_edit": false,
        },
    })
}

#[tokio::test(flavor = "multi_thread")]
async fn a_host_and_three_listeners_stay_in_sync() {
    let sim = start().await;

    // --- join -------------------------------------------------------------
    let mut host = Guest::connect(&sim, hello("", "Хозяин", "")).await;
    let joined = host.expect("joined").await;
    let code = joined["code"].as_str().expect("code").to_string();
    let token = joined["host_token"]
        .as_str()
        .expect("host token")
        .to_string();
    assert_eq!(joined["role"], "host");
    assert_eq!(code.len(), 8, "eight-character code");

    let mut listeners = Vec::new();
    for name in ["Аня", "Боря", "Вера"] {
        let mut listener = Guest::connect(&sim, hello(&code, name, "")).await;
        let joined = listener.expect("joined").await;
        assert_eq!(joined["role"], "listener");
        listeners.push(listener);
    }
    // The host sees every arrival, not just the first: one list per join.
    for expected in 2..=4 {
        let members = host.expect("members").await;
        assert_eq!(
            members["members"].as_array().expect("members").len(),
            expected
        );
    }

    // --- the first track --------------------------------------------------
    host.send(track("1", "Первая", true, 0)).await;
    for listener in &mut listeners {
        let state = listener.expect("state").await;
        assert_eq!(state["state"]["track_id"], "1");
        assert_eq!(state["state"]["playing"], true);
        // The host's crossfade travels with the state, so the listener can
        // overlap by the same amount instead of running ahead.
        assert_eq!(state["state"]["fade_ms"], 6_000);
    }

    // --- the shared queue -------------------------------------------------
    host.send(queue(
        &[("1", "Первая"), ("2", "Вторая"), ("3", "Третья")],
        0,
    ))
    .await;
    for listener in &mut listeners {
        let shared = listener.expect("queue").await;
        assert_eq!(shared["queue"]["items"].as_array().expect("items").len(), 3);
        assert_eq!(shared["queue"]["index"], 0);
        // The cover travels with the row, so a listener needs no lookup of its
        // own and shows art even for a track its account cannot resolve.
        assert_eq!(
            shared["queue"]["items"][0]["cover"],
            "https://avatars.yandex.net/get-music-content/1/a/600x600"
        );
    }

    // --- a listener edits the queue, the host approves --------------------
    listeners[1]
        .send(json!({"t": "queueop", "op": {"kind": "remove", "track_id": "2"}}))
        .await;
    let request = host.expect("queuerequest").await;
    let request_id = request["id"].as_u64().expect("request id");
    assert_eq!(request["name"], "Боря");
    host.send(json!({"t": "queueresolve", "id": request_id, "accept": true}))
        .await;
    let resolved = listeners[1].expect("queueresolved").await;
    assert_eq!(resolved["accept"], true);
    assert_eq!(resolved["id"], request_id);

    // Only the requester is told, and the answer says who asked.
    assert_eq!(resolved["from_id"], request["from_id"]);

    // --- a listener cannot control playback -------------------------------
    listeners[0].send(track("1", "Взлом", false, 0)).await;
    let refused = listeners[0].expect("error").await;
    assert_eq!(refused["code"], "not_host");

    // --- the next track: the case that used to freeze ---------------------
    host.send(track("2", "Вторая", true, 0)).await;
    for listener in &mut listeners {
        let state = listener.expect("state").await;
        assert_eq!(state["state"]["track_id"], "2");
        assert_eq!(state["state"]["playing"], true);
    }

    // --- clock probe ------------------------------------------------------
    listeners[2].send(json!({"t": "ping", "n": 7})).await;
    let pong = listeners[2].expect("pong").await;
    assert_eq!(pong["n"], 7);
    assert!(pong["server_ms"].as_i64().unwrap_or(0) > 0);

    // --- the host stops: nobody keeps playing -----------------------------
    host.send(track("", "", false, 0)).await;
    for listener in &mut listeners {
        let state = listener.expect("state").await;
        assert_eq!(state["state"]["track_id"], "");
        assert_eq!(state["state"]["playing"], false);
    }

    // --- the host leaves while playing: the room freezes ------------------
    host.send(track("3", "Третья", true, 5_000)).await;
    for listener in &mut listeners {
        let state = listener.expect("state").await;
        assert_eq!(state["state"]["track_id"], "3");
        assert_eq!(state["state"]["position_ms"], 5_000);
    }
    host.vanish().await;
    for listener in &mut listeners {
        // Playback freezes instead of running past a host that is gone.
        let state = listener.expect("state").await;
        assert_eq!(state["state"]["playing"], false);
        assert_eq!(state["state"]["track_id"], "3");
    }
    let remaining = listeners[0].expect("members").await;
    assert_eq!(
        remaining["members"].as_array().expect("members").len(),
        3,
        "the departed host is gone from the list"
    );

    // --- the host comes back with its token -------------------------------
    let mut host = Guest::connect(&sim, hello(&code, "Хозяин", &token)).await;
    let rejoined = host.expect("joined").await;
    assert_eq!(rejoined["role"], "host");
    // The room outlived the gap, and the listeners see the host return.
    let back = listeners[0].expect("members").await;
    assert_eq!(back["members"].as_array().expect("members").len(), 4);

    // ...and it can take the room over again.
    host.send(track("4", "Четвёртая", true, 1_000)).await;
    for listener in &mut listeners {
        let state = listener.expect("state").await;
        assert_eq!(state["state"]["track_id"], "4");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn oversized_text_is_clipped_on_the_wire_and_still_editable() {
    let sim = start().await;
    let mut host = Guest::connect(&sim, hello("", "Хозяин", "")).await;
    let code = host.expect("joined").await["code"]
        .as_str()
        .expect("code")
        .to_string();
    let mut listener = Guest::connect(&sim, hello(&code, "Аня", "")).await;
    listener.expect("joined").await;

    // Longer than the wire allows in both an id and a title.
    let long_id = "i".repeat(200);
    let long_title = "т".repeat(200);
    host.send(queue(&[(long_id.as_str(), long_title.as_str())], 0))
        .await;
    let shared = listener.expect("queue").await;
    let item = &shared["queue"]["items"][0];
    let clipped_id = item["track_id"].as_str().expect("id");
    // Caps are UTF-8 bytes: 32 ASCII bytes of id, 64 bytes of Cyrillic title
    // (32 characters), never split mid-character.
    assert_eq!(clipped_id.len(), 32);
    assert_eq!(item["title"].as_str().expect("title").len(), 64);

    // The listener must be able to name that track back: the host receives the
    // same clipped id, not the original one it never published.
    listener
        .send(json!({"t": "queueop", "op": {"kind": "remove", "track_id": clipped_id}}))
        .await;
    let request = host.expect("queuerequest").await;
    assert_eq!(request["op"]["track_id"], clipped_id);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_burst_ends_on_the_latest_state_not_on_every_frame() {
    let sim = start().await;
    let mut host = Guest::connect(&sim, hello("", "Хозяин", "")).await;
    let code = host.expect("joined").await["code"]
        .as_str()
        .expect("code")
        .to_string();
    let mut listener = Guest::connect(&sim, hello(&code, "Аня", "")).await;
    listener.expect("joined").await;

    // A seek drag: many publishes in one tick, more than the budget allows.
    for position in (0..10_000).step_by(1_000) {
        host.send(track("1", "Первая", true, position)).await;
    }

    // Whatever the budget drops, the last frame a listener sees is the newest
    // state — a coalesced burst, never a stale playhead.
    let mut last = 0;
    while let Ok(Some(Ok(message))) = tokio::time::timeout(
        Duration::from_millis(1_500),
        futures_util::StreamExt::next(&mut listener.ws),
    )
    .await
    {
        let text = message.into_text().expect("text");
        let value: Value = serde_json::from_str(&text).expect("json");
        if value["t"] == "state" {
            last = value["state"]["position_ms"].as_u64().expect("position");
        }
    }
    assert_eq!(last, 9_000, "the deferred frame carries the final position");
}

#[tokio::test(flavor = "multi_thread")]
async fn binary_frames_spend_the_frame_budget() {
    let sim = start().await;
    let mut guest = Guest::connect(&sim, hello("", "Хозяин", "")).await;
    guest.expect("joined").await;

    for _ in 0..(super::MAX_FRAMES_PER_SEC + 8) {
        let sent = guest
            .ws
            .send(tokio_tungstenite::tungstenite::Message::Binary(
                vec![1u8; 8].into(),
            ))
            .await;
        if sent.is_err() {
            break;
        }
    }

    let closed = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            match guest.ws.next().await {
                Some(Ok(tokio_tungstenite::tungstenite::Message::Close(_))) | None => {
                    break true;
                }
                Some(Ok(_)) => {}
                Some(Err(_)) => break true,
            }
        }
    })
    .await
    .unwrap_or(false);
    assert!(closed, "binary frames must not bypass the frame budget");
}

/// The frames the sim builds must be the ones the server parses, or the test
/// would be asserting against its own typo.
#[test]
fn the_sim_speaks_the_real_protocol() {
    let encoded = frame(&ServerMsg::Pong { n: 1, server_ms: 0 });
    let parsed: Value = serde_json::from_str(&encoded).expect("json");
    assert_eq!(parsed["t"], "pong");

    let hello: crate::room::ClientMsg =
        serde_json::from_value(hello("code", "name", "token")).expect("hello parses");
    assert!(matches!(hello, crate::room::ClientMsg::Hello { .. }));
    let control: crate::room::ClientMsg =
        serde_json::from_value(track("1", "t", true, 0)).expect("control parses");
    assert!(matches!(control, crate::room::ClientMsg::Control { .. }));
    // The wire tags the app sends. A rename on either side must fail here, not
    // as a silently ignored queue edit.
    let edit: crate::room::ClientMsg =
        serde_json::from_value(json!({"t": "queueop", "op": {"kind": "remove", "track_id": "1"}}))
            .expect("queue edit tag");
    assert!(matches!(edit, crate::room::ClientMsg::QueueOp { .. }));
    let answer: crate::room::ClientMsg =
        serde_json::from_value(json!({"t": "queueresolve", "id": 1, "accept": true}))
            .expect("resolve tag");
    assert!(matches!(
        answer,
        crate::room::ClientMsg::QueueResolve { .. }
    ));
}
