//! The live room session and the API the UI thread calls.
//!
//! One session per app, held in a static so the Dart thread can reach it
//! without a runtime: `join`, `leave`, queue edits and the follow switch all
//! go through here and hand the work to the socket task.

use super::*;

pub(super) const JOIN_TIMEOUT: Duration = Duration::from_secs(20);

pub(super) struct Session {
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
pub(super) struct SavedQueue {
    tracks: im::Vector<crate::api::models::Track>,
    index: usize,
    position_ms: u64,
    playing: bool,
}

pub(super) static SINK: OnceLock<StdMutex<Option<crate::frb_generated::StreamSink<RoomEvent>>>> =
    OnceLock::new();
pub(super) static SESSION: OnceLock<StdMutex<Option<Session>>> = OnceLock::new();
/// The user's queue from before the room, captured on the first room-driven
/// load and restored on leave.
pub(super) static PRE_ROOM: OnceLock<StdMutex<Option<SavedQueue>>> = OnceLock::new();

pub(super) fn pre_room_slot() -> &'static StdMutex<Option<SavedQueue>> {
    PRE_ROOM.get_or_init(|| StdMutex::new(None))
}

/// Remembers the local queue the first time the room replaces it. Later room
/// tracks must not overwrite this: it is the pre-room state.
pub(super) fn capture_pre_room(signals: &crate::audio::signals::AudioSignals) {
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

pub(super) static NEXT_ID: AtomicU64 = AtomicU64::new(1);
/// While set, [`sync_to_room`] leaves the local player alone: an audio
/// interruption (a call, unplugged headphones) paused a listener, and the
/// 1 s tick must not resume over it. Cleared when the interruption ends, the
/// listener resumes from a media key, or the room session stops.
pub(super) static FOLLOW_PAUSED: AtomicBool = AtomicBool::new(false);
/// Bumped whenever following is paused, so a resume from before the system
/// pause landed cannot be mistaken for the listener asking to rejoin.
pub(super) static FOLLOW_GEN: AtomicU64 = AtomicU64::new(0);
/// Whether this session follows the room. Only a listener does, and only a
/// listener's pause has to suspend following.
pub(super) static LISTENER: AtomicBool = AtomicBool::new(false);
/// Host's switch: listeners' queue edits apply without approval.
pub(super) static OPEN_EDIT: AtomicBool = AtomicBool::new(false);

pub(super) fn sink_slot() -> &'static StdMutex<Option<crate::frb_generated::StreamSink<RoomEvent>>>
{
    SINK.get_or_init(|| StdMutex::new(None))
}

/// Replaces the stream. The Dart side resubscribes after a re-login, and the
/// previous subscription is cancelled, so the old sink cannot be reused.
pub fn set_event_sink(sink: crate::frb_generated::StreamSink<RoomEvent>) {
    *sink_slot().lock() = Some(sink);
}

pub(super) fn emit(event: RoomEvent) {
    let mut guard = sink_slot().lock();
    if let Some(sink) = guard.as_ref()
        && sink.add(event).is_err()
    {
        *guard = None;
    }
}

pub(super) fn session_slot() -> &'static StdMutex<Option<Session>> {
    SESSION.get_or_init(|| StdMutex::new(None))
}

/// Stops the live session, restoring the user's crossfade and repeat settings.
/// `id` guards against a late task clearing the session that replaced it.
pub(super) fn stop_session(id: Option<u64>) {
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
pub(super) fn follow_resumed(playing: bool, observed_gen: Option<u64>, current_gen: u64) -> bool {
    playing && observed_gen == Some(current_gen)
}

/// Host-only switch: when `open` is true, listeners' queue edits apply without
/// approval. Travels to the room with the next queue publish.
pub fn set_open_edit(open: bool) {
    OPEN_EDIT.store(open, Ordering::SeqCst);
}

/// What the socket task does with a message from the UI: either forward a
/// ready frame, or apply a queue edit locally and then answer the server.
pub(super) enum Outgoing {
    Frame(String),
    Resolve { id: u64, accept: bool },
}

/// Sends a frame from the UI thread. Returns false when no session is live.
pub(super) fn send_from_ui(msg: &proto::ClientMsg<'_>) -> bool {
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
