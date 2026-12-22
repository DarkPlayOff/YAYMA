//! FckCensor automatic/manual substitution payloads.

use serde::{Deserialize, Serialize};

use super::track::TrackArtistDto;

/// Entity type a spoof applies to. Serialized lowercase in persistence keys.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SpoofKind {
    /// A single track.
    Track,
    /// An album.
    Album,
    /// An artist.
    Artist,
}

impl SpoofKind {
    /// Lowercase key used by the spoof storage and remote list.
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Track => "track",
            Self::Album => "album",
            Self::Artist => "artist",
        }
    }
}

/// One manual FckCensor spoof as edited in the UI. Absent (`None`) fields
/// keep the catalog values; an empty `artists` list clears them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EntitySpoofDto {
    /// Which kind of entity this spoof belongs to.
    pub kind: SpoofKind,
    /// Entity id (bare or composite; Rust normalizes to base id).
    pub id: String,
    /// Replacement title; `None` keeps the catalog title.
    pub title: Option<String>,
    /// Replacement artists; `None` keeps the catalog artists.
    pub artists: Option<Vec<TrackArtistDto>>,
    /// Replacement cover URL; `None` keeps the catalog cover.
    pub cover_url: Option<String>,
    /// Track-only: direct audio URL replacing the catalog stream.
    pub audio_url: Option<String>,
    /// Track-only: managed local audio file path (set by Rust when a file is
    /// picked in the UI, echoed back for display).
    pub audio_path: Option<String>,
    /// True when the user stored a manual spoof for this entity.
    pub has_local: bool,
    /// True when the remote automatic list has an entry for this entity.
    pub has_auto: bool,
    /// True when the user opted this entity out of the remote layer.
    pub auto_disabled: bool,
}

/// FckCensor state snapshot for the settings screen.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpoofInfoDto {
    /// Number of tracks in the cached remote automatic list.
    pub remote_tracks: u32,
    /// Number of albums in the cached remote automatic list.
    pub remote_albums: u32,
    /// Number of replacement audio URLs in the cached remote list.
    pub remote_audios: u32,
}
