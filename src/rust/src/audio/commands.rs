use crate::audio::enums::RepeatMode;
use crate::audio::queue::PlaybackContext;
use im::Vector;
use std::time::Duration;
use yandex_music::model::track::Track;

#[derive(Debug, Clone)]
pub enum AudioMessage {
    ContextFetched {
        generation: u64,
        result: Result<(PlaybackContext, Vector<Track>, usize), String>,
    },
    // Basic playback
    PlayPause,
    Pause,
    Resume,
    Stop,
    Next,
    Prev,
    /// Unconditional previous-track skip: unlike `Prev`, it does not restart
    /// the current track when the playhead is past the restart threshold.
    PreviousTrack,
    /// Track id captured at send time; the actor drops the seek when the
    /// loaded track changed in flight (auto-advance / Next). `None` keeps
    /// the legacy unguarded behavior.
    Seek(Duration, Option<String>),
    SetVolume(u8),
    /// Applies a transient gain on top of the user volume without changing
    /// the volume signal or its persisted setting (e.g. Android ducking).
    SetTransientVolumeGain(u8),

    // Queue & Context
    PlayTrack(Track),
    /// Restores a persisted session: the track, where it left off, and whether it
    /// was playing. The play state has to ride along with the track — resuming with
    /// a separate `Resume` message races the spawned playback task, which applies
    /// its own start-paused state afterwards and would pause it right back.
    RestoreTrack(Track, Duration, bool),
    /// A room listener loading the host's track: remembers the context the room
    /// replaced, unlike [`Self::RestoreTrack`] which also serves restores.
    /// A room listener loading the host's track together with the published
    /// queue window. `index` points at the playing track inside `tracks`.
    ///
    /// The window is what makes a listener a normal player: gapless, crossfade
    /// and the cover carousel all need to know the next track, and a one-track
    /// queue cannot provide it.
    RoomLoad(Vector<Track>, usize, Duration, bool),
    /// A later publish of the same window: replaces the list and the cursor
    /// without restarting the sound.
    RoomQueue(Vector<Track>, usize),
    /// Puts a saved queue back after leaving a room: tracks, the index that
    /// was playing, and its position/state.
    RestoreQueue(Vector<Track>, usize, bool, Duration),
    LoadContext(PlaybackContext, Vector<Track>, usize, u64),
    QueueTrack(Track),
    RemoveFromQueue(usize),
    ClearQueue,
    /// Moves the queue entry at `from` to `to`, keeping the current track
    /// playing when it is the one being moved.
    ReorderQueue(usize, usize),
    /// Jumps to the queue entry at `index` and plays it; under shuffle the
    /// order is re-rolled anchored on the target track.
    PlayQueueIndex(usize),
    SetRepeatMode(RepeatMode),
    SetShuffle(bool),
    ToggleShuffle,
    ToggleRepeatMode,

    // Yandex specific (will be handled by YandexProvider)
    PlayPlaylist(i64, u32),
    PlayAlbumTrack(u32, String),
    PlayPlaylistTrack(i64, u32, String),
    PlayLikedTrack(String),
    PlayArtistTrack(String, String),
    StartWave(Vec<String>),
    SyncLiked,
    WaveLike(String),
    WaveUnlike(String),
    WaveDislike(String),
    WaveUndislike(String),

    // Device
    SetAudioDevice(Option<String>),

    // Internal/Other
    ReloadCurrentTrack,
    /// Natural end reported by the monitor, stamped with the playback
    /// generation at send time. A stamp that no longer matches means the
    /// actor stalled (device recreate, wave fetch) while the track ended
    /// and a newer advance/reload already handled the boundary — the
    /// handler drops it instead of advancing a second time.
    TrackEnded(u64),
    /// Monitor request (throttled): with the current track nearing its end,
    /// park the prewarmed next session on the second engine player so the
    /// boundary swap is seamless.
    PreheatNext,
    /// Fired by the boundary watch thread within milliseconds of the current
    /// source's last sample. Handlers filter stale firings (player stopped by
    /// skip/seek) via the preheat state and the engine emptiness.
    BoundaryCrossed,
    /// Monitor request: the configured crossfade window has been reached with
    /// a preheated next session parked — start the overlap transition.
    BeginCrossfade,
    RecreateStream,
    /// Stops the audio actor so its post-loop teardown runs. The actor owns
    /// one of the channel's senders itself, so `recv()` can never return
    /// `None` — this message is the only way the loop ends.
    Shutdown,
}
