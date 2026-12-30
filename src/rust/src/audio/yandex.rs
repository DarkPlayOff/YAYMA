use crate::audio::queue::{PlaybackContext, clean_wave_seed};
use crate::audio::signals::AudioSignals;
use crate::http::ApiService;
use im::Vector;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use yandex_music::model::playlist::PlaylistTracks;
use yandex_music::model::track::Track;

/// Orders fetched tracks by the spoofed volume id lists. `None` when any
/// id did not come back — the caller then keeps the native album tracks,
/// mirroring the plugin (and `get_album_details`).
fn order_by_volumes(volumes: &[Vec<String>], fetched: Vec<Track>) -> Option<Vec<Track>> {
    let mut by_id: HashMap<String, Track> = HashMap::new();
    for t in fetched {
        by_id.insert(crate::spoof::base_id(&t.id), t);
    }
    let mut ordered = Vec::new();
    for volume in volumes {
        for id in volume {
            ordered.push(by_id.remove(&crate::spoof::base_id(id))?);
        }
    }
    Some(ordered)
}

type ContextResult =
    Result<(PlaybackContext, Vector<Track>, usize), Box<dyn std::error::Error + Send + Sync>>;

#[derive(Clone)]
pub struct YandexProvider {
    pub api: Arc<ApiService>,
    signals: AudioSignals,
}

impl YandexProvider {
    pub fn new(api: Arc<ApiService>, signals: AudioSignals) -> Self {
        Self { api, signals }
    }

    async fn build_context(
        &self,
        tracks: Vec<Track>,
        track_id: Option<String>,
        make_context: impl FnOnce() -> PlaybackContext,
        error_msg: &'static str,
    ) -> ContextResult {
        if tracks.is_empty() {
            return Err(error_msg.into());
        }
        let index = track_id
            .and_then(|tid| tracks.iter().position(|t| t.id == tid))
            .unwrap_or(0);
        Ok((make_context(), Vector::from(tracks), index))
    }

    async fn fetch_playlist_generic(
        &self,
        mut playlist: yandex_music::model::playlist::Playlist,
        track_id: Option<String>,
        error_msg: &'static str,
    ) -> ContextResult {
        if let Some(tracks_enum) = playlist.tracks.take() {
            // Partial playlist responses contain only IDs.  Resolve the first
            // API-sized page so playback can start immediately, while keeping
            // the original Partial list in the context for QueueManager to
            // lazily resolve as the user approaches its end.
            if let PlaylistTracks::Partial(partial) = tracks_enum.clone() {
                let target_index = track_id
                    .as_ref()
                    .and_then(|id| partial.iter().position(|p| p.id == *id));
                // Resolve a window around the target so playback starts fast
                // even deep inside a big playlist; the rest stays lazy.
                // NOTE: QueueManager derives the lazy tail as
                // `all_ids.skip(loaded_count)`, so the context playlist is
                // trimmed to `ids[window_start..]` — tracks before the window
                // are dropped (Prev limited to the window) but the pending
                // tail stays exact.
                let (window_start, window): (usize, Vec<_>) = match target_index {
                    Some(idx) if idx >= crate::audio::fetcher::FETCH_BATCH_SIZE => {
                        let half = crate::audio::fetcher::FETCH_BATCH_SIZE / 2;
                        let start = idx.saturating_sub(half);
                        let end =
                            (start + crate::audio::fetcher::FETCH_BATCH_SIZE).min(partial.len());
                        (start, partial[start..end].to_vec())
                    }
                    _ => (
                        0,
                        partial
                            .iter()
                            .take(crate::audio::fetcher::FETCH_BATCH_SIZE)
                            .cloned()
                            .collect(),
                    ),
                };
                {
                    let initial = crate::util::track::fetch_full_tracks(
                        &self.api,
                        PlaylistTracks::Partial(window),
                    )
                    .await;
                    if !initial.is_empty() {
                        // Trim context so pending-ids math stays correct.
                        playlist.tracks =
                            Some(PlaylistTracks::Partial(partial[window_start..].to_vec()));
                        let index_in_window = track_id
                            .as_ref()
                            .and_then(|tid| initial.iter().position(|t| &t.id == tid))
                            .or_else(|| {
                                target_index.map(|idx| {
                                    (idx - window_start).min(initial.len().saturating_sub(1))
                                })
                            })
                            .unwrap_or(0);
                        let found = track_id
                            .as_ref()
                            .is_none_or(|tid| initial.iter().any(|t| &t.id == tid));
                        if found {
                            return Ok((
                                PlaybackContext::Playlist(playlist),
                                Vector::from(initial),
                                index_in_window,
                            ));
                        }
                    }
                }
            }
            let tracks = crate::util::track::fetch_full_tracks(&self.api, tracks_enum).await;
            return self
                .build_context(
                    tracks,
                    track_id,
                    || PlaybackContext::Playlist(playlist),
                    error_msg,
                )
                .await;
        }
        Err(error_msg.into())
    }

    pub async fn fetch_playlist_context(
        &self,
        uid: i64,
        kind: u32,
        track_id: Option<String>,
    ) -> ContextResult {
        let playlist = if uid > 0 {
            self.api.fetch_playlist_for_owner(uid as u64, kind).await?
        } else {
            self.api.fetch_playlist(kind).await?
        };
        self.fetch_playlist_generic(
            playlist,
            track_id,
            "Playlist is empty or could not be loaded",
        )
        .await
    }

    pub async fn fetch_liked_context(&self, track_id: Option<String>) -> ContextResult {
        let playlist = self.api.fetch_liked_tracks().await?;
        self.fetch_playlist_generic(
            playlist,
            track_id,
            "Liked tracks are empty or could not be loaded",
        )
        .await
    }

    pub async fn fetch_album_context(
        &self,
        album_id: u32,
        track_id: Option<String>,
    ) -> ContextResult {
        let album = self.api.fetch_album_with_tracks(album_id).await?;
        let tracks: Vec<_> = album.volumes.iter().flatten().cloned().collect();
        // FckCensor: spoofed volumes define the queue like they define the
        // album page (restored deleted tracks). Building from the native
        // volumes instead made every tap fall back to index 0 — the one
        // surviving catalog track.
        let tracks = match crate::spoof::album_volumes(&album_id.to_string()) {
            Some(volumes) => {
                let flat: Vec<String> = volumes.iter().flatten().cloned().collect();
                match self.api.fetch_tracks(flat).await {
                    Ok(fetched) => match order_by_volumes(&volumes, fetched) {
                        Some(mut ordered) => {
                            // Restored tracks often have no cover of their
                            // own; the player cover comes from the queue
                            // track, so fill it from the album patch.
                            if let Some(cover) =
                                crate::spoof::album_cover_source(&album_id.to_string())
                            {
                                for t in &mut ordered {
                                    if crate::model::cover_ref(t, "600x600").is_none() {
                                        t.og_image = Some(cover.clone());
                                    }
                                }
                            }
                            ordered
                        }
                        None => tracks,
                    },
                    Err(_) => tracks,
                }
            }
            None => tracks,
        };
        self.build_context(
            tracks,
            track_id,
            || PlaybackContext::Album(album),
            "Album is empty or could not be loaded",
        )
        .await
    }

    pub async fn fetch_artist_context(
        &self,
        artist_id: String,
        track_id: Option<String>,
    ) -> ContextResult {
        // Pages accumulate until the clicked track is in the queue (Prev
        // history included); the clicked track comes from the artist page,
        // so it is guaranteed to be in this listing.
        const ARTIST_PAGE_SIZE: u32 = 30;
        // Artist metadata in parallel with the first page: saves one RTT.
        let (artist_res, mut next_page) = tokio::join!(
            self.api.fetch_artist(artist_id.clone()),
            self.api
                .fetch_artist_tracks_paginated(artist_id.clone(), 0, ARTIST_PAGE_SIZE)
        );
        let mut tracks: Vec<Track> = Vec::new();
        let mut page: u32 = 0;
        loop {
            let (page_tracks, pager) = next_page?;
            let found = track_id
                .as_ref()
                .is_some_and(|tid| page_tracks.iter().any(|t| &t.id == tid));
            let exhausted =
                page_tracks.is_empty() || tracks.len() + page_tracks.len() >= pager.total as usize;
            tracks.extend(page_tracks);
            if found || exhausted {
                break;
            }
            page += 1;
            next_page = self
                .api
                .fetch_artist_tracks_paginated(artist_id.clone(), page, ARTIST_PAGE_SIZE)
                .await;
        }
        let artist = artist_res?;
        // FckCensor insertions the catalog no longer lists under this
        // artist: fetch and weave them in at their recorded positions
        // (same as the artist page DTO), so clicking one plays it instead
        // of falling back to index 0.
        let (insertions, _) = crate::spoof::artist_insertions(&artist_id);
        if !insertions.is_empty() {
            let present: HashSet<String> = tracks
                .iter()
                .map(|t| crate::spoof::base_id(&t.id))
                .collect();
            let mut missing: Vec<String> = Vec::new();
            for (id, _) in &insertions {
                let base = crate::spoof::base_id(id);
                if !present.contains(&base) && !missing.contains(&base) {
                    missing.push(base);
                }
            }
            if !missing.is_empty()
                && let Ok(fetched) = self.api.fetch_tracks(missing).await
            {
                let mut by_id: HashMap<String, Track> = HashMap::new();
                for t in fetched {
                    by_id.insert(crate::spoof::base_id(&t.id), t);
                }
                for (id, index) in &insertions {
                    if let Some(t) = by_id.remove(&crate::spoof::base_id(id)) {
                        let pos = crate::spoof::insert_pos(*index, tracks.len());
                        tracks.insert(pos, t);
                    }
                }
            }
        }
        self.build_context(
            tracks,
            track_id,
            || PlaybackContext::Artist(artist),
            "Artist tracks are empty or could not be loaded",
        )
        .await
    }

    pub async fn fetch_wave_context(&self, seeds: Vec<String>) -> ContextResult {
        self.signals.current_wave_seeds.set(seeds.clone());
        let clean_seeds: Vec<String> = seeds.iter().map(|s| clean_wave_seed(s)).collect();

        let session = self.api.create_session(clean_seeds).await?;
        let tracks: Vec<_> = session.sequence.iter().map(|s| s.track.clone()).collect();
        self.build_context(
            tracks,
            None,
            || PlaybackContext::Wave(session),
            "Wave session is empty or could not be started",
        )
        .await
    }
}

#[cfg(test)]
mod tests {
    use super::order_by_volumes;
    use crate::util::track::test_track;

    #[test]
    fn orders_fetched_tracks_by_spoofed_volumes() {
        // Fetched out of order (API order is not the album order): the
        // queue must follow the spoofed volumes, not the response.
        let volumes = vec![
            vec!["3".to_string(), "1".to_string()],
            vec!["2".to_string()],
        ];
        let fetched = vec![test_track("1"), test_track("2"), test_track("3")];
        let ordered = order_by_volumes(&volumes, fetched).expect("all ids present");
        let ids: Vec<&str> = ordered.iter().map(|t| t.id.as_str()).collect();
        assert_eq!(ids, ["3", "1", "2"]);
    }

    #[test]
    fn missing_id_falls_back_to_none() {
        let volumes = vec![vec!["1".to_string(), "9".to_string()]];
        let fetched = vec![test_track("1")];
        assert!(order_by_volumes(&volumes, fetched).is_none());
    }
}
