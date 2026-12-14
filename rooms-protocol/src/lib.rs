//! Wire types shared by the room server and the app's room client.
//!
//! One copy on purpose: the two sides must serialize and deserialize the same
//! field names and types. Only serde is pulled in, so neither side drags the
//! other's dependencies into its build.

use serde::{Deserialize, Serialize};

/// Wire protocol version. Bump when a change would make an older client
/// misbehave rather than merely miss a feature: adding a field is safe (serde
/// ignores unknown keys), renaming or removing one is not.
pub const PROTOCOL_VERSION: u32 = 1;

/// Oldest client this build still serves. Lowering it accepts an older release
/// for one rollout window; raising it is how a breaking change forces the
/// update once every client has had time to pick up the new version.
pub const MIN_PROTOCOL_VERSION: u32 = 1;

pub fn accepts_version(version: u32) -> bool {
    (MIN_PROTOCOL_VERSION..=PROTOCOL_VERSION).contains(&version)
}

/// `v: 0` is the marker for a build from before versioning and maps to 1, so
/// the oldest accepted real version cannot be 0.
const _: () = assert!(MIN_PROTOCOL_VERSION >= 1);

#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(tag = "t", rename_all = "lowercase")]
pub enum ClientMsg {
    Hello {
        /// Protocol version the client speaks. Missing means a build from
        /// before versioning existed, which is version 1.
        #[serde(default)]
        v: u32,
        #[serde(default)]
        code: String,
        #[serde(default)]
        name: String,
        #[serde(default)]
        host_token: String,
        /// Only the Yandex avatar identifier, never a URL: the host is fixed,
        /// so members cannot point other clients at a URL of their choosing.
        #[serde(default)]
        avatar_id: String,
    },
    Control {
        state: TrackState,
    },
    /// Host publishes the room queue (and the open-edit switch).
    Queue {
        queue: QueueState,
    },
    /// Any member asks to change the queue; the server routes it to the host.
    QueueOp {
        op: QueueOp,
    },
    /// Host answers a routed request.
    QueueResolve {
        id: u64,
        accept: bool,
    },
    /// Clock probe. `rtt_ms` is the round trip the client measured for its
    /// previous probe, so the server can show latency without spending an
    /// extra round trip of its own.
    Ping {
        #[serde(default)]
        n: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        rtt_ms: Option<u32>,
    },
    Close,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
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

/// One entry of the room's shared queue. Only what the room needs to draw the
/// list: the host resolves ids to full tracks on its side.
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

/// A listener's edit. Addressed by track id rather than by position, so a
/// request still means something if the queue changed while the host was
/// deciding; a track that is gone by then is simply not found.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum QueueOp {
    Add { item: QueueItem },
    Remove { track_id: String },
    Move { track_id: String, to: u32 },
}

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

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Member {
    #[serde(default)]
    pub id: u64,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub is_host: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub avatar_id: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Latency {
    pub id: u64,
    pub ms: u32,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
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

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    Host,
    Listener,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(tag = "t", rename_all = "lowercase")]
pub enum ServerMsg {
    Joined {
        code: String,
        role: Role,
        #[serde(default)]
        self_id: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        host_token: Option<String>,
        #[serde(default)]
        members: Vec<Member>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        state: Option<Snapshot>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        queue: Option<QueueState>,
        /// Pending edits, only present when joining as host after a reconnect.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        requests: Vec<QueueRequestInfo>,
        #[serde(default)]
        server_ms: i64,
    },
    State {
        #[serde(default)]
        state: Snapshot,
        #[serde(default)]
        server_ms: i64,
    },
    Queue {
        queue: QueueState,
    },
    /// Sent only to the host: a listener wants the queue changed.
    QueueRequest {
        id: u64,
        #[serde(default)]
        from_id: u64,
        #[serde(default)]
        name: String,
        op: QueueOp,
    },
    /// Sent to the requester once the host decided.
    QueueResolved {
        id: u64,
        #[serde(default)]
        from_id: u64,
        accept: bool,
    },
    Members {
        #[serde(default)]
        members: Vec<Member>,
    },
    Pong {
        n: u64,
        #[serde(default)]
        server_ms: i64,
    },
    Latency {
        #[serde(default)]
        entries: Vec<Latency>,
    },
    Closed {
        #[serde(default)]
        reason: String,
    },
    Error {
        #[serde(default)]
        code: String,
        #[serde(default)]
        message: String,
    },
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

    #[test]
    fn version_range_is_sane() {
        assert!(accepts_version(PROTOCOL_VERSION));
        assert!(accepts_version(MIN_PROTOCOL_VERSION));
        assert!(!accepts_version(PROTOCOL_VERSION + 1));
        assert!(!accepts_version(MIN_PROTOCOL_VERSION - 1));
    }

    #[test]
    fn the_server_state_frame_matches_this_client() {
        let text = include_str!("../../rooms-backend/fixtures/state_frame.json");
        let Ok(ServerMsg::State { state, server_ms }) = serde_json::from_str(text) else {
            panic!("the shared fixture must parse as a state frame");
        };
        assert_eq!(state.track_id, "12345");
        assert_eq!(state.position_ms, 5_000);
        assert_eq!(server_ms, 6_000);
    }

    #[test]
    fn state_frame_tolerates_unknown_and_missing_fields() {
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
}
