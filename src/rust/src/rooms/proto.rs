//! Wire types shared with the room server, plus the clock math used to
//! project a snapshot onto the local playhead.
//!
//! The server crate keeps its own copy of the same shapes on purpose: the
//! protocol is six small structs, and a shared crate would drag the server's
//! axum dependency tree into the app.

use serde::{Deserialize, Serialize};
use std::time::{Duration, Instant};

/// Must match the server's `PROTOCOL_VERSION`. Bump both together, and only
/// for a change that would make an older client misread frames. The server
/// accepts the whole range from its `MIN_PROTOCOL_VERSION`, so a breaking
/// change can ship before every app has updated.
pub const PROTOCOL_VERSION: u32 = 1;

/// A pending edit as carried in `Joined`, so a host that reconnected still
/// sees requests that were routed to its previous socket.
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct QueueRequestInfo {
    pub id: u64,
    #[serde(default)]
    pub from_id: u64,
    #[serde(default)]
    pub name: String,
    pub op: QueueOp,
}

#[derive(Serialize, Debug)]
#[serde(tag = "t", rename_all = "lowercase")]
pub enum ClientMsg<'a> {
    Hello {
        /// Protocol version. The server refuses a version it cannot speak
        /// instead of letting the client misread frames.
        v: u32,
        code: &'a str,
        name: &'a str,
        host_token: &'a str,
        avatar_id: &'a str,
    },
    Control {
        state: TrackState,
    },
    /// Host publishes the room queue and its open-edit switch.
    Queue {
        queue: QueueState,
    },
    /// Any member asks to change the queue.
    QueueOp {
        op: QueueOp,
    },
    /// Host answers a routed request.
    QueueResolve {
        id: u64,
        accept: bool,
    },
    /// `rtt_ms` is what this client measured for its previous probe, so the
    /// server can show latency without a round trip of its own.
    Ping {
        n: u64,
        #[serde(skip_serializing_if = "Option::is_none")]
        rtt_ms: Option<u32>,
    },
    Close,
}

#[derive(Serialize, Clone, Debug, Default)]
pub struct TrackState {
    pub track_id: String,
    pub title: String,
    pub artists: String,
    pub duration_ms: u32,
    pub playing: bool,
    pub position_ms: u64,
    /// The host's crossfade length: a listener applies the same overlap, so a
    /// room transitions like its host does and stays on one timeline.
    #[serde(default)]
    pub fade_ms: u32,
    /// The host is repeating the current track. A listener must replay it too
    /// instead of advancing into the next window row.
    #[serde(default)]
    pub repeat_single: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct QueueItem {
    #[serde(default)]
    pub track_id: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub artists: String,
    #[serde(default)]
    pub duration_ms: u32,
    /// Cover URL, carried so a listener shows the same row as the host even
    /// for a track its own account cannot resolve. Empty means placeholder.
    #[serde(default)]
    pub cover: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct QueueState {
    /// Only a window around the current track; the host's own queue is local.
    #[serde(default)]
    pub items: Vec<QueueItem>,
    /// Index of the current track within `items`. Absolute positions are
    /// `start + i`, which is what a move request must carry.
    #[serde(default)]
    pub index: u32,
    /// Absolute queue position of `items[0]`.
    #[serde(default)]
    pub start: u32,
    /// Length of the host's full queue, so the UI can say "26 of 100".
    #[serde(default)]
    pub total: u32,
    #[serde(default)]
    pub open_edit: bool,
}

/// A listener's queue edit. Addressed by track id, so it still means something
/// if the host's queue changed while the request was in flight.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum QueueOp {
    Add { item: QueueItem },
    Remove { track_id: String },
    Move { track_id: String, to: u32 },
}

#[derive(Deserialize, Clone, Debug)]
pub struct Member {
    #[serde(default)]
    pub id: u64,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub is_host: bool,
    #[serde(default)]
    pub avatar_id: Option<String>,
}

#[derive(Deserialize, Clone, Debug)]
pub struct Latency {
    pub id: u64,
    pub ms: u32,
}

#[derive(Deserialize, Serialize, Clone, Debug)]
pub struct Snapshot {
    // Every field is defaulted so a frame that grows a field on the server
    // still parses on an older client; without this serde drops the whole
    // `state` frame and the listener silently stops following.
    #[serde(default)]
    pub track_id: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub artists: String,
    #[serde(default)]
    pub duration_ms: u32,
    #[serde(default)]
    pub playing: bool,
    #[serde(default)]
    pub position_ms: u64,
    /// Server clock (ms) when `position_ms` was true.
    #[serde(default)]
    pub updated_at: i64,
    /// The host's crossfade length, mirrored so a listener transitions the
    /// same way the host does.
    #[serde(default)]
    pub fade_ms: u32,
    /// The host is repeating the current track; a listener replays instead of
    /// advancing into the next window row.
    #[serde(default)]
    pub repeat_single: bool,
}

#[derive(Deserialize, Debug)]
#[serde(tag = "t", rename_all = "lowercase")]
pub enum ServerMsg {
    Joined {
        code: String,
        role: String,
        #[serde(default)]
        self_id: u64,
        #[serde(default)]
        host_token: Option<String>,
        #[serde(default)]
        members: Vec<Member>,
        #[serde(default)]
        state: Option<Snapshot>,
        #[serde(default)]
        queue: Option<QueueState>,
        /// Pending edits, only present when joining as host after a reconnect.
        #[serde(default)]
        requests: Vec<QueueRequestInfo>,
        #[serde(default)]
        server_ms: i64,
    },
    State {
        state: Snapshot,
        #[serde(default)]
        server_ms: i64,
    },
    Queue {
        queue: QueueState,
    },
    /// Only the host receives these.
    QueueRequest {
        id: u64,
        #[serde(default)]
        from_id: u64,
        #[serde(default)]
        name: String,
        op: QueueOp,
    },
    QueueResolved {
        id: u64,
        #[serde(default)]
        from_id: u64,
        accept: bool,
    },
    Members {
        members: Vec<Member>,
    },
    Pong {
        n: u64,
        #[serde(default)]
        server_ms: i64,
    },
    Latency {
        entries: Vec<Latency>,
    },
    Closed {
        reason: String,
    },
    Error {
        code: String,
        message: String,
    },
}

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

/// Playhead the room expects at `server_now_ms`.
pub fn projected(snapshot: &Snapshot, server_now_ms: i64) -> u64 {
    if !snapshot.playing {
        return snapshot.position_ms;
    }
    let elapsed = (server_now_ms - snapshot.updated_at).max(0) as u64;
    let position = snapshot.position_ms.saturating_add(elapsed);
    if snapshot.duration_ms > 0 {
        position.min(u64::from(snapshot.duration_ms))
    } else {
        position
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
        assert_eq!(sent, known, "add the field to proto::Snapshot");
    }

    #[test]
    fn a_state_frame_tolerates_unknown_and_missing_fields() {
        // A newer server may add a field; an older one may lack one. Both
        // must parse, or the listener drops the frame and stops following.
        let extra = r#"{"t":"state","state":{"track_id":"1","title":"T","artists":"A",
            "duration_ms":200000,"playing":true,"position_ms":1000,"updated_at":5,
            "volume":80},"server_ms":9}"#;
        let Ok(ServerMsg::State { state, .. }) = serde_json::from_str(extra) else {
            panic!("a frame with an extra field must parse");
        };
        assert_eq!(state.track_id, "1");
        assert_eq!(state.position_ms, 1_000);

        let sparse = r#"{"t":"joined","code":"1","role":"listener","members":[{"id":1}],"state":{"track_id":"1"}}"#;
        let Ok(ServerMsg::Joined { members, state, .. }) = serde_json::from_str(sparse) else {
            panic!("a frame missing optional fields must parse");
        };
        assert_eq!(members.len(), 1);
        assert_eq!(state.map(|s| s.track_id), Some("1".to_string()));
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
