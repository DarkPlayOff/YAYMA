mod room;
#[cfg(test)]
mod sim;

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use axum::{
    Router,
    extract::{
        State,
        ws::{Message, WebSocket, WebSocketUpgrade},
    },
    http::{HeaderMap, HeaderValue, StatusCode, header::ORIGIN},
    response::{IntoResponse, Response},
    routing::get,
};
use futures_util::{SinkExt, StreamExt};
use tokio::sync::{Mutex, mpsc};
use tracing::{info, warn};

use room::{
    ClientMsg, JoinOutcome, MAX_ROOMS, PROTOCOL_VERSION, Registry, Role, ServerMsg,
    accepts_version, frame, printable, sanitize_avatar_id,
};

/// A real client sends `hello` within one round trip of the upgrade. A short
/// window keeps sockets that never say anything from sitting in the pre-join
/// table, which is the cheapest way to burn the server's admission slots.
const HELLO_TIMEOUT: Duration = Duration::from_secs(3);
/// A joined connection that sends nothing for this long is half-open. The
/// app's room client pings every 30 s, so this is three missed probes; closing
/// the socket releases its member slot and starts the host grace instead of
/// leaving a zombie room behind.
const IDLE_TIMEOUT: Duration = Duration::from_secs(90);
/// Frames buffered per connection before the slowest client is disconnected.
/// A slot is a shared `Arc<str>`, so a member that stops reading queues
/// pointers, not its own copy of every queue frame; it is cut instead of
/// showing a stale room, then reconnects and gets a full resync.
const OUTBOX: usize = 16;
/// How long a departed socket may spend flushing its last frames (such as a
/// `closed` reason) before the writer is aborted. A client that stopped
/// reading must not keep the task alive.
const WRITER_DRAIN: Duration = Duration::from_secs(2);

struct AppState {
    registry: Mutex<Registry>,
    /// Sockets that have upgraded but not sent `hello` yet. They are not in
    /// the registry, so the connection cap does not cover them.
    pending: AtomicUsize,
    rejects: Rejects,
    /// Browser origins allowed to open `/ws`; empty (the default) means only
    /// clients that send no `Origin` at all, which is every native app.
    allowed_origins: Vec<String>,
}

/// Why joins were refused, since start. Per-event logging would be a flood
/// under abuse; the periodic stats line reports the totals instead.
#[derive(Default)]
struct Rejects {
    full: AtomicU64,
    busy: AtomicU64,
    exhausted: AtomicU64,
    /// Bad `hello`, or a protocol version this build cannot speak.
    hello: AtomicU64,
}

/// A real client sends `hello` within one round trip. Anything holding a
/// socket longer is either broken or deliberately hoarding them, and without
/// this cap an attacker could open an unbounded number before the registry
/// ever sees them.
const MAX_PENDING: usize = 512;

/// Inbound frame budget per connection. A host publishes `control` and
/// `queue` on the same 200 ms tick, so 10/s is its real ceiling; 12 leaves
/// room for a ping and still bounds how many parses one socket can cost.
const MAX_FRAMES_PER_SEC: u32 = 12;
/// `control` is broadcast to up to 15 listeners, so it gets its own, tighter
/// budget. It sits above the host's 200 ms publish tick rather than on it: a
/// seek drag that lands six frames in one wall-clock second must not close the
/// host's socket mid-session.
const MAX_CONTROL_PER_SEC: u32 = 10;

struct PendingGuard(Arc<AppState>);

impl Drop for PendingGuard {
    fn drop(&mut self) {
        self.0.pending.fetch_sub(1, Ordering::Relaxed);
    }
}

#[tokio::main]
async fn main() {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "info,yayma_room_server=info".into()),
        )
        .init();

    let state = build_state().await;
    tokio::spawn(cleanup_loop(state.clone()));
    tokio::spawn(flush_loop(state.clone()));
    tokio::spawn(memory_loop(state.clone()));
    tokio::spawn(stats_loop(state.clone()));

    let app = router(state);

    let port: u16 = std::env::var("PORT")
        .ok()
        .and_then(|p| p.parse().ok())
        .unwrap_or(8080);
    let listener = tokio::net::TcpListener::bind(("0.0.0.0", port))
        .await
        .expect("bind failed");
    info!(port, "room server listening");
    axum::serve(listener, app).await.expect("server failed");
}

/// The app state exactly as `main` builds it, minus the background loops, so a
/// test can drive the real handlers over a real socket.
async fn build_state() -> Arc<AppState> {
    let state = Arc::new(AppState {
        registry: Mutex::new(Registry::with_limits(max_connections(), max_memory_bytes())),
        pending: AtomicUsize::new(0),
        rejects: Rejects::default(),
        allowed_origins: allowed_origins(),
    });
    {
        let registry = state.registry.lock().await;
        info!(
            max_connections = registry.max_connections(),
            max_memory_mb = max_memory_bytes() / (1024 * 1024),
            max_rooms = MAX_ROOMS,
            allowed_origins = state.allowed_origins.len(),
            "room server limits"
        );
    }
    state
}

fn router(state: Arc<AppState>) -> Router {
    Router::new()
        .route("/healthz", get(|| async { "ok" }))
        .route("/ws", get(upgrade))
        .with_state(state)
}

/// Connection ceiling. Each connection costs memory, so the default keeps the
/// process inside a small container; set `MAX_CONNECTIONS` to trade memory for
/// capacity.
fn max_connections() -> usize {
    std::env::var("MAX_CONNECTIONS")
        .ok()
        .and_then(|raw| raw.trim().parse().ok())
        .filter(|&n| n > 0)
        .unwrap_or(10_000)
}

/// Memory ceiling in bytes, used as a hard stop on new joins where RSS can be
/// read. Set `MAX_MEMORY_MB` to override.
fn max_memory_bytes() -> u64 {
    std::env::var("MAX_MEMORY_MB")
        .ok()
        .and_then(|raw| raw.trim().parse::<u64>().ok())
        .filter(|&n| n > 0)
        .unwrap_or(256)
        * 1024
        * 1024
}

/// Origins a browser page may use to open `/ws`, comma separated. Unset means
/// no browser origin is accepted: the app talks WebSocket from a native
/// client, which sends no `Origin`, and a page on someone else's site must not
/// be able to spend the server's connection budget.
fn allowed_origins() -> Vec<String> {
    std::env::var("ALLOWED_ORIGINS")
        .unwrap_or_default()
        .split(',')
        .map(str::trim)
        .filter(|origin| !origin.is_empty())
        .map(str::to_string)
        .collect()
}

/// Whether an upgrade may proceed. A missing header means a native client,
/// which is the app; a header means a browser page, which must be listed
/// explicitly. A header that is not valid text cannot match anything.
fn origin_allowed(origin: Option<&HeaderValue>, allowed: &[String]) -> bool {
    let Some(origin) = origin else {
        return true;
    };
    origin
        .to_str()
        .ok()
        .is_some_and(|origin| allowed.iter().any(|allowed| allowed == origin))
}

async fn upgrade(
    ws: WebSocketUpgrade,
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
) -> Response {
    // A browser always sends `Origin`; a native client does not. Checking the
    // header, not the absence of one, keeps the desktop app working while a
    // page on any other site is refused. Tokens and room codes never travel in
    // the URL, so this is about admission, not about leaking a room.
    let origin = headers.get(ORIGIN);
    if !origin_allowed(origin, &state.allowed_origins) {
        let shown = origin.map(|origin| String::from_utf8_lossy(origin.as_bytes()));
        warn!(
            origin = %shown.unwrap_or_default(),
            "rejected websocket upgrade from a disallowed origin"
        );
        return (StatusCode::FORBIDDEN, "origin not allowed").into_response();
    }
    // Defaults are 128 KiB read and write per socket, which costs ~144 KiB of
    // RSS per connection. Our frames are small, so 1 KiB buffers are ample.
    // `max_message_size` bounds the inbound frame: `hello`, `control`, `ping`
    // and `close` are all far under a kilobyte (name 32 chars, avatar id 96).
    // The one large inbound frame is the host's queue window (5 back + 20
    // ahead); with long Cyrillic titles that is ~8 KB, hence 16 KiB.
    // `max_write_buffer_size` caps a slow reader: at 3000 connections the old
    // 512 KiB limit could pin 1.5 GB, which cannot fit a 256 MiB box. A queue
    // frame is just under the 16 KiB cap, so 64 KiB is about 4x headroom.
    ws.read_buffer_size(1024)
        .write_buffer_size(1024)
        .max_message_size(16 * 1024)
        .max_write_buffer_size(64 * 1024)
        .on_upgrade(move |socket| handle_socket(state, socket))
}

async fn handle_socket(state: Arc<AppState>, socket: WebSocket) {
    if state.pending.fetch_add(1, Ordering::Relaxed) >= MAX_PENDING {
        state.pending.fetch_sub(1, Ordering::Relaxed);
        // Dropping the socket closes it; nothing was allocated for a registry
        // entry yet.
        return;
    }
    let pending = PendingGuard(state.clone());
    let (mut sink, mut stream) = socket.split();

    // The first frame must be `hello`; anything else closes the socket.
    let hello = tokio::time::timeout(HELLO_TIMEOUT, stream.next()).await;
    let (code_in, name, token, avatar_id) = match hello {
        Ok(Some(Ok(Message::Text(text)))) => match serde_json::from_str::<ClientMsg>(&text) {
            Ok(ClientMsg::Hello {
                v,
                code,
                name,
                host_token,
                avatar_id,
            }) => {
                // Refuse a protocol this build cannot speak instead of letting
                // the client misread frames and look like a frozen room. A
                // range, not equality, so one release can serve both sides of
                // a breaking change while clients update.
                let version = if v == 0 { 1 } else { v };
                if !accepts_version(version) {
                    state.rejects.hello.fetch_add(1, Ordering::Relaxed);
                    let (error, message) = if version > PROTOCOL_VERSION {
                        ("client_too_new", "server is older than this app")
                    } else {
                        ("client_too_old", "this app is outdated")
                    };
                    let _ = write_frame(
                        &mut sink,
                        &ServerMsg::Error {
                            code: error.into(),
                            message: message.into(),
                        },
                    )
                    .await;
                    return;
                }
                (
                    code,
                    sanitize_name(name),
                    host_token,
                    sanitize_avatar_id(avatar_id),
                )
            }
            _ => {
                state.rejects.hello.fetch_add(1, Ordering::Relaxed);
                let _ = write_frame(
                    &mut sink,
                    &ServerMsg::Error {
                        code: "bad_hello".into(),
                        message: "expected hello".into(),
                    },
                )
                .await;
                return;
            }
        },
        _ => {
            state.rejects.hello.fetch_add(1, Ordering::Relaxed);
            // No `hello` within the timeout, or the socket closed: nothing to
            // answer, the pending guard releases the slot on return.
            return;
        }
    };
    // Out of the handshake: from here the registry cap takes over.
    drop(pending);

    // Frames are `Arc<str>`: a broadcast is allocated once per room and every
    // member's outbox holds a pointer to it, so a stuck listener cannot queue
    // 16 private copies of an 8 KB queue frame.
    let (tx, rx) = mpsc::channel::<Arc<str>>(OUTBOX);
    let (outcome, outbound) = {
        let mut registry = state.registry.lock().await;
        if code_in.trim().is_empty() {
            (registry.create(name, avatar_id, tx.clone()), None)
        } else {
            let (outcome, out) = registry.join_deferred(
                &code_in,
                name,
                avatar_id,
                tx.clone(),
                &token,
            );
            (Some(outcome), Some(out))
        }
    };
    if let Some(out) = outbound {
        out.deliver();
    }
    let joined = match outcome {
        Some(JoinOutcome::Joined {
            code,
            conn,
            role,
            host_token,
            members,
            state,
            queue,
            requests,
            server_ms,
            closed,
        }) => Some((
            code, conn, role, host_token, members, state, queue, requests, server_ms, closed,
        )),
        Some(JoinOutcome::NotFound) => {
            let _ = write_frame(
                &mut sink,
                &ServerMsg::Closed {
                    reason: "not_found".into(),
                },
            )
            .await;
            None
        }
        Some(JoinOutcome::Full) => {
            state.rejects.full.fetch_add(1, Ordering::Relaxed);
            let _ = write_frame(
                &mut sink,
                &ServerMsg::Error {
                    code: "room_full".into(),
                    message: "room is full".into(),
                },
            )
            .await;
            None
        }
        Some(JoinOutcome::Busy) => {
            state.rejects.busy.fetch_add(1, Ordering::Relaxed);
            let _ = write_frame(
                &mut sink,
                &ServerMsg::Error {
                    code: "server_busy".into(),
                    message: "server is at capacity, try later".into(),
                },
            )
            .await;
            let _ = sink.close().await;
            None
        }
        None => {
            state.rejects.exhausted.fetch_add(1, Ordering::Relaxed);
            let _ = write_frame(
                &mut sink,
                &ServerMsg::Error {
                    code: "rooms_exhausted".into(),
                    message: "too many rooms, try later".into(),
                },
            )
            .await;
            None
        }
    };
    let Some((code, conn, role, host_token, members, snapshot, queue, requests, server_ms, closed)) =
        joined
    else {
        return;
    };

    let host = role == Role::Host;
    info!(conn, host, "connection joined");
    let joined_frame = frame(&ServerMsg::Joined {
        code: code.clone(),
        role,
        self_id: conn,
        host_token,
        members,
        state: snapshot,
        queue,
        requests,
        server_ms,
    });
    if sink.send(Message::Text(joined_frame.into())).await.is_err() {
        leave(&state, &code, conn).await;
        return;
    }

    let mut writer = tokio::spawn(async move {
        let mut sink = sink;
        let mut rx = rx;
        while let Some(text) = rx.recv().await {
            // `Utf8Bytes` owns the bytes, so this is the one copy made per
            // send; the outbox itself only holds shared pointers.
            if sink
                .send(Message::Text(text.to_string().into()))
                .await
                .is_err()
            {
                break;
            }
        }
        let _ = sink.close().await;
    });

    let mut not_host_notified = false;
    // Rolling one-second window; both counters reset together.
    let mut window = Instant::now();
    let mut frames = 0u32;
    let mut controls = 0u32;
    loop {
        let received = tokio::select! {
            received = tokio::time::timeout(IDLE_TIMEOUT, stream.next()) => received,
            _ = tx.closed() => break,
            _ = closed.notified() => break,
        };
        let received = match received {
            Ok(received) => received,
            Err(_) => {
                warn!(conn, "connection idle, closing");
                break;
            }
        };
        match received {
            Some(Ok(Message::Close(_))) | None => break,
            Some(Err(error)) => {
                warn!(%error, "room socket read failed");
                break;
            }
            Some(Ok(message)) => {
                if window.elapsed() >= Duration::from_secs(1) {
                    window = Instant::now();
                    frames = 0;
                    controls = 0;
                }
                frames += 1;
                if frames > MAX_FRAMES_PER_SEC {
                    warn!(conn, "client exceeded the frame budget");
                    break;
                }
                // Only text frames carry protocol messages; binary and
                // WebSocket control frames still spend the same budget so
                // they cannot bypass it.
                let Message::Text(text) = message else {
                    continue;
                };
                match serde_json::from_str::<ClientMsg>(&text) {
                    Ok(ClientMsg::Control { state: track }) => {
                        controls += 1;
                        if controls > MAX_CONTROL_PER_SEC {
                            warn!(conn, "client exceeded the control budget");
                            break;
                        }
                        let (accepted, out) = {
                            let mut registry = state.registry.lock().await;
                            registry.control_deferred(&code, conn, track)
                        };
                        out.deliver();
                        if !accepted && !not_host_notified {
                            not_host_notified = true;
                            if !send_frame(
                                &tx,
                                &ServerMsg::Error {
                                    code: "not_host".into(),
                                    message: "only the host controls playback".into(),
                                },
                            ) {
                                break;
                            }
                        }
                    }
                    Ok(ClientMsg::Queue { queue: next }) => {
                        let (accepted, out) = {
                            let mut registry = state.registry.lock().await;
                            registry.publish_queue_deferred(&code, conn, next)
                        };
                        out.deliver();
                        if !accepted && !not_host_notified {
                            not_host_notified = true;
                            if !send_frame(
                                &tx,
                                &ServerMsg::Error {
                                    code: "not_host".into(),
                                    message: "only the host changes the queue".into(),
                                },
                            ) {
                                break;
                            }
                        }
                    }
                    Ok(ClientMsg::QueueOp { op }) => {
                        let result = {
                            let mut registry = state.registry.lock().await;
                            registry.queue_op(&code, conn, op)
                        };
                        if let Err(reason) = result
                            && !send_frame(
                                &tx,
                                &ServerMsg::Error {
                                    code: reason.into(),
                                    message: "queue edit refused".into(),
                                },
                            )
                        {
                            break;
                        }
                    }
                    Ok(ClientMsg::QueueResolve { id, accept }) => {
                        state
                            .registry
                            .lock()
                            .await
                            .resolve_queue(&code, conn, id, accept);
                    }
                    Ok(ClientMsg::Ping { n, rtt_ms }) => {
                        // No registry lock here: this runs for every client
                        // every 30 s, and a mutex would put that traffic in
                        // front of every join in the process.
                        if !send_frame(
                            &tx,
                            &ServerMsg::Pong {
                                n,
                                server_ms: room::now_ms(),
                            },
                        ) {
                            break;
                        }
                        if let Some(rtt_ms) = rtt_ms {
                            let out = state
                                .registry
                                .lock()
                                .await
                                .record_latency_deferred(&code, conn, rtt_ms);
                            out.deliver();
                        }
                    }
                    Ok(ClientMsg::Close) => {
                        if host {
                            let out = state.registry.lock().await.close_deferred(&code, conn);
                            out.deliver();
                        }
                        break;
                    }
                    Ok(ClientMsg::Hello { .. }) | Err(_) => {
                        if !send_frame(
                            &tx,
                            &ServerMsg::Error {
                                code: "bad_message".into(),
                                message: "unexpected frame".into(),
                            },
                        ) {
                            break;
                        }
                    }
                }
            }
        }
    }

    leave(&state, &code, conn).await;
    drop(tx);
    // Let the writer flush the final `closed` frame and close the socket, but
    // never let a client that stopped reading keep the task alive.
    if tokio::time::timeout(WRITER_DRAIN, &mut writer)
        .await
        .is_err()
    {
        writer.abort();
    }
    info!(conn, "connection left");
}

async fn leave(state: &AppState, code: &str, conn: u64) {
    let out = state.registry.lock().await.leave_deferred(code, conn);
    out.deliver();
}

/// Queues a frame on the connection's outbox. `false` means the client stopped
/// reading: the caller breaks the loop so the socket closes instead of keeping
/// a silent, half-dead connection.
fn send_frame(tx: &mpsc::Sender<Arc<str>>, msg: &ServerMsg) -> bool {
    tx.try_send(frame(msg).into()).is_ok()
}

async fn write_frame(
    sink: &mut futures_util::stream::SplitSink<WebSocket, Message>,
    msg: &ServerMsg,
) -> Result<(), axum::Error> {
    sink.send(Message::Text(frame(msg).into())).await
}

fn sanitize_name(raw: String) -> String {
    let name = printable(raw.trim(), 32);
    if name.trim().is_empty() {
        "Гость".to_string()
    } else {
        name
    }
}

/// Releases snapshots that a room deferred because it had spent its broadcast
/// budget. Fast tick: this only bounds how long a listener waits for the final
/// state of a burst.
async fn flush_loop(state: Arc<AppState>) {
    let mut tick = tokio::time::interval(Duration::from_millis(250));
    loop {
        tick.tick().await;
        let out = state.registry.lock().await.flush_pending_deferred();
        out.deliver();
    }
}

/// Refreshes the memory guard's sample off the registry lock: `/proc/self/statm`
/// is a blocking read, and a join flood must not be paying for it under the
/// mutex that every connection needs.
async fn memory_loop(state: Arc<AppState>) {
    let mut tick = tokio::time::interval(room::RSS_TTL);
    loop {
        tick.tick().await;
        let sample = room::current_rss_bytes();
        state.registry.lock().await.set_memory_sample(sample);
    }
}

async fn cleanup_loop(state: Arc<AppState>) {
    let mut tick = tokio::time::interval(Duration::from_secs(30));
    loop {
        tick.tick().await;
        let out = state.registry.lock().await.cleanup_deferred();
        out.deliver();
    }
}

/// One line every five minutes: gauges for capacity and memory, counters for
/// usage and refusals. Cheap enough for a small host, and the RSS trend is the
/// only warning before the memory guard starts turning joins away.
async fn stats_loop(state: Arc<AppState>) {
    let mut tick = tokio::time::interval(Duration::from_secs(5 * 60));
    tick.tick().await;
    loop {
        tick.tick().await;
        let (rooms, connections, peak, created, joined, misses, max_connections, max_memory) = {
            let registry = state.registry.lock().await;
            (
                registry.rooms(),
                registry.connections(),
                registry.peak_connections(),
                registry.created_total(),
                registry.joined_total(),
                registry.failed_lookups(),
                registry.max_connections(),
                registry.max_memory_bytes(),
            )
        };
        info!(
            rooms,
            connections,
            peak_connections = peak,
            pending = state.pending.load(Ordering::Relaxed),
            rooms_created = created,
            joins = joined,
            failed_lookups = misses,
            max_connections,
            max_memory_mb = max_memory / (1024 * 1024),
            rss_mb = room::current_rss_bytes().map(|bytes| bytes / (1024 * 1024)),
            rejected_full = state.rejects.full.load(Ordering::Relaxed),
            rejected_busy = state.rejects.busy.load(Ordering::Relaxed),
            rejected_exhausted = state.rejects.exhausted.load(Ordering::Relaxed),
            rejected_hello = state.rejects.hello.load(Ordering::Relaxed),
            "room server stats"
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_native_client_without_origin_is_allowed() {
        assert!(origin_allowed(None, &[]));
    }

    #[test]
    fn a_browser_origin_must_be_listed() {
        let allowed = vec!["https://yayma.example".to_string()];
        let good = HeaderValue::from_static("https://yayma.example");
        let evil = HeaderValue::from_static("https://evil.example");
        assert!(origin_allowed(Some(&good), &allowed));
        assert!(!origin_allowed(Some(&evil), &allowed));
        // An unlisted origin is refused even when nothing is configured.
        assert!(!origin_allowed(Some(&evil), &[]));
    }

    #[test]
    fn a_garbled_origin_header_cannot_slip_through() {
        let garbled = HeaderValue::from_bytes(b"\xff").expect("opaque header value");
        assert!(!origin_allowed(Some(&garbled), &[]));
    }
}
