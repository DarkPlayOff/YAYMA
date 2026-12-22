//! Track, album and artist payloads with their Yandex model mapping.

use serde::{Deserialize, Serialize};
use yandex_music::model::album::Album;
use yandex_music::model::artist::Artist;
use yandex_music::model::track::Track;

use super::cover::{COVER_SIZE_MEDIUM, any_cover, format_cover, format_cover_ref};
use crate::util::track::CleanId;

/// Compact artist reference inside tracks/albums.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrackArtistDto {
    /// Yandex artist id; empty when the source entry carried none.
    pub id: String,
    /// Artist display name.
    pub name: String,
}

impl TrackArtistDto {
    pub(crate) fn from_yandex(a: &Artist) -> Self {
        Self {
            id: a.id.as_ref().map(|id| id.to_string()).unwrap_or_default(),
            name: a.name.clone().unwrap_or_default(),
        }
    }

    /// Owned counterpart for callers that already consumed the model.
    pub(crate) fn from_yandex_owned(mut a: Artist) -> Self {
        Self {
            id: a.id.take().unwrap_or_default(),
            name: a.name.take().unwrap_or_default(),
        }
    }
}

/// List-row track projection shared by search, library, playback and queue.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SimpleTrackDto {
    /// Track id (may carry an `:album` suffix).
    pub id: String,
    /// Track title.
    pub title: String,
    /// Version/remix suffix, when the track has one.
    pub version: Option<String>,
    /// Track artists.
    pub artists: Vec<TrackArtistDto>,
    /// Title of the first album, when available.
    pub album: Option<String>,
    /// Numeric album id of the first album, when available.
    pub album_id: Option<u32>,
    /// Track duration in milliseconds (0 when unknown).
    pub duration_ms: u32,
    /// Cover URL sized for list rows (`600x600`).
    pub cover_url: Option<String>,
    /// True when the track is in the liked collection.
    pub is_liked: bool,
    /// True when the track is in the disliked collection.
    pub is_disliked: bool,
    /// True when a FckCensor substitution applies to this track (metadata
    /// patch, manual spoof, or replacement audio). Drives the UI badge.
    pub is_spoofed: bool,
}

impl SimpleTrackDto {
    pub(crate) fn from_yandex<S: std::hash::BuildHasher>(
        t: &Track,
        liked_ids: &std::collections::HashSet<String, S>,
        disliked_ids: &std::collections::HashSet<String, S>,
    ) -> Self {
        let track_id_base = t.id.to_base_id();
        let (album_title, album_id) = t
            .albums
            .first()
            .map(|a| (a.title.clone(), a.id))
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

    pub(crate) fn from_yandex_owned<S: std::hash::BuildHasher>(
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
            .map(|a| (a.title.take(), a.id))
            .unwrap_or((None, None));

        let mut dto = Self {
            id: t.id,
            title: t.title.take().unwrap_or_default(),
            version: t.version.take(),
            artists: t
                .artists
                .into_iter()
                .map(TrackArtistDto::from_yandex_owned)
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

/// Extended track metadata shown in the track details dialog.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrackDetailsDto {
    /// Track id.
    pub id: String,
    /// Track title.
    pub title: String,
    /// Track artists.
    pub artists: Vec<TrackArtistDto>,
    /// Album title.
    pub album: Option<String>,
    /// Label name (`major.name`).
    pub label: Option<String>,
    /// Music authors (artists with a name).
    pub music_authors: Vec<String>,
}

impl TrackDetailsDto {
    pub(crate) fn from_yandex(mut t: Track) -> Self {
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
                .map(TrackArtistDto::from_yandex_owned)
                .collect(),
            album: album_title,
            label,
            music_authors,
        };
        crate::spoof::apply_track_details_dto(&mut dto);
        dto
    }
}

/// Compact album card used by search and artist pages.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SimpleAlbumDto {
    /// Numeric album id as a string.
    pub id: String,
    /// Album title.
    pub title: String,
    /// Album artists.
    pub artists: Vec<TrackArtistDto>,
    /// Release year.
    pub year: Option<i32>,
    /// Cover URL sized for list rows (`600x600`).
    pub cover_url: Option<String>,
}

impl SimpleAlbumDto {
    pub(crate) fn from_yandex(mut album: Album) -> Self {
        let mut dto = Self {
            id: album.id.unwrap_or(0).to_string(),
            title: album.title.take().unwrap_or_default(),
            artists: album
                .artists
                .into_iter()
                .map(TrackArtistDto::from_yandex_owned)
                .collect(),
            cover_url: format_cover(album.og_image.take(), COVER_SIZE_MEDIUM),
            year: album.year.map(i32::from),
        };
        crate::spoof::apply_album_dto(&mut dto);
        dto
    }
}

/// Album page payload.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AlbumDetailsDto {
    /// Numeric album id as a string.
    pub id: String,
    /// Album title.
    pub title: String,
    /// Album artists.
    pub artists: Vec<TrackArtistDto>,
    /// Release year.
    pub year: Option<i32>,
    /// Cover URL sized for the header (`600x600`).
    pub cover_url: Option<String>,
    /// Album tracks in disc/volume order.
    pub tracks: Vec<SimpleTrackDto>,
}

impl AlbumDetailsDto {
    pub(crate) fn from_yandex<S: std::hash::BuildHasher>(
        mut album: Album,
        liked_ids: &std::collections::HashSet<String, S>,
        disliked_ids: &std::collections::HashSet<String, S>,
    ) -> Self {
        let album_id = album.id.unwrap_or(0).to_string();
        let album_numeric_id = album.id;
        let album_title = album.title.take().unwrap_or_default();
        let cover_url = format_cover(album.og_image.take(), COVER_SIZE_MEDIUM);
        let year = album.year.map(i32::from);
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
                dto.album_id = album_numeric_id;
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

/// Compact artist card used by search and likes lists.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SimpleArtistDto {
    /// Yandex artist id.
    pub id: String,
    /// Artist name.
    pub name: String,
    /// Cover URL sized for list rows (`600x600`).
    pub cover_url: Option<String>,
    /// Likes count when the API provided it.
    pub likes_count: Option<u32>,
    /// Monthly listeners; only filled by the detailed endpoint.
    pub monthly_listeners: Option<u32>,
}

impl SimpleArtistDto {
    pub(crate) fn from_yandex(mut artist: Artist) -> Self {
        let mut dto = Self {
            id: artist.id.take().unwrap_or_default(),
            name: artist.name.take().unwrap_or_default(),
            cover_url: format_cover(
                artist.cover.and_then(|mut c| c.uri.take()),
                COVER_SIZE_MEDIUM,
            ),
            likes_count: artist.likes_count,
            // `artist.ratings.month` is the chart rank, not listeners; only
            // `brief-info` carries the real count (see ArtistDetailsDto).
            monthly_listeners: None,
        };
        crate::spoof::apply_artist_dto(&mut dto);
        dto
    }
}

/// Artist page payload with a paginated track list.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ArtistDetailsDto {
    /// Yandex artist id.
    pub id: String,
    /// Artist name.
    pub name: String,
    /// Cover URL sized for the header (`600x600`).
    pub cover_url: Option<String>,
    /// Requested page of popular tracks.
    pub tracks: Vec<SimpleTrackDto>,
    /// Total number of tracks known to the API.
    pub total_tracks: u32,
    /// Artist albums (filled on the first page only).
    pub albums: Vec<SimpleAlbumDto>,
    /// Likes count when the API provided it.
    pub likes_count: Option<u32>,
    /// Monthly listeners from `brief-info` when available.
    pub monthly_listeners: Option<u32>,
}
