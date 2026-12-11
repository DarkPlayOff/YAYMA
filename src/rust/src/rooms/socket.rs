//! The socket task: connect, reconnect and the frame loop.
//!
//! `run` owns the connection for the whole session and reconnects with the
//! stored host token; `connected` runs the loop for one socket and is the
//! only writer to the player and to the follower state.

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

pub(super) type Ws = WebSocketStream<MaybeTlsStream<tokio::net::TcpStream>>;

/// Result of a background track fetch for a listener. Applying it on the socket
/// task keeps every write to the player and to [`Follower`] in one place, while
/// the fetch itself never blocks the frame loop.
pub(super) enum Loaded {
    Arrived {
        // Boxed: a full `Track` dwarfs the failure variant, and this travels
        // one hop through a channel, not in bulk.
        track: Box<crate::api::models::Track>,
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
pub(super) struct Applied {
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

#[allow(
    clippy::too_many_arguments,
    reason = "one task entry point; each argument is a distinct owned handle"
)]
pub(super) async fn run(
    ctx: AppContext,
    id: u64,
    url: String,
    code: String,
    name: String,
    avatar_id: String,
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
    // Empty means "create"; the server hands back the real code, which every
    // reconnect must reuse or the host would open a second room.
    let mut code = code;

    loop {
        if *shutdown.borrow() {
            break;
        }
        match connect_async(&url).await {
            Ok((socket, _)) => {
                ever_connected = true;
                match connected(
                    &ctx,
                    socket,
                    &mut code,
                    &name,
                    &avatar_id,
                    &mut host_token,
                    &mut shutdown,
                    &mut out,
                    &mut ack,
                )
                .await
                {
                    Outcome::Shutdown => break,
                    Outcome::Closed(reason) => {
                        emit(RoomEvent::Closed(reason));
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
                    ctx.send_event(AppEvent::Notification(
                        "Комната".into(),
                        "Соединение потеряно — переподключаемся".into(),
                    ));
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

    stop_session(Some(id));
}

pub(super) fn dropped(role: &str) -> Outcome {
    Outcome::Dropped {
        joined: !role.is_empty(),
    }
}

#[allow(
    clippy::too_many_arguments,
    reason = "session entry point; each argument is a distinct live handle"
)]
pub(super) async fn connected(
    ctx: &AppContext,
    mut ws: Ws,
    code: &mut String,
    name: &str,
    avatar_id: &str,
    host_token: &mut Option<String>,
    shutdown: &mut watch::Receiver<bool>,
    out: &mut mpsc::UnboundedReceiver<Outgoing>,
    ack: &mut Option<oneshot::Sender<Result<String, String>>>,
) -> Outcome {
    let hello = proto::ClientMsg::Hello {
        v: proto::PROTOCOL_VERSION,
        code: code.as_str(),
        name,
        host_token: host_token.as_deref().unwrap_or(""),
        avatar_id,
    };
    if !send(&mut ws, &hello).await {
        return dropped("");
    }

    let mut role = String::new();
    let mut snapshot: Option<proto::Snapshot> = None;
    let mut clock = proto::Clock::new();
    let mut ping_n = 0u64;
    let mut pending_ping: Option<(u64, Instant)> = None;
    // Last measured round trip, echoed back to the server with each probe.
    let mut last_rtt: Option<u32> = None;
    let mut follower = Follower::default();
    let mut published: Option<Published> = None;
    let mut published_queue: Option<proto::QueueState> = None;
    let mut pending: Vec<(u64, proto::QueueOp)> = Vec::new();
    let mut self_id = 0u64;

    let mut publish_tick = tokio::time::interval(PUBLISH_INTERVAL);
    publish_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut ping_tick = tokio::time::interval(PING_INTERVAL);
    let mut drift_tick = tokio::time::interval(DRIFT_INTERVAL);
    // Fetches run off this task (see `Action::Load`) and come back here to be
    // applied, so a slow network can never stop the loop that reads frames.
    let (loads, mut loaded) = mpsc::unbounded_channel::<Loaded>();
    let (applied, mut resolved) = mpsc::unbounded_channel::<Applied>();

    loop {
        tokio::select! {
            _ = shutdown.changed() => {
                if *shutdown.borrow() {
                    if role == "host" {
                        let _ = send(&mut ws, &proto::ClientMsg::Close).await;
                    }
                    return Outcome::Shutdown;
                }
            }
            Some(outgoing) = out.recv() => {
                match outgoing {
                    Outgoing::Frame(text) => {
                        if ws.send(Message::Text(text.into())).await.is_err() {
                            return dropped(&role);
                        }
                    }
                    Outgoing::Resolve { id, accept } => {
                        // The request may be gone (answered twice, or the room
                        // was re-joined), so the answer goes out either way.
                        let op = pending
                            .iter()
                            .position(|(pending_id, _)| *pending_id == id)
                            .map(|index| pending.remove(index).1);
                        match op {
                            // Applying an add needs a track fetch, so the
                            // verdict follows the result instead of claiming
                            // success for an edit that could not land.
                            Some(op) if accept => {
                                let ctx = (*ctx).clone();
                                let applied = applied.clone();
                                tokio::spawn(async move {
                                    let accept = apply_queue_op(&ctx, &op).await;
                                    let _ = applied.send(Applied { id, accept });
                                });
                            }
                            _ => {
                                if !send(
                                    &mut ws,
                                    &proto::ClientMsg::QueueResolve { id, accept },
                                )
                                .await
                                {
                                    return dropped(&role);
                                }
                            }
                        }
                    }
                }
            }
            received = ws.next() => {
                let Some(message) = received else {
                    return dropped(&role);
                };
                let text = match message {
                    Ok(Message::Text(text)) => text.to_string(),
                    Ok(Message::Close(_)) | Err(_) => return dropped(&role),
                    _ => continue,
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
                match message {
                    proto::ServerMsg::Joined {
                        code: joined_code,
                        role: joined_role,
                        host_token: token,
                        members,
                        state,
                        queue,
                        requests,
                        self_id: joined_self_id,
                        server_ms,
                        ..
                    } => {
                        *code = joined_code.clone();
                        role = joined_role;
                        self_id = joined_self_id;
                        if let Some(token) = token {
                            *host_token = Some(token);
                        }
                        if role == "host" {
                            published = None;
                        }
                        LISTENER.store(role == "listener", Ordering::SeqCst);
                        let dto_state = state.as_ref().map(to_snapshot);
                        tracing::info!(
                            code = %joined_code,
                            role = %role,
                            self_id = self_id,
                            members = members.len(),
                            "room joined"
                        );
                        emit(RoomEvent::Joined(
                            joined_code,
                            role.clone(),
                            to_members(members),
                            dto_state,
                        ));
                        if let Some(queue) = queue {
                            // Same reason as the broadcast arm: the stored
                            // window is the server's sanitized copy, not the
                            // host's sent one.
                            if role != "host" {
                                published_queue = Some(queue.clone());
                            }
                            emit(RoomEvent::Queue(to_queue(queue.clone())));
                            // A join (and a reconnect) carries the window too,
                            // so the player starts with a real queue, not a
                            // single track.
                            if role == "listener" {
                                publish_window_to_player(ctx, &queue).await;
                            }
                        }
                        // Requests routed to a previous host socket: the
                        // reconnect replaced it, so they are replayed here.
                        for request in requests {
                            pending.push((request.id, request.op.clone()));
                            emit(RoomEvent::QueueRequest(RoomQueueRequestDto {
                                id: request.id,
                                from_id: request.from_id,
                                name: request.name,
                                op: to_op_dto(request.op),
                            }));
                        }
                        if let Some(tx) = ack.take() {
                            let _ = tx.send(Ok(code.clone()));
                        }
                        snapshot = state;
                        // The snapshot may be minutes old. Seed the clock
                        // from the join's server time so the sync below
                        // projects it to now instead of seeking to the last
                        // publish.
                        clock.seed(server_ms, Instant::now());
                        if role == "listener"
                            && let Some(state) = &snapshot
                        {
                            sync_to_room(ctx, &mut follower, state, &clock, &loads).await;
                        }
                        // No usable clock yet: ask for a round trip right away.
                        ping_n += 1;
                        pending_ping = Some((ping_n, Instant::now()));
                        let _ = send(
                            &mut ws,
                            &proto::ClientMsg::Ping {
                                n: ping_n,
                                rtt_ms: last_rtt,
                            },
                        )
                        .await;
                    }
                    proto::ServerMsg::State { state, .. } => {
                        emit(RoomEvent::State(to_snapshot(&state)));
                        if role == "listener" {
                            // Same overlap as the host, so the room transitions
                            // together instead of one side running ahead and
                            // being pulled back by the drift correction.
                            ctx.audio.signals.crossfade_ms.set(state.fade_ms);
                            // Repeat-single is the host replaying one track:
                            // the listener must replay too, or its queue window
                            // carries it into the next track. Repeat-all is
                            // deliberately NOT mirrored — the window is not the
                            // whole queue, so wrapping would jump elsewhere.
                            ctx.audio.signals.repeat_mode.set(if state.repeat_single {
                                crate::audio::enums::RepeatMode::Single
                            } else {
                                crate::audio::enums::RepeatMode::None
                            });
                            sync_to_room(ctx, &mut follower, &state, &clock, &loads).await;
                        }
                        snapshot = Some(state);
                    }
                    proto::ServerMsg::Members { members } => {
                        emit(RoomEvent::Members(role.clone(), to_members(members)));
                    }
                    proto::ServerMsg::Queue { queue } => {
                        // A host must not adopt its own echo as the sent
                        // window: the server drops covers it does not allow,
                        // so the echo never matches and the host would
                        // republish the same window every tick.
                        if role != "host" {
                            published_queue = Some(queue.clone());
                        }
                        emit(RoomEvent::Queue(to_queue(queue.clone())));
                        if role == "listener" {
                            publish_window_to_player(ctx, &queue).await;
                        }
                    }
                    proto::ServerMsg::QueueRequest {
                        id,
                        from_id,
                        name,
                        op,
                    } => {
                        tracing::info!(
                            id,
                            from_id,
                            self_id,
                            open_edit = OPEN_EDIT.load(Ordering::SeqCst),
                            "queue request received"
                        );
                        // The host's own edit, or open mode: apply right away.
                        if from_id == self_id || OPEN_EDIT.load(Ordering::SeqCst) {
                            let ctx = (*ctx).clone();
                            let applied = applied.clone();
                            tokio::spawn(async move {
                                let accept = apply_queue_op(&ctx, &op).await;
                                let _ = applied.send(Applied { id, accept });
                            });
                        } else {
                            // The host answers later from the UI, which only
                            // has the DTO. Keep the real op here so an
                            // approval can be applied to the host's player.
                            pending.push((id, op.clone()));
                            emit(RoomEvent::QueueRequest(RoomQueueRequestDto {
                                id,
                                from_id,
                                name,
                                op: to_op_dto(op),
                            }));
                        }
                    }
                    proto::ServerMsg::QueueResolved { from_id, accept, .. } => {
                        if from_id == self_id {
                            emit(RoomEvent::QueueResolved(accept));
                        }
                    }
                    proto::ServerMsg::Pong { n, server_ms } => {
                        if let Some((sent_n, sent_at)) = pending_ping
                            && sent_n == n
                        {
                            let received = Instant::now();
                            last_rtt = Some(
                                received
                                    .saturating_duration_since(sent_at)
                                    .as_millis()
                                    .min(u128::from(u32::MAX)) as u32,
                            );
                            let was_synced = clock.now_ms().is_some();
                            clock.observe(server_ms, sent_at, received);
                            pending_ping = None;
                            // Publish the first measurement now instead of on
                            // the next tick, so the room shows a number at join.
                            if !was_synced {
                                ping_n += 1;
                                pending_ping = Some((ping_n, Instant::now()));
                                if !send(
                                    &mut ws,
                                    &proto::ClientMsg::Ping {
                                        n: ping_n,
                                        rtt_ms: last_rtt,
                                    },
                                )
                                .await
                                {
                                    return dropped(&role);
                                }
                            }
                        }
                    }
                    proto::ServerMsg::Latency { entries } => {
                        emit(RoomEvent::Latency(to_latency(entries)));
                    }
                    proto::ServerMsg::Closed { reason } => {
                        let reason = close_reason(&reason);
                        return match ack.take() {
                            Some(tx) => {
                                let _ = tx.send(Err(reason.clone()));
                                Outcome::Failed(reason)
                            }
                            None => Outcome::Closed(reason),
                        };
                    }
                    proto::ServerMsg::Error { code, message } => {
                        let reason = error_reason(&code, &message);
                        // A join that the server refuses must fail now, not
                        // after the join timeout.
                        if let Some(tx) = ack.take() {
                            let _ = tx.send(Err(reason.clone()));
                            return Outcome::Failed(reason);
                        }
                        // A protocol this build cannot speak will not fix
                        // itself by retrying: end the session so the UI says
                        // "update the app" instead of reconnecting forever.
                        if is_terminal_error(&code) {
                            return Outcome::Closed(reason);
                        }
                        ctx.send_event(AppEvent::Notification("Комната".into(), reason));
                    }
                }
            }
            _ = publish_tick.tick(), if role == "host" => {
                if let Some(state) = next_publish(&ctx.audio.signals, &mut published)
                    && !send(&mut ws, &proto::ClientMsg::Control { state }).await
                {
                    return dropped(&role);
                }
                let queue = queue_state(&ctx.audio.signals, OPEN_EDIT.load(Ordering::SeqCst));
                if published_queue.as_ref() != Some(&queue) {
                    if !send(
                        &mut ws,
                        &proto::ClientMsg::Queue {
                            queue: queue.clone(),
                        },
                    )
                    .await
                    {
                        return dropped(&role);
                    }
                    published_queue = Some(queue);
                }
            }
            _ = ping_tick.tick(), if !role.is_empty() => {
                ping_n += 1;
                pending_ping = Some((ping_n, Instant::now()));
                if !send(
                    &mut ws,
                    &proto::ClientMsg::Ping {
                        n: ping_n,
                        rtt_ms: last_rtt,
                    },
                )
                .await
                {
                    return dropped(&role);
                }
            }
            _ = drift_tick.tick(), if role == "listener" => {
                if let Some(state) = snapshot.clone() {
                    sync_to_room(ctx, &mut follower, &state, &clock, &loads).await;
                }
            }
            Some(loaded) = loaded.recv() => {
                follower.loaded(
                    ctx,
                    loaded,
                    snapshot.as_ref(),
                    published_queue.as_ref(),
                )
                .await;
            }
            Some(applied) = resolved.recv() => {
                if !send(
                    &mut ws,
                    &proto::ClientMsg::QueueResolve {
                        id: applied.id,
                        accept: applied.accept,
                    },
                )
                .await
                {
                    return dropped(&role);
                }
            }
        }
    }
}

pub(super) async fn send(ws: &mut Ws, message: &proto::ClientMsg<'_>) -> bool {
    let Ok(text) = serde_json::to_string(message) else {
        return false;
    };
    ws.send(Message::Text(text.into())).await.is_ok()
}

/// Errors a reconnect cannot fix, so the session ends instead of retrying.
pub(super) fn is_terminal_error(code: &str) -> bool {
    matches!(code, "client_too_old" | "client_too_new")
}

pub(super) fn close_reason(reason: &str) -> String {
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

pub(super) fn error_reason(code: &str, message: &str) -> String {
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
