//! Search results payload.

use serde::{Deserialize, Serialize};

use super::playlists::SimplePlaylistDto;
use super::track::{SimpleAlbumDto, SimpleArtistDto, SimpleTrackDto};

/// Combined search response split by entity type.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SearchResultsDto {
    /// Matching tracks.
    pub tracks: Vec<SimpleTrackDto>,
    /// Matching albums.
    pub albums: Vec<SimpleAlbumDto>,
    /// Matching artists.
    pub artists: Vec<SimpleArtistDto>,
    /// Matching playlists.
    pub playlists: Vec<SimplePlaylistDto>,
}
