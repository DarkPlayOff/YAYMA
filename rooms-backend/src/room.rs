//! In-memory room registry and wire protocol.
//!
//! A room is a host connection plus listeners. The host is the only writer:
//! it publishes `(track, position, playing)` and the server stamps the
//! snapshot with its own monotonic clock so listeners never need the host's
//! clock. Everything is ephemeral — a restart closes every room.

use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::{Notify, mpsc};
use tracing::warn;

/// How long an empty room survives without its host connection. The host
/// token lets the same client reclaim it before the deadline. A room that still
/// has listeners is not empty: it stays frozen until the last one leaves.
pub const HOST_GRACE: Duration = Duration::from_secs(60);
/// How long a room whose host is alone with nothing playing may sit unused
/// before it is closed. Without it a host that opened a room and stopped
/// playing holds one of `MAX_ROOMS` slots for as long as its socket lives.
/// A host that keeps publishing, or that has listeners, keeps its room: this
/// reaps abandoned rooms, it does not stop a deliberate flood.
const IDLE_EMPTY_ROOM: Duration = Duration::from_secs(10 * 60);
/// A full room: one host and 15 listeners. Every state frame is copied to all
/// of them, so this is the main multiplier on a room's egress.
const MAX_MEMBERS: usize = 16;
pub const MAX_ROOMS: usize = 512;
/// Hard ceiling on simultaneous connections, because each one costs real RSS.
/// Override with `MAX_CONNECTIONS`.
const DEFAULT_MAX_CONNECTIONS: usize = 10_000;
/// Second line of defence: refuse new connections once the process RSS passes
/// this. Only enforced where the RSS can be read (Linux, i.e. the container).
const DEFAULT_MAX_MEMORY_MB: u64 = 256;
/// Typed on a phone with one thumb, so a short, unpunctuated code. Crockford
/// base32 keeps the digits and drops I, L, O and U, so a code read out loud
/// cannot be mistyped for another character. 32^8 ≈ 1.1e12 combinations.
const CODE_LEN: usize = 8;
const CODE_ALPHABET: &[u8] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";
/// Log a failed-lookup warning every this many misses, so an attack is visible
/// without flooding the log with normal typos.
const FAILURE_LOG_EVERY: u64 = 50;
const TOKEN_LEN: usize = 24;
/// Tokens keep the full alphabet: no 0/O/1/I confusion matters less there,
/// and 24 symbols of entropy are what protects the host slot.
const TOKEN_ALPHABET: &[u8] = b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789";
/// Sustained broadcasts per room, shared by `state` and `queue`. One frame is
/// copied to every listener, so this caps a room's egress and stops a hostile
/// host from flooding listeners with large queue frames. Real use is a
/// handful of state changes per song; a seek drag fits in the burst.
const BROADCAST_RATE: f64 = 2.0;
/// How much burst a room may save up, in broadcasts.
const BROADCAST_BURST: f64 = 6.0;

/// A latency change smaller than this is not worth a frame.
const LATENCY_STEP_MS: u32 = 25;
/// Anything above this is not a real round trip; the value is client-reported.
const MAX_LATENCY_MS: u32 = 5_000;
/// At most one latency frame per room in this window; changes in between are
/// batched into the next one.
const LATENCY_INTERVAL: Duration = Duration::from_secs(60);
/// How often the memory guard's RSS sample is refreshed. It only needs to
/// catch a trend, and the read happens on a timer instead of on the join path.
pub const RSS_TTL: Duration = Duration::from_secs(1);

/// Cap on the shared queue window. The client sends 26 items (5 back, 20 ahead,
/// the current one); 26 is that exact window, because a queue row now carries a
/// cover URL and a wider window at worst-case field lengths breaks the 16 KiB
/// inbound cap (40 items reach 22 KB).
const MAX_QUEUE_ITEMS: usize = 26;
/// Longest track id that travels in a queue frame or a queue edit, in bytes.
/// The two must match: a listener edits by id, and an id clipped shorter here
/// than in the edit would name a track the host cannot find, so the edit would
/// fail silently. Real ids are a few digits.
const MAX_TRACK_ID_BYTES: usize = 32;

/// Longest crossfade a listener will apply on a host's word. The setting itself
/// tops out well below this; the cap only stops a hostile host.
const MAX_FADE_MS: u32 = 30_000;
/// How many listener edits may wait for the host at once. Beyond this the host
/// cannot keep up anyway, so the sender is told to retry.
const MAX_QUEUE_REQUESTS: usize = 8;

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

#[derive(Deserialize, Debug)]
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
        #[serde(default)]
        rtt_ms: Option<u32>,
    },
    Close,
}

#[derive(Deserialize, Serialize, Clone, Debug, Default)]
pub struct TrackState {
    pub track_id: String,
    pub title: String,
    pub artists: String,
    pub duration_ms: u32,
    pub playing: bool,
    pub position_ms: u64,
    /// The host's crossfade length. A listener overlaps by the same amount, so
    /// both sides stay on one timeline instead of one running ahead.
    #[serde(default)]
    pub fade_ms: u32,
    /// The host is repeating the current track, so a listener must replay it
    /// instead of advancing into the next window row.
    #[serde(default)]
    pub repeat_single: bool,
}

/// One entry of the room's shared queue. Only what the room needs to draw the
/// list: the host resolves ids to full tracks on its side.
#[derive(Deserialize, Serialize, Clone, Debug, Default, PartialEq)]
pub struct QueueItem {
    #[serde(default)]
    pub track_id: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub artists: String,
    #[serde(default)]
    pub duration_ms: u32,
    /// Cover URL, so a listener shows the same row as the host even for a
    /// track its own account cannot see. Empty means placeholder art.
    #[serde(default)]
    pub cover: String,
}

#[derive(Deserialize, Serialize, Clone, Debug, Default, PartialEq)]
pub struct QueueState {
    /// A window around the current track, not the host's whole queue.
    #[serde(default)]
    pub items: Vec<QueueItem>,
    /// Index of the current track within `items`.
    #[serde(default)]
    pub index: u32,
    /// Absolute queue position of `items[0]`; absolute = `start + i`.
    #[serde(default)]
    pub start: u32,
    /// Length of the host's full queue.
    #[serde(default)]
    pub total: u32,
    /// Host-side switch: listeners' edits apply without waiting for approval.
    #[serde(default)]
    pub open_edit: bool,
}

/// A listener's edit. Addressed by track id rather than by position, so a
/// request still means something if the queue changed while the host was
/// deciding; a track that is gone by then is simply not found.
#[derive(Deserialize, Serialize, Clone, Debug, PartialEq)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum QueueOp {
    Add { item: QueueItem },
    Remove { track_id: String },
    Move { track_id: String, to: u32 },
}

#[derive(Serialize, Clone, Debug)]
pub struct MemberDto {
    pub id: u64,
    pub name: String,
    pub is_host: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub avatar_id: Option<String>,
}

/// Latency of one member, in the small frame that updates it. Kept out of
/// `Members` so a changing ping does not resend names and avatars.
#[derive(Serialize, Clone, Debug)]
pub struct LatencyEntry {
    pub id: u64,
    pub ms: u32,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Snapshot {
    pub track_id: String,
    pub title: String,
    pub artists: String,
    pub duration_ms: u32,
    pub playing: bool,
    pub position_ms: u64,
    /// Server clock (ms) when `position_ms` was true.
    pub updated_at: i64,
    /// The host's crossfade, forwarded so listeners overlap the same way.
    pub fade_ms: u32,
    /// The host is repeating the current track, so listeners replay it.
    pub repeat_single: bool,
}

#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    Host,
    Listener,
}

#[derive(Serialize, Debug)]
#[serde(tag = "t", rename_all = "lowercase")]
pub enum ServerMsg {
    Joined {
        code: String,
        role: Role,
        self_id: u64,
        #[serde(skip_serializing_if = "Option::is_none")]
        host_token: Option<String>,
        members: Vec<MemberDto>,
        #[serde(skip_serializing_if = "Option::is_none")]
        state: Option<Snapshot>,
        #[serde(skip_serializing_if = "Option::is_none")]
        queue: Option<QueueState>,
        /// Pending edits, only for a joining host: they were routed to its
        /// previous connection, which a reconnect replaced.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        requests: Vec<QueueRequestDto>,
        server_ms: i64,
    },
    State {
        state: Snapshot,
        server_ms: i64,
    },
    Queue {
        queue: QueueState,
    },
    /// Sent only to the host: a listener wants the queue changed.
    QueueRequest {
        id: u64,
        from_id: u64,
        name: String,
        op: QueueOp,
    },
    /// Sent to the requester once the host decided.
    QueueResolved {
        id: u64,
        from_id: u64,
        accept: bool,
    },
    Members {
        members: Vec<MemberDto>,
    },
    Pong {
        n: u64,
        server_ms: i64,
    },
    Latency {
        entries: Vec<LatencyEntry>,
    },
    Closed {
        reason: &'static str,
    },
    Error {
        code: &'static str,
        message: String,
    },
}

pub struct Member {
    pub name: String,
    /// Outbox of the connection. A full channel means the client stopped
    /// reading: [`Member::deliver`] wakes its socket so it reconnects and
    /// resyncs instead of showing stale members or a stale queue.
    /// Frames are `Arc<str>`, so one broadcast is allocated once per room no
    /// matter how many members it reaches; a stuck client queues pointers,
    /// not 15 copies of a queue frame.
    pub tx: mpsc::Sender<Arc<str>>,
    pub avatar_id: Option<String>,
    /// Woken when the server removes this connection (or gives up on its
    /// outbox); the socket handler then closes it.
    closed: Arc<Notify>,
    ping_ms: Option<u32>,
    /// The latency last broadcast to the room, so a change is measured from
    /// what listeners actually see, not from the previous private sample.
    latency_sent: Option<u32>,
}

struct Room {
    host_token: String,
    host_conn: Option<u64>,
    host_deadline: Option<Instant>,
    members: HashMap<u64, Member>,
    snapshot: Option<Snapshot>,
    last_latency: Option<Instant>,
    /// Broadcast budget. Every frame goes to up to 15 listeners, so a room's
    /// egress is `broadcasts x members`; this is the knob that bounds it.
    /// Deferred frames are flushed by [`Registry::flush_pending`].
    broadcast_tokens: f64,
    broadcast_refilled: Instant,
    pending_state: bool,
    /// Latest queue the host published, and the host's open-edit switch.
    queue: Option<QueueState>,
    /// A queue broadcast was deferred by the shared budget.
    pending_queue: bool,
    /// A member-list broadcast was deferred by the shared budget.
    pending_members: bool,
    /// A latency broadcast was deferred by the shared budget.
    pending_latency: bool,
    /// Last time the host published something. A room alone with nothing
    /// playing is closed after [`IDLE_EMPTY_ROOM`] of this.
    last_activity: Instant,
    /// Listener edits waiting for the host. Capped so a flood cannot grow this
    /// without bound; the host drains it by resolving each one.
    queue_requests: Vec<QueueRequest>,
    next_request_id: u64,
    /// Member ids start at 1 in every room. Ids are visible to everyone in
    /// the room, so a process-wide counter would leak how many connections
    /// the server has accepted to any client that watches its own id.
    next_member_id: u64,
}

struct QueueRequest {
    id: u64,
    from: u64,
    name: String,
    op: QueueOp,
}

#[derive(Serialize, Clone, Debug)]
pub struct QueueRequestDto {
    id: u64,
    from_id: u64,
    name: String,
    op: QueueOp,
}

// Built once per join and consumed immediately, so the variant size only
// costs stack space at that moment; boxing would be noise for no gain.
#[allow(clippy::large_enum_variant)]
pub enum JoinOutcome {
    Joined {
        code: String,
        conn: u64,
        role: Role,
        host_token: Option<String>,
        members: Vec<MemberDto>,
        state: Option<Snapshot>,
        queue: Option<QueueState>,
        /// Pending edits, only for a joining host: they were routed to its
        /// previous connection, which a reconnect replaced.
        requests: Vec<QueueRequestDto>,
        server_ms: i64,
        /// Woken when the server removes this socket; see [`Member::closed`].
        closed: Arc<Notify>,
    },
    NotFound,
    /// The room already has `MAX_MEMBERS`.
    Full,
    /// The process is at its connection ceiling.
    Busy,
}

pub struct Registry {
    rooms: HashMap<String, Room>,
    /// Live connections across all rooms; kept in step with `members`.
    connections: usize,
    max_connections: usize,
    max_memory_bytes: u64,
    /// Misses in `join`. A typo adds one; code guessing adds thousands, so
    /// this counter is the cheapest way to notice an attack without having to
    /// trust an IP that a proxy or carrier NAT hides.
    failed_lookups: u64,
    /// Rooms created and joins accepted since start, for the periodic stats
    /// line: they show usage and churn, which the live gauges cannot.
    created_total: u64,
    joined_total: u64,
    peak_connections: usize,
    /// Last RSS sample. Taken by a background timer via
    /// [`Registry::set_memory_sample`], so a join flood never turns the memory
    /// guard into a `/proc` read under the registry lock.
    rss: Option<u64>,
}

impl Default for Registry {
    fn default() -> Self {
        Self::new()
    }
}

impl Registry {
    pub fn new() -> Self {
        Self::with_limits(DEFAULT_MAX_CONNECTIONS, DEFAULT_MAX_MEMORY_MB * 1024 * 1024)
    }

    pub fn with_limits(max_connections: usize, max_memory_bytes: u64) -> Self {
        Self {
            rooms: HashMap::new(),
            connections: 0,
            max_connections,
            max_memory_bytes,
            failed_lookups: 0,
            created_total: 0,
            joined_total: 0,
            peak_connections: 0,
            rss: None,
        }
    }

    pub fn connections(&self) -> usize {
        self.connections
    }

    pub fn max_connections(&self) -> usize {
        self.max_connections
    }

    pub fn max_memory_bytes(&self) -> u64 {
        self.max_memory_bytes
    }

    pub fn rooms(&self) -> usize {
        self.rooms.len()
    }

    pub fn peak_connections(&self) -> usize {
        self.peak_connections
    }

    pub fn created_total(&self) -> u64 {
        self.created_total
    }

    pub fn joined_total(&self) -> u64 {
        self.joined_total
    }

    pub fn failed_lookups(&self) -> u64 {
        self.failed_lookups
    }

    /// True when the process has already spent its memory budget. Unreadable
    /// RSS (non-Linux) means "no opinion" and leaves the connection cap to do
    /// the job. This reads the cached sample only: the `/proc` read happens on
    /// a timer, never on the join path while the registry lock is held.
    fn over_memory(&self) -> bool {
        self.rss.is_some_and(|rss| rss > self.max_memory_bytes)
    }

    /// Replaces the memory guard's sample. Called by the server's timer, which
    /// reads `/proc` outside the lock.
    pub fn set_memory_sample(&mut self, bytes: Option<u64>) {
        self.rss = bytes;
    }

    /// Creates a room; `code` is generated. Host token is returned once and
    /// never sent to listeners.
    pub fn create(
        &mut self,
        name: String,
        avatar_id: Option<String>,
        tx: mpsc::Sender<Arc<str>>,
    ) -> Option<JoinOutcome> {
        if self.rooms.len() >= MAX_ROOMS {
            return None;
        }
        if self.connections >= self.max_connections || self.over_memory() {
            return Some(JoinOutcome::Busy);
        }
        let code = loop {
            let candidate = random_code();
            if !self.rooms.contains_key(&candidate) {
                break candidate;
            }
        };
        let now_ms = now_ms();
        let host_token = random_token();
        let conn = 1;
        let closed = Arc::new(Notify::new());
        let mut members = HashMap::new();
        members.insert(
            conn,
            Member {
                name: name.clone(),
                tx,
                avatar_id,
                closed: closed.clone(),
                ping_ms: None,
                latency_sent: None,
            },
        );
        self.rooms.insert(
            code.clone(),
            Room {
                host_token: host_token.clone(),
                host_conn: Some(conn),
                host_deadline: None,
                members,
                snapshot: None,
                last_latency: None,
                broadcast_tokens: BROADCAST_BURST,
                broadcast_refilled: Instant::now(),
                pending_state: false,
                queue: None,
                pending_queue: false,
                pending_members: false,
                pending_latency: false,
                last_activity: Instant::now(),
                queue_requests: Vec::new(),
                next_request_id: 1,
                next_member_id: 2,
            },
        );
        let room = self.rooms.get(&code)?;
        self.connections += 1;
        self.created_total += 1;
        self.peak_connections = self.peak_connections.max(self.connections);
        Some(JoinOutcome::Joined {
            code,
            conn,
            role: Role::Host,
            host_token: Some(host_token),
            members: room.members_dto(),
            state: None,
            queue: None,
            requests: Vec::new(),
            server_ms: now_ms,
            closed,
        })
    }

    /// Joins an existing room, or reclaims host when `host_token` matches.
    pub fn join(
        &mut self,
        code: &str,
        name: String,
        avatar_id: Option<String>,
        tx: mpsc::Sender<Arc<str>>,
        host_token: &str,
    ) -> JoinOutcome {
        let code = normalize_code(code);
        // Only a complete code can name a room; anything shorter is a typo in
        // progress, not a guess worth counting.
        if code.len() != CODE_LEN {
            return JoinOutcome::NotFound;
        }
        if !self.rooms.contains_key(&code) {
            self.failed_lookups += 1;
            if self.failed_lookups.is_multiple_of(FAILURE_LOG_EVERY) {
                warn!(
                    misses = self.failed_lookups,
                    rooms = self.rooms.len(),
                    "room lookups are missing; possible code guessing"
                );
            }
            return JoinOutcome::NotFound;
        }
        let now_ms = now_ms();
        let connections = self.connections;
        let max_connections = self.max_connections;
        let over_memory = self.over_memory();
        let room = self.rooms.get_mut(&code).expect("room checked above");
        let is_host = !host_token.is_empty() && host_token == room.host_token;
        // The host may reconnect into a full room: its stale socket is one of
        // the members, and the reclaim below evicts it. Refusing here would
        // lock the host out of its own room until that socket disappears. If
        // the old socket is already gone, the room may sit one member over
        // the cap; a room without its host is useless.
        if !is_host && room.members.len() >= MAX_MEMBERS {
            return JoinOutcome::Full;
        }
        let conn = room.next_member_id;
        room.next_member_id += 1;

        // Reclaiming the host slot frees the old socket, so it does not need
        // a second connection slot.
        let reclaimed = is_host && room.host_conn.is_some_and(|old| old != conn);
        if connections + 1 - usize::from(reclaimed) > max_connections || over_memory {
            return JoinOutcome::Busy;
        }
        if is_host {
            // A reconnect races the old socket: evict it so the same account
            // does not show up twice.
            if reclaimed
                && let Some(old) = room.host_conn.take()
                && let Some(old_member) = room.members.remove(&old)
            {
                old_member.deliver(frame(&ServerMsg::Closed { reason: "replaced" }));
                old_member.closed.notify_one();
                self.connections = self.connections.saturating_sub(1);
            }
            room.host_conn = Some(conn);
            room.host_deadline = None;
            room.last_activity = Instant::now();
        }

        let closed = Arc::new(Notify::new());
        room.members.insert(
            conn,
            Member {
                name,
                tx,
                avatar_id,
                closed: closed.clone(),
                ping_ms: None,
                latency_sent: None,
            },
        );
        self.connections += 1;
        self.joined_total += 1;
        self.peak_connections = self.peak_connections.max(self.connections);

        let role = if room.host_conn == Some(conn) {
            Role::Host
        } else {
            Role::Listener
        };
        // The new socket gets the member list in `Joined`, so only the members
        // already in the room need the broadcast. Sending it twice would spend
        // one of the room's two frames per second for nothing.
        emit_members(room, Some(conn));

        JoinOutcome::Joined {
            code,
            conn,
            role,
            // Only `create` hands the token out. On a reconnect the client
            // already has it, and every extra frame carrying it is another
            // chance for it to land in a proxy log.
            host_token: None,
            members: room.members_dto(),
            state: room.snapshot.clone(),
            queue: room.queue.clone(),
            requests: room.host_requests(role == Role::Host),
            server_ms: now_ms,
            closed,
        }
    }

    /// Records the round trip a client measured and reports it to the room.
    /// The number comes from the client, so it is clamped: a member must not
    /// be able to paint "4294967295 ms" in everyone's UI.
    /// The frame carries only the members whose number moved, so a steady
    /// network costs a handful of bytes a minute instead of a full member
    /// list (with avatars) every ten seconds.
    pub fn record_latency(&mut self, code: &str, conn: u64, rtt_ms: u32) {
        let rtt_ms = rtt_ms.min(MAX_LATENCY_MS);
        let Some(room) = self.rooms.get_mut(code) else {
            return;
        };
        let Some(member) = room.members.get_mut(&conn) else {
            return;
        };
        member.ping_ms = Some(rtt_ms);
        // A frame already waiting for budget carries this sample too.
        if room.pending_latency {
            return;
        }
        // Compare against the number listeners actually saw, not the previous
        // private sample: a change made inside the window is not lost just
        // because the next probe reports the same stable value.
        let first = member.latency_sent.is_none();
        let due = first
            || room
                .last_latency
                .is_none_or(|at| at.elapsed() >= LATENCY_INTERVAL);
        if due {
            emit_latency(room);
        }
    }

    /// Accepts a control frame only from the current host. Returns false when
    /// the sender is a listener (or a replaced host).
    pub fn control(&mut self, code: &str, conn: u64, state: TrackState) -> bool {
        let now_ms = now_ms();
        let Some(room) = self.rooms.get_mut(code) else {
            return false;
        };
        if room.host_conn != Some(conn) {
            return false;
        }
        let state = sanitize(state);
        // A resent snapshot changes nothing; do not pay 15 copies for it.
        if let Some(prev) = &room.snapshot
            && prev.track_id == state.track_id
            && prev.playing == state.playing
            && prev.position_ms == state.position_ms
        {
            return true;
        }
        room.snapshot = Some(Snapshot {
            track_id: state.track_id,
            title: state.title,
            artists: state.artists,
            duration_ms: state.duration_ms,
            playing: state.playing,
            position_ms: state.position_ms,
            updated_at: now_ms,
            fade_ms: state.fade_ms,
            repeat_single: state.repeat_single,
        });
        room.last_activity = Instant::now();
        emit_state(room, now_ms);
        true
    }

    /// Stores and broadcasts the queue the host published. Returns false when
    /// the sender is not the current host.
    pub fn publish_queue(&mut self, code: &str, conn: u64, queue: QueueState) -> bool {
        let Some(room) = self.rooms.get_mut(code) else {
            return false;
        };
        if room.host_conn != Some(conn) {
            return false;
        }
        let queue = sanitize_queue(queue);
        if room.queue.as_ref() == Some(&queue) {
            return true;
        }
        room.queue = Some(queue.clone());
        room.last_activity = Instant::now();
        // A pending edit for a track the host has since removed can no longer
        // mean anything; tell the sender instead of leaving it waiting, then
        // drop it so the host's inbox stays honest.
        {
            let (queue_requests, members) = (&mut room.queue_requests, &room.members);
            queue_requests.retain(|request| {
                if request_applies(&queue, &request.op) {
                    return true;
                }
                if let Some(member) = members.get(&request.from) {
                    member.deliver(frame(&ServerMsg::QueueResolved {
                        id: request.id,
                        from_id: request.from,
                        accept: false,
                    }));
                }
                false
            });
        }
        emit_queue(room);
        true
    }

    /// Routes a listener's edit to the host. An error code comes back instead
    /// when the room has no queue yet or the host's inbox is full.
    pub fn queue_op(&mut self, code: &str, conn: u64, op: QueueOp) -> Result<(), &'static str> {
        let Some(room) = self.rooms.get_mut(code) else {
            return Err("not_member");
        };
        if !room.members.contains_key(&conn) {
            return Err("not_member");
        }
        if room.queue.is_none() {
            return Err("no_queue");
        }
        // Without a host nobody can approve, and the inbox would only fill up.
        let Some(host) = room.host_conn.and_then(|host| room.members.get(&host)) else {
            return Err("no_host");
        };
        if room.queue_requests.len() >= MAX_QUEUE_REQUESTS {
            return Err("queue_busy");
        }
        // `conn` is a member: checked above, and nothing removes members while
        // this lock is held.
        let name = room.members[&conn].name.clone();
        let id = room.next_request_id;
        let op = sanitize_op(op);
        let text = frame(&ServerMsg::QueueRequest {
            id,
            from_id: conn,
            name: name.clone(),
            op: op.clone(),
        });
        // Record the request only after the host received it: a request the
        // host never saw would sit in the inbox forever, and eight of those
        // block queue edits for the rest of the room's life.
        if host.tx.try_send(text.into()).is_err() {
            return Err("queue_busy");
        }
        room.next_request_id += 1;
        room.queue_requests.push(QueueRequest {
            id,
            from: conn,
            name,
            op,
        });
        Ok(())
    }

    /// Host's answer to a routed edit. Returns false when the sender is not the
    /// host or the request is already gone.
    pub fn resolve_queue(&mut self, code: &str, conn: u64, id: u64, accept: bool) -> bool {
        let Some(room) = self.rooms.get_mut(code) else {
            return false;
        };
        if room.host_conn != Some(conn) {
            return false;
        }
        let Some(position) = room
            .queue_requests
            .iter()
            .position(|request| request.id == id)
        else {
            return false;
        };
        let request = room.queue_requests.remove(position);
        if let Some(member) = room.members.get(&request.from) {
            member.deliver(frame(&ServerMsg::QueueResolved {
                id,
                from_id: request.from,
                accept,
            }));
        }
        true
    }

    /// Sends deferred snapshots whose room has budget again. Called on a timer;
    /// without it the last state of a burst would never reach listeners.
    pub fn flush_pending(&mut self) {
        let now_ms = now_ms();
        for room in self.rooms.values_mut() {
            if room.pending_state {
                emit_state(room, now_ms);
            }
            if room.pending_queue {
                emit_queue(room);
            }
            if room.pending_members {
                emit_members(room, None);
            }
            if room.pending_latency {
                emit_latency(room);
            }
        }
    }

    /// Removes a connection. Host loss freezes playback and keeps the room
    /// alive for [`HOST_GRACE`] when it is empty, or for as long as any
    /// listener stays, so a closed laptop does not end everyone's session.
    pub fn leave(&mut self, code: &str, conn: u64) {
        let now_ms = now_ms();
        let Some(room) = self.rooms.get_mut(code) else {
            return;
        };
        // A socket that was never a member (a replaced host's old connection)
        // still reaches `leave`; sending a member list for it would spend one
        // of the room's two frames per second for nothing.
        if room.members.remove(&conn).is_none() {
            return;
        }
        self.connections = self.connections.saturating_sub(1);
        // A request from a member who left can never be answered, and the
        // host's inbox must not show ghosts.
        room.queue_requests.retain(|request| request.from != conn);

        if room.host_conn == Some(conn) {
            room.host_conn = None;
            room.host_deadline = Some(Instant::now() + HOST_GRACE);
            // Nobody is left to approve these, so answer the senders instead
            // of leaving them waiting out the grace window.
            for request in room.queue_requests.drain(..) {
                if let Some(member) = room.members.get(&request.from) {
                    member.deliver(frame(&ServerMsg::QueueResolved {
                        id: request.id,
                        from_id: request.from,
                        accept: false,
                    }));
                }
            }
            if let Some(snapshot) = room.snapshot.as_mut()
                && snapshot.playing
            {
                snapshot.position_ms = projected(snapshot, now_ms);
                snapshot.playing = false;
                snapshot.updated_at = now_ms;
                emit_state(room, now_ms);
            }
        }

        emit_members(room, None);
    }

    /// Host closed the room explicitly.
    pub fn close(&mut self, code: &str, conn: u64) {
        let Some(room) = self.rooms.get(code) else {
            return;
        };
        if room.host_conn != Some(conn) {
            return;
        }
        shutdown(room, "room_closed");
        self.connections = self.connections.saturating_sub(room.members.len());
        self.rooms.remove(code);
    }

    /// Drops rooms whose host-grace window ended with nobody left, and closes
    /// empty rooms nobody has used for [`IDLE_EMPTY_ROOM`]. Frames that cannot
    /// be delivered are dropped with the room.
    pub fn cleanup(&mut self) {
        let now = Instant::now();
        let mut drop_codes = Vec::new();
        for (code, room) in &mut self.rooms {
            // Only an empty room ends on the deadline: listeners still present
            // are a live session waiting out a host that may come back.
            let expired = match room.host_deadline {
                Some(deadline) => {
                    room.host_conn.is_none() && room.members.is_empty() && now >= deadline
                }
                None => false,
            };
            let idle = room.host_conn.is_some()
                && room.members.len() == 1
                && room
                    .snapshot
                    .as_ref()
                    .is_none_or(|snapshot| !snapshot.playing)
                && now.saturating_duration_since(room.last_activity) >= IDLE_EMPTY_ROOM;
            if expired || idle {
                shutdown(room, if expired { "host_timeout" } else { "idle" });
                drop_codes.push(code.clone());
            }
        }
        for code in drop_codes {
            if let Some(room) = self.rooms.remove(&code) {
                self.connections = self.connections.saturating_sub(room.members.len());
            }
        }
    }
}

impl Room {
    /// Pending edits, only for a joining host: they were routed to its
    /// previous connection, which a reconnect replaced.
    fn host_requests(&self, is_host: bool) -> Vec<QueueRequestDto> {
        self.queue_requests
            .iter()
            .filter(|_| is_host)
            .map(|request| QueueRequestDto {
                id: request.id,
                from_id: request.from,
                name: request.name.clone(),
                op: request.op.clone(),
            })
            .collect()
    }

    fn members_dto(&self) -> Vec<MemberDto> {
        self.members
            .iter()
            .map(|(id, member)| MemberDto {
                id: *id,
                name: member.name.clone(),
                is_host: self.host_conn == Some(*id),
                avatar_id: member.avatar_id.clone(),
            })
            .collect()
    }
}

/// Position at `now_ms`, capped by the track duration so a stale snapshot
/// cannot scroll past the end.
pub fn projected(snapshot: &Snapshot, now_ms: i64) -> u64 {
    if !snapshot.playing {
        return snapshot.position_ms;
    }
    let elapsed = (now_ms - snapshot.updated_at).max(0) as u64;
    let position = snapshot.position_ms.saturating_add(elapsed);
    if snapshot.duration_ms > 0 {
        position.min(u64::from(snapshot.duration_ms))
    } else {
        position
    }
}

/// Server clock, in ms since start. A plain atomic instead of a registry read:
/// every client ping asks for this, and taking the registry mutex on that hot
/// path would let one connection stall joins for the whole process.
pub fn now_ms() -> i64 {
    static START: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_millis() as i64
}

/// Resident set size of this process. Linux only, which is where the server
/// runs; elsewhere the connection cap is the only limit.
#[cfg(target_os = "linux")]
pub fn current_rss_bytes() -> Option<u64> {
    // /proc/self/statm: size resident shared text lib data dt, in pages.
    let statm = std::fs::read_to_string("/proc/self/statm").ok()?;
    let resident: u64 = statm.split_whitespace().nth(1)?.parse().ok()?;
    Some(resident * 4096)
}

#[cfg(not(target_os = "linux"))]
pub fn current_rss_bytes() -> Option<u64> {
    None
}

/// Accepts what a person might type for a code: any case, with spaces or
/// dashes, and the classic confusions. `O` becomes `0`, `I` and `L` become `1`;
/// anything outside the alphabet is dropped rather than rejected, so a pasted
/// "12 34-56 78" still works. A prefix made of alphabet letters does not:
/// "tel:12345678" becomes "TE112345". Old all-digit codes are a valid subset,
/// so codes handed out before base32 keep working.
pub fn normalize_code(raw: &str) -> String {
    raw.chars()
        .filter(char::is_ascii)
        .map(|c| c.to_ascii_uppercase())
        .map(|c| match c {
            'O' => '0',
            'I' | 'L' => '1',
            other => other,
        })
        .filter(|c| CODE_ALPHABET.contains(&(*c as u8)))
        .take(CODE_LEN)
        .collect()
}

fn sanitize(state: TrackState) -> TrackState {
    TrackState {
        track_id: printable(&state.track_id, 128),
        title: printable(&state.title, 200),
        artists: printable(&state.artists, 200),
        duration_ms: state.duration_ms.min(24 * 60 * 60 * 1000),
        playing: state.playing,
        position_ms: state.position_ms.min(24 * 60 * 60 * 1000),
        // A listener applies this to its own player, so a hostile host must not
        // be able to ask for an absurd overlap.
        fade_ms: state.fade_ms.min(MAX_FADE_MS),
        repeat_single: state.repeat_single,
    }
}

/// Text shown in everyone's UI, so drop characters that let a member hide or
/// reverse what other people read: control codes, bidi overrides and
/// zero-width joiners. `\u{202e}` alone would flip the rest of a line.
fn sanitize_item(item: QueueItem) -> QueueItem {
    QueueItem {
        // 32 bytes for the id and 64 for the text: the queue row is a single
        // ellipsised line, and a 26-item window at these byte caps stays under
        // the 16 KiB inbound cap even when every character is CJK or a quote
        // (which JSON escapes to two bytes).
        track_id: printable_bytes(&item.track_id, MAX_TRACK_ID_BYTES),
        title: printable_bytes(&item.title, 64),
        artists: printable_bytes(&item.artists, 64),
        duration_ms: item.duration_ms.min(24 * 60 * 60 * 1000),
        cover: sanitize_cover(&item.cover),
    }
}

fn sanitize_queue(mut queue: QueueState) -> QueueState {
    queue.items.truncate(MAX_QUEUE_ITEMS);
    queue.items = queue.items.into_iter().map(sanitize_item).collect();
    let last = queue.items.len().saturating_sub(1) as u32;
    queue.index = queue.index.min(last);
    queue.start = queue.start.min(queue.total);
    queue
}

fn sanitize_op(op: QueueOp) -> QueueOp {
    match op {
        QueueOp::Add { item } => QueueOp::Add {
            item: sanitize_item(item),
        },
        QueueOp::Remove { track_id } => QueueOp::Remove {
            track_id: printable_bytes(&track_id, MAX_TRACK_ID_BYTES),
        },
        QueueOp::Move { track_id, to } => QueueOp::Move {
            track_id: printable_bytes(&track_id, MAX_TRACK_ID_BYTES),
            to,
        },
    }
}

/// Whether a pending edit still targets something in the queue. An add is
/// self-contained; the rest address a track that may have been removed.
fn request_applies(queue: &QueueState, op: &QueueOp) -> bool {
    match op {
        QueueOp::Add { .. } => true,
        QueueOp::Remove { track_id } | QueueOp::Move { track_id, .. } => {
            queue.items.iter().any(|item| &item.track_id == track_id)
        }
    }
}

pub fn printable(raw: &str, max: usize) -> String {
    raw.chars()
        .filter(|c| {
            !c.is_control()
                && !matches!(
                    c,
                    '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'
                )
        })
        .take(max)
        .collect()
}

/// [`printable`] capped in UTF-8 bytes. A queue frame's size is bytes, not
/// characters: a 64-char CJK title is 192 bytes and pushed the host's 26-row
/// window over the 16 KiB inbound cap. The cut lands on a character boundary.
fn printable_bytes(raw: &str, max: usize) -> String {
    let mut filtered = printable(raw, usize::MAX);
    let mut end = filtered.len().min(max);
    while !filtered.is_char_boundary(end) {
        end -= 1;
    }
    filtered.truncate(end);
    filtered
}

/// Longest cover URL the wire carries, in bytes. A real track cover is ~100
/// chars: host, `get-music-content` path with two segments, and `600x600`.
const MAX_COVER_BYTES: usize = 160;

/// The only hosts a queue cover may come from. A cover is a URL every
/// listener's device fetches on its own, so a room must not be able to point
/// them at a server it chooses — that would leak every listener's address.
///
/// `music-avatars` serves user-uploaded art; dropping it left those rows
/// without covers for listeners while the host still saw them.
const COVER_HOSTS: [&str; 3] = [
    "https://avatars.yandex.net/",
    "https://avatars.mds.yandex.net/",
    "https://music-avatars.music.yandex.net/",
];

/// Keeps a cover only when it is a plain URL on Yandex's avatar hosts.
/// Anything else becomes empty, which clients draw as placeholder art.
///
/// A URL over the cap is dropped rather than clipped: a cut-off URL is
/// guaranteed to 404, and an error icon is worse than placeholder art.
pub fn sanitize_cover(raw: &str) -> String {
    let url = printable_bytes(raw, MAX_COVER_BYTES);
    let plain = url
        .bytes()
        .all(|b| b.is_ascii_graphic() && b != b'"' && b != b'\\');
    if raw.len() <= MAX_COVER_BYTES
        && plain
        && COVER_HOSTS.iter().any(|host| url.starts_with(host))
    {
        url
    } else {
        String::new()
    }
}

/// Avatars live on one fixed Yandex host, so the wire carries only the id.
/// A real id is one or two segments (`12345/avatar-PLACEHOLDER-1`).
/// Restricting each segment's charset and rejecting empty or dotted segments
/// keeps a member from smuggling anything else into the URL every other
/// client will fetch.
pub fn sanitize_avatar_id(raw: String) -> Option<String> {
    let id = raw.trim();
    (!id.is_empty()
        && id.len() <= 96
        && id.split('/').all(|segment| {
            !segment.is_empty()
                && segment.len() <= 64
                && segment
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        }))
    .then(|| id.to_string())
}

fn random_code() -> String {
    use rand::RngExt;
    let mut rng = rand::rng();
    (0..CODE_LEN)
        .map(|_| char::from(CODE_ALPHABET[rng.random_range(0..CODE_ALPHABET.len())]))
        .collect()
}

fn random_token() -> String {
    use rand::RngExt;
    let mut rng = rand::rng();
    (0..TOKEN_LEN)
        .map(|_| TOKEN_ALPHABET[rng.random_range(0..TOKEN_ALPHABET.len())] as char)
        .collect()
}

pub fn frame(msg: &ServerMsg) -> String {
    serde_json::to_string(msg).unwrap_or_default()
}

/// Tells every member why the room ended and wakes each socket so it closes.
/// Shared by `close` and `cleanup` so the two paths cannot drift apart.
fn shutdown(room: &Room, reason: &'static str) {
    for member in room.members.values() {
        member.deliver(frame(&ServerMsg::Closed { reason }));
        member.closed.notify_one();
    }
}

impl Member {
    /// Sends one frame; a full outbox means the client stopped reading, so
    /// wake its socket to close and reconnect for a full resync.
    fn deliver(&self, text: impl Into<Arc<str>>) {
        if self.tx.try_send(text.into()).is_err() {
            self.closed.notify_one();
        }
    }
}

/// Sends the room's current snapshot if the budget allows, otherwise marks it
/// as pending. The snapshot is complete, so dropping intermediate ones loses
/// nothing — the last one wins.
fn emit_state(room: &mut Room, now_ms: i64) {
    if !take_token(room) {
        room.pending_state = true;
        return;
    }
    room.pending_state = false;
    if let Some(snapshot) = room.snapshot.clone() {
        broadcast(
            room,
            &ServerMsg::State {
                state: snapshot,
                server_ms: now_ms,
            },
        );
    }
}

/// Sends the stored queue if the shared budget allows. It shares the state
/// budget because every queue frame is copied to every listener too.
fn emit_queue(room: &mut Room) {
    if !take_token(room) {
        room.pending_queue = true;
        return;
    }
    room.pending_queue = false;
    if let Some(queue) = room.queue.clone() {
        broadcast(room, &ServerMsg::Queue { queue });
    }
}

/// Sends the member list if the shared budget allows, otherwise marks it
/// pending. Joins and leaves must not bypass the budget: anyone who knows the
/// code can cycle sockets, and two member lists per cycle fill every
/// listener's outbox and get it disconnected.
fn emit_members(room: &mut Room, except: Option<u64>) {
    if !take_token(room) {
        room.pending_members = true;
        return;
    }
    room.pending_members = false;
    let text: Arc<str> = frame(&ServerMsg::Members {
        members: room.members_dto(),
    })
    .into();
    for (id, member) in &room.members {
        if Some(*id) != except {
            member.deliver(text.clone());
        }
    }
}

/// Sends the latency deltas if the shared budget allows. The room's own
/// one-minute window decides when this is tried; the budget is what keeps a
/// join flood from turning every newcomer's first ping into a frame.
fn emit_latency(room: &mut Room) {
    // Work out what moved before spending a token: a probe that changed
    // nothing must not eat a broadcast the host could have used for a seek,
    // and `last_latency` stays where it was so the next probe tries again.
    let entries: Vec<LatencyEntry> = room
        .members
        .iter()
        .filter_map(|(id, member)| {
            let ms = member.ping_ms?;
            let moved = member
                .latency_sent
                .is_none_or(|sent| sent.abs_diff(ms) >= LATENCY_STEP_MS);
            moved.then_some(LatencyEntry { id: *id, ms })
        })
        .collect();
    if entries.is_empty() {
        room.pending_latency = false;
        return;
    }
    if !take_token(room) {
        room.pending_latency = true;
        return;
    }
    room.pending_latency = false;
    for entry in &entries {
        if let Some(member) = room.members.get_mut(&entry.id) {
            member.latency_sent = Some(entry.ms);
        }
    }
    room.last_latency = Some(Instant::now());
    broadcast(room, &ServerMsg::Latency { entries });
}

/// Refills the room's token bucket and spends one token. Shared by every
/// room-wide frame, so none of them can exceed the room's broadcast ceiling.
fn take_token(room: &mut Room) -> bool {
    let now = Instant::now();
    let elapsed = now
        .saturating_duration_since(room.broadcast_refilled)
        .as_secs_f64();
    room.broadcast_tokens = (room.broadcast_tokens + elapsed * BROADCAST_RATE).min(BROADCAST_BURST);
    room.broadcast_refilled = now;
    if room.broadcast_tokens < 1.0 {
        return false;
    }
    room.broadcast_tokens -= 1.0;
    true
}

fn broadcast(room: &Room, msg: &ServerMsg) {
    // Allocated once per room: listeners share this `Arc`, not a copy each.
    let text: Arc<str> = frame(msg).into();
    for member in room.members.values() {
        member.deliver(text.clone());
    }
}

#[cfg(test)]
mod tests;
