//! Bridge/domain models shared by the Rust layers and the generated Dart API.
//!
//! These types live outside `api/` so internal modules never depend on the
//! bridge module. Only the thin `api/` adapters and `frb_generated` expose
//! them to Dart; conversion helpers are `pub(crate)` and never cross the
//! bridge themselves.

pub mod audio;
pub mod auth;
pub mod content;
pub mod cover;
pub mod events;
pub mod hotkeys;
pub mod library;
pub mod log;
pub mod lyrics;
pub mod playback;
pub mod playlists;
pub mod rooms;
pub mod settings;
pub mod spoof;
pub mod track;
pub mod updates;

pub use audio::{
    AudioDeviceDto, AudioEffectDto, AudioQuality, BandDto, EffectParamDto, EqualizerDto, VibeStyle,
};
pub use auth::{DeviceCodeDto, DeviceTokenDto, UserAccountDto};
pub use content::{StationCategoryDto, StationItemDto};
pub(crate) use cover::{COVER_SIZE_MEDIUM, cover_ref, format_cover, format_cover_ref};
pub use events::{AppEvent, LikedTracksEvent};
pub use hotkeys::{
    HotkeyAction, HotkeyBindingDto, HotkeyChordDto, HotkeySettingsDto, HotkeyUpdateResultDto,
};
pub use library::SearchResultsDto;
pub use log::DartLogLevel;
pub use lyrics::{
    LyricItemDto, LyricsLineDto, LyricsProviderId, LyricsProviderSettingDto, LyricsResultDto,
    LyricsWordDto,
};
pub use playback::{
    PlaybackContextDto, PlaybackContextKind, PlaybackProgressDto, PlaybackState,
    QueueNeighborhoodDto, RepeatModeDto, SavedStateDto,
};
pub use playlists::{PlaylistDetailsDto, SimplePlaylistDto};
pub use rooms::{
    RoomEvent, RoomLatencyDto, RoomMemberDto, RoomQueueDto, RoomQueueItemDto, RoomQueueOpDto,
    RoomQueueRequestDto, RoomRole, RoomSnapshotDto, RoomTrackDto,
};
pub use settings::InitialSettingsDto;
pub use spoof::{EntitySpoofDto, SpoofInfoDto, SpoofKind};
pub use track::{
    AlbumDetailsDto, ArtistDetailsDto, SimpleAlbumDto, SimpleArtistDto, SimpleTrackDto,
    TrackArtistDto, TrackDetailsDto,
};
pub use updates::AppUpdateInfoDto;
