//! Live listening room event and state payloads.

use serde::{Deserialize, Serialize};

/// This device's role in a joined room.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RoomRole {
    /// Owns the shared queue and playback position.
    Host,
    /// Follows the host's snapshot and may request queue edits.
    Listener,
}

/// Events of the live room stream (`room_event_stream`).
#[derive(Debug, Clone, PartialEq)]
pub enum RoomEvent {
    /// The server accepted the join. `code` is the share code; `state` is the
    /// host's current snapshot when one is already playing.
    Joined {
        /// Room share code.
        code: String,
        /// Role assigned by the server.
        role: RoomRole,
        /// Current member list.
        members: Vec<RoomMemberDto>,
        /// Current playback snapshot, if any.
        state: Option<RoomSnapshotDto>,
    },
    /// The host published a new playback snapshot.
    State {
        /// Latest snapshot.
        state: RoomSnapshotDto,
    },
    /// The member list or this device's role changed.
    Members {
        /// Role assigned by the server.
        role: RoomRole,
        /// Current member list.
        members: Vec<RoomMemberDto>,
    },
    /// Round-trip times changed for some members.
    Latency {
        /// Entries whose value changed.
        entries: Vec<RoomLatencyDto>,
    },
    /// Signed playback drift of this device against the room clock.
    Drift {
        /// Drift in milliseconds; positive means this device is behind.
        drift_ms: i64,
    },
    /// The system paused this listener (`true`) or following resumed
    /// (`false`), e.g. at the end of a call. While paused, pressing play
    /// rejoins the room.
    FollowPaused {
        /// Whether following is currently suspended.
        paused: bool,
    },
    /// The room's shared queue as the host last published it (a window
    /// around the current track).
    Queue {
        /// Latest queue window.
        queue: RoomQueueDto,
    },
    /// Sent to the host only: someone wants the queue changed.
    QueueRequest {
        /// Pending edit requested by a listener.
        request: RoomQueueRequestDto,
    },
    /// The host answered this device's queue edit.
    QueueResolved {
        /// True when the edit was applied.
        accepted: bool,
    },
    /// The room connection ended; an empty reason means a clean local leave.
    Closed {
        /// Human-readable close reason, empty for a normal leave.
        reason: String,
    },
}

/// The room's shared queue window around the current track.
#[derive(Debug, Clone, PartialEq)]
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

/// One row of the room queue window.
#[derive(Debug, Clone, PartialEq)]
pub struct RoomQueueItemDto {
    /// Track id (may carry an `:album` suffix).
    pub track_id: String,
    /// Track title.
    pub title: String,
    /// Artists joined with ", ".
    pub artists: String,
    /// Track duration in milliseconds.
    pub duration_ms: u32,
    /// Carried in the frame by the host, so a listener shows the same art even
    /// for a track its own account cannot resolve. `None` means placeholder.
    pub cover_url: Option<String>,
}

/// A pending listener request to edit the room queue.
#[derive(Debug, Clone, PartialEq)]
pub struct RoomQueueRequestDto {
    /// Request id echoed when the host resolves it.
    pub id: u64,
    /// User id of the listener who requested the edit.
    pub from_id: u64,
    /// Listener display name.
    pub name: String,
    /// Requested edit.
    pub op: RoomQueueOpDto,
}

/// Queue edit requested by a listener or applied by the host.
#[derive(Debug, Clone, PartialEq)]
pub enum RoomQueueOpDto {
    /// Append a track to the queue.
    Add {
        /// Track metadata carried in the frame.
        item: RoomQueueItemDto,
    },
    /// Remove the track with this id from the queue.
    Remove {
        /// Track id to remove.
        track_id: String,
    },
    /// Move a track to the absolute queue position `to`.
    Move {
        /// Track id to move.
        track_id: String,
        /// Destination index in the host's full queue.
        to: u32,
    },
}

/// One member of the room.
#[derive(Debug, Clone, PartialEq)]
pub struct RoomMemberDto {
    /// Server-assigned member id (string form of the user id).
    pub id: String,
    /// Display name.
    pub name: String,
    /// True for the host.
    pub is_host: bool,
    /// Avatar URL resolved locally from the avatar id, when present.
    pub avatar_url: Option<String>,
}

/// Measured round trip to one member.
#[derive(Debug, Clone, PartialEq)]
pub struct RoomLatencyDto {
    /// Member id.
    pub id: String,
    /// Round-trip time in milliseconds.
    pub ping_ms: u32,
}

/// Current playback snapshot published by the host.
#[derive(Debug, Clone, PartialEq)]
pub struct RoomSnapshotDto {
    /// Playing track; `None` when the room is stopped.
    pub track: Option<RoomTrackDto>,
    /// Whether the host is playing.
    pub playing: bool,
    /// Position at `updated_at`, as reported by the room.
    pub position_ms: u32,
    /// Server clock (ms) when `position_ms` was true.
    pub updated_at: i64,
}

/// Track metadata carried in a room snapshot.
#[derive(Debug, Clone, PartialEq)]
pub struct RoomTrackDto {
    /// Track id.
    pub id: String,
    /// Track title.
    pub title: String,
    /// Artists joined with ", ".
    pub artists: String,
    /// Track duration in milliseconds.
    pub duration_ms: u32,
}
