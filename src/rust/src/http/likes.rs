use super::*;
use yandex_music::api::{
    album::{add_liked_album::AddLikedAlbumOptions, remove_liked_album::RemoveLikedAlbumOptions},
    artist::{
        add_disliked_artist::AddDislikedArtistOptions, add_liked_artist::AddLikedArtistOptions,
        remove_disliked_artist::RemoveDislikedArtistOptions,
        remove_liked_artist::RemoveLikedArtistOptions,
    },
    collection::sync_liked_tracks::{LikedTracksSync as LibrarySync, SyncLikedTracksOptions},
    playlist::{
        add_liked_playlist::AddLikedPlaylistOptions,
        remove_liked_playlist::RemoveLikedPlaylistOptions,
    },
    track::{
        add_disliked_tracks::AddDislikedTracksOptions, add_liked_tracks::AddLikedTracksOptions,
        get_disliked_tracks::GetDislikedTracksOptions,
        remove_disliked_tracks::RemoveDislikedTracksOptions,
        remove_liked_tracks::RemoveLikedTracksOptions,
    },
};

impl ApiService {
    pub async fn add_like_track(&self, track_id: String) -> Result<()> {
        let opts = AddLikedTracksOptions::new(self.user_id, vec![track_id]);
        // yandex_music crate returns Err if the response JSON has no `revision`
        // (InvalidValue), so `?` here rejects non-OK responses without revision.
        let _revision: u64 = self.client.add_liked_tracks(&opts).await?;
        Ok(())
    }

    pub async fn remove_like_track(&self, track_id: String) -> Result<()> {
        let opts = RemoveLikedTracksOptions::new(self.user_id, vec![track_id]);
        // Same revision check as above: Err if no `revision` in response.
        let _revision: u64 = self.client.remove_liked_tracks(&opts).await?;
        Ok(())
    }

    pub async fn add_dislike_track(&self, track_id: String) -> Result<()> {
        let opts = AddDislikedTracksOptions::new(self.user_id, vec![track_id]);
        // Same revision check as above: Err if no `revision` in response.
        let _revision: u64 = self.client.add_disliked_tracks(&opts).await?;
        Ok(())
    }

    pub async fn remove_dislike_track(&self, track_id: String) -> Result<()> {
        let opts = RemoveDislikedTracksOptions::new(self.user_id, vec![track_id]);
        // Same revision check as above: Err if no `revision` in response.
        let _revision: u64 = self.client.remove_disliked_tracks(&opts).await?;
        Ok(())
    }

    pub async fn add_like_album(&self, album_id: u32) -> Result<()> {
        let opts = AddLikedAlbumOptions::new(self.user_id, album_id);
        self.client.add_liked_album(&opts).await?;
        Ok(())
    }

    pub async fn remove_like_album(&self, album_id: u32) -> Result<()> {
        let opts = RemoveLikedAlbumOptions::new(self.user_id, album_id);
        self.client.remove_liked_album(&opts).await?;
        Ok(())
    }

    pub async fn add_like_artist(&self, artist_id: String) -> Result<()> {
        let opts = AddLikedArtistOptions::new(self.user_id, artist_id);
        self.client.add_liked_artist(&opts).await?;
        Ok(())
    }

    pub async fn remove_like_artist(&self, artist_id: String) -> Result<()> {
        let opts = RemoveLikedArtistOptions::new(self.user_id, artist_id);
        self.client.remove_liked_artist(&opts).await?;
        Ok(())
    }

    pub async fn add_dislike_artist(&self, artist_id: String) -> Result<()> {
        let opts = AddDislikedArtistOptions::new(self.user_id, artist_id);
        self.client.add_disliked_artist(&opts).await?;
        Ok(())
    }

    pub async fn remove_dislike_artist(&self, artist_id: String) -> Result<()> {
        let opts = RemoveDislikedArtistOptions::new(self.user_id, artist_id);
        self.client.remove_disliked_artist(&opts).await?;
        Ok(())
    }

    pub async fn add_like_playlist(&self, owner_uid: u64, kind: u32) -> Result<()> {
        let opts = AddLikedPlaylistOptions::new(self.user_id, owner_uid, kind);
        self.client.add_liked_playlist(&opts).await?;
        Ok(())
    }

    pub async fn remove_like_playlist(&self, owner_uid: u64, kind: u32) -> Result<()> {
        let opts = RemoveLikedPlaylistOptions::new(self.user_id, owner_uid, kind);
        self.client.remove_liked_playlist(&opts).await?;
        Ok(())
    }

    pub async fn fetch_liked_ids(&self) -> Result<Vec<String>> {
        let opts =
            yandex_music::api::track::get_liked_tracks::GetLikedTracksOptions::new(self.user_id);
        let library = self.client.get_liked_tracks(&opts).await?;

        Ok(library.tracks.into_iter().map(|t| t.id).collect())
    }

    /// Authoritative disliked list, newest first. The in-memory cache only
    /// learns about dislikes from the revision-gated collection sync, which
    /// skips them once the stored revision is current, so a refresh has to ask
    /// the server.
    pub async fn fetch_disliked_ids(&self) -> Result<Vec<String>> {
        let opts = GetDislikedTracksOptions::new(self.user_id);
        let library = self.client.get_disliked_tracks(&opts).await?;
        Ok(library.track_ids_newest_first())
    }

    /// Revision-gated collection sync for liked tracks (mirrors the official
    /// desktop client): with a known `revision` the server answers
    /// `likedTracks: {info: {...}}` with **no `values`** when nothing changed,
    /// which the client reports as `Unchanged`.
    pub async fn sync_liked_tracks_collection(
        &self,
        revision: Option<u64>,
    ) -> Result<LikedTracksSync> {
        let options = SyncLikedTracksOptions { revision };
        match self.client.sync_liked_tracks(&options).await? {
            LibrarySync::Unchanged { .. } => Ok(LikedTracksSync::Unchanged),
            LibrarySync::Changed {
                revision,
                liked,
                disliked,
            } => Ok(LikedTracksSync::Changed {
                revision,
                liked_track_ids: liked.into_iter().map(|t| t.track_id).collect(),
                disliked_track_ids: disliked.into_iter().map(|t| t.track_id).collect(),
            }),
        }
    }
}
