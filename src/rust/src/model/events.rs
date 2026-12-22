//! Event stream emitted from Rust to the Dart UI.

use super::auth::UserAccountDto;
use super::playback::{PlaybackProgressDto, PlaybackState};
use crate::error::AppError;
use serde::{Deserialize, Serialize};

/// One occurrence in the liked-tracks stream sequence.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum LikedTracksEvent {
    /// A new sequence starts; drop the chunks accumulated so far.
    Reset,
    /// Tracks of the current sequence, in liked order.
    Tracks {
        /// Chunk of up to 50 tracks.
        tracks: Vec<super::track::SimpleTrackDto>,
    },
    /// Sequence finished; `total` is how many tracks it carried.
    Done {
        /// Number of tracks sent in the sequence just finished.
        total: u32,
    },
}

/// Application-wide event stream (`app_event_stream`).
#[derive(Debug, Clone)]
#[expect(
    clippy::large_enum_variant,
    reason = "events cross the stream one at a time; boxing would add per-event allocation"
)]
pub enum AppEvent {
    /// The playback snapshot changed.
    PlaybackStateChanged {
        /// New snapshot.
        state: PlaybackState,
    },
    /// Playhead progress tick while playing.
    PlaybackProgress {
        /// Current position and track duration.
        progress: PlaybackProgressDto,
    },
    /// One frame of shader uniforms for the vibe background.
    VibeTick {
        /// 26 floats consumed by the selected shader.
        uniforms: [f32; 26],
    },
    /// The signed-in account profile was refreshed.
    AccountUpdated {
        /// Fresh profile.
        account: UserAccountDto,
    },
    /// User-facing notification with a title and message.
    Notification {
        /// Notification title.
        title: String,
        /// Notification body.
        message: String,
    },
    /// Typed error; auth variants trigger the confirmed-logout flow.
    Error {
        /// Typed error value.
        error: AppError,
    },
    /// A batch download started a track.
    TrackDownloadStarted {
        /// Track id being downloaded.
        track_id: String,
    },
    /// A batch download finished a track successfully.
    TrackDownloadFinished {
        /// Track id downloaded.
        track_id: String,
    },
    /// A batch download failed a track.
    TrackDownloadFailed {
        /// Track id that failed.
        track_id: String,
        /// Human-readable failure reason.
        error: String,
    },
}
