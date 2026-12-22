//! Bridge surface for live listening rooms. The protocol, clock sync and
//! queue policy live in `crate::rooms`.

use crate::app::AppContext;
use crate::error::AppError;
use crate::frb_generated::StreamSink;
use crate::model::{COVER_SIZE_MEDIUM, RoomEvent, cover_ref};

impl AppContext {
    /// Joins a room (creating one when `code` is empty) using the configured
    /// server and returns the share code. Connection, presence, clock sync
    /// and drift correction all run in Rust; `room_event_stream` reports what
    /// happens.
    pub async fn room_join(
        &self,
        code: String,
        name: String,
        avatar_url: Option<String>,
    ) -> Result<String, AppError> {
        crate::rooms::join(self, code, name, avatar_url).await
    }

    /// Asks the room to append a track to the shared queue. Fetches the
    /// track's metadata first so callers that only hold an id (context menus)
    /// do not have to resolve it themselves.
    pub async fn room_queue_add_track(&self, track_id: String) -> Result<(), AppError> {
        let mut tracks = self.core.api.fetch_tracks(vec![track_id]).await?;
        let track = tracks
            .pop()
            .ok_or_else(|| AppError::NotFound("Track".to_string()))?;
        crate::rooms::queue_op(crate::rooms::proto::QueueOp::Add {
            item: crate::rooms::proto::QueueItem {
                track_id: track.id.clone(),
                title: track.title.clone().unwrap_or_default(),
                artists: track
                    .artists
                    .iter()
                    .filter_map(|artist| artist.name.clone())
                    .collect::<Vec<_>>()
                    .join(", "),
                duration_ms: track.duration.map_or(0, |d| d.as_millis() as u32),
                cover: cover_ref(&track, COVER_SIZE_MEDIUM).unwrap_or_default(),
            },
        })
    }

    /// Removes a track from the room queue.
    pub async fn room_queue_remove(&self, track_id: String) -> Result<(), AppError> {
        crate::rooms::queue_op(crate::rooms::proto::QueueOp::Remove { track_id })
    }

    /// Moves a track to the absolute position `to` in the room queue.
    pub async fn room_queue_move(&self, track_id: String, to: u32) -> Result<(), AppError> {
        crate::rooms::queue_op(crate::rooms::proto::QueueOp::Move { track_id, to })
    }

    /// Host answers a pending queue edit. `accept` false rejects it.
    pub async fn room_resolve_queue(&self, id: u64, accept: bool) -> Result<(), AppError> {
        crate::rooms::resolve_queue(id, accept)
    }
}

/// Leaves the room (or cancels a join in flight). Safe to call when not in
/// one.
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

/// Events of the live room. Subscribe once at startup; joins and reconnects
/// are reported on the same stream.
pub fn room_event_stream(sink: StreamSink<RoomEvent>) {
    crate::rooms::set_event_sink(sink);
}
