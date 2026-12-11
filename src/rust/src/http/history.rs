use super::*;
use yandex_music::model::track::Track;

impl ApiService {
    /// `GET /music-history` — the server-side listening history fed by
    /// `POST /plays`. The endpoint ignores paging params and returns the whole
    /// window it keeps, so [offset]/[limit] slice that window: one entry per
    /// play, repeats included.
    pub async fn fetch_music_history(&self, offset: usize, limit: usize) -> Result<Vec<Track>> {
        Ok(self.client.get_music_history_tracks(offset, limit).await?)
    }
}
