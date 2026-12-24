use crate::audio::cache::{CachedStreamInfo, UrlCache};
use crate::audio::progress::TrackProgress;
use crate::audio::signals::StreamInfo;
use crate::http::ApiService;
use crate::storage::cache::TrackCache;
use crate::stream;
use foldhash::HashMap;
use parking_lot::Mutex;
use std::collections::VecDeque;
use std::sync::Arc;

use yandex_music::model::track::Track;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;

pub struct PreparedStream {
    pub session: stream::StreamingSession,
    pub progress: Arc<TrackProgress>,
    pub stream_info: StreamInfo,
    /// Starts disarmed; `AudioController` arms it once this session is the one
    /// actually feeding the engine. See `BufferingGate`.
    pub buffering: Arc<stream::BufferingGate>,
}

impl PreparedStream {
    fn new(
        session: stream::StreamingSession,
        progress: Arc<TrackProgress>,
        codec: String,
        bitrate_kbps: Option<u32>,
        buffering: Arc<stream::BufferingGate>,
    ) -> Self {
        let stream_info = StreamInfo {
            codec: Some(codec),
            bitrate_kbps,
            bits_per_sample: session.bits_per_sample,
        };
        Self {
            session,
            progress,
            stream_info,
            buffering,
        }
    }
}

/// Average bitrate from size/duration: bits per millisecond == kbit/s.
/// Yandex reports 0 for lossless codecs, so FLAC falls back to this.
fn average_bitrate_kbps(total_bytes: u64, duration_ms: u64) -> Option<u32> {
    (total_bytes > 0 && duration_ms > 0)
        .then(|| (total_bytes * 8 / duration_ms) as u32)
        .filter(|&bitrate| bitrate > 0)
}

// Keep one prepared stream ahead of the current track. This mirrors the desktop client's
// single-source preload policy and avoids competing network reads during rapid skips.
const MAX_PREWARM_ENTRIES: usize = 1;

#[derive(Default)]
struct PrewarmCache {
    entries: HashMap<String, PreparedStream>,
    in_flight: HashMap<String, u64>,
    next_generation: u64,
    // Insertion order, oldest first, for FIFO eviction once `entries` is full.
    order: VecDeque<String>,
}

impl PrewarmCache {
    fn contains(&self, id: &str) -> bool {
        self.entries.contains_key(id) || self.in_flight.contains_key(id)
    }

    /// True when a finished decode session is cached for `id` (not merely
    /// in flight). Used to skip redundant URL prefetching for that track:
    /// session building already resolved and cached its URL.
    fn has_ready(&self, id: &str) -> bool {
        self.entries.contains_key(id)
    }

    fn start(&mut self, id: &str) -> Option<u64> {
        if self.contains(id) {
            return None;
        }
        // Ready entries are evictable (a stale prewarm must not wedge the
        // cache for the session); only an in-flight decode blocks a start.
        while self.entries.len() + self.in_flight.len() >= MAX_PREWARM_ENTRIES {
            let oldest = self.order.front().cloned()?;
            self.remove(&oldest);
        }
        self.next_generation = self.next_generation.wrapping_add(1);
        let generation = self.next_generation;
        self.in_flight.insert(id.to_owned(), generation);
        Some(generation)
    }

    fn finish(&mut self, id: &str, generation: u64, result: Option<PreparedStream>) {
        if self.in_flight.get(id) == Some(&generation) {
            self.in_flight.remove(id);
            if let Some(result) = result {
                self.insert(id.to_owned(), result);
            }
        }
    }

    fn remove(&mut self, id: &str) -> Option<PreparedStream> {
        let result = self.entries.remove(id);
        if result.is_some() {
            self.order.retain(|existing| existing != id);
        }
        result
    }

    fn invalidate(&mut self, id: &str) -> Option<PreparedStream> {
        self.in_flight.remove(id);
        self.remove(id)
    }

    fn insert(&mut self, id: String, result: PreparedStream) {
        if self.entries.contains_key(&id) {
            return;
        }
        while self.entries.len() >= MAX_PREWARM_ENTRIES {
            if let Some(oldest) = self.order.pop_front() {
                self.entries.remove(&oldest);
            } else {
                break;
            }
        }
        self.order.push_back(id.clone());
        self.entries.insert(id, result);
    }
}

#[derive(Clone)]
pub struct StreamManager {
    api: Arc<ApiService>,
    url_cache: UrlCache,
    track_cache: Arc<TrackCache>,
    prewarm_cache: Arc<Mutex<PrewarmCache>>,
    http_client: reqwest::Client,
    third_party_http_client: reqwest::Client,
}

impl StreamManager {
    pub fn new(api: Arc<ApiService>, url_cache: UrlCache, track_cache: Arc<TrackCache>) -> Self {
        let http_client = match crate::util::tls::builder()
            .pool_max_idle_per_host(4)
            .pool_idle_timeout(std::time::Duration::from_secs(60))
            // Range fetches carry up to a few MB; a total deadline kills them
            // on any link slower than ~3 Mbit/s and starves playback. The
            // data source already enforces its own per-range deadlines; here
            // only a dead peer needs detection, which read_timeout provides.
            .connect_timeout(std::time::Duration::from_secs(10))
            .read_timeout(std::time::Duration::from_secs(10))
            .build()
        {
            Ok(client) => client,
            Err(e) => {
                // The custom builder carries the platform verifier; falling back
                // silently would surface later as unexplainable TLS failures.
                tracing::error!(error = %e, "http_client_build_failed_using_default");
                reqwest::Client::new()
            }
        };

        let third_party_http_client = reqwest::Client::builder()
            .pool_max_idle_per_host(4)
            .pool_idle_timeout(std::time::Duration::from_secs(60))
            .connect_timeout(std::time::Duration::from_secs(10))
            .read_timeout(std::time::Duration::from_secs(10))
            .redirect(crate::http::public_redirect_policy())
            .build()
            .unwrap_or_default();

        Self {
            api,
            url_cache,
            track_cache,
            prewarm_cache: Arc::new(Mutex::new(PrewarmCache::default())),
            http_client,
            third_party_http_client,
        }
    }

    pub fn prewarm(&self, track: Track) {
        let id = track.id.clone();
        let Some(generation) = self.prewarm_cache.lock().start(&id) else {
            return;
        };

        let this = self.clone();
        tokio::spawn(async move {
            let result = match this.create_stream_session(&track).await {
                Ok(session) => Some(session),
                Err(e) => {
                    tracing::warn!(track_id = %track.id, error = %e, "prewarm_failed");
                    None
                }
            };
            this.prewarm_cache
                .lock()
                .finish(&track.id, generation, result);
        });
    }

    pub fn invalidate_track(&self, track_id: &str) {
        self.url_cache.remove(track_id);
        let mut cache = self.prewarm_cache.lock();
        cache.invalidate(track_id);
    }

    /// Whether a finished prewarm session is cached for `track_id`.
    /// Its URL was resolved during session building, so the URL prefetcher
    /// can skip this id without risking a cold start.
    pub fn has_prewarm_ready(&self, track_id: &str) -> bool {
        self.prewarm_cache.lock().has_ready(track_id)
    }

    /// Adopts an already-built prewarm session without ever building a new
    /// one — the gapless preheat path must never block the audio actor on a
    /// cold network session. Returns `None` when the session is still being
    /// built (the preheat trigger retries on its next tick).
    pub fn adopt_prewarmed(&self, track_id: &str) -> Option<PreparedStream> {
        self.prewarm_cache.lock().remove(track_id)
    }

    pub async fn is_track_offline(&self, track_id: &str) -> bool {
        self.track_cache.get_track_file(track_id).is_some()
    }

    pub async fn create_stream_session(&self, track: &Track) -> Result<PreparedStream> {
        {
            let mut cache = self.prewarm_cache.lock();
            if let Some(res) = cache.remove(&track.id) {
                return Ok(res);
            }
        }

        let progress = Arc::new(TrackProgress::new());

        let progress_clone = progress.clone();

        // 1. Check if track is fully downloaded in offline cache. A manual
        // FckCensor audio file spoof takes precedence over the cached copy.
        let offline_file = crate::spoof::local_audio_path(&track.id)
            .map(|p| {
                let codec = crate::spoof::codec_for_path(&p);
                (p, codec)
            })
            .or_else(|| self.track_cache.get_track_file(&track.id));
        if let Some((path, codec)) = offline_file {
            let codec_clone = codec.clone();

            // Blocking FS stays off the async executor.
            let (file, total_bytes) = tokio::task::spawn_blocking(move || {
                let file = std::fs::File::open(&path)?;
                let total = file.metadata().map(|m| m.len()).unwrap_or(0);
                std::io::Result::Ok((file, total))
            })
            .await
            .map_err(|e| Box::<dyn std::error::Error + Send + Sync>::from(e.to_string()))?
            .map_err(|e| {
                Box::<dyn std::error::Error + Send + Sync>::from(format!(
                    "failed to open offline file: {}",
                    e
                ))
            })?;
            if total_bytes == 0 {
                return Err(Box::<dyn std::error::Error + Send + Sync>::from(
                    "offline file is empty",
                ));
            }

            // Offline files carry no API bitrate; average it from size/duration.
            let bitrate_kbps = track
                .duration
                .and_then(|d| average_bitrate_kbps(total_bytes, d.as_millis() as u64));

            let session = tokio::task::spawn_blocking(move || {
                stream::create_streaming_session(file, total_bytes, codec_clone, progress_clone)
            })
            .await
            .map_err(|e| Box::<dyn std::error::Error + Send + Sync>::from(e.to_string()))??;
            // A local file never waits on the network, so this gate stays silent.
            return Ok(PreparedStream::new(
                session,
                progress,
                codec,
                bitrate_kbps,
                stream::BufferingGate::new(),
            ));
        }

        // 2. Fallback to streaming.
        let duration_ms = track.duration.map(|d| d.as_millis() as u64);
        let resolved = if let Some(cached) = self.url_cache.get(&track.id) {
            cached
        } else {
            let info = match self.api.fetch_track_stream_info(track.id.clone()).await {
                Ok(info) => info,
                Err(err) => {
                    // Some catalog entries refuse file-info (403) while
                    // their substituted/matched take serves fine — retry
                    // once with that id before giving up.
                    let alt_id = track
                        .substituted
                        .as_deref()
                        .or(track.matched_track.as_deref())
                        .map(|t| t.id.clone());
                    match alt_id {
                        Some(alt_id) => self.api.fetch_track_stream_info(alt_id).await,
                        None => Err(err),
                    }
                    .map_err(|e| Box::<dyn std::error::Error + Send + Sync>::from(e.to_string()))?
                }
            };
            self.url_cache.insert(
                track.id.clone(),
                CachedStreamInfo {
                    url: info.url.clone(),
                    mirror_urls: info.mirror_urls.clone(),
                    codec: info.codec.clone(),
                    bitrate_kbps: info.bitrate_kbps,
                },
            );
            CachedStreamInfo {
                url: info.url,
                mirror_urls: info.mirror_urls,
                codec: info.codec,
                bitrate_kbps: info.bitrate_kbps,
            }
        };
        let CachedStreamInfo {
            url,
            mirror_urls,
            codec,
            bitrate_kbps,
        } = resolved;

        let client = if crate::util::hosts::is_yandex_host(&url) {
            self.http_client.clone()
        } else {
            self.third_party_http_client.clone()
        };
        let buffering = stream::BufferingGate::new();
        let track_id = track.id.clone();
        let url_cache = self.url_cache.clone();
        let data_source = stream::StreamingDataSource::new(
            client,
            url,
            mirror_urls,
            Arc::clone(&buffering),
            duration_ms,
        )
        .await
        .map_err(|e| {
            // Only a server-side rejection means the cached URL is dead;
            // a transport failure must keep it for the next attempt.
            if matches!(e, stream::StreamSourceError::Rejected(_)) {
                url_cache.remove(&track_id);
            }
            Box::<dyn std::error::Error + Send + Sync>::from(e)
        })?;
        let codec_clone = codec.clone();

        let total_bytes = data_source.total_bytes();
        // Yandex reports no bitrate for FLAC (0); average it from the
        // size/duration instead of forwarding a bogus zero to the UI.
        let bitrate_kbps = (bitrate_kbps > 0)
            .then_some(bitrate_kbps)
            .or_else(|| duration_ms.and_then(|ms| average_bitrate_kbps(total_bytes, ms)));
        let session = tokio::task::spawn_blocking(move || {
            stream::create_streaming_session(data_source, total_bytes, codec_clone, progress_clone)
        })
        .await
        .map_err(|e| Box::<dyn std::error::Error + Send + Sync>::from(e.to_string()))??;

        Ok(PreparedStream::new(
            session,
            progress,
            codec,
            bitrate_kbps,
            buffering,
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::{PreparedStream, PrewarmCache, average_bitrate_kbps};
    use crate::audio::progress::TrackProgress;
    use crate::stream::{BufferingGate, create_streaming_session};
    use std::io::Cursor;
    use std::sync::Arc;

    /// A real (tiny, silent) prepared stream so the cache holds a ready
    /// entry without any network.
    fn prepared() -> PreparedStream {
        let data: Vec<u8> = (0..4410).flat_map(|_| 0i16.to_le_bytes()).collect();
        let mut wav = Vec::with_capacity(44 + data.len());
        wav.extend_from_slice(b"RIFF");
        wav.extend_from_slice(&(36 + data.len() as u32).to_le_bytes());
        wav.extend_from_slice(b"WAVEfmt ");
        wav.extend_from_slice(&16u32.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes());
        wav.extend_from_slice(&44100u32.to_le_bytes());
        wav.extend_from_slice(&88200u32.to_le_bytes());
        wav.extend_from_slice(&2u16.to_le_bytes());
        wav.extend_from_slice(&16u16.to_le_bytes());
        wav.extend_from_slice(b"data");
        wav.extend_from_slice(&(data.len() as u32).to_le_bytes());
        wav.extend_from_slice(&data);

        let session = create_streaming_session(
            Cursor::new(wav.clone()),
            wav.len() as u64,
            "wav".to_string(),
            Arc::new(TrackProgress::default()),
        )
        .expect("in-memory wav decodes");
        PreparedStream::new(
            session,
            Arc::new(TrackProgress::default()),
            "wav".to_string(),
            None,
            BufferingGate::new(),
        )
    }

    #[test]
    fn average_bitrate_comes_from_size_and_duration() {
        // 35 MB over 200 s of audio averages 1400 kbit/s.
        assert_eq!(average_bitrate_kbps(35_000_000, 200_000), Some(1400));
        assert_eq!(average_bitrate_kbps(0, 200_000), None);
        assert_eq!(average_bitrate_kbps(35_000_000, 0), None);
    }

    #[test]
    fn stale_prewarm_finish_cannot_consume_a_new_attempt() {
        let mut cache = PrewarmCache::default();
        let first = cache.start("track-42").expect("first attempt starts");

        cache.invalidate("track-42");
        let second = cache.start("track-42").expect("second attempt starts");
        assert_ne!(first, second);

        cache.finish("track-42", first, None);
        assert_eq!(cache.in_flight.get("track-42"), Some(&second));

        cache.finish("track-42", second, None);
        assert!(!cache.in_flight.contains_key("track-42"));
    }

    #[test]
    fn duplicate_prewarm_start_is_rejected() {
        let mut cache = PrewarmCache::default();
        cache.start("track-7").expect("first attempt starts");
        assert!(cache.start("track-7").is_none());
        assert!(!cache.has_ready("track-7"));
    }

    #[test]
    fn a_ready_entry_is_evicted_instead_of_wedging_the_cache() {
        let mut cache = PrewarmCache::default();
        let generation = cache.start("track-a").expect("first attempt starts");
        cache.finish("track-a", generation, Some(prepared()));
        assert!(cache.has_ready("track-a"));

        // Regression: a ready entry used to block every later start, so
        // prewarming a different next track silently died for the session.
        let gen_b = cache
            .start("track-b")
            .expect("second attempt evicts the ready entry");
        assert!(!cache.has_ready("track-a"));
        assert_eq!(cache.in_flight.get("track-b"), Some(&gen_b));
    }

    #[test]
    fn invalidate_unblocks_a_new_attempt() {
        let mut cache = PrewarmCache::default();
        cache.start("track-7").expect("first attempt starts");
        cache.invalidate("track-7");
        assert!(!cache.has_ready("track-7"));
        cache
            .start("track-7")
            .expect("attempt restarts after invalidate");
    }
}
