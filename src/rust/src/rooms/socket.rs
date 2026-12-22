//! The socket task: connect, reconnect and the frame loop.
//!
//! `run` owns the connection for the whole session and reconnects with the
//! stored host token; `connected` runs the loop for one socket, and `Conn` is
//! the only writer to the player and to the follower state.

use super::*;

pub(super) const PUBLISH_INTERVAL: Duration = Duration::from_millis(200);
pub(super) const PING_INTERVAL: Duration = Duration::from_secs(30);
pub(super) const DRIFT_INTERVAL: Duration = Duration::from_secs(1);

pub(super) const RECONNECT_DELAYS: [Duration; 5] = [
    Duration::from_secs(1),
    Duration::from_secs(2),
    Duration::from_secs(4),
    Duration::from_secs(8),
    Duration::from_secs(15),
];

type Ws = WebSocketStream<MaybeTlsStream<tokio::net::TcpStream>>;

/// Result of a background track fetch for a listener. Applying it on the socket
/// task keeps every write to the player and to [`Follower`] in one place, while
/// the fetch itself never blocks the frame loop.
pub(super) enum Loaded {
    Arrived {
        // Boxed: a full `Track` dwarfs the failure variant, and this travels
        // one hop through a channel, not in bulk.
        track: Box<yandex_music::model::track::Track>,
        track_id: String,
        position_ms: u64,
        playing: bool,
    },
    /// Nothing to load: the fetch failed, or an interruption came back while it
    /// was in flight. `unavailable` drives the one-time notice.
    Failed { track_id: String, unavailable: bool },
}

/// Verdict of an accepted queue edit, computed in the background because it may
/// need the same fetch. It goes out on the loop so this task stays the only
/// writer of the socket.
struct Applied {
    id: u64,
    accept: bool,
}

pub(super) enum Outcome {
    /// The room is gone for good; no reconnect.
    Closed(String),
    /// Socket died; reconnect with the stored host token. `joined` says the
    /// retry follows a working join, which is what resets the backoff — a
    /// socket that dies before `joined` is a failing attempt, not a success.
    Dropped {
        joined: bool,
    },
    Shutdown,
    /// The very first join failed; report it to `join` instead of emitting.
    Failed(String),
}

/// Where and as whom to join. `code` is empty to create the room; the server
/// answers with the real one, which every reconnect must reuse or the host
/// would open a second room.
pub(super) struct Room {
    pub id: u64,
    pub url: String,
    pub code: String,
    pub name: String,
    pub avatar_id: String,
}

pub(super) async fn run(
    ctx: AppContext,
    mut room: Room,
    mut shutdown: watch::Receiver<bool>,
    mut out: mpsc::UnboundedReceiver<Outgoing>,
    ack: oneshot::Sender<Result<String, String>>,
) {
    let mut ack = Some(ack);
    let mut host_token: Option<String> = None;
    let mut ever_connected = false;
    let mut attempt = 0usize;
    // One warning per outage: a reconnect that keeps failing must not spam the
    // notification each second, and the room panel cannot tell "reconnecting"
    // from "live" on its own.
    let mut outage_notified = false;

    loop {
        if *shutdown.borrow() {
            break;
        }
        match connect_async(&room.url).await {
            Ok((socket, _)) => {
                ever_connected = true;
                let outcome = connected(
                    &ctx,
                    socket,
                    &mut room,
                    &mut host_token,
                    &mut shutdown,
                    &mut out,
                    &mut ack,
                )
                .await;
                match outcome {
                    Outcome::Shutdown => break,
                    Outcome::Closed(reason) => {
                        emit(RoomEvent::Closed { reason });
                        break;
                    }
                    Outcome::Failed(message) => {
                        if let Some(tx) = ack.take() {
                            let _ = tx.send(Err(message));
                        }
                        break;
                    }
                    Outcome::Dropped { joined } => {
                        // Only a connection that actually joined is a success;
                        // otherwise a refused join would retry every second.
                        if joined {
                            attempt = 0;
                            outage_notified = false;
                        }
                    }
                }
            }
            Err(error) => {
                if !ever_connected {
                    if let Some(tx) = ack.take() {
                        let _ = tx.send(Err(format!(
                            "Не удалось подключиться к серверу комнат: {error}"
                        )));
                    }
                    break;
                }
                if !outage_notified {
                    outage_notified = true;
                    ctx.send_event(AppEvent::Notification {
                        title: "Комната".into(),
                        message: "Соединение потеряно — переподключаемся".into(),
                    });
                }
                tracing::warn!(%error, "room_reconnect_failed");
            }
        }

        let delay = RECONNECT_DELAYS[attempt.min(RECONNECT_DELAYS.len() - 1)];
        attempt += 1;
        tokio::select! {
            _ = tokio::time::sleep(delay) => {}
            _ = shutdown.changed() => {
                if *shutdown.borrow() {
                    break;
                }
            }
        }
    }

    stop_session(Some(room.id));
}

/// Runs the frame loop for one socket, until the shutdown, a fatal frame or a
/// dead connection takes it down.
async fn connected(
    ctx: &AppContext,
    mut ws: Ws,
    room: &mut Room,
    host_token: &mut Option<String>,
    shutdown: &mut watch::Receiver<bool>,
    out: &mut mpsc::UnboundedReceiver<Outgoing>,
    ack: &mut Option<oneshot::Sender<Result<String, String>>>,
) -> Outcome {
    // Fetches (a listener's track, the host's queue edits) run off this task
    // and come back here to be applied, so a slow network can never stop the
    // loop that reads frames.
    let (loads, mut loaded) = mpsc::unbounded_channel::<Loaded>();
    let (applied, mut resolved) = mpsc::unbounded_channel::<Applied>();
    let mut conn = Conn::new(ctx, room, host_token, ack, loads, applied);

    if conn.send(&mut ws, &conn.hello()).await.is_err() {
        return conn.dropped();
    }

    let mut publish_tick = tokio::time::interval(PUBLISH_INTERVAL);
    publish_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut ping_tick = tokio::time::interval(PING_INTERVAL);
    let mut drift_tick = tokio::time::interval(DRIFT_INTERVAL);

    loop {
        tokio::select! {
            _ = shutdown.changed() => {
                if *shutdown.borrow() {
                    if conn.role.is_host() {
                        let _ = conn.send(&mut ws, &proto::ClientMsg::Close).await;
                    }
                    return Outcome::Shutdown;
                }
            }
            Some(outgoing) = out.recv() => {
                if let Err(outcome) = conn.on_outgoing(&mut ws, outgoing).await {
                    return outcome;
                }
            }
            received = ws.next() => {
                let text = match received {
                    Some(Ok(Message::Text(text))) => text,
                    Some(Ok(Message::Close(_))) | Some(Err(_)) | None => return conn.dropped(),
                    Some(Ok(_)) => continue,
                };
                let message = match serde_json::from_str::<proto::ServerMsg>(&text) {
                    Ok(message) => message,
                    Err(error) => {
                        // A frame this build cannot read is a version mismatch,
                        // not noise: say so instead of acting like a dead room.
                        tracing::warn!(
                            error = %error,
                            frame = %text.chars().take(120).collect::<String>(),
                            "unreadable room frame"
                        );
                        continue;
                    }
                };
                if let Err(outcome) = conn.on_message(&mut ws, message).await {
                    return outcome;
                }
            }
            _ = publish_tick.tick(), if conn.role.is_host() => {
                if let Err(outcome) = conn.publish(&mut ws).await {
                    return outcome;
                }
            }
            _ = ping_tick.tick(), if conn.role.joined() => {
                if let Err(outcome) = conn.probe(&mut ws).await {
                    return outcome;
                }
            }
            _ = drift_tick.tick(), if conn.role.is_listener() => {
                if let Some(state) = conn.snapshot.as_ref() {
                    sync_to_room(conn.ctx, &mut conn.follower, state, &conn.clock, &conn.loads).await;
                }
            }
            Some(loaded) = loaded.recv() => {
                conn.follower
                    .loaded(conn.ctx, loaded, conn.snapshot.as_ref(), conn.published_queue.as_ref())
                    .await;
            }
            Some(applied) = resolved.recv() => {
                let answer = proto::ClientMsg::QueueResolve {
                    id: applied.id,
                    accept: applied.accept,
                };
                if let Err(outcome) = conn.send(&mut ws, &answer).await {
                    return outcome;
                }
            }
        }
    }
}

/// What this device is in the room. `Unjoined` until the server answers the hello.
#[derive(Clone, Copy, PartialEq)]
enum Role {
    Unjoined,
    Host,
    Listener,
}

impl Role {
    fn from_proto(role: proto::Role) -> Self {
        match role {
            proto::Role::Host => Self::Host,
            proto::Role::Listener => Self::Listener,
        }
    }

    fn joined(self) -> bool {
        self != Self::Unjoined
    }

    fn is_host(self) -> bool {
        self == Self::Host
    }

    fn is_listener(self) -> bool {
        self == Self::Listener
    }

    fn name(self) -> &'static str {
        match self {
            Self::Host => "host",
            Self::Listener => "listener",
            Self::Unjoined => "",
        }
    }

    fn room_role(self) -> Option<RoomRole> {
        match self {
            Self::Host => Some(RoomRole::Host),
            Self::Listener => Some(RoomRole::Listener),
            Self::Unjoined => None,
        }
    }
}

/// Latency probes: one in flight at a time, each numbered so a late pong is
/// ignored.
#[derive(Default)]
struct Ping {
    n: u64,
    /// The probe in flight, and when it left.
    in_flight: Option<(u64, Instant)>,
    /// Last measured round trip, echoed back to the server with each probe.
    rtt_ms: Option<u32>,
}

impl Ping {
    /// Starts the next probe.
    fn start(&mut self) -> proto::ClientMsg {
        self.n += 1;
        self.in_flight = Some((self.n, Instant::now()));
        proto::ClientMsg::Ping {
            n: self.n,
            rtt_ms: self.rtt_ms,
        }
    }

    /// Matches a pong to the probe in flight and feeds the clock.
    fn answer(&mut self, n: u64, server_ms: i64, clock: &mut proto::Clock) {
        let Some((sent_n, sent_at)) = self.in_flight else {
            return;
        };
        if sent_n != n {
            return;
        }
        let received = Instant::now();
        self.rtt_ms = Some(
            received
                .saturating_duration_since(sent_at)
                .as_millis()
                .min(u128::from(u32::MAX)) as u32,
        );
        clock.observe(server_ms, sent_at, received);
        self.in_flight = None;
    }
}

/// One step of the frame loop: `Err` ends the connection with that outcome.
type Step = Result<(), Outcome>;

/// One socket's view of the room. Every write to the player and to the
/// follower state goes through here, so they keep one order.
struct Conn<'a> {
    ctx: &'a AppContext,
    /// This device's name and avatar in the room.
    name: &'a str,
    avatar_id: &'a str,
    /// The room code; replaced by the server's on join.
    code: &'a mut String,
    host_token: &'a mut Option<String>,
    /// Answers `join` with the first result: a refusal, or the room's code.
    ack: &'a mut Option<oneshot::Sender<Result<String, String>>>,
    role: Role,
    self_id: u64,
    snapshot: Option<proto::Snapshot>,
    clock: proto::Clock,
    ping: Ping,
    follower: Follower,
    published: Option<Published>,
    published_queue: Option<proto::QueueState>,
    /// Edits that wait for the host's answer from the UI.
    pending: Vec<(u64, proto::QueueOp)>,
    loads: mpsc::UnboundedSender<Loaded>,
    applied: mpsc::UnboundedSender<Applied>,
}

impl<'a> Conn<'a> {
    fn new(
        ctx: &'a AppContext,
        room: &'a mut Room,
        host_token: &'a mut Option<String>,
        ack: &'a mut Option<oneshot::Sender<Result<String, String>>>,
        loads: mpsc::UnboundedSender<Loaded>,
        applied: mpsc::UnboundedSender<Applied>,
    ) -> Self {
        Self {
            ctx,
            name: &room.name,
            avatar_id: &room.avatar_id,
            code: &mut room.code,
            host_token,
            ack,
            role: Role::Unjoined,
            self_id: 0,
            snapshot: None,
            clock: proto::Clock::new(),
            ping: Ping::default(),
            follower: Follower::default(),
            published: None,
            published_queue: None,
            pending: Vec::new(),
            loads,
            applied,
        }
    }

    /// The first frame: who this device is, and which room it wants.
    fn hello(&self) -> proto::ClientMsg {
        proto::ClientMsg::Hello {
            v: proto::PROTOCOL_VERSION,
            code: self.code.clone(),
            name: self.name.to_string(),
            host_token: self.host_token.clone().unwrap_or_default(),
            avatar_id: self.avatar_id.to_string(),
        }
    }

    /// The connection is dead and worth a reconnect.
    fn dropped(&self) -> Outcome {
        Outcome::Dropped {
            joined: self.role.joined(),
        }
    }

    async fn send(&self, ws: &mut Ws, message: &proto::ClientMsg) -> Step {
        let Ok(text) = serde_json::to_string(message) else {
            return Err(self.dropped());
        };
        ws.send(Message::Text(text.into()))
            .await
            .map_err(|_| self.dropped())
    }

    /// Sends a latency probe.
    async fn probe(&mut self, ws: &mut Ws) -> Step {
        let ping = self.ping.start();
        self.send(ws, &ping).await
    }

    async fn on_outgoing(&mut self, ws: &mut Ws, outgoing: Outgoing) -> Step {
        match outgoing {
            Outgoing::Frame(text) => ws
                .send(Message::Text(text.into()))
                .await
                .map_err(|_| self.dropped()),
            Outgoing::Resolve { id, accept } => self.resolve(ws, id, accept).await,
        }
    }

    async fn on_message(&mut self, ws: &mut Ws, message: proto::ServerMsg) -> Step {
        match message {
            proto::ServerMsg::Joined {
                code,
                role,
                host_token,
                members,
                state,
                queue,
                requests,
                self_id,
                server_ms,
            } => {
                self.on_joined(
                    ws, code, role, host_token, members, state, queue, requests, self_id, server_ms,
                )
                .await
            }
            proto::ServerMsg::State { state, .. } => self.on_state(state).await,
            proto::ServerMsg::Members { members } => {
                let members = members.iter().map(Into::into).collect();
                if let Some(role) = self.role.room_role() {
                    emit(RoomEvent::Members { role, members });
                }
                Ok(())
            }
            proto::ServerMsg::Queue { queue } => {
                self.show_queue(&queue);
                if self.role.is_listener() {
                    publish_window_to_player(self.ctx, &queue).await;
                }
                Ok(())
            }
            proto::ServerMsg::QueueRequest {
                id,
                from_id,
                name,
                op,
            } => self.on_queue_request(id, from_id, name, op),
            proto::ServerMsg::QueueResolved {
                from_id, accept, ..
            } => {
                if from_id == self.self_id {
                    emit(RoomEvent::QueueResolved { accepted: accept });
                }
                Ok(())
            }
            proto::ServerMsg::Pong { n, server_ms } => {
                self.ping.answer(n, server_ms, &mut self.clock);
                Ok(())
            }
            proto::ServerMsg::Latency { entries } => {
                emit(RoomEvent::Latency {
                    entries: entries.into_iter().map(Into::into).collect(),
                });
                Ok(())
            }
            proto::ServerMsg::Closed { reason } => Err(self.refused(close_reason(&reason))),
            proto::ServerMsg::Error { code, message } => self.on_error(code, message),
        }
    }

    /// The server accepted the hello: adopt the room's identity and catch up
    /// with its state.
    #[allow(
        clippy::too_many_arguments,
        reason = "one frame's fields; the protocol has no struct for it"
    )]
    async fn on_joined(
        &mut self,
        ws: &mut Ws,
        code: String,
        role: proto::Role,
        host_token: Option<String>,
        members: Vec<proto::Member>,
        state: Option<proto::Snapshot>,
        queue: Option<proto::QueueState>,
        requests: Vec<proto::QueueRequestInfo>,
        self_id: u64,
        server_ms: i64,
    ) -> Step {
        *self.code = code.clone();
        self.role = Role::from_proto(role);
        self.self_id = self_id;
        if host_token.is_some() {
            *self.host_token = host_token;
        }
        if self.role.is_host() {
            self.published = None;
        }
        set_listener(self.role.is_listener());
        let members: Vec<RoomMemberDto> = members.iter().map(Into::into).collect();
        tracing::info!(
            code = %code,
            role = self.role.name(),
            self_id,
            members = members.len(),
            "room joined"
        );
        if let Some(role) = self.role.room_role() {
            emit(RoomEvent::Joined {
                code,
                role,
                members,
                state: state.as_ref().map(Into::into),
            });
        }
        if let Some(queue) = &queue {
            // A join (and a reconnect) carries the window too, so the player
            // starts with a real queue, not a single track.
            self.show_queue(queue);
            if self.role.is_listener() {
                publish_window_to_player(self.ctx, queue).await;
            }
        }
        // Requests routed to a previous host socket: the reconnect replaced
        // it, so they are replayed here.
        for request in requests {
            let proto::QueueRequestInfo {
                id,
                from_id,
                name,
                op,
            } = request;
            self.hold_request(id, from_id, name, op);
        }
        if let Some(tx) = self.ack.take() {
            let _ = tx.send(Ok(self.code.clone()));
        }
        // The snapshot may be minutes old. Seed the clock from the join's
        // server time so the sync below projects it to now instead of seeking
        // to the last publish.
        self.clock.seed(server_ms, Instant::now());
        self.snapshot = state;
        if self.role.is_listener()
            && let Some(state) = self.snapshot.as_ref()
        {
            sync_to_room(
                self.ctx,
                &mut self.follower,
                state,
                &self.clock,
                &self.loads,
            )
            .await;
        }
        // No usable clock yet: ask for a round trip right away.
        let ping = self.ping.start();
        let _ = self.send(ws, &ping).await;
        Ok(())
    }

    async fn on_state(&mut self, state: proto::Snapshot) -> Step {
        emit(RoomEvent::State {
            state: (&state).into(),
        });
        if self.role.is_listener() {
            // Same overlap as the host, so the room transitions together
            // instead of one side running ahead and being pulled back by the
            // drift correction.
            self.ctx.audio.signals.crossfade_ms.set(state.fade_ms);
            // Repeat-single is the host replaying one track: the listener must
            // replay too, or its queue window carries it into the next track.
            // Repeat-all is deliberately NOT mirrored — the window is not the
            // whole queue, so wrapping would jump elsewhere.
            self.ctx
                .audio
                .signals
                .repeat_mode
                .set(if state.repeat_single {
                    crate::audio::enums::RepeatMode::Single
                } else {
                    crate::audio::enums::RepeatMode::None
                });
            sync_to_room(
                self.ctx,
                &mut self.follower,
                &state,
                &self.clock,
                &self.loads,
            )
            .await;
        }
        self.snapshot = Some(state);
        Ok(())
    }

    fn on_queue_request(
        &mut self,
        id: u64,
        from_id: u64,
        name: String,
        op: proto::QueueOp,
    ) -> Step {
        tracing::info!(
            id,
            from_id,
            self_id = self.self_id,
            open_edit = open_edit(),
            "queue request received"
        );
        // The host's own edit, or open mode: apply right away.
        if from_id == self.self_id || open_edit() {
            self.apply_in_background(id, op);
        } else {
            self.hold_request(id, from_id, name, op);
        }
        Ok(())
    }

    fn on_error(&mut self, code: String, message: String) -> Step {
        let reason = error_reason(&code, &message);
        // A join that the server refuses must fail now, not after the join
        // timeout.
        if self.ack.is_some() {
            return Err(self.refused(reason));
        }
        // A protocol this build cannot speak will not fix itself by retrying:
        // end the session so the UI says "update the app" instead of
        // reconnecting forever.
        if is_terminal_error(&code) {
            return Err(Outcome::Closed(reason));
        }
        self.ctx.send_event(AppEvent::Notification {
            title: "Комната".into(),
            message: reason,
        });
        Ok(())
    }

    /// The host's publish tick: the state when it changed, the queue when the
    /// window changed.
    async fn publish(&mut self, ws: &mut Ws) -> Step {
        if let Some(state) = next_publish(&self.ctx.audio.signals, &mut self.published) {
            self.send(ws, &proto::ClientMsg::Control { state }).await?;
        }
        let queue = queue_state(&self.ctx.audio.signals, open_edit());
        if self.published_queue.as_ref() != Some(&queue) {
            self.send(
                ws,
                &proto::ClientMsg::Queue {
                    queue: queue.clone(),
                },
            )
            .await?;
            self.published_queue = Some(queue);
        }
        Ok(())
    }

    /// Shows the room's queue to the UI.
    ///
    /// A host must not adopt its own echo as the sent window: the server drops
    /// covers it does not allow, so the echo never matches and the host would
    /// republish the same window every tick.
    fn show_queue(&mut self, queue: &proto::QueueState) {
        if !self.role.is_host() {
            self.published_queue = Some(queue.clone());
        }
        emit(RoomEvent::Queue {
            queue: queue.into(),
        });
    }

    /// Asks the host's UI to answer an edit, keeping the real op here so an
    /// approval can be applied to the host's player.
    fn hold_request(&mut self, id: u64, from_id: u64, name: String, op: proto::QueueOp) {
        let request = RoomQueueRequestDto {
            id,
            from_id,
            name,
            op: (&op).into(),
        };
        self.pending.push((id, op));
        emit(RoomEvent::QueueRequest { request });
    }

    /// Applies an edit to the host's player in the background and answers the
    /// server with the result. The answer goes out on the frame loop, which
    /// stays the only writer of the socket.
    fn apply_in_background(&self, id: u64, op: proto::QueueOp) {
        let ctx = (*self.ctx).clone();
        let applied = self.applied.clone();
        tokio::spawn(async move {
            let accept = apply_queue_op(&ctx, &op).await;
            let _ = applied.send(Applied { id, accept });
        });
    }

    /// Answers a routed edit. An accepted one is applied first, because an add
    /// needs a track fetch and the verdict must follow the result instead of
    /// claiming success for an edit that could not land.
    ///
    /// The request may be gone (answered twice, or the room was re-joined), so
    /// the answer goes out either way.
    async fn resolve(&mut self, ws: &mut Ws, id: u64, accept: bool) -> Step {
        let op = self
            .pending
            .iter()
            .position(|(pending_id, _)| *pending_id == id)
            .map(|index| self.pending.remove(index).1);
        match op {
            Some(op) if accept => {
                self.apply_in_background(id, op);
                Ok(())
            }
            _ => {
                self.send(ws, &proto::ClientMsg::QueueResolve { id, accept })
                    .await
            }
        }
    }

    /// The server refused this connection. A join that is refused outright is
    /// reported to `join`; later on the same answer ends the session.
    fn refused(&mut self, reason: String) -> Outcome {
        match self.ack.take() {
            Some(tx) => {
                let _ = tx.send(Err(reason.clone()));
                Outcome::Failed(reason)
            }
            None => Outcome::Closed(reason),
        }
    }
}

/// Errors a reconnect cannot fix, so the session ends instead of retrying.
fn is_terminal_error(code: &str) -> bool {
    matches!(code, "client_too_old" | "client_too_new")
}

fn close_reason(reason: &str) -> String {
    match reason {
        "room_closed" => "Комната закрыта ведущим",
        "host_timeout" => "Ведущий отключился",
        "idle" => "Комната закрыта: давно не использовалась",
        "not_found" => "Комната не найдена",
        "replaced" => "Подключение заменено другим устройством",
        other => other,
    }
    .to_string()
}

fn error_reason(code: &str, message: &str) -> String {
    match code {
        "server_busy" => "Сервер комнат перегружен, попробуйте позже".to_string(),
        "room_full" => "В комнате уже максимум участников".to_string(),
        "rooms_exhausted" => "Слишком много комнат, попробуйте позже".to_string(),
        "client_too_old" => "Приложение устарело — обновите его".to_string(),
        "client_too_new" => "Сервер комнат устарел — попробуйте позже".to_string(),
        "no_queue" => "Ведущий ещё не включил очередь".to_string(),
        "no_host" => "Ведущий вышел из комнаты".to_string(),
        "queue_busy" => "Слишком много запросов, попробуйте позже".to_string(),
        _ => message.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_version_refusal_ends_the_session() {
        // Retrying cannot help: the server will answer the same way until the
        // app or server is updated, so the client must stop instead of looping.
        assert!(is_terminal_error("client_too_old"));
        assert!(is_terminal_error("client_too_new"));
        // Everything else is worth a reconnect.
        assert!(!is_terminal_error("server_busy"));
        assert!(!is_terminal_error("room_full"));
        assert!(!is_terminal_error("not_found"));
    }
}
