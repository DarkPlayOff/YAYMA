use crate::api::models::AppError;
use crate::app::AppContext;
use crate::frb_generated::StreamSink;

/// Joins a room (creating one when `code` is empty) and returns the code to
/// share. Connection, presence, clock sync and drift correction all run in
/// Rust; `room_event_stream` reports what happens.
pub async fn room_join(
    ctx: &AppContext,
    server_url: String,
    code: String,
    name: String,
    avatar_url: Option<String>,
) -> Result<String, AppError> {
    crate::rooms::join(ctx, server_url, code, name, avatar_url)
        .await
        .map_err(AppError::Unknown)
}

/// Leaves the room (or cancels a join in flight). Safe to call when not in one.
pub fn room_leave() {
    crate::rooms::leave();
}

/// Suspends or resumes room following while this device is paused on purpose
/// or by a system audio interruption (a call, unplugged headphones); called
/// again with `false` when the listener presses play or the interruption
/// ends. Only affects listeners.
pub fn room_set_follow_paused(paused: bool) {
    crate::rooms::set_follow_paused(paused);
}

/// Host-only: listeners' queue edits apply without approval.
pub fn room_set_open_edit(open: bool) {
    crate::rooms::set_open_edit(open);
}

/// Asks the room to append a track to the shared queue. For the host (and for
/// anyone while open edit is on) it applies immediately.
pub fn room_queue_add(
    track_id: String,
    title: String,
    artists: String,
    duration_ms: u32,
    cover: String,
) -> bool {
    crate::rooms::queue_op(crate::rooms::proto::QueueOp::Add {
        item: crate::rooms::proto::QueueItem {
            track_id,
            title,
            artists,
            duration_ms,
            cover,
        },
    })
}

/// Same, resolving the track's metadata here so callers that only hold an id
/// (context menus) do not have to fetch it first.
pub async fn room_queue_add_track(ctx: &AppContext, track_id: String) -> bool {
    let Ok(mut tracks) = ctx.core.api.fetch_tracks(vec![track_id]).await else {
        return false;
    };
    let Some(track) = tracks.pop() else {
        return false;
    };
    room_queue_add(
        track.id.clone(),
        track.title.clone().unwrap_or_default(),
        track
            .artists
            .iter()
            .filter_map(|artist| artist.name.clone())
            .collect::<Vec<_>>()
            .join(", "),
        track.duration.map_or(0, |d| d.as_millis() as u32),
        crate::api::models::cover_ref(&track, crate::api::models::COVER_SIZE_MEDIUM)
            .unwrap_or_default(),
    )
}

pub fn room_queue_remove(track_id: String) -> bool {
    crate::rooms::queue_op(crate::rooms::proto::QueueOp::Remove { track_id })
}

pub fn room_queue_move(track_id: String, to: u32) -> bool {
    crate::rooms::queue_op(crate::rooms::proto::QueueOp::Move { track_id, to })
}

/// Host answers a pending edit. `accept` false rejects it. Returns false when
/// the answer could not be handed to a live session.
pub fn room_resolve_queue(id: u64, accept: bool) -> bool {
    crate::rooms::resolve_queue(id, accept)
}

/// Events of the live room. Subscribe once at startup; joins and reconnects
/// are reported on the same stream.
pub fn room_event_stream(sink: StreamSink<RoomEvent>) {
    crate::rooms::set_event_sink(sink);
}

#[derive(Debug, Clone)]
pub enum RoomEvent {
    /// code, role ("host" | "listener"), members, current state
    Joined(String, String, Vec<RoomMemberDto>, Option<RoomSnapshotDto>),
    State(RoomSnapshotDto),
    /// role, members
    Members(String, Vec<RoomMemberDto>),
    /// Measured round trip of the members whose value changed.
    Latency(Vec<RoomLatencyDto>),
    /// Signed drift of this device against the room, in ms.
    Drift(i64),
    /// The system paused this listener (`true`) or following resumed
    /// (`false`), e.g. at the end of a call. While paused, pressing play
    /// rejoins the room.
    FollowPaused(bool),
    /// The room's shared queue, as the host last published it.
    Queue(RoomQueueDto),
    /// Sent to the host only: someone wants the queue changed.
    QueueRequest(RoomQueueRequestDto),
    /// The host answered this device's edit.
    QueueResolved(bool),
    Closed(String),
}

#[derive(Debug, Clone)]
pub struct RoomQueueDto {
    /// A window around the current track, not the whole queue.
    pub items: Vec<RoomQueueItemDto>,
    /// Index of the current track within `items`.
    pub index: u32,
    /// Absolute queue position of `items.first()`.
    pub start: u32,
    /// Length of the host's full queue.
    pub total: u32,
    /// When true, listener edits apply without waiting for the host.
    pub open_edit: bool,
}

#[derive(Debug, Clone)]
pub struct RoomQueueItemDto {
    pub track_id: String,
    pub title: String,
    pub artists: String,
    pub duration_ms: u32,
    /// Carried in the frame by the host, so a listener shows the same art even
    /// for a track its own account cannot resolve. `None` means placeholder.
    pub cover_url: Option<String>,
}

#[derive(Debug, Clone)]
pub struct RoomQueueRequestDto {
    pub id: u64,
    pub from_id: u64,
    pub name: String,
    pub op: RoomQueueOpDto,
}

#[derive(Debug, Clone)]
pub enum RoomQueueOpDto {
    Add(RoomQueueItemDto),
    Remove(String),
    Move(String, u32),
}

#[derive(Debug, Clone)]
pub struct RoomMemberDto {
    pub id: String,
    pub name: String,
    pub is_host: bool,
    pub avatar_url: Option<String>,
}

#[derive(Debug, Clone)]
pub struct RoomLatencyDto {
    pub id: String,
    pub ping_ms: u32,
}

#[derive(Debug, Clone)]
pub struct RoomSnapshotDto {
    pub track: Option<RoomTrackDto>,
    pub playing: bool,
    /// Position at `updated_at`, as reported by the room.
    pub position_ms: u32,
    /// Server clock (ms) when `position_ms` was true.
    pub updated_at: i64,
}

#[derive(Debug, Clone)]
pub struct RoomTrackDto {
    pub id: String,
    pub title: String,
    pub artists: String,
    pub duration_ms: u32,
}
