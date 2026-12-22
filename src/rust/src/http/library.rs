use super::*;
use yandex_music::api::{
    album::get_album::GetAlbumOptions,
    artist::{
        get_artist::GetArtistOptions, get_artist_albums::GetArtistAlbumsOptions,
        get_artist_brief_info::GetArtistBriefInfoOptions, get_artist_tracks::ArtistTracksOptions,
    },
    collection::{
        get_liked_albums::GetLikedAlbumsOptions, get_liked_artists::GetLikedArtistsOptions,
    },
    playlist::get_playlists::GetPlaylistsOptions,
    search::get_search::SearchOptions,
    track::get_lyrics::GetLyricsOptions,
};
use yandex_music::model::{
    album::Album,
    artist::Artist,
    info::{lyrics::LyricsFormat, pager::Pager},
    playlist::Playlist,
    search::Search,
    track::Track,
};

impl ApiService {
    pub async fn search(&self, query: &str) -> Result<Search> {
        let opts = SearchOptions::new(query);
        Ok(self.client.search(&opts).await?)
    }

    pub async fn fetch_liked_tracks(&self) -> Result<Playlist> {
        self.fetch_first(
            self.client.get_playlists(
                &GetPlaylistsOptions::new(self.user_id)
                    .kinds([crate::model::playlists::LIKED_TRACKS_PLAYLIST_KIND])
                    .with_tracks(true),
            ),
        )
        .await
    }

    pub async fn fetch_liked_albums(&self) -> Result<Vec<Album>> {
        Ok(self
            .client
            .get_liked_albums(&GetLikedAlbumsOptions::new(self.user_id))
            .await?)
    }

    pub async fn fetch_liked_artists(&self) -> Result<Vec<Artist>> {
        Ok(self
            .client
            .get_liked_artists(&GetLikedArtistsOptions::new(self.user_id))
            .await?)
    }

    pub async fn fetch_lyrics(
        &self,
        track_id: String,
        format: LyricsFormat,
    ) -> Result<Option<String>> {
        Ok(self
            .client
            .get_lyrics_text(&GetLyricsOptions::new(track_id, format))
            .await?)
    }

    pub async fn fetch_album_with_tracks(&self, album_id: u32) -> Result<Album> {
        let opts = GetAlbumOptions::new(album_id).with_tracks();
        Ok(self.client.get_album(&opts).await?)
    }

    pub async fn fetch_artist(
        &self,
        artist_id: String,
    ) -> Result<yandex_music::model::artist::Artist> {
        let opts = GetArtistOptions::new(artist_id);
        Ok(self.client.get_artist(&opts).await?.artist)
    }

    /// Monthly listeners live on `brief-info` (`stats.lastMonthListeners`),
    /// not in `artist.ratings.month`, which is the chart rating position.
    pub async fn fetch_artist_monthly_listeners(&self, artist_id: String) -> Result<Option<u32>> {
        let opts = GetArtistBriefInfoOptions::new(artist_id);
        Ok(self
            .client
            .get_artist_brief_info(&opts)
            .await?
            .stats
            .map(|s| s.last_month_listeners))
    }

    pub async fn fetch_artist_albums(
        &self,
        artist_id: String,
        page: u32,
        page_size: u32,
    ) -> Result<Vec<Album>> {
        let opts = GetArtistAlbumsOptions::new(artist_id)
            .page(page)
            .page_size(page_size);
        Ok(self.client.get_artist_albums(&opts).await?.albums)
    }

    pub async fn fetch_artist_tracks_paginated(
        &self,
        artist_id: String,
        page: u32,
        page_size: u32,
    ) -> Result<(Vec<Track>, Pager)> {
        let opts = ArtistTracksOptions::new(artist_id)
            .page(page)
            .page_size(page_size);
        let result = self.client.get_artist_tracks(&opts).await?;
        Ok((result.tracks, result.pager))
    }
}
