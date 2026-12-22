//! Bridge methods for the liked library, playlists and UGC uploads. All logic
//! lives in `crate::library`.

use crate::app::AppContext;
use crate::error::AppError;
use crate::frb_generated::StreamSink;
use crate::model::{
    LikedTracksEvent, SimpleAlbumDto, SimpleArtistDto, SimplePlaylistDto, SimpleTrackDto,
};

impl AppContext {
    /// Whether `track_id` is currently in the liked cache.
    pub async fn is_track_liked(&self, track_id: String) -> bool {
        crate::library::is_track_liked(self, &track_id).await
    }

    /// Whether `track_id` is currently in the disliked cache.
    pub async fn is_track_disliked(&self, track_id: String) -> bool {
        crate::library::is_track_disliked(self, &track_id).await
    }

    /// Disliked tracks, newest dislike first (falls back to the persisted
    /// list when offline).
    pub async fn get_disliked_tracks(&self) -> Result<Vec<SimpleTrackDto>, AppError> {
        crate::library::get_disliked_tracks(self).await
    }

    /// Toggles the like state with an optimistic update, rolled back on API
    /// failure.
    pub async fn toggle_like(&self, track_id: String) -> Result<(), AppError> {
        crate::library::toggle_like(self, track_id).await
    }

    /// Toggles the dislike state with an optimistic update, rolled back on API
    /// failure.
    pub async fn toggle_dislike(&self, track_id: String) -> Result<(), AppError> {
        crate::library::toggle_dislike(self, track_id).await
    }

    /// Uploads a local audio file as a UGC track, optionally binding it to a
    /// playlist (`None` targets the Likes upload playlist).
    pub async fn upload_user_track(
        &self,
        file_path: String,
        playlist_kind: Option<u32>,
    ) -> Result<(), AppError> {
        crate::library::upload_user_track(self, file_path, playlist_kind).await
    }

    /// All playlists of the signed-in account.
    pub async fn get_playlists(&self) -> Result<Vec<SimplePlaylistDto>, AppError> {
        crate::library::get_playlists(self).await
    }

    /// Subset of `kinds` whose playlists already contain `track_id`.
    pub async fn get_playlists_containing_track(
        &self,
        kinds: Vec<u32>,
        track_id: String,
    ) -> Result<Vec<u32>, AppError> {
        crate::library::get_playlists_containing_track(self, kinds, &track_id).await
    }

    /// Albums the user liked.
    pub async fn get_liked_albums(&self) -> Result<Vec<SimpleAlbumDto>, AppError> {
        crate::library::get_liked_albums(self).await
    }

    /// Artists the user liked.
    pub async fn get_liked_artists(&self) -> Result<Vec<SimpleArtistDto>, AppError> {
        crate::library::get_liked_artists(self).await
    }

    /// Likes an album optimistically, rolling back on API failure.
    pub async fn add_liked_album(&self, album_id: u32) -> Result<(), AppError> {
        crate::library::add_liked_album(self, album_id).await
    }

    /// Removes an album like optimistically, rolling back on API failure.
    pub async fn remove_liked_album(&self, album_id: u32) -> Result<(), AppError> {
        crate::library::remove_liked_album(self, album_id).await
    }

    /// Likes an artist optimistically, rolling back on API failure.
    pub async fn add_liked_artist(&self, artist_id: String) -> Result<(), AppError> {
        crate::library::add_liked_artist(self, artist_id).await
    }

    /// Removes an artist like optimistically, rolling back on API failure.
    pub async fn remove_liked_artist(&self, artist_id: String) -> Result<(), AppError> {
        crate::library::remove_liked_artist(self, artist_id).await
    }

    /// Adds a track to the playlist `kind` (`album_id` is required by the
    /// composite `id:album` like API when known).
    pub async fn add_track_to_playlist(
        &self,
        kind: u32,
        track_id: String,
        album_id: Option<u32>,
    ) -> Result<(), AppError> {
        crate::library::add_track_to_playlist(self, kind, track_id, album_id).await
    }

    /// Removes a track from the playlist `kind`.
    pub async fn remove_track_from_playlist(
        &self,
        kind: u32,
        track_id: String,
        album_id: Option<u32>,
    ) -> Result<(), AppError> {
        crate::library::remove_track_from_playlist(self, kind, track_id, album_id).await
    }

    /// Creates a playlist. The title is trimmed and validated (1..=200 chars).
    pub async fn create_playlist(&self, title: String, is_public: bool) -> Result<(), AppError> {
        crate::library::create_playlist(self, title, is_public).await
    }

    /// Deletes the playlist `kind`.
    pub async fn delete_playlist(&self, kind: u32) -> Result<(), AppError> {
        crate::library::delete_playlist(self, kind).await
    }

    /// Renames the playlist `kind` (validated like creation; unchanged title
    /// is a no-op).
    pub async fn rename_playlist(&self, kind: u32, new_title: String) -> Result<(), AppError> {
        crate::library::rename_playlist(self, kind, new_title).await
    }

    /// Changes playlist visibility (`true` = public).
    pub async fn set_playlist_visibility(
        &self,
        kind: u32,
        is_public: bool,
    ) -> Result<(), AppError> {
        crate::library::set_playlist_visibility(self, kind, is_public).await
    }

    /// Moves a track inside playlist `kind` from `from_index` to `to_index`.
    pub async fn move_track_in_playlist(
        &self,
        kind: u32,
        from_index: u32,
        to_index: u32,
        track_id: String,
        album_id: Option<u32>,
    ) -> Result<(), AppError> {
        crate::library::move_track_in_playlist(self, kind, from_index, to_index, track_id, album_id)
            .await
    }

    /// Streams the liked tracks in sequences of `Reset`, `Tracks` chunks and
    /// `Done`, re-emitting on library changes. `query` filters by
    /// title/artists/album.
    pub async fn liked_tracks_stream(
        &self,
        sink: StreamSink<LikedTracksEvent>,
        query: Option<String>,
    ) {
        crate::library::run_liked_tracks_stream(self, query, |event| sink.add(event).is_ok()).await;
    }
}
