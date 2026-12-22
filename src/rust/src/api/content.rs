//! Bridge methods for catalog browsing, downloads and lyrics. All business
//! logic lives in `crate::content`, `crate::download` and `crate::lyrics`.

use crate::app::AppContext;
use crate::error::AppError;
use crate::model::{
    AlbumDetailsDto, ArtistDetailsDto, LyricsProviderId, LyricsProviderSettingDto, LyricsResultDto,
    PlaylistDetailsDto, SearchResultsDto, StationCategoryDto, TrackDetailsDto,
};

impl AppContext {
    /// Searches tracks, albums, artists and playlists in one request.
    pub async fn search(&self, query: String) -> Result<SearchResultsDto, AppError> {
        crate::content::search(self, query).await
    }

    /// Extended metadata for the track details dialog.
    pub async fn get_track_details(&self, track_id: String) -> Result<TrackDetailsDto, AppError> {
        crate::content::get_track_details(self, track_id).await
    }

    /// Album page with its tracks (including FckCensor-restored volumes).
    pub async fn get_album_details(&self, album_id: u32) -> Result<AlbumDetailsDto, AppError> {
        crate::content::get_album_details(self, album_id).await
    }

    /// Artist page: one page of popular tracks plus albums on the first page.
    pub async fn get_artist_details(
        &self,
        artist_id: String,
        page: u32,
        page_size: u32,
    ) -> Result<ArtistDetailsDto, AppError> {
        crate::content::get_artist_details(self, artist_id, page, page_size).await
    }

    /// Playlist page with its full track list, optionally filtered by `query`.
    pub async fn get_playlist_details(
        &self,
        kind: u32,
        query: Option<String>,
    ) -> Result<PlaylistDetailsDto, AppError> {
        crate::content::get_playlist_details(self, kind, query).await
    }

    /// Fetches all rotor wave stations grouped into UI categories.
    pub async fn fetch_wave_stations(&self) -> Result<Vec<StationCategoryDto>, AppError> {
        crate::content::fetch_wave_stations(self).await
    }

    /// Overrides the download directory used for file downloads (`None`
    /// clears the override and falls back to the system Downloads folder).
    pub async fn set_download_path(&self, path: Option<String>) -> Result<(), AppError> {
        let mut db = self.core.db.lock().await;
        match path {
            Some(path) => db.save_download_path(&path).await?,
            None => db.save_download_path("").await?,
        }
        Ok(())
    }

    /// Returns the configured download directory override, if any.
    pub async fn get_download_path(&self) -> Result<Option<String>, AppError> {
        self.core.db.lock().await.load_download_path().await
    }

    /// Downloads tracks into the offline cache (`to_cache`) or as tagged files
    /// into the downloads directory (optionally inside `collection_name`).
    /// Returns the written paths in input order; failed tracks are reported
    /// through `AppEvent` download events and the first error is returned.
    pub async fn download_tracks(
        &self,
        track_ids: Vec<String>,
        to_cache: bool,
        collection_name: Option<String>,
    ) -> Result<Vec<String>, AppError> {
        crate::download::download_tracks(self, track_ids, to_cache, collection_name).await
    }

    /// Deletes one downloaded track from the offline cache.
    pub async fn delete_downloaded_track(&self, track_id: String) -> Result<(), AppError> {
        crate::download::delete_downloaded_track(self, track_id).await
    }

    /// Deletes several downloaded tracks in one call, ignoring per-track
    /// failures and returning how many were removed.
    pub async fn delete_downloaded_tracks(&self, track_ids: Vec<String>) -> u32 {
        crate::download::delete_downloaded_tracks(self, track_ids).await
    }

    /// All track ids currently stored in the offline cache.
    pub async fn get_downloaded_track_ids(&self) -> Vec<String> {
        crate::download::get_downloaded_track_ids(self).await
    }

    /// Fetches lyrics for a track, racing word-sync-capable providers first
    /// and falling back to Yandex Music. `Ok(None)` means no provider has
    /// lyrics (or the track is instrumental); a transient provider failure is
    /// returned as a typed error so the caller can retry after a TTL.
    pub async fn get_lyrics(&self, track_id: String) -> Result<Option<LyricsResultDto>, AppError> {
        crate::lyrics::service::fetch_lyrics(self, track_id).await
    }

    /// Settings rows for the toggleable lyrics providers (Yandex excluded).
    pub async fn get_lyrics_provider_settings(&self) -> Vec<LyricsProviderSettingDto> {
        crate::lyrics::service::get_lyrics_provider_settings(self).await
    }

    /// Enables or disables one lyrics provider. Yandex Music is always-on and
    /// cannot be disabled.
    pub async fn set_lyrics_provider_enabled(
        &self,
        provider: LyricsProviderId,
        enabled: bool,
    ) -> Result<(), AppError> {
        crate::lyrics::service::set_lyrics_provider_enabled(self, provider, enabled).await
    }
}
