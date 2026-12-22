//! Playlist summary/details payloads and their Yandex model mapping.

use serde::{Deserialize, Serialize};
use yandex_music::model::playlist::Playlist;

use super::cover::{COVER_SIZE_MEDIUM, format_cover, playlist_cover_url};
use super::track::SimpleTrackDto;

/// Well-known system playlist kind: the liked-tracks collection.
pub(crate) const LIKED_TRACKS_PLAYLIST_KIND: u32 = 3;

/// Well-known system playlist kind: the Likes collection, also the default
/// upload target for UGC tracks.
pub(crate) const LIKES_PLAYLIST_KIND: u32 = 1000;

/// Short playlist card used by lists and menus.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SimplePlaylistDto {
    /// Playlist kind: unique numeric playlist identifier passed back to all
    /// playlist operations.
    pub kind: u32,
    /// Owner uid.
    pub uid: i64,
    /// Playlist title.
    pub title: String,
    /// Cover URL sized for list rows.
    pub cover_url: Option<String>,
    /// Number of tracks in the playlist.
    pub track_count: u32,
    /// True when the playlist is visible to other users.
    pub is_public: bool,
}

impl SimplePlaylistDto {
    pub(crate) fn from_yandex(mut playlist: Playlist) -> Self {
        let is_public = playlist.visibility.to_ascii_lowercase().contains("public");
        Self {
            kind: playlist.kind,
            uid: playlist.uid as i64,
            title: std::mem::take(&mut playlist.title),
            cover_url: format_cover(playlist_cover_url(&mut playlist), COVER_SIZE_MEDIUM),
            track_count: playlist.track_count,
            is_public,
        }
    }
}

/// Full playlist view: metadata plus its tracks.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlaylistDetailsDto {
    /// Playlist kind: unique numeric playlist identifier.
    pub kind: u32,
    /// Owner uid.
    pub uid: i64,
    /// Playlist title.
    pub title: String,
    /// Cover URL sized for the header.
    pub cover_url: Option<String>,
    /// Tracks in playlist order, already filtered by the search query when
    /// one was supplied.
    pub tracks: Vec<SimpleTrackDto>,
    /// Number of tracks in the full playlist (before filtering).
    pub track_count: u32,
    /// True when the playlist is visible to other users.
    pub is_public: bool,
}

impl PlaylistDetailsDto {
    pub(crate) fn from_yandex(mut playlist: Playlist) -> Self {
        let cover_url = format_cover(playlist_cover_url(&mut playlist), COVER_SIZE_MEDIUM);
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
