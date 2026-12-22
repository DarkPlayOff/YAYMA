//! Playback state, queue and radio-station payloads.

use serde::{Deserialize, Serialize};

/// Which entity the current queue was loaded from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PlaybackContextKind {
    /// User playlist or "liked tracks" collection.
    Playlist,
    /// Artist page ("popular tracks" / artist radio).
    Artist,
    /// Album page.
    Album,
    /// A single track or track radio.
    Track,
    /// "My wave" / station radio session.
    Wave,
    /// One-off queue without a persisted source.
    Standalone,
    /// A follower's queue mirrored from a live room host.
    Room,
}

/// Active playback context projection: what the queue came from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlaybackContextDto {
    /// Source kind, rendered by the UI as "Играет из …".
    pub kind: PlaybackContextKind,
    /// Source id (playlist kind, artist string id, album id, track id, wave
    /// session id); `None` for standalone/room contexts.
    pub id: Option<String>,
    /// Source title when the context carried one at load time.
    pub title: Option<String>,
}

/// Repeat policy of the queue.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum RepeatModeDto {
    /// Stop at the end of the queue.
    None,
    /// Wrap to the first track after the last one.
    All,
    /// Repeat the current track.
    Single,
}

/// Tracks around the playhead plus the next/previous previews under the real
/// repeat policy. Used by the cover carousel and queue hints.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct QueueNeighborhoodDto {
    /// Up to three tracks around the playhead (including the current one).
    pub tracks: Vec<super::track::SimpleTrackDto>,
    /// Track that "previous" would play right now.
    pub previous: Option<super::track::SimpleTrackDto>,
    /// Track that "next" would play right now.
    pub next: Option<super::track::SimpleTrackDto>,
}

/// Snapshot of the playback state emitted on every change.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlaybackState {
    /// True while audio is actually playing (not paused/buffering).
    pub is_playing: bool,
    /// True while the stream is loading or stalled.
    pub is_buffering: bool,
    /// User volume, 0..=100.
    pub volume: u8,
    /// Current repeat policy.
    pub repeat_mode: RepeatModeDto,
    /// Whether shuffle is enabled.
    pub is_shuffled: bool,
    /// Number of entries currently in the queue.
    pub queue_count: u32,
    /// Index of the current entry within the queue.
    pub queue_index: u32,
    /// Changes whenever the queue is replaced or reordered, even when the new
    /// queue has the same length as the old one.
    pub queue_revision: u32,
    /// The playing track, if any.
    pub current_track: Option<super::track::SimpleTrackDto>,
    /// Seeds of the active "My wave" session (opaque to the UI beyond
    /// selected-chip checks).
    pub current_wave_seeds: Vec<String>,
    /// Whether the "reset wave" action is available (the wave is not already
    /// the default one).
    pub can_reset_wave: bool,
    /// Active non-catalog station (track/playlist/exotic seed) when it is not
    /// one of the main mood/activity seeds; ready to render.
    pub active_extra_station: Option<super::content::StationItemDto>,
    /// Audio codec name of the current stream, e.g. "flac" / "aac" / "mp3".
    pub codec: Option<String>,
    /// Stream bitrate in kbps when known.
    pub bitrate_kbps: Option<u32>,
    /// Bits per sample (16/24/32) when known.
    pub bits_per_sample: Option<u32>,
    /// Source the queue was loaded from.
    pub playback_context: Option<PlaybackContextDto>,
}

/// Playhead position and track duration.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlaybackProgressDto {
    /// Current position in milliseconds.
    pub position_ms: u32,
    /// Track duration in milliseconds.
    pub duration_ms: u32,
}

/// Last persisted restore point for the player.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedStateDto {
    /// Track id to restore.
    pub track_id: String,
    /// Playhead position in milliseconds.
    pub position_ms: u32,
}
