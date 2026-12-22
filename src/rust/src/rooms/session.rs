//! The live room session and the API the UI thread calls.
//!
//! One session per app, held in a static so the Dart thread can reach it
//! without a runtime: `join`, `leave`, queue edits and the follow switch all
//! go through here and hand the work to the socket task.

use super::*;

pub(super) const JOIN_TIMEOUT: Duration = Duration::from_secs(20);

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
    tracks: im::Vector<yandex_music::model::track::Track>,
    index: usize,
    position_ms: u64,
    playing: bool,
}

/// Everything the UI thread and the socket task share about the live session.
/// One lock, so a session's flags are set and cleared together with the
/// session itself.
struct State {
    /// Counts sessions up, so each gets an id a task outlived by its
    /// replacement can be checked against.
    sessions: u64,
    /// While set, [`sync_to_room`] leaves the local player alone: an audio
    /// interruption (a call, unplugged headphones) paused a listener, and the
    /// 1 s tick must not resume over it. Cleared when the interruption ends,
    /// the listener resumes from a media key, or the room session stops.
    follow_paused: bool,
    /// Bumped whenever following is paused, so a resume from before the system
    /// pause landed cannot be mistaken for the listener asking to rejoin.
    follow_gen: u64,
    /// Whether this session follows the room. Only a listener does, and only a
    /// listener's pause has to suspend following.
    listener: bool,
    /// Host's switch: listeners' queue edits apply without approval.
    open_edit: bool,
    session: Option<Session>,
    /// The user's queue from before the room, captured on the first
    /// room-driven load and restored on leave.
    pre_room: Option<SavedQueue>,
}

static STATE: StdMutex<State> = StdMutex::new(State {
    sessions: 0,
    follow_paused: false,
    follow_gen: 0,
    listener: false,
    open_edit: false,
    session: None,
    pre_room: None,
});

/// The Dart side's subscription. Kept apart from [`STATE`]: events are sent
/// while no session lock is held, and a failed send drops the sink.
static SINK: StdMutex<Option<crate::frb_generated::StreamSink<RoomEvent>>> = StdMutex::new(None);

/// Replaces the stream. The Dart side resubscribes after a re-login, and the
/// previous subscription is cancelled, so the old sink cannot be reused.
pub fn set_event_sink(sink: crate::frb_generated::StreamSink<RoomEvent>) {
    *SINK.lock() = Some(sink);
}

pub(super) fn emit(event: RoomEvent) {
    let mut sink = SINK.lock();
    if let Some(current) = sink.as_ref()
        && current.add(event).is_err()
    {
        *sink = None;
    }
}

/// Remembers the local queue the first time the room replaces it. Later room
/// tracks must not overwrite this: it is the pre-room state.
pub(super) fn capture_pre_room(signals: &crate::audio::signals::AudioSignals) {
    let mut state = STATE.lock();
    if state.pre_room.is_some() {
        return;
    }
    let index = signals.queue_index.get();
    let tracks = signals.queue.with(|queue| queue.clone());
    if tracks.is_empty() {
        return;
    }
    state.pre_room = Some(SavedQueue {
        tracks,
        index,
        position_ms: signals.position_ms.get(),
        playing: signals.is_playing.get(),
    });
}

/// Stops the live session, restoring the user's crossfade and repeat settings.
/// `id` guards against a late task clearing the session that replaced it.
pub(super) fn stop_session(id: Option<u64>) {
    let mut state = STATE.lock();
    let Some(current) = state.session.as_ref() else {
        return;
    };
    if id.is_some_and(|id| id != current.id) {
        return;
    }
    state.follow_paused = false;
    state.listener = false;
    state.open_edit = false;
    let session = state.session.take().expect("checked above");
    let saved = state.pre_room.take();
    drop(state);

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
    if let Some(saved) = saved {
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
    let changed = {
        let mut state = STATE.lock();
        if !state.listener {
            return;
        }
        let was = state.follow_paused;
        state.follow_paused = paused;
        if paused && !was {
            state.follow_gen += 1;
        }
        was != paused
    };
    if changed {
        emit(RoomEvent::FollowPaused { paused });
    }
}

/// The interruption generation while following is suspended, `None` while the
/// listener follows the room.
pub(super) fn follow_hold() -> Option<u64> {
    let state = STATE.lock();
    state.follow_paused.then_some(state.follow_gen)
}

/// A listener that the system paused wants back in the room when the player
/// has been seen paused under the current interruption and is playing again:
/// that second transition can only come from a media key or tray action,
/// because following itself is suspended. The generation check keeps a resume
/// issued just before the pause landed from defeating the pause.
pub(super) fn follow_resumed(playing: bool, observed_gen: Option<u64>, current_gen: u64) -> bool {
    playing && observed_gen == Some(current_gen)
}

/// Records whether this session follows the room. Set by the socket task on join.
pub(super) fn set_listener(listener: bool) {
    STATE.lock().listener = listener;
}

/// Host-only switch: when `open` is true, listeners' queue edits apply without
/// approval. Travels to the room with the next queue publish.
pub fn set_open_edit(open: bool) {
    STATE.lock().open_edit = open;
}

pub(super) fn open_edit() -> bool {
    STATE.lock().open_edit
}

/// What the socket task does with a message from the UI: either forward a
/// ready frame, or apply a queue edit locally and then answer the server.
pub(super) enum Outgoing {
    Frame(String),
    Resolve { id: u64, accept: bool },
}

/// Sends a frame from the UI thread. Returns false when no session is live.
pub(super) fn send_from_ui(msg: &proto::ClientMsg) -> bool {
    let Ok(text) = serde_json::to_string(msg) else {
        return false;
    };
    send_to_session(Outgoing::Frame(text))
}

pub fn queue_op(op: proto::QueueOp) -> Result<(), AppError> {
    if send_from_ui(&proto::ClientMsg::QueueOp { op }) {
        Ok(())
    } else {
        Err(AppError::invalid_input("Комната не активна"))
    }
}

/// Approves or rejects a routed edit. The socket task applies an accepted edit
/// to the host's player and then answers the server: nothing changes the queue
/// otherwise, because the server only relays the verdict.
///
/// This must not spawn a task: it is called from the Dart UI thread, which has
/// no Tokio runtime (`tokio::spawn` panics there and the panic restarts the
/// room, dropping the pending edit).
pub fn resolve_queue(id: u64, accept: bool) -> Result<(), AppError> {
    if send_to_session(Outgoing::Resolve { id, accept }) {
        Ok(())
    } else {
        Err(AppError::invalid_input("Комната не активна"))
    }
}

/// Hands a message to the live session's socket task. Returns false when no
/// session is live.
fn send_to_session(message: Outgoing) -> bool {
    let state = STATE.lock();
    let Some(session) = state.session.as_ref() else {
        return false;
    };
    session.out.send(message).is_ok()
}

/// Joins (or creates, when `code` is empty) a room and returns the share
/// code. Resolves once the server has acknowledged the join.
pub async fn join(
    ctx: &AppContext,
    code: String,
    name: String,
    avatar_url: Option<String>,
) -> Result<String, AppError> {
    let url = resolve_room_server(ctx).await;
    if url.is_empty() {
        return Err(AppError::invalid_input("Адрес сервера комнат не настроен"));
    }
    stop_session(None);

    // Remembered so leaving restores this device's own transition; while the
    // room is live the listener takes the host's value from each state frame.
    let crossfade_ms = ctx.audio.signals.crossfade_ms.get();
    let repeat_mode = ctx.audio.signals.repeat_mode.get();

    let (shutdown_tx, shutdown_rx) = watch::channel(false);
    let (out_tx, out_rx) = mpsc::unbounded_channel();
    let id = {
        let mut state = STATE.lock();
        state.sessions += 1;
        let id = state.sessions;
        state.session = Some(Session {
            id,
            shutdown: shutdown_tx,
            out: out_tx,
            crossfade_ms,
            repeat_mode,
            runtime: tokio::runtime::Handle::current(),
            ctx: ctx.clone(),
        });
        id
    };

    let (ack_tx, ack_rx) = oneshot::channel();
    tokio::spawn(run(
        ctx.clone(),
        Room {
            id,
            url,
            code: code.trim().to_string(),
            name,
            avatar_id: avatar_url
                .as_deref()
                .and_then(avatar_id_from_url)
                .unwrap_or_default()
                .to_string(),
        },
        shutdown_rx,
        out_rx,
        ack_tx,
    ));

    match tokio::time::timeout(JOIN_TIMEOUT, ack_rx).await {
        Ok(Ok(Ok(code))) => Ok(code),
        Ok(Ok(Err(message))) => {
            stop_session(Some(id));
            Err(AppError::Unknown(message))
        }
        Ok(Err(_)) => {
            stop_session(Some(id));
            Err(AppError::Unknown(
                "Соединение с комнатой прервано".to_string(),
            ))
        }
        Err(_) => {
            stop_session(Some(id));
            Err(AppError::Unknown("Сервер комнат не отвечает".to_string()))
        }
    }
}
