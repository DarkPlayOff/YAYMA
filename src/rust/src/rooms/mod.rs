//! Room session: one WebSocket task per app, joined as host or listener.
//!
//! The host publishes its playhead every change; listeners follow it by
//! applying the snapshot to the local audio actor and correcting drift. All
//! timing math lives here so the UI only renders `RoomEvent`s.

pub mod proto;

use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use futures::{SinkExt, StreamExt};
use parking_lot::Mutex as StdMutex;
use tokio::sync::{mpsc, oneshot, watch};
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream, connect_async};

use crate::api::rooms::{
    RoomEvent, RoomLatencyDto, RoomMemberDto, RoomQueueDto, RoomQueueItemDto, RoomQueueOpDto,
    RoomQueueRequestDto, RoomSnapshotDto, RoomTrackDto,
};
use crate::api::simple::AppEvent;
use crate::app::AppContext;
use crate::audio::commands::AudioMessage;

const PUBLISH_INTERVAL: Duration = Duration::from_millis(200);
const PING_INTERVAL: Duration = Duration::from_secs(30);
const DRIFT_INTERVAL: Duration = Duration::from_secs(1);
const DRIFT_THRESHOLD_MS: u64 = 300;
const DRIFT_REPORT_MS: i64 = 25;
const RESYNC_COOLDOWN: Duration = Duration::from_secs(3);
const TRACK_SETTLE: Duration = Duration::from_millis(800);
/// A local advance outruns the host's next publish by up to one interval; the
/// stale snapshot must not be read as "wrong track" for that long.
const LOCAL_ADVANCE_GRACE: Duration = Duration::from_millis(1500);
/// How much of the queue travels to the room. The host keeps the whole thing
/// locally; this is only the shared view, kept small enough that a frame fits
/// well under the server's inbound cap even with long Cyrillic titles.
const QUEUE_BEHIND: usize = 5;
const QUEUE_AHEAD: usize = 20;
const FETCH_RETRY: Duration = Duration::from_secs(5);
const HOST_POSITION_EPSILON_MS: u64 = 1_000;
const JOIN_TIMEOUT: Duration = Duration::from_secs(20);
const RECONNECT_DELAYS: [Duration; 5] = [
    Duration::from_secs(1),
    Duration::from_secs(2),
    Duration::from_secs(4),
    Duration::from_secs(8),
    Duration::from_secs(15),
];

type Ws = WebSocketStream<MaybeTlsStream<tokio::net::TcpStream>>;

struct Session {
    id: u64,
    shutdown: watch::Sender<bool>,
    /// Queue edits and approvals from the UI thread, pre-serialized so the
    /// socket task stays the only writer.
    out: mpsc::UnboundedSender<Outgoing>,
    /// This device's crossfade before the room took over. While the room is
    /// live a listener applies the host's value instead, and leaving restores
    /// this one.
    crossfade_ms: u32,
    /// Same for the repeat mode: the room's state frame overwrites it even
    /// when no track was ever loaded, so it must be restored on leave.
    repeat_mode: crate::audio::enums::RepeatMode,
    /// Runtime handle captured when the session started. `stop_session` runs on
    /// the Dart UI thread, which has no reactor of its own.
    runtime: tokio::runtime::Handle,
    ctx: AppContext,
}

/// What the user was playing before the room took over, so leaving restores it
/// instead of leaving an empty player.
struct SavedQueue {
    tracks: im::Vector<crate::api::models::Track>,
    index: usize,
    position_ms: u64,
    playing: bool,
}

static SINK: OnceLock<StdMutex<Option<crate::frb_generated::StreamSink<RoomEvent>>>> =
    OnceLock::new();
static SESSION: OnceLock<StdMutex<Option<Session>>> = OnceLock::new();
/// The user's queue from before the room, captured on the first room-driven
/// load and restored on leave.
static PRE_ROOM: OnceLock<StdMutex<Option<SavedQueue>>> = OnceLock::new();

fn pre_room_slot() -> &'static StdMutex<Option<SavedQueue>> {
    PRE_ROOM.get_or_init(|| StdMutex::new(None))
}

/// Remembers the local queue the first time the room replaces it. Later room
/// tracks must not overwrite this: it is the pre-room state.
fn capture_pre_room(signals: &crate::audio::signals::AudioSignals) {
    let mut slot = pre_room_slot().lock();
    if slot.is_some() {
        return;
    }
    let index = signals.queue_index.get();
    let tracks = signals.queue.with(|queue| queue.clone());
    if tracks.is_empty() {
        return;
    }
    *slot = Some(SavedQueue {
        tracks,
        index,
        position_ms: signals.position_ms.get(),
        playing: signals.is_playing.get(),
    });
}
static NEXT_ID: AtomicU64 = AtomicU64::new(1);
/// While set, [`sync_to_room`] leaves the local player alone: an audio
/// interruption (a call, unplugged headphones) paused a listener, and the
/// 1 s tick must not resume over it. Cleared when the interruption ends, the
/// listener resumes from a media key, or the room session stops.
static FOLLOW_PAUSED: AtomicBool = AtomicBool::new(false);
/// Bumped whenever following is paused, so a resume from before the system
/// pause landed cannot be mistaken for the listener asking to rejoin.
static FOLLOW_GEN: AtomicU64 = AtomicU64::new(0);
/// Whether this session follows the room. Only a listener does, and only a
/// listener's pause has to suspend following.
static LISTENER: AtomicBool = AtomicBool::new(false);
/// Host's switch: listeners' queue edits apply without approval.
static OPEN_EDIT: AtomicBool = AtomicBool::new(false);

fn sink_slot() -> &'static StdMutex<Option<crate::frb_generated::StreamSink<RoomEvent>>> {
    SINK.get_or_init(|| StdMutex::new(None))
}

/// Replaces the stream. The Dart side resubscribes after a re-login, and the
/// previous subscription is cancelled, so the old sink cannot be reused.
pub fn set_event_sink(sink: crate::frb_generated::StreamSink<RoomEvent>) {
    *sink_slot().lock() = Some(sink);
}

fn emit(event: RoomEvent) {
    let mut guard = sink_slot().lock();
    if let Some(sink) = guard.as_ref()
        && sink.add(event).is_err()
    {
        *guard = None;
    }
}

fn session_slot() -> &'static StdMutex<Option<Session>> {
    SESSION.get_or_init(|| StdMutex::new(None))
}

/// Stops the live session, restoring the user's crossfade and repeat settings.
/// `id` guards against a late task clearing the session that replaced it.
fn stop_session(id: Option<u64>) {
    let mut guard = session_slot().lock();
    let Some(current) = guard.as_ref() else {
        return;
    };
    if id.is_some_and(|id| id != current.id) {
        return;
    }
    let session = guard.take().expect("checked above");
    FOLLOW_PAUSED.store(false, Ordering::SeqCst);
    LISTENER.store(false, Ordering::SeqCst);
    OPEN_EDIT.store(false, Ordering::SeqCst);
    let _ = session.shutdown.send(true);
    session
        .ctx
        .audio
        .signals
        .crossfade_ms
        .set(session.crossfade_ms);
    session
        .ctx
        .audio
        .signals
        .set_repeat_mode(session.repeat_mode);

    // Put the user's own queue back: the room replaced it, and leaving an
    // empty player would look like data loss.
    if let Some(saved) = pre_room_slot().lock().take() {
        let tx = session.ctx.audio.tx.clone();
        session.runtime.spawn(async move {
            let _ = tx
                .send(AudioMessage::RestoreQueue(
                    saved.tracks,
                    saved.index,
                    saved.playing,
                    Duration::from_millis(saved.position_ms),
                ))
                .await;
        });
    }
}

pub fn leave() {
    stop_session(None);
}

/// Suspends or resumes room following while this device is paused on purpose
/// or by a system audio interruption. While suspended, [`sync_to_room`] does
/// not play, pause or seek this device.
pub fn set_follow_paused(paused: bool) {
    // Only a listener follows the room, so a pause on the host (or outside any
    // room) has nothing to suspend.
    if !LISTENER.load(Ordering::SeqCst) {
        return;
    }
    let was = FOLLOW_PAUSED.swap(paused, Ordering::SeqCst);
    if paused && !was {
        FOLLOW_GEN.fetch_add(1, Ordering::SeqCst);
    }
    if was != paused {
        emit(RoomEvent::FollowPaused(paused));
    }
}

/// A listener that the system paused wants back in the room when the player
/// has been seen paused under the current interruption and is playing again:
/// that second transition can only come from a media key or tray action,
/// because following itself is suspended. The generation check keeps a resume
/// issued just before the pause landed from defeating the pause.
fn follow_resumed(playing: bool, observed_gen: Option<u64>, current_gen: u64) -> bool {
    playing && observed_gen == Some(current_gen)
}

/// Host-only switch: when `open` is true, listeners' queue edits apply without
/// approval. Travels to the room with the next queue publish.
pub fn set_open_edit(open: bool) {
    OPEN_EDIT.store(open, Ordering::SeqCst);
}

/// What the socket task does with a message from the UI: either forward a
/// ready frame, or apply a queue edit locally and then answer the server.
enum Outgoing {
    Frame(String),
    Resolve { id: u64, accept: bool },
}

/// Result of a background track fetch for a listener. Applying it on the socket
/// task keeps every write to the player and to [`Follower`] in one place, while
/// the fetch itself never blocks the frame loop.
enum Loaded {
    Arrived {
        // Boxed: a full `Track` dwarfs the failure variant, and this travels
        // one hop through a channel, not in bulk.
        track: Box<crate::api::models::Track>,
        track_id: String,
        position_ms: u64,
        playing: bool,
    },
    /// Nothing to load: the fetch failed, or an interruption came back while it
    /// was in flight. `unavailable` drives the one-time notice.
    Failed { track_id: String, unavailable: bool },
}

/// Verdict of an accepted queue edit, computed in the background because it may
/// need the same fetch. It goes out on the loop so this task stays the only
/// writer of the socket.
struct Applied {
    id: u64,
    accept: bool,
}

/// Sends a frame from the UI thread. Returns false when no session is live.
fn send_from_ui(msg: &proto::ClientMsg<'_>) -> bool {
    let Ok(text) = serde_json::to_string(msg) else {
        return false;
    };
    let guard = session_slot().lock();
    let Some(session) = guard.as_ref() else {
        return false;
    };
    session.out.send(Outgoing::Frame(text)).is_ok()
}

pub fn queue_op(op: proto::QueueOp) -> bool {
    send_from_ui(&proto::ClientMsg::QueueOp { op })
}

/// Approves or rejects a routed edit. The socket task applies an accepted edit
/// to the host's player and then answers the server: nothing changes the queue
/// otherwise, because the server only relays the verdict.
///
/// This must not spawn a task: it is called from the Dart UI thread, which has
/// no Tokio runtime (`tokio::spawn` panics there and the panic restarts the
/// room, dropping the pending edit).
pub fn resolve_queue(id: u64, accept: bool) -> bool {
    let guard = session_slot().lock();
    let Some(session) = guard.as_ref() else {
        return false;
    };
    session.out.send(Outgoing::Resolve { id, accept }).is_ok()
}

/// Joins (or creates, when `code` is empty) a room and returns the share
/// code. Resolves once the server has acknowledged the join.
pub async fn join(
    ctx: &AppContext,
    server_url: String,
    code: String,
    name: String,
    avatar_url: Option<String>,
) -> Result<String, String> {
    let url = server_url.trim().to_string();
    if url.is_empty() {
        return Err("Адрес сервера комнат не настроен".to_string());
    }
    stop_session(None);

    let id = NEXT_ID.fetch_add(1, Ordering::SeqCst);
    // Remembered so leaving restores this device's own transition; while the
    // room is live the listener takes the host's value from each state frame.
    let crossfade_ms = ctx.audio.signals.crossfade_ms.get();
    let repeat_mode = ctx.audio.signals.repeat_mode.get();

    let (shutdown_tx, shutdown_rx) = watch::channel(false);
    let (out_tx, out_rx) = mpsc::unbounded_channel();
    *session_slot().lock() = Some(Session {
        id,
        shutdown: shutdown_tx,
        out: out_tx,
        crossfade_ms,
        repeat_mode,
        runtime: tokio::runtime::Handle::current(),
        ctx: ctx.clone(),
    });

    let (ack_tx, ack_rx) = oneshot::channel();
    tokio::spawn(run(
        ctx.clone(),
        id,
        url,
        code.trim().to_string(),
        name,
        avatar_url
            .as_deref()
            .and_then(avatar_id_from_url)
            .unwrap_or_default()
            .to_string(),
        shutdown_rx,
        out_rx,
        ack_tx,
    ));

    match tokio::time::timeout(JOIN_TIMEOUT, ack_rx).await {
        Ok(Ok(Ok(code))) => Ok(code),
        Ok(Ok(Err(message))) => {
            stop_session(Some(id));
            Err(message)
        }
        Ok(Err(_)) => {
            stop_session(Some(id));
            Err("Соединение с комнатой прервано".to_string())
        }
        Err(_) => {
            stop_session(Some(id));
            Err("Сервер комнат не отвечает".to_string())
        }
    }
}

enum Outcome {
    /// The room is gone for good; no reconnect.
    Closed(String),
    /// Socket died; reconnect with the stored host token. `joined` says the
    /// retry follows a working join, which is what resets the backoff — a
    /// socket that dies before `joined` is a failing attempt, not a success.
    Dropped {
        joined: bool,
    },
    Shutdown,
    /// The very first join failed; report it to `join` instead of emitting.
    Failed(String),
}

#[allow(
    clippy::too_many_arguments,
    reason = "one task entry point; each argument is a distinct owned handle"
)]
async fn run(
    ctx: AppContext,
    id: u64,
    url: String,
    code: String,
    name: String,
    avatar_id: String,
    mut shutdown: watch::Receiver<bool>,
    mut out: mpsc::UnboundedReceiver<Outgoing>,
    ack: oneshot::Sender<Result<String, String>>,
) {
    let mut ack = Some(ack);
    let mut host_token: Option<String> = None;
    let mut ever_connected = false;
    let mut attempt = 0usize;
    // One warning per outage: a reconnect that keeps failing must not spam the
    // notification each second, and the room panel cannot tell "reconnecting"
    // from "live" on its own.
    let mut outage_notified = false;
    // Empty means "create"; the server hands back the real code, which every
    // reconnect must reuse or the host would open a second room.
    let mut code = code;

    loop {
        if *shutdown.borrow() {
            break;
        }
        match connect_async(&url).await {
            Ok((socket, _)) => {
                ever_connected = true;
                match connected(
                    &ctx,
                    socket,
                    &mut code,
                    &name,
                    &avatar_id,
                    &mut host_token,
                    &mut shutdown,
                    &mut out,
                    &mut ack,
                )
                .await
                {
                    Outcome::Shutdown => break,
                    Outcome::Closed(reason) => {
                        emit(RoomEvent::Closed(reason));
                        break;
                    }
                    Outcome::Failed(message) => {
                        if let Some(tx) = ack.take() {
                            let _ = tx.send(Err(message));
                        }
                        break;
                    }
                    Outcome::Dropped { joined } => {
                        // Only a connection that actually joined is a success;
                        // otherwise a refused join would retry every second.
                        if joined {
                            attempt = 0;
                            outage_notified = false;
                        }
                    }
                }
            }
            Err(error) => {
                if !ever_connected {
                    if let Some(tx) = ack.take() {
                        let _ = tx.send(Err(format!(
                            "Не удалось подключиться к серверу комнат: {error}"
                        )));
                    }
                    break;
                }
                if !outage_notified {
                    outage_notified = true;
                    ctx.send_event(AppEvent::Notification(
                        "Комната".into(),
                        "Соединение потеряно — переподключаемся".into(),
                    ));
                }
                tracing::warn!(%error, "room_reconnect_failed");
            }
        }

        let delay = RECONNECT_DELAYS[attempt.min(RECONNECT_DELAYS.len() - 1)];
        attempt += 1;
        tokio::select! {
            _ = tokio::time::sleep(delay) => {}
            _ = shutdown.changed() => {
                if *shutdown.borrow() {
                    break;
                }
            }
        }
    }

    stop_session(Some(id));
}

fn dropped(role: &str) -> Outcome {
    Outcome::Dropped {
        joined: !role.is_empty(),
    }
}

#[allow(
    clippy::too_many_arguments,
    reason = "session entry point; each argument is a distinct live handle"
)]
async fn connected(
    ctx: &AppContext,
    mut ws: Ws,
    code: &mut String,
    name: &str,
    avatar_id: &str,
    host_token: &mut Option<String>,
    shutdown: &mut watch::Receiver<bool>,
    out: &mut mpsc::UnboundedReceiver<Outgoing>,
    ack: &mut Option<oneshot::Sender<Result<String, String>>>,
) -> Outcome {
    let hello = proto::ClientMsg::Hello {
        v: proto::PROTOCOL_VERSION,
        code: code.as_str(),
        name,
        host_token: host_token.as_deref().unwrap_or(""),
        avatar_id,
    };
    if !send(&mut ws, &hello).await {
        return dropped("");
    }

    let mut role = String::new();
    let mut snapshot: Option<proto::Snapshot> = None;
    let mut clock = proto::Clock::new();
    let mut ping_n = 0u64;
    let mut pending_ping: Option<(u64, Instant)> = None;
    // Last measured round trip, echoed back to the server with each probe.
    let mut last_rtt: Option<u32> = None;
    let mut follower = Follower::default();
    let mut published: Option<Published> = None;
    let mut published_queue: Option<proto::QueueState> = None;
    let mut pending: Vec<(u64, proto::QueueOp)> = Vec::new();
    let mut self_id = 0u64;

    let mut publish_tick = tokio::time::interval(PUBLISH_INTERVAL);
    publish_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut ping_tick = tokio::time::interval(PING_INTERVAL);
    let mut drift_tick = tokio::time::interval(DRIFT_INTERVAL);
    // Fetches run off this task (see `Action::Load`) and come back here to be
    // applied, so a slow network can never stop the loop that reads frames.
    let (loads, mut loaded) = mpsc::unbounded_channel::<Loaded>();
    let (applied, mut resolved) = mpsc::unbounded_channel::<Applied>();

    loop {
        tokio::select! {
            _ = shutdown.changed() => {
                if *shutdown.borrow() {
                    if role == "host" {
                        let _ = send(&mut ws, &proto::ClientMsg::Close).await;
                    }
                    return Outcome::Shutdown;
                }
            }
            Some(outgoing) = out.recv() => {
                match outgoing {
                    Outgoing::Frame(text) => {
                        if ws.send(Message::Text(text.into())).await.is_err() {
                            return dropped(&role);
                        }
                    }
                    Outgoing::Resolve { id, accept } => {
                        // The request may be gone (answered twice, or the room
                        // was re-joined), so the answer goes out either way.
                        let op = pending
                            .iter()
                            .position(|(pending_id, _)| *pending_id == id)
                            .map(|index| pending.remove(index).1);
                        match op {
                            // Applying an add needs a track fetch, so the
                            // verdict follows the result instead of claiming
                            // success for an edit that could not land.
                            Some(op) if accept => {
                                let ctx = (*ctx).clone();
                                let applied = applied.clone();
                                tokio::spawn(async move {
                                    let accept = apply_queue_op(&ctx, &op).await;
                                    let _ = applied.send(Applied { id, accept });
                                });
                            }
                            _ => {
                                if !send(
                                    &mut ws,
                                    &proto::ClientMsg::QueueResolve { id, accept },
                                )
                                .await
                                {
                                    return dropped(&role);
                                }
                            }
                        }
                    }
                }
            }
            received = ws.next() => {
                let Some(message) = received else {
                    return dropped(&role);
                };
                let text = match message {
                    Ok(Message::Text(text)) => text.to_string(),
                    Ok(Message::Close(_)) | Err(_) => return dropped(&role),
                    _ => continue,
                };
                let message = match serde_json::from_str::<proto::ServerMsg>(&text) {
                    Ok(message) => message,
                    Err(error) => {
                        // A frame this build cannot read is a version mismatch,
                        // not noise: say so instead of acting like a dead room.
                        tracing::warn!(
                            error = %error,
                            frame = %text.chars().take(120).collect::<String>(),
                            "unreadable room frame"
                        );
                        continue;
                    }
                };
                match message {
                    proto::ServerMsg::Joined {
                        code: joined_code,
                        role: joined_role,
                        host_token: token,
                        members,
                        state,
                        queue,
                        requests,
                        self_id: joined_self_id,
                        server_ms,
                        ..
                    } => {
                        *code = joined_code.clone();
                        role = joined_role;
                        self_id = joined_self_id;
                        if let Some(token) = token {
                            *host_token = Some(token);
                        }
                        if role == "host" {
                            published = None;
                        }
                        LISTENER.store(role == "listener", Ordering::SeqCst);
                        let dto_state = state.as_ref().map(to_snapshot);
                        tracing::info!(
                            code = %joined_code,
                            role = %role,
                            self_id = self_id,
                            members = members.len(),
                            "room joined"
                        );
                        emit(RoomEvent::Joined(
                            joined_code,
                            role.clone(),
                            to_members(members),
                            dto_state,
                        ));
                        if let Some(queue) = queue {
                            // Same reason as the broadcast arm: the stored
                            // window is the server's sanitized copy, not the
                            // host's sent one.
                            if role != "host" {
                                published_queue = Some(queue.clone());
                            }
                            emit(RoomEvent::Queue(to_queue(queue.clone())));
                            // A join (and a reconnect) carries the window too,
                            // so the player starts with a real queue, not a
                            // single track.
                            if role == "listener" {
                                publish_window_to_player(ctx, &queue).await;
                            }
                        }
                        // Requests routed to a previous host socket: the
                        // reconnect replaced it, so they are replayed here.
                        for request in requests {
                            pending.push((request.id, request.op.clone()));
                            emit(RoomEvent::QueueRequest(RoomQueueRequestDto {
                                id: request.id,
                                from_id: request.from_id,
                                name: request.name,
                                op: to_op_dto(request.op),
                            }));
                        }
                        if let Some(tx) = ack.take() {
                            let _ = tx.send(Ok(code.clone()));
                        }
                        snapshot = state;
                        // The snapshot may be minutes old. Seed the clock
                        // from the join's server time so the sync below
                        // projects it to now instead of seeking to the last
                        // publish.
                        clock.seed(server_ms, Instant::now());
                        if role == "listener"
                            && let Some(state) = &snapshot
                        {
                            sync_to_room(ctx, &mut follower, state, &clock, &loads).await;
                        }
                        // No usable clock yet: ask for a round trip right away.
                        ping_n += 1;
                        pending_ping = Some((ping_n, Instant::now()));
                        let _ = send(
                            &mut ws,
                            &proto::ClientMsg::Ping {
                                n: ping_n,
                                rtt_ms: last_rtt,
                            },
                        )
                        .await;
                    }
                    proto::ServerMsg::State { state, .. } => {
                        emit(RoomEvent::State(to_snapshot(&state)));
                        if role == "listener" {
                            // Same overlap as the host, so the room transitions
                            // together instead of one side running ahead and
                            // being pulled back by the drift correction.
                            ctx.audio.signals.crossfade_ms.set(state.fade_ms);
                            // Repeat-single is the host replaying one track:
                            // the listener must replay too, or its queue window
                            // carries it into the next track. Repeat-all is
                            // deliberately NOT mirrored — the window is not the
                            // whole queue, so wrapping would jump elsewhere.
                            ctx.audio.signals.repeat_mode.set(if state.repeat_single {
                                crate::audio::enums::RepeatMode::Single
                            } else {
                                crate::audio::enums::RepeatMode::None
                            });
                            sync_to_room(ctx, &mut follower, &state, &clock, &loads).await;
                        }
                        snapshot = Some(state);
                    }
                    proto::ServerMsg::Members { members } => {
                        emit(RoomEvent::Members(role.clone(), to_members(members)));
                    }
                    proto::ServerMsg::Queue { queue } => {
                        // A host must not adopt its own echo as the sent
                        // window: the server drops covers it does not allow,
                        // so the echo never matches and the host would
                        // republish the same window every tick.
                        if role != "host" {
                            published_queue = Some(queue.clone());
                        }
                        emit(RoomEvent::Queue(to_queue(queue.clone())));
                        if role == "listener" {
                            publish_window_to_player(ctx, &queue).await;
                        }
                    }
                    proto::ServerMsg::QueueRequest {
                        id,
                        from_id,
                        name,
                        op,
                    } => {
                        tracing::info!(
                            id,
                            from_id,
                            self_id,
                            open_edit = OPEN_EDIT.load(Ordering::SeqCst),
                            "queue request received"
                        );
                        // The host's own edit, or open mode: apply right away.
                        if from_id == self_id || OPEN_EDIT.load(Ordering::SeqCst) {
                            let ctx = (*ctx).clone();
                            let applied = applied.clone();
                            tokio::spawn(async move {
                                let accept = apply_queue_op(&ctx, &op).await;
                                let _ = applied.send(Applied { id, accept });
                            });
                        } else {
                            // The host answers later from the UI, which only
                            // has the DTO. Keep the real op here so an
                            // approval can be applied to the host's player.
                            pending.push((id, op.clone()));
                            emit(RoomEvent::QueueRequest(RoomQueueRequestDto {
                                id,
                                from_id,
                                name,
                                op: to_op_dto(op),
                            }));
                        }
                    }
                    proto::ServerMsg::QueueResolved { from_id, accept, .. } => {
                        if from_id == self_id {
                            emit(RoomEvent::QueueResolved(accept));
                        }
                    }
                    proto::ServerMsg::Pong { n, server_ms } => {
                        if let Some((sent_n, sent_at)) = pending_ping
                            && sent_n == n
                        {
                            let received = Instant::now();
                            last_rtt = Some(
                                received
                                    .saturating_duration_since(sent_at)
                                    .as_millis()
                                    .min(u128::from(u32::MAX)) as u32,
                            );
                            let was_synced = clock.now_ms().is_some();
                            clock.observe(server_ms, sent_at, received);
                            pending_ping = None;
                            // Publish the first measurement now instead of on
                            // the next tick, so the room shows a number at join.
                            if !was_synced {
                                ping_n += 1;
                                pending_ping = Some((ping_n, Instant::now()));
                                if !send(
                                    &mut ws,
                                    &proto::ClientMsg::Ping {
                                        n: ping_n,
                                        rtt_ms: last_rtt,
                                    },
                                )
                                .await
                                {
                                    return dropped(&role);
                                }
                            }
                        }
                    }
                    proto::ServerMsg::Latency { entries } => {
                        emit(RoomEvent::Latency(to_latency(entries)));
                    }
                    proto::ServerMsg::Closed { reason } => {
                        let reason = close_reason(&reason);
                        return match ack.take() {
                            Some(tx) => {
                                let _ = tx.send(Err(reason.clone()));
                                Outcome::Failed(reason)
                            }
                            None => Outcome::Closed(reason),
                        };
                    }
                    proto::ServerMsg::Error { code, message } => {
                        let reason = error_reason(&code, &message);
                        // A join that the server refuses must fail now, not
                        // after the join timeout.
                        if let Some(tx) = ack.take() {
                            let _ = tx.send(Err(reason.clone()));
                            return Outcome::Failed(reason);
                        }
                        // A protocol this build cannot speak will not fix
                        // itself by retrying: end the session so the UI says
                        // "update the app" instead of reconnecting forever.
                        if is_terminal_error(&code) {
                            return Outcome::Closed(reason);
                        }
                        ctx.send_event(AppEvent::Notification("Комната".into(), reason));
                    }
                }
            }
            _ = publish_tick.tick(), if role == "host" => {
                if let Some(state) = next_publish(&ctx.audio.signals, &mut published)
                    && !send(&mut ws, &proto::ClientMsg::Control { state }).await
                {
                    return dropped(&role);
                }
                let queue = queue_state(&ctx.audio.signals, OPEN_EDIT.load(Ordering::SeqCst));
                if published_queue.as_ref() != Some(&queue) {
                    if !send(
                        &mut ws,
                        &proto::ClientMsg::Queue {
                            queue: queue.clone(),
                        },
                    )
                    .await
                    {
                        return dropped(&role);
                    }
                    published_queue = Some(queue);
                }
            }
            _ = ping_tick.tick(), if !role.is_empty() => {
                ping_n += 1;
                pending_ping = Some((ping_n, Instant::now()));
                if !send(
                    &mut ws,
                    &proto::ClientMsg::Ping {
                        n: ping_n,
                        rtt_ms: last_rtt,
                    },
                )
                .await
                {
                    return dropped(&role);
                }
            }
            _ = drift_tick.tick(), if role == "listener" => {
                if let Some(state) = snapshot.clone() {
                    sync_to_room(ctx, &mut follower, &state, &clock, &loads).await;
                }
            }
            Some(loaded) = loaded.recv() => {
                match loaded {
                    Loaded::Arrived {
                        track,
                        track_id,
                        position_ms,
                        playing,
                    } => {
                        // The room may have moved on while the fetch was in
                        // flight; loading the old track would be undone by the
                        // next tick and cost another fetch.
                        if snapshot
                            .as_ref()
                            .is_some_and(|state| state.track_id != track_id)
                        {
                            follower.pending = None;
                            continue;
                        }
                        // Save the user's queue before the room replaces it.
                        capture_pre_room(&ctx.audio.signals);
                        // Load the host's track inside the published window:
                        // the player then knows the next track, which is what
                        // gapless, crossfade and the cover carousel need.
                        let (mut tracks, index) = match published_queue.as_ref() {
                            Some(queue) if !queue.items.is_empty() => {
                                let index = (queue.index as usize).min(queue.items.len() - 1);
                                (room_tracks(queue), index)
                            }
                            // No window yet: a single-track queue still plays,
                            // and the next publish replaces it.
                            _ => (im::Vector::new(), 0),
                        };
                        if tracks.is_empty() {
                            tracks.push_back((*track).clone());
                        } else {
                            tracks[index] = (*track).clone();
                        }
                        let _ = ctx
                            .audio
                            .tx
                            .send(AudioMessage::RoomLoad(
                                tracks,
                                index,
                                Duration::from_millis(position_ms),
                                playing,
                            ))
                            .await;
                        follower.pending = Some((track_id.clone(), Instant::now()));
                        follower.loaded_at = Some(Instant::now());
                        follower.last_correction = Some(Instant::now());
                        follower.last_fetch_fail = None;
                        follower.warned_track = None;
                        // This change is the follower's own, not a local
                        // advance: it must not open a "behind the snapshot"
                        // window, or a host that goes back within the grace
                        // would be ignored.
                        follower.seen_id = Some(track_id);
                        follower.left_id = None;
                        follower.left_at = None;
                    }
                    Loaded::Failed {
                        track_id,
                        unavailable,
                    } => {
                        follower.pending = None;
                        // A load skipped because the listener was interrupted
                        // is not a failure: recording one would delay the
                        // rejoin by the retry window once they resume.
                        if unavailable {
                            follower.last_fetch_fail = Some(Instant::now());
                        }
                        if unavailable && follower.warned_track.as_deref() != Some(&track_id) {
                            follower.warned_track = Some(track_id);
                            ctx.send_event(AppEvent::Notification(
                                "Комната".into(),
                                "Трек недоступен в вашем аккаунте".into(),
                            ));
                        }
                    }
                }
            }
            Some(applied) = resolved.recv() => {
                if !send(
                    &mut ws,
                    &proto::ClientMsg::QueueResolve {
                        id: applied.id,
                        accept: applied.accept,
                    },
                )
                .await
                {
                    return dropped(&role);
                }
            }
        }
    }
}

async fn send(ws: &mut Ws, message: &proto::ClientMsg<'_>) -> bool {
    let Ok(text) = serde_json::to_string(message) else {
        return false;
    };
    ws.send(Message::Text(text.into())).await.is_ok()
}

/// Errors a reconnect cannot fix, so the session ends instead of retrying.
fn is_terminal_error(code: &str) -> bool {
    matches!(code, "client_too_old" | "client_too_new")
}

fn close_reason(reason: &str) -> String {
    match reason {
        "room_closed" => "Комната закрыта ведущим",
        "host_timeout" => "Ведущий отключился",
        "idle" => "Комната закрыта: давно не использовалась",
        "not_found" => "Комната не найдена",
        "replaced" => "Подключение заменено другим устройством",
        other => other,
    }
    .to_string()
}

fn error_reason(code: &str, message: &str) -> String {
    match code {
        "server_busy" => "Сервер комнат перегружен, попробуйте позже".to_string(),
        "room_full" => "В комнате уже максимум участников".to_string(),
        "rooms_exhausted" => "Слишком много комнат, попробуйте позже".to_string(),
        "client_too_old" => "Приложение устарело — обновите его".to_string(),
        "client_too_new" => "Сервер комнат устарел — попробуйте позже".to_string(),
        "no_queue" => "Ведущий ещё не включил очередь".to_string(),
        "no_host" => "Ведущий вышел из комнаты".to_string(),
        "queue_busy" => "Слишком много запросов, попробуйте позже".to_string(),
        _ => message.to_string(),
    }
}

fn to_snapshot(snapshot: &proto::Snapshot) -> RoomSnapshotDto {
    RoomSnapshotDto {
        track: (!snapshot.track_id.is_empty()).then(|| RoomTrackDto {
            id: snapshot.track_id.clone(),
            title: snapshot.title.clone(),
            artists: snapshot.artists.clone(),
            duration_ms: snapshot.duration_ms,
        }),
        playing: snapshot.playing,
        position_ms: snapshot.position_ms.min(u32::MAX as u64) as u32,
        updated_at: snapshot.updated_at,
    }
}

fn to_members(members: Vec<proto::Member>) -> Vec<RoomMemberDto> {
    members
        .into_iter()
        .map(|member| RoomMemberDto {
            id: member.id.to_string(),
            name: member.name,
            is_host: member.is_host,
            avatar_url: member.avatar_id.as_deref().map(avatar_url),
        })
        .collect()
}

/// Yandex serves every account avatar from this one host, so the room only
/// carries the id and each client rebuilds the URL locally.
fn avatar_url(avatar_id: &str) -> String {
    format!("https://avatars.mds.yandex.net/get-yapic/{avatar_id}/islands-200")
}

/// Pulls the id out of the account avatar URL. A real id has two segments
/// (`12345/avatar-PLACEHOLDER-1`), so the whole path before the size
/// suffix is the id. Anything unexpected yields `None`, so a malformed URL
/// simply means "no avatar" rather than a half-parsed one.
fn avatar_id_from_url(url: &str) -> Option<&str> {
    let rest = url.strip_prefix("https://avatars.mds.yandex.net/get-yapic/")?;
    let id = rest.strip_suffix("/islands-200")?;
    let valid = !id.is_empty()
        && id.len() <= 96
        && id.split('/').all(|segment| {
            !segment.is_empty()
                && segment.len() <= 64
                && segment
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        });
    valid.then_some(id)
}

/// The room's shared queue as the host sees it right now. Capped like the
/// server so the published frame and the stored one cannot drift.
/// Titles are clipped here too: the room row is one ellipsised line, and the
/// server rejects oversized frames. The caps are in UTF-8 bytes, not chars:
/// a 64-char CJK title is 192 bytes and pushed a 26-row window over the
/// server's 16 KiB inbound cap.
const QUEUE_TEXT_BYTES: usize = 64;
/// The server clips ids to this length; clipping differently here would let a
/// listener's edit name an id the host cannot match.
const QUEUE_ID_BYTES: usize = 32;
/// Same for a cover URL: the server stores at most this many bytes, so clipping
/// differently here would make the stored queue differ from the published one
/// and the host would republish on every tick.
const QUEUE_COVER_BYTES: usize = 160;

/// Cuts at `max` bytes without splitting a character, after dropping the
/// characters the server strips. Clipping the same way on both sides is what
/// makes the host's frame equal the server's stored copy.
fn take_bytes(text: &str, max: usize) -> String {
    let filtered: String = text
        .chars()
        .filter(|c| {
            !c.is_control()
                && !matches!(
                    c,
                    '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'
                )
        })
        .collect();
    let mut end = filtered.len().min(max);
    while !filtered.is_char_boundary(end) {
        end -= 1;
    }
    filtered[..end].to_string()
}

fn clip(text: &str) -> String {
    take_bytes(text, QUEUE_TEXT_BYTES)
}

fn clip_id(text: &str) -> String {
    take_bytes(text, QUEUE_ID_BYTES)
}

/// The shared queue as it goes on the wire: a window around the current track.
/// The host's own queue is local and unlimited, so this only bounds the frame
/// — a 100-track playlist would otherwise be an 18 KB message per change, and
/// the server caps inbound frames.
fn queue_state(
    signals: &crate::audio::signals::AudioSignals,
    open_edit: bool,
) -> proto::QueueState {
    let index = signals.queue_index.get();
    signals.queue.with(|queue| {
        let start = index.saturating_sub(QUEUE_BEHIND);
        let end = (index + QUEUE_AHEAD + 1).min(queue.len());
        proto::QueueState {
            items: queue
                .iter()
                .skip(start)
                .take(end - start)
                .map(|track| proto::QueueItem {
                    // Clipped exactly like the server clips it, otherwise the
                    // stored queue and the published one differ on every tick
                    // and the host republishes forever.
                    track_id: clip_id(&track.id),
                    title: clip(track.title.as_deref().unwrap_or_default()),
                    artists: clip(
                        &track
                            .artists
                            .iter()
                            .filter_map(|artist| artist.name.clone())
                            .collect::<Vec<_>>()
                            .join(", "),
                    ),
                    duration_ms: track.duration.map_or(0, |d| d.as_millis() as u32),
                    // Resolved from the host's own metadata, so a listener
                    // shows the real art even when the track is unavailable in
                    // its own account.
                    // A cover over the cap is dropped, not clipped: a cut-off
                    // URL is guaranteed to 404 and would show an error icon.
                    cover: crate::api::models::cover_ref(
                        track,
                        crate::api::models::COVER_SIZE_MEDIUM,
                    )
                    .filter(|url| url.len() <= QUEUE_COVER_BYTES)
                    .unwrap_or_default(),
                })
                .collect(),
            index: (index - start) as u32,
            start: start as u32,
            total: queue.len() as u32,
            open_edit,
        }
    })
}

fn to_queue(queue: proto::QueueState) -> RoomQueueDto {
    RoomQueueDto {
        items: queue
            .items
            .into_iter()
            .map(|item| RoomQueueItemDto {
                track_id: item.track_id,
                title: item.title,
                artists: item.artists,
                duration_ms: item.duration_ms,
                cover_url: (!item.cover.is_empty()).then_some(item.cover),
            })
            .collect(),
        index: queue.index,
        start: queue.start,
        total: queue.total,
        open_edit: queue.open_edit,
    }
}

/// Hands the published window to the local player.
///
/// A listener used to load exactly one track, which cost every player feature
/// that looks at the queue: gapless, crossfade, the cover carousel and the
/// "N more" counter. The window is already on the wire, so the queue is real
/// here and those features work the same as outside a room.
async fn publish_window_to_player(ctx: &AppContext, queue: &proto::QueueState) {
    let tracks = room_tracks(queue);
    if tracks.is_empty() {
        return;
    }
    let _ = ctx
        .audio
        .tx
        .send(AudioMessage::RoomQueue(tracks, queue.index as usize))
        .await;
}

/// The room window as playable tracks. A queue row carries only what a row
/// needs, which is also the minimum a player accepts: ids, title, artists,
/// duration and cover.
fn room_tracks(queue: &proto::QueueState) -> im::Vector<crate::api::models::Track> {
    queue.items.iter().filter_map(track_from_item).collect()
}

fn track_from_item(item: &proto::QueueItem) -> Option<crate::api::models::Track> {
    // Deserialising keeps this in step with the model: a field rename breaks
    // here (as a missing track) instead of silently playing a blank row.
    serde_json::from_value(serde_json::json!({
        "id": item.track_id,
        "realId": item.track_id,
        "title": item.title,
        "artists": [{ "name": item.artists }],
        "durationMs": item.duration_ms,
        "coverUri": item.cover,
    }))
    .ok()
}

fn to_op_dto(op: proto::QueueOp) -> RoomQueueOpDto {
    match op {
        proto::QueueOp::Add { item } => RoomQueueOpDto::Add(RoomQueueItemDto {
            track_id: item.track_id,
            title: item.title,
            artists: item.artists,
            duration_ms: item.duration_ms,
            cover_url: (!item.cover.is_empty()).then_some(item.cover),
        }),
        proto::QueueOp::Remove { track_id } => RoomQueueOpDto::Remove(track_id),
        proto::QueueOp::Move { track_id, to } => RoomQueueOpDto::Move(track_id, to),
    }
}

/// Applies an approved edit to the host's own player. The host stays the only
/// writer of its queue; everyone else learns about it from the next publish.
/// Returns false when the edit could not be applied, so the requester is told
/// the truth instead of "applied" on a queue that did not change.
async fn apply_queue_op(ctx: &AppContext, op: &proto::QueueOp) -> bool {
    let signals = &ctx.audio.signals;
    match op {
        proto::QueueOp::Add { item } => {
            match ctx.core.api.fetch_tracks(vec![item.track_id.clone()]).await {
                Ok(mut tracks) if !tracks.is_empty() => {
                    let Some(track) = tracks.pop() else {
                        return false;
                    };
                    ctx.audio
                        .tx
                        .send(AudioMessage::QueueTrack(track))
                        .await
                        .is_ok()
                }
                _ => false,
            }
        }
        proto::QueueOp::Remove { track_id } => {
            // Ids travel clipped (see `clip_id`), so match on the same form
            // instead of the host's full id.
            let index = signals.queue.with(|queue| {
                queue
                    .iter()
                    .position(|track| &clip_id(&track.id) == track_id)
            });
            match index {
                Some(index) => ctx
                    .audio
                    .tx
                    .send(AudioMessage::RemoveFromQueue(index))
                    .await
                    .is_ok(),
                None => false,
            }
        }
        proto::QueueOp::Move { track_id, to } => {
            let from = signals.queue.with(|queue| {
                queue
                    .iter()
                    .position(|track| &clip_id(&track.id) == track_id)
            });
            match from {
                Some(from) => {
                    let len = signals.queue_length.get();
                    let to = (*to as usize).min(len.saturating_sub(1));
                    ctx.audio
                        .tx
                        .send(AudioMessage::ReorderQueue(from, to))
                        .await
                        .is_ok()
                }
                None => false,
            }
        }
    }
}

fn to_latency(entries: Vec<proto::Latency>) -> Vec<RoomLatencyDto> {
    entries
        .into_iter()
        .map(|entry| RoomLatencyDto {
            id: entry.id.to_string(),
            ping_ms: entry.ms,
        })
        .collect()
}

fn expected(snapshot: &proto::Snapshot, clock: &proto::Clock) -> u64 {
    clock
        .now_ms()
        .map_or(snapshot.position_ms, |now| proto::projected(snapshot, now))
}

struct Published {
    track_id: String,
    title: String,
    artists: String,
    playing: bool,
    position_ms: u64,
    fade_ms: u32,
    repeat_single: bool,
    at: Instant,
}

/// What to send: the host reports a track/play change, or a playhead that
/// moved by more than a second from where the room expects it (a seek).
fn next_publish(
    signals: &crate::audio::signals::AudioSignals,
    published: &mut Option<Published>,
) -> Option<proto::TrackState> {
    let Some(track_id) = signals.current_track_id.get() else {
        // A stop must reach the room, or listeners keep playing the last
        // track to its projected end. Publish it once, like any transition;
        // a fresh connection also publishes it so a reconnect cannot leave a
        // stale playing snapshot behind.
        if published
            .as_ref()
            .is_some_and(|last| last.track_id.is_empty())
        {
            return None;
        }
        *published = Some(Published {
            track_id: String::new(),
            title: String::new(),
            artists: String::new(),
            playing: false,
            position_ms: 0,
            fade_ms: 0,
            repeat_single: false,
            at: Instant::now(),
        });
        return Some(proto::TrackState {
            track_id: String::new(),
            title: String::new(),
            artists: String::new(),
            duration_ms: 0,
            playing: false,
            position_ms: 0,
            fade_ms: 0,
            repeat_single: false,
        });
    };
    let title = signals.title.get().unwrap_or_default();
    let artists = signals.artists.get().unwrap_or_default();
    let playing = signals.is_playing.get();
    let position_ms = signals.position_ms.get();
    // The room transitions the way its host does: a listener applies the same
    // overlap, so both sides stay on one timeline.
    let fade_ms = signals.crossfade_ms.get();
    let repeat_single = matches!(
        signals.repeat_mode.get(),
        crate::audio::enums::RepeatMode::Single
    );

    if let Some(last) = published {
        let projected = if last.playing {
            last.position_ms + last.at.elapsed().as_millis() as u64
        } else {
            last.position_ms
        };
        // Title and artists are compared too: metadata for the same id can
        // arrive after the first publish, and the room would keep showing the
        // old row for the whole track otherwise.
        let unchanged = last.track_id == track_id
            && last.title == title
            && last.artists == artists
            && last.playing == playing
            && last.fade_ms == fade_ms
            && last.repeat_single == repeat_single
            && position_ms.abs_diff(projected) < HOST_POSITION_EPSILON_MS;
        if unchanged {
            return None;
        }
    }

    let state = proto::TrackState {
        track_id: track_id.clone(),
        title: title.clone(),
        artists: artists.clone(),
        duration_ms: signals.duration_ms.get().min(u32::MAX as u64) as u32,
        playing,
        position_ms,
        fade_ms,
        repeat_single,
    };
    *published = Some(Published {
        track_id,
        title,
        artists,
        playing,
        position_ms,
        fade_ms,
        repeat_single,
        at: Instant::now(),
    });
    Some(state)
}

#[derive(Default)]
struct Follower {
    /// Track id handed to the audio actor whose load has not landed in
    /// `current_track_id` yet. Stops the 1 s tick from reloading the same
    /// track while the fetch is still in flight.
    pending: Option<(String, Instant)>,
    loaded_at: Option<Instant>,
    last_correction: Option<Instant>,
    last_fetch_fail: Option<Instant>,
    warned_track: Option<String>,
    last_drift: Option<i64>,
    /// Interruption generation under which this device was seen paused, so a
    /// later play can be attributed to the listener. See [`follow_resumed`].
    paused_gen: Option<u64>,
    /// The local current track id as of the previous tick, and the id it
    /// replaced, so a local advance can be told from a host-side change.
    seen_id: Option<String>,
    left_id: Option<String>,
    left_at: Option<Instant>,
}

/// Pulls this device onto the room: loads the host's track when they differ,
/// mirrors play/pause, then corrects the playhead. Runs on every room update
/// and once a second, so a local pause or seek cannot survive — except during
/// a system audio interruption, when [`set_follow_paused`] holds it back.
async fn sync_to_room(
    ctx: &AppContext,
    follower: &mut Follower,
    snapshot: &proto::Snapshot,
    clock: &proto::Clock,
    loads: &mpsc::UnboundedSender<Loaded>,
) {
    let signals = &ctx.audio.signals;

    if FOLLOW_PAUSED.load(Ordering::SeqCst) {
        let generation = FOLLOW_GEN.load(Ordering::SeqCst);
        let playing = signals.is_playing.get();
        if !playing {
            follower.paused_gen = Some(generation);
            return;
        }
        if !follow_resumed(playing, follower.paused_gen, generation) {
            return;
        }
        // Playing again while following is suspended: the listener pressed
        // play on a media key or in the tray. Rejoin instead of staying frozen
        // until the next join.
        set_follow_paused(false);
    }
    follower.paused_gen = None;

    // Track the row this device moved off on its own, so the follower can
    // ignore the host's not-yet-updated snapshot naming that same row. Skipped
    // while a load settles: the audio thread applies `RoomLoad` a moment after
    // it is sent, and that id change is not an advance.
    let settling = follower
        .loaded_at
        .is_some_and(|at| at.elapsed() < TRACK_SETTLE);
    if !settling {
        let local_id = signals.current_track_id.get();
        if follower.seen_id != local_id {
            follower.left_id = follower.seen_id.take();
            follower.left_at = Some(Instant::now());
            follower.seen_id = local_id;
        }
    }

    let timers = Timers {
        settling,
        behind_snapshot: follower.left_id.as_deref() == Some(snapshot.track_id.as_str())
            && follower
                .left_at
                .is_some_and(|at| at.elapsed() < LOCAL_ADVANCE_GRACE),
        fetch_blocked: follower
            .pending
            .as_ref()
            .is_some_and(|(id, at)| id == &snapshot.track_id && at.elapsed() < FETCH_RETRY)
            || follower
                .last_fetch_fail
                .is_some_and(|at| at.elapsed() < FETCH_RETRY),
        cooldown_over: follower
            .last_correction
            .is_none_or(|at| at.elapsed() >= RESYNC_COOLDOWN),
    };
    let expected_position = expected(snapshot, clock);

    match decide(snapshot, expected_position, signals, &timers) {
        Action::Wait => {}
        Action::Idle { drift } => {
            follower.pending = None;
            if let Some(signed) = drift
                && follower
                    .last_drift
                    .is_none_or(|last| (signed - last).abs() >= DRIFT_REPORT_MS)
            {
                follower.last_drift = Some(signed);
                emit(RoomEvent::Drift(signed));
            }
        }
        Action::Stop => {
            follower.pending = None;
            follower.loaded_at = None;
            follower.last_correction = None;
            follower.last_fetch_fail = None;
            follower.warned_track = None;
            follower.left_id = None;
            follower.left_at = None;
            if signals.current_track_id.get().is_some() {
                let _ = ctx.audio.tx.send(AudioMessage::Stop).await;
            }
        }
        Action::Load => {
            // The fetch is a network round trip with no timeout of its own.
            // Awaiting it here would stop this task from reading frames, and a
            // client that ignores its outbox for a few seconds is disconnected
            // by the server. Fetch in the background; the result comes back on
            // the loop to be applied.
            follower.pending = Some((snapshot.track_id.clone(), Instant::now()));
            let ctx = (*ctx).clone();
            let snapshot = snapshot.clone();
            let clock = clock.clone();
            let loads = loads.clone();
            tokio::spawn(async move {
                let track_id = snapshot.track_id.clone();
                let message = match ctx.core.api.fetch_tracks(vec![track_id.clone()]).await {
                    Ok(mut tracks) if !tracks.is_empty() => {
                        // An interruption may have started while the fetch was
                        // in flight; do not load the track into a paused
                        // session.
                        if FOLLOW_PAUSED.load(Ordering::SeqCst) {
                            Loaded::Failed {
                                track_id,
                                unavailable: false,
                            }
                        } else {
                            Loaded::Arrived {
                                // Fresh at dispatch time: the fetch took a
                                // moment while the room kept playing.
                                position_ms: expected(&snapshot, &clock),
                                playing: snapshot.playing,
                                track_id,
                                track: Box::new(tracks.remove(0)),
                            }
                        }
                    }
                    _ => Loaded::Failed {
                        track_id,
                        unavailable: true,
                    },
                };
                let _ = loads.send(message);
            });
        }
        Action::Pause => {
            follower.pending = None;
            let _ = ctx.audio.tx.send(AudioMessage::Pause).await;
            follower.last_correction = Some(Instant::now());
        }
        Action::Resume { seek_ms } => {
            follower.pending = None;
            if let Some(position) = seek_ms {
                let _ = ctx
                    .audio
                    .tx
                    .send(AudioMessage::Seek(
                        Duration::from_millis(position),
                        Some(snapshot.track_id.clone()),
                    ))
                    .await;
            }
            let _ = ctx.audio.tx.send(AudioMessage::Resume).await;
            follower.last_correction = Some(Instant::now());
        }
        Action::Seek { position_ms } => {
            follower.pending = None;
            let _ = ctx
                .audio
                .tx
                .send(AudioMessage::Seek(
                    Duration::from_millis(position_ms),
                    Some(snapshot.track_id.clone()),
                ))
                .await;
            follower.last_correction = Some(Instant::now());
        }
    }
}

/// Time-based gates taken from the follower's own timestamps.
struct Timers {
    /// The track was just handed to the actor; let it settle before judging
    /// play state or drift.
    settling: bool,
    /// A fetch for the room's track is in flight or failed recently.
    fetch_blocked: bool,
    /// The snapshot still names the row this device just left on its own: the
    /// host has not published the advance yet, so a load would replay it.
    behind_snapshot: bool,
    /// The anti-flicker cooldown after the last correction has elapsed.
    cooldown_over: bool,
}

/// What one tick of following should do.
#[derive(Debug, PartialEq)]
enum Action {
    /// Nothing to change. `drift` is this device's signed lag for the UI; it
    /// is absent while a track loads and cannot be compared.
    Idle {
        drift: Option<i64>,
    },
    /// A fetch for the room's track is already running or just failed; reload
    /// now would only repeat it.
    Wait,
    Stop,
    Load,
    Pause,
    /// Room is playing while this device is not. Seek first when the spot is
    /// more than [`DRIFT_THRESHOLD_MS`] off, then resume.
    Resume {
        seek_ms: Option<u64>,
    },
    /// Same play state but the playhead drifted too far.
    Seek {
        position_ms: u64,
    },
}

/// Decides one tick of room following without touching the player. `expected`
/// is the room's projected position at the moment of the call.
fn decide(
    snapshot: &proto::Snapshot,
    expected: u64,
    signals: &crate::audio::signals::AudioSignals,
    timers: &Timers,
) -> Action {
    // An empty track means the host stopped. Without this the last track
    // would keep playing to its projected end.
    if snapshot.track_id.is_empty() {
        return Action::Stop;
    }

    let local_id = signals.current_track_id.get();
    if local_id.as_deref() != Some(snapshot.track_id.as_str()) {
        if timers.fetch_blocked || timers.behind_snapshot {
            return Action::Wait;
        }
        return Action::Load;
    }

    // A track still loading has a stale position and play flag; judging it
    // would seek or pause mid-load.
    if signals.is_buffering.get() || timers.settling {
        return Action::Idle { drift: None };
    }

    // Same track, room playing, but this device is stopped at the very start:
    // a room-driven load whose stream never opened (auth, 403, no network).
    // `current_track_id` already matches, so without this the follower would
    // only ever send Resume into an empty engine — audio silent, progress
    // frozen, and the room looking dead until the session is rejoined.
    if snapshot.playing && signals.is_stopped.get() && signals.position_ms.get() == 0 {
        if timers.fetch_blocked {
            return Action::Wait;
        }
        return Action::Load;
    }

    let playing = signals.is_playing.get();
    if snapshot.playing != playing {
        if !snapshot.playing {
            return Action::Pause;
        }
        // Seeking here bypasses the cooldown on purpose: a resume would
        // otherwise start from the spot the device was paused at.
        let seek_ms =
            (expected.abs_diff(signals.position_ms.get()) > DRIFT_THRESHOLD_MS).then_some(expected);
        return Action::Resume { seek_ms };
    }

    let signed = expected as i64 - signals.position_ms.get() as i64;
    if signed.unsigned_abs() > DRIFT_THRESHOLD_MS && timers.cooldown_over {
        return Action::Seek {
            position_ms: expected,
        };
    }
    Action::Idle {
        drift: Some(signed),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::signals::AudioSignals;

    #[test]
    fn avatar_urls_round_trip_through_the_id() {
        let url = avatar_url("4f0f2a1b-9c3d");
        assert_eq!(
            url,
            "https://avatars.mds.yandex.net/get-yapic/4f0f2a1b-9c3d/islands-200"
        );
        assert_eq!(avatar_id_from_url(&url), Some("4f0f2a1b-9c3d"));

        // Real accounts use a two-segment id; truncating it at the first slash
        // produces a URL Yandex rejects, so the room showed no avatar.
        let id = "12345/avatar-PLACEHOLDER-1";
        let url = avatar_url(id);
        assert_eq!(
            url,
            "https://avatars.mds.yandex.net/get-yapic/12345/avatar-PLACEHOLDER-1/islands-200"
        );
        assert_eq!(avatar_id_from_url(&url), Some(id));

        // Other hosts and shapes are refused instead of half-parsed.
        assert_eq!(avatar_id_from_url("https://evil.example/a.png"), None);
        assert_eq!(
            avatar_id_from_url("https://avatars.mds.yandex.net/get-yapic/"),
            None
        );
        assert_eq!(
            avatar_id_from_url("https://avatars.mds.yandex.net/get-yapic/12345/x"),
            None
        );
        assert_eq!(
            avatar_id_from_url("https://avatars.mds.yandex.net/get-yapic/../x/islands-200"),
            None
        );
        assert_eq!(
            avatar_id_from_url("https://avatars.yandex.net/a/600x600/x"),
            None
        );
    }

    #[test]
    fn published_state_ignores_plain_playback_progress() {
        let signals = AudioSignals::new();
        signals.set_current_track(Some(crate::util::track::test_track("7")));
        signals.set_playing(true);
        signals.update_progress(10_000, 200_000);

        let mut published = None;
        assert!(next_publish(&signals, &mut published).is_some());
        assert!(next_publish(&signals, &mut published).is_none());

        // A real seek changes the playhead by far more than the threshold.
        signals.update_progress(80_000, 200_000);
        let seek = next_publish(&signals, &mut published).expect("seek publishes");
        assert_eq!(seek.position_ms, 80_000);
        assert_eq!(seek.track_id, "7");
    }

    #[test]
    fn a_version_refusal_ends_the_session() {
        // Retrying cannot help: the server will answer the same way until the
        // app or server is updated, so the client must stop instead of looping.
        assert!(is_terminal_error("client_too_old"));
        assert!(is_terminal_error("client_too_new"));
        // Everything else is worth a reconnect.
        assert!(!is_terminal_error("server_busy"));
        assert!(!is_terminal_error("room_full"));
        assert!(!is_terminal_error("not_found"));
    }

    #[test]
    fn a_fresh_host_without_a_track_publishes_a_stop_once() {
        let signals = AudioSignals::new();
        let mut published = None;
        let stopped = next_publish(&signals, &mut published).expect("stop must publish");
        assert!(stopped.track_id.is_empty());
        assert!(next_publish(&signals, &mut published).is_none());
    }

    #[test]
    fn a_stop_is_published_once() {
        let signals = AudioSignals::new();
        signals.set_current_track(Some(crate::util::track::test_track("7")));
        signals.set_playing(true);
        signals.update_progress(10_000, 200_000);

        let mut published = None;
        assert!(next_publish(&signals, &mut published).is_some());

        signals.set_current_track(None);
        signals.set_playing(false);
        let stopped = next_publish(&signals, &mut published).expect("stop must publish");
        assert!(stopped.track_id.is_empty());
        assert!(!stopped.playing);
        assert_eq!(stopped.position_ms, 0);
        assert!(next_publish(&signals, &mut published).is_none());
    }

    #[test]
    fn the_published_queue_is_a_window_around_the_current_track() {
        let signals = AudioSignals::new();
        let queue = (0..100)
            .map(|i| crate::util::track::test_track(&i.to_string()))
            .collect::<im::Vector<_>>();
        signals.set_queue(queue, 50);

        let state = queue_state(&signals, false);
        // 5 back, the current one, 20 ahead.
        assert_eq!(state.items.len(), 26);
        assert_eq!(state.start, 45);
        assert_eq!(state.index, 5);
        assert_eq!(state.total, 100);
        assert_eq!(state.items[0].track_id, "45");
        assert_eq!(state.items[25].track_id, "70");

        // Near the start the window cannot reach back, so the offset is 0.
        signals.set_queue(
            (0..100)
                .map(|i| crate::util::track::test_track(&i.to_string()))
                .collect(),
            2,
        );
        let state = queue_state(&signals, false);
        assert_eq!(state.start, 0);
        assert_eq!(state.index, 2);
        assert_eq!(state.items.len(), 23);

        // Near the end it cannot reach forward.
        signals.set_queue(
            (0..100)
                .map(|i| crate::util::track::test_track(&i.to_string()))
                .collect(),
            99,
        );
        let state = queue_state(&signals, false);
        assert_eq!(state.start, 94);
        assert_eq!(state.index, 5);
        assert_eq!(state.items.len(), 6);
        assert_eq!(state.total, 100);

        // Absolute positions must be recoverable, which is what a move carries.
        assert_eq!(state.start as usize + state.index as usize, 99);
    }

    #[test]
    fn the_published_queue_frame_stays_under_the_server_inbound_cap() {
        // The host is the side that *sends* this frame, so this is where the
        // 16 KiB inbound limit has to hold. Worst case: every field at its
        // byte cap, text JSON escapes to two bytes per char, and a full cover.
        let escaped = "\"".repeat(200);
        let track: crate::api::models::Track = serde_json::from_value(serde_json::json!({
            "id": escaped,
            "realId": escaped,
            "title": escaped,
            "artists": [{ "name": escaped }],
            "durationMs": 214_000,
            // A cover exactly at the cap: the largest one the wire can carry.
            "coverUri": format!(
                "avatars.yandex.net/{}",
                "x".repeat(160 - "https://avatars.yandex.net/".len())
            ),
        }))
        .expect("track");
        let signals = AudioSignals::new();
        signals.set_queue((0..26).map(|_| track.clone()).collect::<im::Vector<_>>(), 0);

        let queue = queue_state(&signals, false);
        // The row really is full: nothing was dropped, so the frame is the worst.
        assert_eq!(queue.items[0].title.len(), 64);
        assert_eq!(queue.items[0].track_id.len(), 32);
        assert_eq!(queue.items[0].cover.len(), 160);
        let frame = serde_json::to_string(&proto::ClientMsg::Queue { queue }).expect("json");
        assert!(
            frame.len() < 16 * 1024,
            "queue frame is {} B, over the 16 KiB inbound cap",
            frame.len()
        );
    }

    #[test]
    fn a_queue_row_carries_its_cover_and_an_empty_one_stays_placeholder() {
        // The cover travels in the frame, so a listener draws the host's art
        // even for a track its own account cannot resolve — no lookup, no
        // delay, no placeholder flash.
        let queue = to_queue(proto::QueueState {
            items: vec![
                proto::QueueItem {
                    track_id: "1:42".into(),
                    cover: "https://avatars.yandex.net/get-music-content/1/a/600x600".into(),
                    ..proto::QueueItem::default()
                },
                proto::QueueItem {
                    track_id: "2".into(),
                    ..proto::QueueItem::default()
                },
            ],
            index: 0,
            start: 0,
            total: 2,
            open_edit: false,
        });

        assert_eq!(
            queue.items[0].cover_url.as_deref(),
            Some("https://avatars.yandex.net/get-music-content/1/a/600x600")
        );
        // The server strips a cover it does not trust; that must land as
        // placeholder art rather than an empty string the UI tries to load.
        assert_eq!(queue.items[1].cover_url, None);
    }

    #[test]
    fn a_stale_resume_before_the_pause_lands_does_not_rejoin() {
        // The pause command has not reached the player yet.
        assert!(!follow_resumed(true, None, 1));
        // Playing under a different interruption says nothing about this one.
        assert!(!follow_resumed(true, Some(0), 1));
        // Paused under this interruption, then playing: the listener acted.
        assert!(follow_resumed(true, Some(1), 1));
        // Still paused: nothing to rejoin.
        assert!(!follow_resumed(false, Some(1), 1));
    }

    #[test]
    fn an_empty_track_is_not_exposed_as_a_track() {
        let mut snapshot = proto::Snapshot {
            track_id: String::new(),
            title: String::new(),
            artists: String::new(),
            duration_ms: 0,
            playing: false,
            position_ms: 0,
            updated_at: 123,
            fade_ms: 0,
            repeat_single: false,
        };
        assert!(to_snapshot(&snapshot).track.is_none());

        snapshot.track_id = "7".into();
        assert!(to_snapshot(&snapshot).track.is_some());
    }

    fn room_state(track_id: &str, playing: bool, position_ms: u64) -> proto::Snapshot {
        proto::Snapshot {
            track_id: track_id.into(),
            title: "Song".into(),
            artists: "Artist".into(),
            duration_ms: 200_000,
            playing,
            position_ms,
            updated_at: 0,
            fade_ms: 0,
            repeat_single: false,
        }
    }

    fn local(track_id: Option<&str>, playing: bool, position_ms: u64) -> AudioSignals {
        let signals = AudioSignals::new();
        signals.set_current_track(track_id.map(crate::util::track::test_track));
        signals.set_playing(playing);
        signals.update_progress(position_ms, 200_000);
        signals
    }

    fn timers() -> Timers {
        Timers {
            settling: false,
            behind_snapshot: false,
            fetch_blocked: false,
            cooldown_over: true,
        }
    }

    #[test]
    fn a_stopped_room_stops_this_device() {
        let signals = local(Some("7"), true, 30_000);
        assert_eq!(
            decide(&room_state("", false, 0), 0, &signals, &timers()),
            Action::Stop
        );
    }

    /// A listener's device as the follower sees it: the real `decide` drives
    /// this model, so a whole session runs in virtual time.
    ///
    /// `open_after` is how long its stream takes to open; `fail_track` names a
    /// track whose stream refuses to start, which is the case that used to
    /// leave a listener stuck until it rejoined the room.
    struct Device {
        signals: AudioSignals,
        open_after: u64,
        /// The one track whose load fails, consumed by the failure.
        fail_track: Option<&'static str>,
        /// Half-open load: the engine is not playing yet.
        opening: Option<u64>,
        fails_on_open: bool,
        /// Whether the engine actually has a stream. A `Resume` into an empty
        /// engine does nothing, which is exactly the failure being modelled.
        engine_ready: bool,
        /// When the last load failed, for the retry gate.
        failed_at: Option<u64>,
        /// Loads requested, so a test can assert a retry really happened.
        loads: u32,
        /// Whether the room wants playback right now.
        room_playing: bool,
    }

    impl Device {
        fn new(open_after: u64, fail_track: Option<&'static str>) -> Self {
            Self {
                signals: AudioSignals::new(),
                open_after,
                fail_track,
                opening: None,
                fails_on_open: false,
                engine_ready: false,
                failed_at: None,
                loads: 0,
                room_playing: false,
            }
        }

        fn load(&mut self, track_id: &str, now: u64) {
            self.loads += 1;
            self.engine_ready = false;
            self.signals
                .set_current_track(Some(crate::util::track::test_track(track_id)));
            self.signals.update_progress(0, 200_000);
            self.signals.set_playing(false);
            self.signals.set_buffering(true);
            self.opening = Some(now + self.open_after);
            self.fails_on_open = self.fail_track == Some(track_id);
            if self.fails_on_open {
                self.fail_track = None;
            }
        }

        /// The stream opens (or fails) and the playhead advances.
        fn tick(&mut self, now: u64, step: u64) {
            if let Some(at) = self.opening
                && now >= at
            {
                self.opening = None;
                self.signals.set_buffering(false);
                if self.fails_on_open {
                    // Same signals the controller leaves behind: the id is
                    // already the new track, the engine is empty.
                    self.engine_ready = false;
                    self.signals.is_stopped.set(true);
                    self.signals.set_playing(false);
                    self.signals.update_progress(0, 200_000);
                    self.failed_at = Some(now);
                } else {
                    self.engine_ready = true;
                    self.signals.is_stopped.set(false);
                    self.signals.set_playing(self.room_playing);
                    self.failed_at = None;
                }
            }
            if self.engine_ready
                && self.signals.is_playing.get()
                && !self.signals.is_buffering.get()
            {
                let position = self.signals.position_ms.get() + step;
                self.signals
                    .update_progress(position, self.signals.duration_ms.get());
            }
        }

        fn timers(&self, now: u64) -> Timers {
            Timers {
                settling: self.opening.is_some(),
                behind_snapshot: false,
                fetch_blocked: self
                    .failed_at
                    .is_some_and(|at| now < at + FETCH_RETRY.as_millis() as u64),
                cooldown_over: true,
            }
        }

        fn apply(&mut self, action: Action, now: u64, room_track: &str) {
            match action {
                Action::Load => self.load(room_track, now),
                Action::Seek { position_ms } => {
                    self.signals.update_progress(position_ms, 200_000);
                }
                Action::Resume { seek_ms } => {
                    // An empty engine ignores the resume: this is why a track
                    // whose stream died looks "synced" but silent.
                    if !self.engine_ready {
                        return;
                    }
                    if let Some(position) = seek_ms {
                        self.signals.update_progress(position, 200_000);
                    }
                    self.signals.is_stopped.set(false);
                    self.signals.set_playing(true);
                }
                Action::Pause => self.signals.set_playing(false),
                Action::Stop => {
                    self.signals.set_current_track(None);
                    self.signals.set_playing(false);
                }
                Action::Idle { .. } | Action::Wait => {}
            }
        }
    }

    /// The room's position at `now`, projected from its last snapshot.
    fn projected_at(snapshot: &proto::Snapshot, now: u64) -> u64 {
        if snapshot.playing {
            let elapsed = (now as i64 - snapshot.updated_at).max(0) as u64;
            snapshot.position_ms + elapsed
        } else {
            snapshot.position_ms
        }
    }

    fn host_at(track_id: &str, position_ms: u64, updated_at: i64) -> proto::Snapshot {
        proto::Snapshot {
            track_id: track_id.into(),
            title: format!("Трек {track_id}"),
            artists: "Исполнитель".into(),
            duration_ms: 200_000,
            playing: true,
            position_ms,
            updated_at,
            fade_ms: 0,
            repeat_single: false,
        }
    }

    /// Three listeners with different networks follow a host across three
    /// tracks. One of them cannot open its stream on the second track — the
    /// failure that used to freeze a listener until it rejoined the room.
    #[test]
    fn three_listeners_converge_after_a_skipped_track() {
        let host = [
            host_at("a", 0, 0),
            host_at("b", 0, 12_000),
            host_at("c", 0, 24_000),
        ];
        // Fast, slow, and one whose stream dies on the second track.
        let mut devices = [
            Device::new(150, None),
            Device::new(900, None),
            Device::new(150, Some("b")),
        ];
        let step = 50u64;
        // Sampled mid-track: the point of the test is that a listener is in
        // sync *during* a track, not only by the time the next one starts.
        let mut mid_track = Vec::new();

        for now in (0..40_000).step_by(step as usize) {
            let index = match now {
                0..12_000 => 0,
                12_000..24_000 => 1,
                _ => 2,
            };
            let snapshot = &host[index];
            let expected = projected_at(snapshot, now);
            for device in &mut devices {
                device.room_playing = snapshot.playing;
                // The device learns of a new track the way the follower does:
                // the snapshot reaches it, then a tick decides what to do.
                let action = decide(snapshot, expected, &device.signals, &device.timers(now));
                device.apply(action, now, &snapshot.track_id);
                device.tick(now, step);
            }
            if now == 20_000 {
                for (index, device) in devices.iter().enumerate() {
                    mid_track.push((
                        index,
                        device.signals.current_track_id.get(),
                        device.signals.is_playing.get(),
                    ));
                }
            }
        }

        for (index, track, playing) in mid_track {
            assert_eq!(track.as_deref(), Some("b"), "listener {index} is on `b`");
            assert!(playing, "listener {index} is playing `b`, not frozen");
        }

        for (index, device) in devices.iter().enumerate() {
            assert_eq!(
                device.signals.current_track_id.get().as_deref(),
                Some("c"),
                "listener {index} is on the host's track"
            );
            assert!(
                device.signals.is_playing.get(),
                "listener {index} is playing"
            );
            let drift = device
                .signals
                .position_ms
                .get()
                .abs_diff(projected_at(&host[2], 40_000));
            assert!(
                drift <= DRIFT_THRESHOLD_MS,
                "listener {index} drifted {drift} ms"
            );
        }
        // The broken one really did load twice, i.e. it recovered rather than
        // having never noticed the track.
        assert!(
            devices[2].loads >= devices[1].loads,
            "the failed stream was retried"
        );
    }

    /// A listener whose stream dies on the current track is reloaded instead
    /// of sitting silent with a correct track id — the reported "one track
    /// plays, then nothing updates".
    #[test]
    fn a_dead_stream_on_the_current_track_does_not_freeze_the_listener() {
        let snapshot = host_at("b", 5_000, 0);
        let mut device = Device::new(150, Some("b"));
        device.room_playing = true;
        device.load("b", 0);
        device.tick(1_000, 0); // stream fails: id is right, engine is empty

        // First tick inside the retry window: wait, do not hammer the API.
        let action = decide(&snapshot, 5_000, &device.signals, &device.timers(1_000));
        assert_eq!(action, Action::Wait);

        // Past the window it reloads, and then plays in sync.
        let now = 1_000 + FETCH_RETRY.as_millis() as u64 + 1;
        let action = decide(&snapshot, 6_000, &device.signals, &device.timers(now));
        assert_eq!(action, Action::Load);
        device.apply(action, now, "b");
        device.tick(now + 500, 0);
        assert!(device.signals.is_playing.get());
        assert!(!device.signals.is_stopped.get());
    }

    #[test]
    fn a_queue_row_becomes_a_playable_track() {
        // The window is the listener's real queue, so every row has to survive
        // the trip into the player model: a dropped field would silently give
        // the listener a blank row it cannot play.
        let track = track_from_item(&proto::QueueItem {
            track_id: "42:7".into(),
            title: "Песня".into(),
            artists: "Исполнитель".into(),
            duration_ms: 213_000,
            cover: "https://avatars.yandex.net/get-music-content/1/a/600x600".into(),
        })
        .expect("a queue row parses into a track");

        assert_eq!(track.id, "42:7");
        assert_eq!(track.title.as_deref(), Some("Песня"));
        assert_eq!(track.duration, Some(Duration::from_millis(213_000)));
        assert!(
            track
                .artists
                .iter()
                .any(|artist| artist.name.as_deref() == Some("Исполнитель"))
        );
        // The cover survives so the carousel has art after a native advance.
        assert_eq!(
            crate::api::models::cover_ref(&track, crate::api::models::COVER_SIZE_MEDIUM).as_deref(),
            Some("https://avatars.yandex.net/get-music-content/1/a/600x600")
        );
    }

    #[test]
    fn a_local_advance_is_not_mistaken_for_the_wrong_track() {
        // The listener's own queue moved to the next row, while the host's
        // snapshot still names the row it just left. Reloading that row would
        // replay its tail at every track boundary.
        let signals = local(Some("8"), true, 0);
        let behind = Timers {
            behind_snapshot: true,
            ..timers()
        };
        assert_eq!(
            decide(&room_state("7", true, 0), 0, &signals, &behind),
            Action::Wait
        );
        // Once the grace expires, a host that really went back is honoured.
        assert_eq!(
            decide(&room_state("7", true, 0), 0, &signals, &timers()),
            Action::Load
        );
    }

    #[test]
    fn a_track_whose_stream_never_opened_is_loaded_again() {
        // The reported failure: the first track plays, the next one's stream
        // fails to open. `play_track` publishes the new id before the stream
        // exists, so the ids match and the room looks synced — but the engine
        // is empty, nothing advances, and only a Resume is ever sent.
        let signals = local(Some("42"), false, 0);
        signals.is_stopped.set(true);
        assert_eq!(
            decide(&room_state("42", true, 0), 0, &signals, &timers()),
            Action::Load
        );

        // The retry gate keeps that from becoming a fetch every second.
        let blocked = Timers {
            fetch_blocked: true,
            ..timers()
        };
        assert_eq!(
            decide(&room_state("42", true, 0), 0, &signals, &blocked),
            Action::Wait
        );

        // A track that is actually running is judged on drift, not reloaded.
        let playing = local(Some("42"), true, 30_000);
        assert_eq!(
            decide(&room_state("42", true, 30_000), 30_000, &playing, &timers()),
            Action::Idle { drift: Some(0) }
        );

        // A paused room never triggers that reload: the room is not asking
        // for playback.
        assert!(matches!(
            decide(&room_state("42", false, 0), 0, &signals, &timers()),
            Action::Idle { .. }
        ));
    }

    #[test]
    fn another_track_starts_a_load() {
        let signals = local(Some("7"), true, 30_000);
        assert_eq!(
            decide(&room_state("42", true, 0), 0, &signals, &timers()),
            Action::Load
        );
    }

    #[test]
    fn a_fetch_in_flight_is_not_repeated() {
        let signals = local(Some("7"), true, 30_000);
        let blocked = Timers {
            fetch_blocked: true,
            ..timers()
        };
        assert_eq!(
            decide(&room_state("42", true, 0), 0, &signals, &blocked),
            Action::Wait
        );
    }

    #[test]
    fn a_loading_track_is_left_alone() {
        // Settling after a load, and buffering mid-track: both have a stale
        // position, so judging them would seek or pause at the wrong time.
        let signals = local(Some("42"), false, 0);
        let settling = Timers {
            settling: true,
            ..timers()
        };
        assert_eq!(
            decide(&room_state("42", true, 10_000), 10_000, &signals, &settling),
            Action::Idle { drift: None }
        );

        let signals = local(Some("42"), false, 0);
        signals.is_buffering.set(true);
        assert_eq!(
            decide(&room_state("42", true, 10_000), 10_000, &signals, &timers()),
            Action::Idle { drift: None }
        );
    }

    #[test]
    fn a_room_pause_pauses_this_device() {
        let signals = local(Some("42"), true, 10_000);
        assert_eq!(
            decide(
                &room_state("42", false, 10_000),
                10_000,
                &signals,
                &timers()
            ),
            Action::Pause
        );
    }

    #[test]
    fn resuming_from_the_room_lands_on_its_position() {
        let signals = local(Some("42"), false, 10_000);
        // The room moved on while this device sat paused, so resuming must
        // seek instead of starting from the stale spot.
        assert_eq!(
            decide(&room_state("42", true, 10_000), 40_000, &signals, &timers()),
            Action::Resume {
                seek_ms: Some(40_000)
            }
        );
    }

    #[test]
    fn resuming_near_the_room_position_does_not_seek() {
        let signals = local(Some("42"), false, 10_000);
        assert_eq!(
            decide(&room_state("42", true, 10_100), 10_100, &signals, &timers()),
            Action::Resume { seek_ms: None }
        );
    }

    #[test]
    fn a_drifted_playhead_is_seeked_back() {
        let signals = local(Some("42"), true, 10_000);
        assert_eq!(
            decide(&room_state("42", true, 11_000), 11_000, &signals, &timers()),
            Action::Seek {
                position_ms: 11_000
            }
        );

        // The cooldown keeps a just-corrected device from seeking again.
        let cooling = Timers {
            cooldown_over: false,
            ..timers()
        };
        assert_eq!(
            decide(&room_state("42", true, 11_000), 11_000, &signals, &cooling),
            Action::Idle { drift: Some(1_000) }
        );
    }

    #[test]
    fn a_small_drift_is_reported_not_corrected() {
        let signals = local(Some("42"), true, 10_000);
        assert_eq!(
            decide(&room_state("42", true, 10_150), 10_150, &signals, &timers()),
            Action::Idle { drift: Some(150) }
        );
    }
}
