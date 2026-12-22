//! Offline cache helpers exposed on `AppContext`.

use crate::app::AppContext;

impl AppContext {
    /// Returns a cached local file path for `url` (cover cache first, then
    /// the HTTP file cache) when it has been fetched already.
    pub async fn get_cached_image_path(&self, url: String) -> Option<String> {
        if let Some(path) = self.core.track_cache.get_cover(&url).await {
            return Some(path.to_string_lossy().into_owned());
        }
        self.core
            .http_cache
            .get_file(&url)
            .await
            .ok()
            .map(|p| p.to_string_lossy().into_owned())
    }

    /// Total size of the HTTP file cache in bytes.
    pub async fn get_cache_size(&self) -> i64 {
        self.core.http_cache.get_size().await.unwrap_or(0)
    }

    /// Clears the HTTP file cache (used after an active stream is stopped).
    pub async fn clear_cache(&self) {
        let _ = self.core.http_cache.clear().await;
    }

    /// Total size of the offline track cache in bytes.
    pub async fn get_track_cache_size(&self) -> i64 {
        self.core.track_cache.get_size().await.unwrap_or(0)
    }

    /// Clears the offline track cache.
    pub async fn clear_track_cache(&self) {
        let _ = self.core.track_cache.clear().await;
    }
}
