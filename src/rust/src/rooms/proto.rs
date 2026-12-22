//! Room wire types re-exported from the shared crate, plus the clock math
//! used to project a snapshot onto the local playhead.

pub use yayma_rooms_protocol::{
    ClientMsg, Latency, MIN_PROTOCOL_VERSION, Member, PROTOCOL_VERSION, QueueItem, QueueOp,
    QueueRequestInfo, QueueState, Role, ServerMsg, Snapshot, TrackState, accepts_version,
    projected,
};

use std::time::{Duration, Instant};

/// Estimated server clock. The anchor is refreshed only by a pong whose
/// round-trip is no worse than the best one seen, so jitter cannot bend the
/// estimate back and forth.
///
/// Cloneable by value: a copy projects the same server time at any later
/// instant, which is what a background fetch needs to stamp the position it
/// will start the listener at.
#[derive(Clone)]
pub struct Clock {
    anchor_ms: i64,
    anchor_at: Instant,
    best_rtt: Duration,
    synced: bool,
}

impl Clock {
    pub fn new() -> Self {
        Self {
            anchor_ms: 0,
            anchor_at: Instant::now(),
            best_rtt: Duration::MAX,
            synced: false,
        }
    }

    pub fn now_ms(&self) -> Option<i64> {
        self.synced
            .then(|| self.anchor_ms + self.anchor_at.elapsed().as_millis() as i64)
    }

    /// Starts the estimate from a server timestamp received at `received_at`
    /// (the `Joined` frame), so a snapshot can be projected before the first
    /// pong. The first pong refines it; until then the error is at most half a
    /// round trip, far better than treating the last publish as "now".
    pub fn seed(&mut self, server_ms: i64, received_at: Instant) {
        self.anchor_ms = server_ms;
        self.anchor_at = received_at;
        self.synced = true;
    }

    pub fn observe(&mut self, server_ms: i64, sent_at: Instant, received_at: Instant) {
        let rtt = received_at.saturating_duration_since(sent_at);
        let stale = self.anchor_at.elapsed() > Duration::from_secs(300);
        if self.synced && rtt > self.best_rtt && !stale {
            return;
        }
        self.best_rtt = rtt;
        // The server stamped the pong halfway through our round trip.
        self.anchor_ms = server_ms + (rtt.as_millis() / 2) as i64;
        self.anchor_at = received_at;
        self.synced = true;
    }
}

impl Default for Clock {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snapshot(playing: bool, position_ms: u64, updated_at: i64) -> Snapshot {
        Snapshot {
            track_id: "1".into(),
            title: "T".into(),
            artists: "A".into(),
            duration_ms: 200_000,
            playing,
            position_ms,
            updated_at,
            fade_ms: 0,
            repeat_single: false,
        }
    }

    #[test]
    fn paused_snapshot_does_not_drift() {
        let snap = snapshot(false, 5_000, 1_000);
        assert_eq!(projected(&snap, 99_000), 5_000);
    }

    #[test]
    fn playing_snapshot_advances_and_stops_at_the_end() {
        let snap = snapshot(true, 5_000, 1_000);
        assert_eq!(projected(&snap, 3_000), 7_000);
        assert_eq!(projected(&snap, 999_000), 200_000);
    }

    #[test]
    fn clock_keeps_the_best_round_trip() {
        let mut clock = Clock::new();
        assert!(clock.now_ms().is_none());

        let start = Instant::now();
        clock.observe(10_000, start, start + Duration::from_millis(100));
        let good = clock.now_ms().expect("synced");

        // A slower sample must not move the anchor.
        clock.observe(90_000, start, start + Duration::from_millis(900));
        let still_good = clock.now_ms().expect("synced");
        assert_eq!(still_good - good, 0);

        // Sanity: the anchor sits half a round trip ahead of the server stamp.
        assert!((10_050..=10_200).contains(&good));
    }

    #[test]
    fn the_server_state_frame_matches_this_client() {
        // The fixture is the server's own output, asserted byte for byte by
        // `the_state_frame_matches_the_shared_fixture`. Here it must parse and
        // every field it carries must be one this client reads: a server field
        // nobody reads would silently stop being followed.
        let text = include_str!("../../../../rooms-backend/fixtures/state_frame.json");
        let Ok(ServerMsg::State { state, server_ms }) = serde_json::from_str(text) else {
            panic!("the shared fixture must parse as a state frame");
        };
        assert_eq!(state.track_id, "12345");
        assert_eq!(state.position_ms, 5_000);
        assert_eq!(server_ms, 6_000);

        let frame: serde_json::Value = serde_json::from_str(text).expect("json");
        let sent: std::collections::BTreeSet<&str> = frame["state"]
            .as_object()
            .expect("state object")
            .keys()
            .map(String::as_str)
            .collect();
        let parsed = serde_json::to_value(&state).expect("json");
        let known: std::collections::BTreeSet<&str> = parsed
            .as_object()
            .expect("object")
            .keys()
            .map(String::as_str)
            .collect();
        assert_eq!(sent, known, "add the field to the shared Snapshot");
    }

    #[test]
    fn a_seeded_clock_projects_before_the_first_pong() {
        let mut clock = Clock::new();
        let received = Instant::now();
        clock.seed(10_000, received);
        let now = clock.now_ms().expect("seeded");
        assert!((10_000..11_000).contains(&now));

        // The first real pong still replaces the seed.
        clock.observe(12_000, received, received + Duration::from_millis(100));
        let refined = clock.now_ms().expect("synced");
        assert!((12_050..=13_000).contains(&refined));
    }
}
