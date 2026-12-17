use crate::util::track::CleanId;
use serde::{Deserialize, Serialize};
pub use yandex_music::model::{album::Album, artist::Artist, playlist::Playlist, track::Track};

pub const COVER_SIZE_MEDIUM: &str = "600x600";

#[flutter_rust_bridge::frb(unignore)]
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct HotkeyBindingDto {
    pub action: String,
    pub enabled: bool,
    /// A `keyboard_types::Code` variant name ("Space", "ArrowLeft", "KeyL").
    pub key: String,
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub meta: bool,
}

#[flutter_rust_bridge::frb(unignore)]
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct HotkeySettingsDto {
    pub enabled: bool,
    pub bindings: Vec<HotkeyBindingDto>,
}

#[flutter_rust_bridge::frb(unignore)]
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct HotkeyUpdateResultDto {
    /// Updated settings on success.
    pub settings: Option<HotkeySettingsDto>,
    /// Action name that already owns the requested combo.
    pub conflict_with: Option<String>,
    /// True when the captured key usage cannot be mapped to a hotkey code.
    pub invalid_key: bool,
}

#[flutter_rust_bridge::frb(unignore)]
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct InitialSettingsDto {
    pub custom_titlebar: bool,
    pub auto_hide_navbar: bool,
    pub close_to_tray: bool,
    pub vibe_animation_enabled: bool,
    /// Vibe background render scale, 0.25..=0.75 of screen pixels.
    pub vibe_render_scale: f64,
    /// Which background shader to show: "aurora" (Сияние), "wave" (Волна)
    /// or "snow" (Снег).
    pub vibe_style: String,
    /// Crossfade toggle: on = fixed-length overlap, off = strict gapless.
    pub crossfade_enabled: bool,
    /// "Меньше ИИ": fewer AI-generated tracks in the recommendations.
    pub ai_content_reduction: bool,
    /// Room server override, e.g. `wss://host/ws`. Empty means "use the
    /// address baked in at build time".
    pub room_server: String,
    /// FckCensor substitutions (uncensored tracks/albums): master toggle.
    pub fck_enabled: bool,
    /// Lite mode: only audio replacements apply, metadata patches don't.
    pub fck_lite_mode: bool,
}

impl Default for InitialSettingsDto {
    fn default() -> Self {
        Self {
            custom_titlebar: true,
            auto_hide_navbar: false,
            close_to_tray: true,
            vibe_animation_enabled: true,
            vibe_render_scale: 0.50,
            vibe_style: "aurora".to_string(),
            crossfade_enabled: true,
            ai_content_reduction: false,
            room_server: String::new(),
            fck_enabled: true,
            fck_lite_mode: false,
        }
    }
}

pub fn format_cover(uri: Option<String>, size: &str) -> Option<String> {
    uri.as_deref().map(|s| format_cover_ref(s, size))
}

/// Same as [`format_cover`] for a borrowed source: callers that already hold a
/// `&str` (the `Track` -> DTO path) skip the intermediate clone. Builds the
/// result in one allocation instead of re-growing the source string twice.
pub(crate) fn format_cover_ref(uri: &str, size: &str) -> String {
    let prefix = if uri.starts_with("//") {
        "https:"
    } else if uri.starts_with("http") {
        ""
    } else {
        "https://"
    };
    let mut out = String::with_capacity(prefix.len() + uri.len() + size.len());
    out.push_str(prefix);
    match uri.find("%%") {
        Some(pos) => {
            out.push_str(&uri[..pos]);
            out.push_str(size);
            out.push_str(&uri[pos + 2..]);
        }
        None => out.push_str(uri),
    }
    out
}

/// The cover a track would show at `size`, without cloning the source URI.
pub(crate) fn cover_ref(t: &Track, size: &str) -> Option<String> {
    any_cover(t).map(|u| format_cover_ref(u, size))
}

fn any_cover(t: &Track) -> Option<&str> {
    t.og_image
        .as_deref()
        .or(t.cover_uri.as_deref())
        .or_else(|| {
            t.albums
                .first()
                .and_then(|a| a.og_image.as_deref().or(a.cover_uri.as_deref()))
        })
}

/// `cover.uri` is empty for playlists using an auto-generated "mosaic" cover
/// (no custom art set), so fall back to `og_image`, which Yandex always
/// populates with a rendered cover.
#[flutter_rust_bridge::frb(ignore)]
fn get_playlist_cover(playlist: &mut Playlist) -> Option<String> {
    playlist.cover.uri.take().or_else(|| {
        let og_image = std::mem::take(&mut playlist.og_image);
        (!og_image.is_empty()).then_some(og_image)
    })
}

#[cfg(test)]
mod format_cover_tests {
    use super::format_cover_ref;

    #[test]
    fn replaces_size_template_and_adds_scheme() {
        assert_eq!(
            format_cover_ref("//avatars.yandex.net/a/%%/x", "600x600"),
            "https://avatars.yandex.net/a/600x600/x"
        );
        assert_eq!(
            format_cover_ref("avatars.yandex.net/a/%%", "200x200"),
            "https://avatars.yandex.net/a/200x200"
        );
        assert_eq!(
            format_cover_ref("https://avatars.yandex.net/a/%%", "orig"),
            "https://avatars.yandex.net/a/orig"
        );
        assert_eq!(
            format_cover_ref("https://cdn/plain.jpg", "600x600"),
            "https://cdn/plain.jpg"
        );
    }
}

#[flutter_rust_bridge::frb(unignore)]
#[derive(Debug, Clone, Copy, Serialize, Deserialize, Default, PartialEq, Eq)]
pub enum AudioQuality {
    Low, // lq
    #[default]
    Normal, // nq (192kbps)
    High, // lossless (320kbps or FLAC)
}

#[flutter_rust_bridge::frb(unignore)]
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SearchResultsDto {
    pub tracks: Vec<SimpleTrackDto>,
    pub albums: Vec<SimpleAlbumDto>,
    pub artists: Vec<SimpleArtistDto>,
    pub playlists: Vec<SimplePlaylistDto>,
}

#[flutter_rust_bridge::frb(unignore)]
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct TrackArtistDto {
    pub id: String,
    pub name: String,
}

#[flutter_rust_bridge::frb(ignore)]
impl TrackArtistDto {
    pub fn from_yandex(a: &yandex_music::model::artist::Artist) -> Self {
        Self {
            id: a.id.as_ref().map(|id| id.to_string()).unwrap_or_default(),
            name: a.name.clone().unwrap_or_default(),
        }
    }

    /// Owned counterpart for callers that already consumed the model.
    pub fn from_yandex_owned(mut a: yandex_music::model::artist::Artist) -> Self {
        Self {
            id: a.id.take().unwrap_or_default(),
            name: a.name.take().unwrap_or_default(),
        }
    }
}

#[flutter_rust_bridge::frb(unignore)]
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SimpleTrackDto {
    pub id: String,
    pub title: String,
    pub version: Option<String>,
    pub artists: Vec<TrackArtistDto>,
    pub album: Option<String>,
    pub album_id: Option<String>,
    pub duration_ms: u32,
    pub cover_url: Option<String>,
    pub is_liked: bool,
    pub is_disliked: bool,
    /// True when a FckCensor substitution applies to this track (metadata
    /// patch, manual spoof, or replacement audio). Drives the UI badge.
    pub is_spoofed: bool,
}

/// Playhead neighbourhood: the tracks around the playhead plus the resolved
/// previous/next previews under the real repeat policy.
#[flutter_rust_bridge::frb(unignore)]
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct QueueNeighborhoodDto {
    pub tracks: Vec<SimpleTrackDto>,
    pub previous: Option<SimpleTrackDto>,
    pub next: Option<SimpleTrackDto>,
}

/// One step of a liked-tracks stream sequence.
///
/// The stream marks boundaries explicitly: previously they were empty `Vec`s
/// and the frontend had to tell "sequence starts here" from "the list is
/// really empty" by position.
#[flutter_rust_bridge::frb(unignore)]
#[derive(Debug, Clone)]
pub enum LikedTracksEvent {
    /// A new sequence starts; drop the chunks accumulated so far.
    Reset,
    /// Tracks of the current sequence, in liked order.
    Tracks(Vec<SimpleTrackDto>),
    /// Sequence finished; `total` is how many tracks it carried.
    Done { total: u32 },
}

#[flutter_rust_bridge::frb(ignore)]
impl SimpleTrackDto {
    pub fn from_yandex<S: std::hash::BuildHasher>(
        t: &Track,
        liked_ids: &std::collections::HashSet<String, S>,
        disliked_ids: &std::collections::HashSet<String, S>,
    ) -> Self {
        let track_id_base = t.id.to_base_id();
        let (album_title, album_id) = t
            .albums
            .first()
            .map(|a| (a.title.clone(), a.id.as_ref().map(|id| id.to_string())))
            .unwrap_or((None, None));

        let mut dto = Self {
            id: t.id.clone(),
            title: t.title.clone().unwrap_or_default(),
            version: t.version.clone(),
            artists: t.artists.iter().map(TrackArtistDto::from_yandex).collect(),
            album: album_title,
            album_id,
            duration_ms: t.duration.map(|d| d.as_millis() as u32).unwrap_or(0),
            cover_url: any_cover(t).map(|u| format_cover_ref(u, COVER_SIZE_MEDIUM)),
            is_liked: liked_ids.contains(track_id_base),
            is_disliked: disliked_ids.contains(track_id_base),
            is_spoofed: false,
        };
        crate::spoof::apply_track_dto(&mut dto);
        dto
    }

    pub fn from_yandex_owned<S: std::hash::BuildHasher>(
        mut t: Track,
        liked_ids: &std::collections::HashSet<String, S>,
        disliked_ids: &std::collections::HashSet<String, S>,
    ) -> Self {
        let is_liked = liked_ids.contains(t.id.to_base_id());
        let is_disliked = disliked_ids.contains(t.id.to_base_id());
        let cover_url = any_cover(&t).map(|u| format_cover_ref(u, COVER_SIZE_MEDIUM));
        let (album_title, album_id) = t
            .albums
            .first_mut()
            .map(|a| (a.title.take(), a.id.take().map(|id| id.to_string())))
            .unwrap_or((None, None));

        let mut dto = Self {
            id: t.id,
            title: t.title.take().unwrap_or_default(),
            version: t.version.take(),
            artists: t
                .artists
                .into_iter()
                .map(|mut a| TrackArtistDto {
                    id: a.id.take().map(|id| id.to_string()).unwrap_or_default(),
                    name: a.name.take().unwrap_or_default(),
                })
                .collect(),
            album: album_title,
            album_id,
            duration_ms: t.duration.map(|d| d.as_millis() as u32).unwrap_or(0),
            cover_url,
            is_liked,
            is_disliked,
            is_spoofed: false,
        };
        crate::spoof::apply_track_dto(&mut dto);
        dto
    }
}

#[flutter_rust_bridge::frb(unignore)]
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct TrackDetailsDto {
    pub id: String,
    pub title: String,
    pub artists: Vec<TrackArtistDto>,
    pub album: Option<String>,
    pub label: Option<String>,
    pub music_authors: Vec<String>,
}

#[flutter_rust_bridge::frb(ignore)]
impl TrackDetailsDto {
    pub fn from_yandex(mut t: Track) -> Self {
        let album_title = t.albums.first_mut().and_then(|a| a.title.take());

        // In yandex-music-rs, the label is located in major.name
        let label = t.major.take().map(|m| m.name);

        // Authors are often listed as separate artists or via metadata,
        // but in this simplified view, we take all artists
        let music_authors = t.artists.iter().filter_map(|a| a.name.clone()).collect();

        let mut dto = Self {
            id: t.id,
            title: t.title.take().unwrap_or_default(),
            artists: t
                .artists
                .into_iter()
                .map(|mut a| TrackArtistDto {
                    id: a.id.take().map(|id| id.to_string()).unwrap_or_default(),
                    name: a.name.take().unwrap_or_default(),
                })
                .collect(),
            album: album_title,
            label,
            music_authors,
        };
        crate::spoof::apply_track_details_dto(&mut dto);
        dto
    }
}

#[flutter_rust_bridge::frb(unignore)]
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub enum RepeatModeDto {
    None,
    All,
    Single,
}

/// Active playback context projection. `kind` is one of
/// "playlist"|"album"|"artist"|"track"|"wave"|"standalone"; `title` is only
/// set when the context carried one at load time.
#[flutter_rust_bridge::frb(unignore)]
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PlaybackContextDto {
    pub kind: String,
    pub id: Option<String>,
    pub title: Option<String>,
}

#[flutter_rust_bridge::frb(unignore)]
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct PlaybackState {
    pub is_playing: bool,
    pub is_buffering: bool,
    pub volume: u8,
    pub repeat_mode: RepeatModeDto,
    pub is_shuffled: bool,
    pub queue_count: u32,
    pub queue_index: u32,
    /// Changes whenever the queue is replaced or reordered, even when the new
    /// queue has the same length as the old one.
    pub queue_revision: u32,
    pub current_track: Option<SimpleTrackDto>,
    pub current_wave_seeds: Vec<String>,
    pub codec: Option<String>,
    pub bitrate_kbps: Option<u32>,
    pub bits_per_sample: Option<u32>,
    pub playback_context: Option<PlaybackContextDto>,
}

#[flutter_rust_bridge::frb(unignore)]
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PlaybackProgressDto {
    pub position_ms: u32,
    pub duration_ms: u32,
}

#[flutter_rust_bridge::frb(unignore)]
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct AlbumDetailsDto {
    pub id: String,
    pub title: String,
    pub artists: Vec<TrackArtistDto>,
    pub year: Option<i32>,
    pub cover_url: Option<String>,
    pub tracks: Vec<SimpleTrackDto>,
}

#[flutter_rust_bridge::frb(ignore)]
impl AlbumDetailsDto {
    pub fn from_yandex<S: std::hash::BuildHasher>(
        mut album: Album,
        liked_ids: &std::collections::HashSet<String, S>,
        disliked_ids: &std::collections::HashSet<String, S>,
    ) -> Self {
        let album_id = album.id.unwrap_or(0).to_string();
        let album_title = album.title.take().unwrap_or_default();
        let cover_url = format_cover(album.og_image.take(), "600x600");
        let year = album.year.map(|y| y as i32);
        let artists = album
            .artists
            .into_iter()
            .map(TrackArtistDto::from_yandex_owned)
            .collect();

        let tracks = album
            .volumes
            .into_iter()
            .flatten()
            .map(|t| {
                let mut dto = SimpleTrackDto::from_yandex_owned(t, liked_ids, disliked_ids);
                dto.album = Some(album_title.clone());
                dto.album_id = Some(album_id.clone());
                dto
            })
            .collect();

        let mut dto = Self {
            id: album_id,
            title: album_title,
            artists,
            year,
            cover_url,
            tracks,
        };
        crate::spoof::apply_album_details_dto(&mut dto);
        dto
    }
}

#[flutter_rust_bridge::frb(unignore)]
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ArtistDetailsDto {
    pub id: String,
    pub name: String,
    pub cover_url: Option<String>,
    pub tracks: Vec<SimpleTrackDto>,
    pub total_tracks: u32,
    pub albums: Vec<SimpleAlbumDto>,
    pub likes_count: Option<u32>,
    pub monthly_listeners: Option<u32>,
}

#[flutter_rust_bridge::frb(unignore)]
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SimpleAlbumDto {
    pub id: String,
    pub title: String,
    pub artists: Vec<TrackArtistDto>,
    pub year: Option<i32>,
    pub cover_url: Option<String>,
}

#[flutter_rust_bridge::frb(ignore)]
impl SimpleAlbumDto {
    pub fn from_yandex(mut album: yandex_music::model::album::Album) -> Self {
        let mut dto = Self {
            id: album.id.unwrap_or(0).to_string(),
            title: album.title.take().unwrap_or_default(),
            artists: album
                .artists
                .into_iter()
                .map(TrackArtistDto::from_yandex_owned)
                .collect(),
            cover_url: format_cover(album.og_image.take(), "600x600"),
            year: album.year.map(|y| y as i32),
        };
        crate::spoof::apply_album_dto(&mut dto);
        dto
    }
}

#[flutter_rust_bridge::frb(unignore)]
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SimpleArtistDto {
    pub id: String,
    pub name: String,
    pub cover_url: Option<String>,
    pub likes_count: Option<u32>,
    pub monthly_listeners: Option<u32>,
}

#[flutter_rust_bridge::frb(ignore)]
impl SimpleArtistDto {
    pub fn from_yandex(mut artist: Artist) -> Self {
        let mut dto = Self {
            id: artist.id.take().unwrap_or_default(),
            name: artist.name.take().unwrap_or_default(),
            cover_url: format_cover(artist.cover.and_then(|mut c| c.uri.take()), "600x600"),
            likes_count: artist.likes_count,
            // `artist.ratings.month` is the chart rank, not listeners; only
            // `brief-info` carries the real count (see ArtistDetailsDto).
            monthly_listeners: None,
        };
        crate::spoof::apply_artist_dto(&mut dto);
        dto
    }
}

#[flutter_rust_bridge::frb(unignore)]
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct PlaylistDetailsDto {
    pub kind: u32,
    pub uid: i64,
    pub title: String,
    pub cover_url: Option<String>,
    pub tracks: Vec<SimpleTrackDto>,
    pub track_count: u32,
    pub is_public: bool,
}

#[flutter_rust_bridge::frb(ignore)]
impl PlaylistDetailsDto {
    pub fn from_yandex(mut playlist: Playlist) -> Self {
        let cover_url = format_cover(get_playlist_cover(&mut playlist), "600x600");
        let title = std::mem::take(&mut playlist.title);
        let track_count = playlist.track_count;
        let is_public = playlist.visibility.to_ascii_lowercase().contains("public");

        Self {
            kind: playlist.kind,
            uid: playlist.uid as i64,
            title,
            cover_url,
            tracks: Vec::new(),
            track_count,
            is_public,
        }
    }
}

#[flutter_rust_bridge::frb(unignore)]
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SimplePlaylistDto {
    pub kind: u32,
    pub uid: i64,
    pub title: String,
    pub cover_url: Option<String>,
    pub track_count: u32,
    pub is_public: bool,
}

#[flutter_rust_bridge::frb(ignore)]
impl SimplePlaylistDto {
    pub fn from_yandex(mut playlist: Playlist) -> Self {
        let is_public = playlist.visibility.to_ascii_lowercase().contains("public");
        Self {
            kind: playlist.kind,
            uid: playlist.uid as i64,
            title: std::mem::take(&mut playlist.title),
            cover_url: format_cover(get_playlist_cover(&mut playlist), "600x600"),
            track_count: playlist.track_count,
            is_public,
        }
    }
}

#[flutter_rust_bridge::frb(unignore)]
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SavedStateDto {
    pub track_id: String,
    pub position_ms: u32,
}

#[flutter_rust_bridge::frb(unignore)]
#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct StationCategoryDto {
    pub title: String,
    pub items: Vec<StationItemDto>,
}

#[flutter_rust_bridge::frb(unignore)]
#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
pub struct StationItemDto {
    pub label: String,
    pub seed: String,
}

#[flutter_rust_bridge::frb(unignore)]
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct LyricsProviderSettingDto {
    pub id: String,
    pub name: String,
    pub enabled: bool,
}

/// One manual FckCensor spoof as edited in the UI. `kind` is
/// "track"|"album"|"artist". Absent (`None`) fields keep the catalog
/// values; an empty `artists` list clears them.
#[flutter_rust_bridge::frb(unignore)]
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct EntitySpoofDto {
    pub kind: String,
    pub id: String,
    pub title: Option<String>,
    pub artists: Option<Vec<TrackArtistDto>>,
    pub cover_url: Option<String>,
    /// Track-only: direct audio URL replacing the catalog stream.
    pub audio_url: Option<String>,
    /// Track-only: managed local audio file path (set by Rust when a file
    /// is picked in the UI, echoed back for display).
    pub audio_path: Option<String>,
    /// True when the user stored a manual spoof for this entity.
    pub has_local: bool,
    /// True when the remote automatic list has an entry for this entity.
    pub has_auto: bool,
    /// True when the user opted this entity out of the remote layer.
    pub auto_disabled: bool,
}

/// FckCensor state snapshot for the settings screen.
#[flutter_rust_bridge::frb(unignore)]
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SpoofInfoDto {
    pub remote_tracks: u32,
    pub remote_albums: u32,
    pub remote_audios: u32,
}

#[flutter_rust_bridge::frb(unignore)]
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct LyricsWordDto {
    pub text: String,
    pub start_ms: i64,
    pub end_ms: i64,
}

#[flutter_rust_bridge::frb(unignore)]
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct LyricsLineDto {
    pub start_ms: i64,
    pub text: String,
    pub words: Vec<LyricsWordDto>,
}

#[flutter_rust_bridge::frb(unignore)]
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct LyricItemDto {
    /// Start of the item on the track timeline.
    pub time_ms: i64,
    /// How long the item stays current: the text of a line, or a pause.
    pub duration_ms: i64,
    /// `None` means a pause/timer between lines, not a lyric line.
    pub line: Option<LyricsLineDto>,
}

#[flutter_rust_bridge::frb(unignore)]
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct LyricsResultDto {
    pub timeline: Vec<LyricItemDto>,
    pub provider_name: String,
}

#[flutter_rust_bridge::frb(unignore)]
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct UserAccountDto {
    pub uid: i64,
    pub login: String,
    pub full_name: Option<String>,
    pub display_name: Option<String>,
    pub has_plus: bool,
    pub avatar_url: Option<String>,
}

#[flutter_rust_bridge::frb(ignore)]
impl UserAccountDto {
    pub fn from_yandex(
        status: yandex_music::model::account::status::AccountStatus,
        avatar_url: Option<String>,
    ) -> Self {
        Self {
            uid: status.account.uid.unwrap_or(0) as i64,
            login: status.account.login.unwrap_or_default(),
            full_name: status.account.full_name,
            display_name: status.account.display_name,
            has_plus: status.plus.has_plus,
            avatar_url,
        }
    }
}

#[flutter_rust_bridge::frb(unignore)]
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct BandDto {
    pub frequency: f32,
    pub gain_db: f32,
    pub index: u32,
}

#[flutter_rust_bridge::frb(unignore)]
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct EqualizerDto {
    pub enabled: bool,
    pub bands: Vec<BandDto>,
}

#[flutter_rust_bridge::frb(unignore)]
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct EffectParamDto {
    pub name: String,
    pub value: f32,
    pub default_value: f32,
    pub min: f32,
    pub max: f32,
    pub step: f32,
    pub unit: String,
    pub index: u32,
}

#[flutter_rust_bridge::frb(unignore)]
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct AudioEffectDto {
    pub id: String,
    pub name: String,
    pub enabled: bool,
    pub params: Vec<EffectParamDto>,
}

#[flutter_rust_bridge::frb(unignore)]
#[derive(thiserror::Error, Debug)]
pub enum AppError {
    #[error("API error: {0}")]
    ApiError(String),
    #[error("Database error: {0}")]
    DbError(String),
    #[error("Invalid token or session expired")]
    Unauthorized,
    #[error("Invalid token")]
    InvalidToken,
    #[error("Network error: please check your connection")]
    NetworkError,
    #[error("Resource not found: {0}")]
    NotFound(String),
    #[error("Rate limited: too many requests")]
    RateLimited,
    #[error("IO error: {0}")]
    IoError(String),
    #[error("Unknown error: {0}")]
    Unknown(String),
}

/// Only the music API host answers 401 for a bad token. A 401 from a CDN or
/// avatar host means the URL is stale, not that the session died — treating it
/// as an auth failure logged users out mid-track.
const AUTH_HOST: &str = "api.music.yandex.net";

/// True when [host] is (or cannot be determined to be anything but) the auth
/// host; an unknown host keeps the previous, conservative behaviour.
fn is_auth_host_str(host: Option<&str>) -> bool {
    host.is_none_or(|h| h == AUTH_HOST)
}

/// True when [url] is (or cannot be determined to be anything but) the auth
/// host; an unknown URL keeps the previous, conservative behaviour.
fn is_auth_host(url: Option<&reqwest::Url>) -> bool {
    is_auth_host_str(url.and_then(|u| u.host_str()))
}

impl From<yandex_music::error::ClientError> for AppError {
    fn from(err: yandex_music::error::ClientError) -> Self {
        match err {
            yandex_music::error::ClientError::RequestError { error } => {
                let s = error.to_string();
                if s.contains("401") && is_auth_host(error.url()) {
                    AppError::Unauthorized
                } else if s.contains("404") {
                    AppError::NotFound(s)
                } else if s.contains("429") {
                    AppError::RateLimited
                } else if s.contains("timeout") || s.contains("connection") {
                    AppError::NetworkError
                } else {
                    AppError::ApiError(s)
                }
            }
            yandex_music::error::ClientError::YandexMusicError { error } => {
                AppError::ApiError(error.message.unwrap_or(error.name))
            }
            yandex_music::error::ClientError::JsonParseError { error } => {
                AppError::Unknown(format!("Deserialization error: {}", error))
            }
            _ => AppError::Unknown(err.to_string()),
        }
    }
}

impl From<rusqlite::Error> for AppError {
    fn from(err: rusqlite::Error) -> Self {
        AppError::DbError(err.to_string())
    }
}

impl From<reqwest::Error> for AppError {
    fn from(err: reqwest::Error) -> Self {
        let s = err.to_string();
        if s.contains("401") && is_auth_host(err.url()) {
            AppError::Unauthorized
        } else if s.contains("404") {
            AppError::NotFound(s)
        } else if s.contains("429") {
            AppError::RateLimited
        } else if s.contains("timeout") || s.contains("connection") {
            AppError::NetworkError
        } else {
            AppError::ApiError(s)
        }
    }
}

impl From<std::io::Error> for AppError {
    fn from(err: std::io::Error) -> Self {
        AppError::IoError(err.to_string())
    }
}

impl From<Box<dyn std::error::Error + Send + Sync>> for AppError {
    fn from(err: Box<dyn std::error::Error + Send + Sync>) -> Self {
        // `send_with_retry` boxes an [HttpStatusError](crate::http::HttpStatusError)
        // that still knows its host: apply the same host rule as the typed
        // branches above instead of string matching, so a stale CDN link's
        // 401 is not mistaken for a dead session.
        if let Some(e) = err.downcast_ref::<crate::http::HttpStatusError>() {
            return match e.status {
                401 if is_auth_host_str(e.host.as_deref()) => AppError::Unauthorized,
                404 => AppError::NotFound(e.to_string()),
                429 => AppError::RateLimited,
                _ => AppError::ApiError(e.to_string()),
            };
        }
        let s = err.to_string();
        // Same host rule as above, for errors that still carry their request.
        let auth_401 = err
            .downcast_ref::<reqwest::Error>()
            .is_none_or(|e| is_auth_host(e.url()));
        if (s.contains("401") || s.contains("unauthorized")) && auth_401 {
            AppError::Unauthorized
        } else if s.contains("404") || s.contains("not found") {
            AppError::NotFound(s)
        } else if s.contains("429") || s.contains("too many requests") {
            AppError::RateLimited
        } else if s.contains("timeout") || s.contains("connection") {
            AppError::NetworkError
        } else {
            AppError::ApiError(s)
        }
    }
}

#[cfg(test)]
mod boxed_401_tests {
    use super::AppError;
    use crate::http::HttpStatusError;

    fn boxed(status: u16, host: &str) -> Box<dyn std::error::Error + Send + Sync> {
        Box::new(HttpStatusError {
            status,
            host: Some(host.to_string()),
        })
    }

    #[test]
    fn boxed_401_from_auth_host_is_unauthorized() {
        assert!(matches!(
            AppError::from(boxed(401, "api.music.yandex.net")),
            AppError::Unauthorized
        ));
    }

    #[test]
    fn boxed_401_from_cdn_host_is_not_unauthorized() {
        // A stale signed download link answers 401 without the session dying.
        assert!(!matches!(
            AppError::from(boxed(401, "strm.yandex.net")),
            AppError::Unauthorized
        ));
    }
}
