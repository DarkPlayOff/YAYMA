use foldhash::HashMap;
use foldhash::HashMapExt;
use parking_lot::RwLock;
use std::sync::Arc;
use std::time::{Duration, Instant};

const STRM_URL_TTL: Duration = Duration::from_secs(45);

/// Resolved stream location + reported quality for one track.
#[derive(Clone)]
pub struct CachedStreamInfo {
    pub url: String,
    pub mirror_urls: Vec<String>,
    pub codec: String,
    pub bitrate_kbps: u32,
}

#[derive(Clone)]
struct CachedUrl {
    info: CachedStreamInfo,
    fetched_at: Instant,
}

#[derive(Clone, Default)]
pub struct UrlCache {
    cache: Arc<RwLock<HashMap<String, CachedUrl>>>,
}

impl UrlCache {
    pub fn new() -> Self {
        Self {
            cache: Arc::new(RwLock::new(HashMap::new())),
        }
    }

    pub fn get(&self, track_id: &str) -> Option<CachedStreamInfo> {
        let entry = self.cache.read().get(track_id).cloned()?;
        if entry.fetched_at.elapsed() >= STRM_URL_TTL {
            return None;
        }
        Some(entry.info)
    }

    pub fn insert(&self, track_id: String, info: CachedStreamInfo) {
        let mut cache = self.cache.write();
        // Sweep expired entries + cap size so a long session doesn't grow
        // one entry per played track forever.
        cache.retain(|_, e| e.fetched_at.elapsed() < STRM_URL_TTL);
        if cache.len() > 200
            && let Some(oldest) = cache
                .iter()
                .min_by_key(|(_, e)| e.fetched_at)
                .map(|(k, _)| k.clone())
        {
            cache.remove(&oldest);
        }
        cache.insert(
            track_id,
            CachedUrl {
                info,
                fetched_at: Instant::now(),
            },
        );
    }

    pub fn remove(&self, track_id: &str) {
        self.cache.write().remove(track_id);
    }
}
