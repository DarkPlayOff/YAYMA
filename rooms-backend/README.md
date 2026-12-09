# Room server for YAYMA

Ephemeral rooms that keep several clients on the same track. The server keeps
only `(track, position, playing)` per room in memory; audio always plays from
each participant's own account.

## Protocol

One WebSocket at `/ws`, JSON frames tagged with `t`. The first frame must be
`hello`; `code: ""` creates a room and returns the share code plus a host
token. Only the connection holding that token may send `control`. Codes are
eight Crockford base32 symbols — digits plus upper-case letters without
`I`, `L`, `O` and `U` — so they can be read out loud without ambiguity. Input
is folded before lookup: any case, `O`→`0`, `I`/`L`→`1`, separators dropped.

### Queue

The host owns the queue and republishes it whenever it changes; edits never
mutate the server's state directly. The frame carries only a window around the
current track: 5 tracks behind and 20 ahead, plus `start` (absolute position of
`items[0]`, so a move request can address the real slot) and `total` (length of
the host's full queue). The host's own queue stays local and unlimited, so a
long playlist is not affected — the window only bounds what the room sees, and
keeps the frame well under the inbound size cap.

- Any member sends `queueop {op}`; `op` is `add {item}`, `remove {track_id}` or
  `move {track_id, to}`. Addressed by track id, so a request still means
  something if the queue moved while it was in flight.
- The server routes it to the host as `queuerequest {id, from_id, name, op}`.
  At most 8 wait at once; beyond that, or when the host's outbox is full, the
  sender gets `queue_busy`.
- The host answers with `queueresolve {id, accept}`; the requester gets
  `queueresolved {id, accept}`. The host then applies the edit to its own
  player, and the next publish carries it to the room. If a publish drops a
  track out of the window while an edit for it is still waiting, the server
  answers that edit with `accept: false` instead of leaving it unanswered.
- `open_edit` is the host's switch: when true, listeners' edits apply without
  approval. Routing is the same, so the host still sees every change.

Every room broadcast — `state`, `queue`, `members` and `latency` — shares one
budget (about 2/s with a burst of 6), so neither a hostile host nor a flood of
joins and leaves can fill listeners' outboxes. A client whose outbox fills is
disconnected; it reconnects and receives the full room state, so members and
the queue resync instead of staying stale.

`hello` carries `v`, the protocol version. A build from before the field
existed sends nothing, which is treated as version 1, so versioning can never
break a client that already works. The server accepts
`MIN_PROTOCOL_VERSION..=PROTOCOL_VERSION`; anything outside that range is
refused with `error {code: "client_too_old" | "client_too_new"}` instead of
letting the client misread frames and look like a frozen room. The client
treats those two as terminal: it ends the session with "update the app" rather
than reconnecting into the same refusal.

Bump `PROTOCOL_VERSION` (in both the server and `rooms/proto.rs`) only for a
change that would make an older client misbehave: renaming or removing a field,
or changing its meaning. Adding a field is safe in both directions, because the
server ignores unknown keys and every client-side field has `#[serde(default)]`
— but only if clients default their fields, so a new client never drops the
whole frame from an older server. That also fixes the rollout order: **server
first, then clients**, and `MIN_PROTOCOL_VERSION` stays at the old version for
one release so the two can overlap.

- client → server: `hello`, `control`, `ping`, `close`
- server → client: `joined`, `state`, `members`, `latency`, `pong`, `closed`, `error`

`hello` also carries `avatar_id` — the Yandex avatar identifier only, never a
URL. A real id is one or two path segments, e.g.
`12345/avatar-PLACEHOLDER-1`. Avatars live on one fixed host, so clients
rebuild `https://avatars.mds.yandex.net/get-yapic/<id>/islands-200`
locally. Each segment is validated as `[A-Za-z0-9_-]{1,64}` (96 chars total,
no empty or dotted segments), which stops a member from pointing other clients
at a URL of their choosing.

`updated_at` is the server's monotonic clock, so the host never has to share
its clock and listeners only need one round trip to estimate it.

Every 30 s a client sends `ping {n, rtt_ms}`, where `rtt_ms` is the round trip
it measured for its previous probe. One exchange therefore serves both the
clock and the latency display, and the server answers with `pong {n, server_ms}`.

Latency is published as a delta: `latency {entries: [{id, ms}]}` carries only
the members whose number moved by 25 ms or more, at most once a minute (a
new member's first number goes out immediately). Names and avatars travel
only in `joined`/`members`, so they are never resent just because a ping
changed.

## Deploy

State is in memory, so run exactly **one replica** — replicas would each have
their own rooms. A room whose host is alone with nothing playing is closed
after 10 minutes, so an abandoned room does not hold one of the 512 slots; a
host that is playing or has listeners keeps it. Losing the host freezes the
room rather than ending it: it is dropped when its last listener leaves (or
after 60 seconds if nobody is left to hear it). Health check: `GET /healthz`.
`PORT`, `MAX_CONNECTIONS` and
`MAX_MEMORY_MB` are plain environment variables, set per deployment.
`ALLOWED_ORIGINS` is a comma-separated list of browser origins allowed to open
`/ws`; unset means every request that carries an `Origin` header is refused
with 403. The desktop app is a native WebSocket client and sends no `Origin`,
so it works with the default; add your web origin only if you host one. One line
every five minutes reports `rooms`, `connections`, `peak_connections`, `rss_mb`,
`rooms_created`, `joins`, `failed_lookups` and the rejection counters, which is
enough to see capacity and memory trends without a metrics stack.
