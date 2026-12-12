use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

/// Per-track playback counters, all atomics: sharing one instance across
/// threads needs no replacement, mutation suffices. Callers hold it as
/// `Arc<TrackProgress>`, so the counters stay plain fields.
#[derive(Default, Debug)]
pub struct TrackProgress {
    current_position_millis: AtomicU64,
    total_duration_millis: AtomicU64,
    generation: AtomicU64,
}

impl TrackProgress {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn set_current_position(&self, position: Duration) {
        self.current_position_millis
            .store(position.as_millis() as u64, Ordering::Relaxed);
    }

    pub fn set_total_duration(&self, duration: Duration) {
        self.total_duration_millis
            .store(duration.as_millis() as u64, Ordering::Relaxed);
    }

    pub fn get_generation(&self) -> u64 {
        self.generation.load(Ordering::Relaxed)
    }

    pub fn current_position(&self) -> Duration {
        Duration::from_millis(self.current_position_millis.load(Ordering::Relaxed))
    }

    pub fn total_duration(&self) -> Duration {
        Duration::from_millis(self.total_duration_millis.load(Ordering::Relaxed))
    }

    pub fn reset(&self) {
        self.generation.fetch_add(1, Ordering::SeqCst);
        self.set_current_position(Duration::ZERO);
        self.set_total_duration(Duration::ZERO);
    }

    /// Copy the stream-written duration from a per-track source into the
    /// shared clock. Position excluded: engine.pos() is the single
    /// source for it (see controller monitor loop).
    pub fn sync_stream_state(&self, other: &Self) {
        self.set_total_duration(other.total_duration());
    }
}
