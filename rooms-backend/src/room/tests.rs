use super::*;
use futures_util::FutureExt;

fn room_with_host(name: &str) -> (Registry, String, u64, String, mpsc::Receiver<Arc<str>>) {
    let mut registry = Registry::new();
    let (tx, rx) = mpsc::channel(64);
    let JoinOutcome::Joined {
        code,
        conn,
        host_token,
        ..
    } = registry.create(name.to_string(), None, tx).expect("create")
    else {
        panic!("create must join");
    };
    (registry, code, conn, host_token.expect("host token"), rx)
}

fn join_listener(
    registry: &mut Registry,
    code: &str,
    name: &str,
) -> (u64, mpsc::Receiver<Arc<str>>) {
    let (tx, rx) = mpsc::channel(64);
    let JoinOutcome::Joined { conn, role, .. } =
        registry.join(code, name.to_string(), None, tx, "")
    else {
        panic!("listener must join");
    };
    assert_eq!(role, Role::Listener);
    (conn, rx)
}

fn drain(rx: &mut mpsc::Receiver<Arc<str>>) -> Vec<serde_json::Value> {
    let mut out = Vec::new();
    while let Ok(text) = rx.try_recv() {
        out.push(serde_json::from_str(&text).expect("frame must be JSON"));
    }
    out
}

fn control_broadcasts_state(
    registry: &mut Registry,
    code: &str,
    host_conn: u64,
    listener_rx: &mut mpsc::Receiver<Arc<str>>,
    state: TrackState,
) {
    registry.rooms.get_mut(code).expect("room").broadcast_tokens = BROADCAST_BURST;
    assert!(registry.control(code, host_conn, state));
    assert!(
        drain(listener_rx).iter().any(|f| f["t"] == "state"),
        "a changed state must be broadcast"
    );
}

fn state_frame(playing: bool, position_ms: u64) -> TrackState {
    TrackState {
        track_id: "42".into(),
        title: "Song".into(),
        artists: "Artist".into(),
        duration_ms: 200_000,
        playing,
        position_ms,
        fade_ms: 0,
        repeat_single: false,
    }
}

#[test]
fn codes_are_eight_crockford_symbols() {
    let code = random_code();
    assert_eq!(code.len(), CODE_LEN);
    assert!(
        code.bytes().all(|b| CODE_ALPHABET.contains(&b)),
        "code left the alphabet: {code}"
    );
    // The ambiguous letters are the whole point of the alphabet.
    assert!(!code.contains(['I', 'L', 'O', 'U']));

    assert_eq!(normalize_code(" 12-34 5678 "), "12345678");
    // Lower case, separators and the confusable letters are forgiven.
    assert_eq!(normalize_code("ab12 cd34"), "AB12CD34");
    assert_eq!(normalize_code("OIL"), "011");
    assert_eq!(normalize_code("wxyz-2345"), "WXYZ2345");
    // Anything outside the alphabet is dropped, and long input is clipped.
    assert_eq!(normalize_code("AB!?123456789"), "AB123456");
    assert_eq!(normalize_code("ЖИ"), "");
}

#[test]
fn tokens_are_not_digits_only() {
    let token = random_token();
    assert_eq!(token.len(), TOKEN_LEN);
    assert!(token.bytes().all(|b| TOKEN_ALPHABET.contains(&b)));
}

#[test]
fn a_burst_of_controls_is_coalesced_but_the_last_state_always_lands() {
    let (mut registry, code, host_conn, _, _host_rx) = room_with_host("Host");
    let (_, mut listener_rx) = join_listener(&mut registry, &code, "Guest");
    drain(&mut listener_rx);

    // A seek drag: many positions in a row, faster than the budget.
    for position in 1..=40u64 {
        let mut state = state_frame(true, position * 1_000);
        state.position_ms = position * 1_000;
        assert!(registry.control(&code, host_conn, state));
    }
    let sent = drain(&mut listener_rx)
        .into_iter()
        .filter(|f| f["t"] == "state")
        .count();
    assert!(sent < 40, "burst was not coalesced ({sent} broadcasts)");
    assert!(sent >= 1, "at least one snapshot must go out");

    // Whatever was held back is flushed by the timer, and it is the last
    // position, not a stale one.
    registry.flush_pending();
    let last = drain(&mut listener_rx)
        .into_iter()
        .rfind(|f| f["t"] == "state");
    let position = last
        .as_ref()
        .and_then(|f| f["state"]["position_ms"].as_u64())
        .unwrap_or_else(|| {
            // Everything already went out; the stored snapshot is the truth.
            registry.rooms[&code]
                .snapshot
                .as_ref()
                .expect("snapshot")
                .position_ms
        });
    assert_eq!(position, 40_000);
}

#[test]
fn an_identical_resend_is_not_broadcast() {
    let (mut registry, code, host_conn, _, _host_rx) = room_with_host("Host");
    let (_, mut listener_rx) = join_listener(&mut registry, &code, "Guest");
    drain(&mut listener_rx);

    assert!(registry.control(&code, host_conn, state_frame(true, 5_000)));
    assert!(registry.control(&code, host_conn, state_frame(true, 5_000)));
    let sent = drain(&mut listener_rx)
        .into_iter()
        .filter(|f| f["t"] == "state")
        .count();
    assert_eq!(sent, 1, "the duplicate must not cost 15 copies");
}

#[test]
fn metadata_only_state_changes_are_not_dropped_as_duplicates() {
    let (mut registry, code, host_conn, _, _host_rx) = room_with_host("Host");
    let (_, mut listener_rx) = join_listener(&mut registry, &code, "Guest");
    drain(&mut listener_rx);

    let mut state = state_frame(true, 5_000);
    control_broadcasts_state(
        &mut registry,
        &code,
        host_conn,
        &mut listener_rx,
        state.clone(),
    );

    state.repeat_single = true;
    control_broadcasts_state(
        &mut registry,
        &code,
        host_conn,
        &mut listener_rx,
        state.clone(),
    );

    state.fade_ms = 1_500;
    control_broadcasts_state(
        &mut registry,
        &code,
        host_conn,
        &mut listener_rx,
        state.clone(),
    );

    state.title = "Other".into();
    control_broadcasts_state(
        &mut registry,
        &code,
        host_conn,
        &mut listener_rx,
        state.clone(),
    );

    state.artists = "Other".into();
    control_broadcasts_state(
        &mut registry,
        &code,
        host_conn,
        &mut listener_rx,
        state.clone(),
    );

    state.duration_ms = 123_000;
    control_broadcasts_state(&mut registry, &code, host_conn, &mut listener_rx, state);
}

#[test]
fn a_seventeenth_member_is_refused() {
    let (mut registry, code, _host_conn, _, _host_rx) = room_with_host("Host");
    // 15 listeners fill the room; the host is the 16th member.
    for i in 0..MAX_MEMBERS - 1 {
        let (tx, _rx) = mpsc::channel(8);
        assert!(
            matches!(
                registry.join(&code, format!("L{i}"), None, tx, ""),
                JoinOutcome::Joined { .. }
            ),
            "listener {i} must fit"
        );
    }
    let (tx, _rx) = mpsc::channel(8);
    assert!(matches!(
        registry.join(&code, "TooMany".into(), None, tx, ""),
        JoinOutcome::Full
    ));
}

#[test]
fn the_memory_guard_reads_the_sampled_value() {
    // The guard must not read `/proc` itself: the timer feeds it a sample, and
    // the verdict follows that sample only.
    let mut under = Registry::with_limits(8, 1024);
    under.set_memory_sample(Some(0));
    assert!(!under.over_memory());

    let mut over = Registry::with_limits(8, 1024);
    over.set_memory_sample(Some(u64::MAX));
    assert!(over.over_memory());

    // Unreadable RSS (non-Linux) leaves the connection cap in charge.
    let mut unknown = Registry::with_limits(8, 1024);
    unknown.set_memory_sample(None);
    assert!(!unknown.over_memory());
}

#[test]
fn the_supported_range_covers_the_current_version() {
    assert!(accepts_version(PROTOCOL_VERSION));
    assert!(accepts_version(MIN_PROTOCOL_VERSION));
    assert!(!accepts_version(PROTOCOL_VERSION + 1));
    assert!(!accepts_version(MIN_PROTOCOL_VERSION - 1));
}

#[test]
fn a_long_queue_frame_stays_under_the_inbound_cap() {
    // The bug this guards: 64-char CJK titles in a 26-item window produced an
    // 18.6 KB frame, over the 16 KiB inbound cap, and the server closed the
    // host's connection mid-track. Caps are bytes now, and this row is built at
    // the true worst case: text JSON escapes to two bytes per char, and a cover
    // that survives sanitising at exactly the cap.
    let escaped = "\"".repeat(200);
    let long_id = "i".repeat(200);
    let cover = format!(
        "https://avatars.yandex.net/{}",
        "x".repeat(MAX_COVER_BYTES - "https://avatars.yandex.net/".len())
    );
    let queue = QueueState {
        items: (0..MAX_QUEUE_ITEMS)
            .map(|_| QueueItem {
                track_id: long_id.clone(),
                title: escaped.clone(),
                artists: escaped.clone(),
                duration_ms: 214_000,
                cover: cover.clone(),
            })
            .collect(),
        index: 0,
        start: 0,
        total: MAX_QUEUE_ITEMS as u32,
        open_edit: false,
    };
    let sanitized = sanitize_queue(queue);
    // The row really is full: nothing was dropped, so the frame is the worst.
    assert_eq!(sanitized.items[0].title.len(), 64);
    assert_eq!(sanitized.items[0].track_id.len(), MAX_TRACK_ID_BYTES);
    assert_eq!(sanitized.items[0].cover.len(), MAX_COVER_BYTES);
    let frame = frame(&ServerMsg::Queue { queue: sanitized });
    assert!(
        frame.len() < 16 * 1024,
        "queue frame is {} B, over the 16 KiB inbound cap",
        frame.len()
    );
}

#[test]
fn a_host_fade_is_clamped_before_it_reaches_listeners() {
    // A listener applies this value to its own player, so a hostile host must
    // not be able to ask for an absurd overlap.
    let state = sanitize(TrackState {
        fade_ms: u32::MAX,
        ..state_frame(true, 0)
    });
    assert_eq!(state.fade_ms, MAX_FADE_MS);

    // A sane value passes through unchanged.
    let state = sanitize(TrackState {
        fade_ms: 6_000,
        ..state_frame(true, 0)
    });
    assert_eq!(state.fade_ms, 6_000);
}

#[test]
fn a_cover_is_only_kept_on_a_yandex_avatar_host() {
    // A cover is a URL every listener's device fetches by itself, so a room
    // must not be able to point them at a server it picks: that would leak
    // every listener's address to the host.
    let own = "https://avatars.yandex.net/get-music-content/1/a/600x600";
    assert_eq!(sanitize_cover(own), own);
    assert_eq!(
        sanitize_cover("https://avatars.mds.yandex.net/get-music-content/1/a/600x600"),
        "https://avatars.mds.yandex.net/get-music-content/1/a/600x600"
    );
    // User-uploaded art comes from this host; rejecting it left a listener
    // without the cover the host was showing.
    assert_eq!(
        sanitize_cover("https://music-avatars.music.yandex.net/get-music-content/1/u.abc/600x600"),
        "https://music-avatars.music.yandex.net/get-music-content/1/u.abc/600x600"
    );

    for hostile in [
        "https://evil.example/track.png",
        "http://avatars.yandex.net/x",
        "https://avatars.yandex.net.evil.example/x",
        "javascript:alert(1)",
        "//avatars.yandex.net/x",
        "",
    ] {
        assert_eq!(sanitize_cover(hostile), "", "{hostile} must be dropped");
    }

    // A cover longer than the cap is dropped, not clipped: a cut-off URL is
    // guaranteed to 404, and clients would show an error icon for it.
    let long = format!(
        "https://avatars.yandex.net/get-music-content/{}/a/600x600",
        "x".repeat(400)
    );
    assert_eq!(sanitize_cover(&long), "");

    // Exactly at the cap still goes through, so the limit is a real bound and
    // not a reason to lose a cover that fits.
    let exact = format!(
        "https://avatars.yandex.net/{}",
        "x".repeat(MAX_COVER_BYTES - "https://avatars.yandex.net/".len())
    );
    assert_eq!(exact.len(), MAX_COVER_BYTES);
    assert_eq!(sanitize_cover(&exact), exact);
}

#[test]
fn a_queue_edit_names_the_same_id_the_queue_showed() {
    // A listener edits by id. If the queue clipped ids further than the edit
    // does, the host would get an id it can never find, and the edit would be
    // answered "applied" while changing nothing.
    let long = "i".repeat(200);
    let item = sanitize_item(QueueItem {
        track_id: long.clone(),
        ..QueueItem::default()
    });
    let QueueOp::Remove { track_id: removed } = sanitize_op(QueueOp::Remove {
        track_id: long.clone(),
    }) else {
        panic!("remove stays a remove");
    };
    let QueueOp::Move {
        track_id: moved, ..
    } = sanitize_op(QueueOp::Move {
        track_id: long,
        to: 1,
    })
    else {
        panic!("move stays a move");
    };
    assert_eq!(item.track_id, removed);
    assert_eq!(item.track_id, moved);

    // And the clipped id still addresses the published item.
    let queue = QueueState {
        items: vec![item.clone()],
        ..QueueState::default()
    };
    assert!(request_applies(
        &queue,
        &QueueOp::Remove { track_id: removed }
    ));
}

#[test]
fn the_host_queue_is_broadcast_and_edits_are_routed() {
    let (mut registry, code, host_conn, _, mut host_rx) = room_with_host("Host");
    let (listener_conn, mut listener_rx) = join_listener(&mut registry, &code, "Guest");
    drain(&mut host_rx);
    drain(&mut listener_rx);

    let queue = QueueState {
        items: vec![QueueItem {
            track_id: "1".into(),
            title: "A".into(),
            artists: "B".into(),
            duration_ms: 1000,
            cover: String::new(),
        }],
        index: 0,
        total: 1,
        start: 0,
        open_edit: false,
    };
    assert!(registry.publish_queue(&code, host_conn, queue));
    let to_listener = drain(&mut listener_rx);
    assert!(to_listener.iter().any(|f| f["t"] == "queue"));

    // A listener cannot publish the queue itself.
    assert!(!registry.publish_queue(&code, listener_conn, QueueState::default()));

    // Its edit goes to the host only.
    assert!(
        registry
            .queue_op(
                &code,
                listener_conn,
                QueueOp::Remove {
                    track_id: "1".into()
                },
            )
            .is_ok()
    );
    let to_host = drain(&mut host_rx);
    let request = to_host
        .iter()
        .find(|f| f["t"] == "queuerequest")
        .expect("host must receive the request");
    let id = request["id"].as_u64().expect("request id");
    assert_eq!(request["from_id"], listener_conn);
    assert!(
        drain(&mut listener_rx)
            .iter()
            .all(|f| f["t"] != "queuerequest"),
        "the request must not leak to listeners"
    );

    // Only the host can answer it.
    assert!(!registry.resolve_queue(&code, listener_conn, id, true));
    assert!(registry.resolve_queue(&code, host_conn, id, true));
    let resolved = drain(&mut listener_rx);
    assert!(
        resolved
            .iter()
            .any(|f| f["t"] == "queueresolved" && f["accept"] == true)
    );
}

#[test]
fn a_stale_edit_is_dropped_and_the_inbox_is_capped() {
    let (mut registry, code, host_conn, _, mut host_rx) = room_with_host("Host");
    let (listener_conn, mut listener_rx) = join_listener(&mut registry, &code, "Guest");
    drain(&mut host_rx);
    drain(&mut listener_rx);

    assert!(
        registry
            .queue_op(
                &code,
                listener_conn,
                QueueOp::Add {
                    item: QueueItem {
                        track_id: "9".into(),
                        ..Default::default()
                    }
                }
            )
            .is_err(),
        "no queue yet"
    );

    registry.publish_queue(
        &code,
        host_conn,
        QueueState {
            items: vec![QueueItem {
                track_id: "1".into(),
                ..Default::default()
            }],
            ..Default::default()
        },
    );
    drain(&mut host_rx);

    // An edit for a track that is not in the queue cannot be approved, so
    // it is dropped when the host publishes the next queue.
    assert!(
        registry
            .queue_op(
                &code,
                listener_conn,
                QueueOp::Remove {
                    track_id: "gone".into()
                },
            )
            .is_ok()
    );
    registry.publish_queue(
        &code,
        host_conn,
        QueueState {
            items: vec![QueueItem {
                track_id: "2".into(),
                ..Default::default()
            }],
            ..Default::default()
        },
    );
    drain(&mut host_rx);
    // The sender is told instead of waiting forever.
    let refused = drain(&mut listener_rx)
        .into_iter()
        .find(|f| f["t"] == "queueresolved" && f["accept"] == false)
        .expect("a dropped edit must be answered");
    assert_eq!(refused["from_id"].as_u64(), Some(listener_conn));

    // The inbox is bounded, so a flood cannot grow it without limit.
    for _ in 0..(MAX_QUEUE_REQUESTS + 4) {
        let _ = registry.queue_op(
            &code,
            listener_conn,
            QueueOp::Add {
                item: QueueItem {
                    track_id: "9".into(),
                    ..Default::default()
                },
            },
        );
    }
    assert_eq!(
        registry.queue_op(
            &code,
            listener_conn,
            QueueOp::Add {
                item: QueueItem {
                    track_id: "9".into(),
                    ..Default::default()
                },
            },
        ),
        Err("queue_busy")
    );
}

#[test]
fn a_reconnecting_host_gets_the_pending_edits_replayed() {
    let (mut registry, code, host_conn, host_token, mut host_rx) = room_with_host("Host");
    let (listener_conn, _listener_rx) = join_listener(&mut registry, &code, "Guest");
    drain(&mut host_rx);

    registry.publish_queue(
        &code,
        host_conn,
        QueueState {
            items: vec![QueueItem {
                track_id: "1".into(),
                ..Default::default()
            }],
            total: 1,
            ..Default::default()
        },
    );
    registry
        .queue_op(
            &code,
            listener_conn,
            QueueOp::Remove {
                track_id: "1".into(),
            },
        )
        .expect("request accepted");

    // The host reconnects: its old socket is replaced, so the request
    // that was routed there must come back with the new join.
    let (tx, _rx) = mpsc::channel(8);
    let JoinOutcome::Joined { requests, .. } =
        registry.join(&code, "Host".into(), None, tx, &host_token)
    else {
        panic!("host must rejoin");
    };
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].from_id, listener_conn);

    // A listener joining sees nothing of the host's inbox.
    let (tx, _rx) = mpsc::channel(8);
    let JoinOutcome::Joined { requests, .. } = registry.join(&code, "Other".into(), None, tx, "")
    else {
        panic!("listener must join");
    };
    assert!(requests.is_empty());
}

#[test]
fn stats_track_peak_and_totals_across_a_leave() {
    let (mut registry, code, host_conn, _host_token, _host_rx) = room_with_host("Host");
    assert_eq!(registry.created_total(), 1);
    assert_eq!(registry.joined_total(), 0);
    assert_eq!(registry.peak_connections(), 1);

    let (listener, _rx) = join_listener(&mut registry, &code, "Guest");
    assert_eq!(registry.joined_total(), 1);
    assert_eq!(registry.connections(), 2);
    assert_eq!(registry.peak_connections(), 2);

    registry.leave(&code, listener);
    // The gauge drops, the peak and the totals do not: they describe the
    // window since start, which is what the stats line reports.
    assert_eq!(registry.connections(), 1);
    assert_eq!(registry.peak_connections(), 2);
    assert_eq!(registry.joined_total(), 1);
    assert_eq!(registry.rooms(), 1);

    registry.close(&code, host_conn);
    assert_eq!(registry.rooms(), 0);
    assert_eq!(registry.created_total(), 1);
}

#[test]
fn a_host_reclaims_its_slot_even_when_the_room_is_full() {
    let (mut registry, code, _host_conn, host_token, _host_rx) = room_with_host("Host");
    for i in 0..MAX_MEMBERS - 1 {
        join_listener(&mut registry, &code, &format!("L{i}"));
    }

    let (tx, _rx) = mpsc::channel(8);
    let JoinOutcome::Joined { role, members, .. } =
        registry.join(&code, "Host".into(), None, tx, &host_token)
    else {
        panic!("host must reclaim a full room");
    };
    assert_eq!(role, Role::Host);
    // The stale host socket was evicted, so the room stays at the cap.
    assert_eq!(members.len(), MAX_MEMBERS);
    assert_eq!(
        members.iter().filter(|m| m.is_host).count(),
        1,
        "the reconnect must leave exactly one host"
    );

    // Listeners still cannot overfill it.
    let (tx, _rx) = mpsc::channel(8);
    assert!(matches!(
        registry.join(&code, "Late".into(), None, tx, ""),
        JoinOutcome::Full
    ));
}

#[test]
fn listeners_cannot_fill_the_host_slot_while_the_host_is_gone() {
    let (mut registry, code, host_conn, host_token, _host_rx) = room_with_host("Host");
    registry.leave(&code, host_conn);
    for i in 0..MAX_MEMBERS - 1 {
        join_listener(&mut registry, &code, &format!("L{i}"));
    }
    let (tx, _rx) = mpsc::channel(8);
    assert!(matches!(
        registry.join(&code, "TooMany".into(), None, tx, ""),
        JoinOutcome::Full
    ));

    let (tx, _rx) = mpsc::channel(8);
    let JoinOutcome::Joined { role, members, .. } =
        registry.join(&code, "Host".into(), None, tx, &host_token)
    else {
        panic!("host must reclaim its room");
    };
    assert_eq!(role, Role::Host);
    assert_eq!(members.len(), MAX_MEMBERS);
}

#[test]
fn track_ids_reject_path_traversal_and_unsafe_characters() {
    for safe in ["12345:678", "track_1-a.b", ""] {
        let state = sanitize(TrackState {
            track_id: safe.into(),
            ..state_frame(true, 0)
        });
        assert_eq!(state.track_id, safe);
        let item = sanitize_item(QueueItem {
            track_id: safe.into(),
            ..QueueItem::default()
        });
        assert_eq!(item.track_id, safe);
        let QueueOp::Remove { track_id } = sanitize_op(QueueOp::Remove {
            track_id: safe.into(),
        }) else {
            panic!("remove stays a remove");
        };
        assert_eq!(track_id, safe);
    }

    for hostile in [
        "../../etc/passwd",
        "..",
        "a/b",
        "a\\b",
        "12345:678/../x",
        "123 45",
        "Ж",
        "a?b",
    ] {
        let state = sanitize(TrackState {
            track_id: hostile.into(),
            ..state_frame(true, 0)
        });
        assert_eq!(state.track_id, "", "{hostile} must be rejected in state");
        let item = sanitize_item(QueueItem {
            track_id: hostile.into(),
            ..QueueItem::default()
        });
        assert_eq!(
            item.track_id, "",
            "{hostile} must be rejected in a queue item"
        );
        let QueueOp::Remove { track_id } = sanitize_op(QueueOp::Remove {
            track_id: hostile.into(),
        }) else {
            panic!("remove stays a remove");
        };
        assert_eq!(track_id, "");
        let QueueOp::Move {
            track_id: moved, ..
        } = sanitize_op(QueueOp::Move {
            track_id: hostile.into(),
            to: 1,
        })
        else {
            panic!("move stays a move");
        };
        assert_eq!(moved, "");
        let QueueOp::Add { item } = sanitize_op(QueueOp::Add {
            item: QueueItem {
                track_id: hostile.into(),
                ..QueueItem::default()
            },
        }) else {
            panic!("add stays an add");
        };
        assert_eq!(item.track_id, "");
    }

    let long = "1".repeat(200);
    let item = sanitize_item(QueueItem {
        track_id: long,
        ..QueueItem::default()
    });
    assert_eq!(item.track_id.len(), MAX_TRACK_ID_BYTES);
}

#[test]
fn only_the_host_can_publish() {
    let (mut registry, code, host_conn, _, _host_rx) = room_with_host("Host");
    let (listener_conn, mut listener_rx) = join_listener(&mut registry, &code, "Listener");

    assert!(!registry.control(&code, listener_conn, state_frame(true, 0)));
    assert!(registry.control(&code, host_conn, state_frame(true, 0)));

    let frames = drain(&mut listener_rx);
    let state = frames
        .iter()
        .find(|f| f["t"] == "state")
        .expect("state broadcast");
    assert_eq!(state["state"]["playing"], true);
    assert_eq!(state["state"]["position_ms"], 0);
}

#[test]
fn listener_join_and_leave_are_broadcast_to_members() {
    let (mut registry, code, _host_conn, _, mut host_rx) = room_with_host("Host");
    let (listener_conn, mut listener_rx) = join_listener(&mut registry, &code, "Guest");
    drain(&mut listener_rx); // its own join frame

    let joined = drain(&mut host_rx)
        .into_iter()
        .find(|f| f["t"] == "members")
        .expect("members broadcast");
    assert_eq!(joined["members"].as_array().expect("array").len(), 2);

    registry.leave(&code, listener_conn);
    let left = drain(&mut host_rx)
        .into_iter()
        .find(|f| f["t"] == "members")
        .expect("members broadcast");
    assert_eq!(left["members"].as_array().expect("array").len(), 1);
    // The departing socket got nothing; it is gone.
    assert!(drain(&mut listener_rx).is_empty());
}

#[test]
fn host_loss_freezes_playback_and_outlives_the_host_while_watched() {
    let (mut registry, code, host_conn, _, mut _host_rx) = room_with_host("Host");
    let (listener_conn, mut listener_rx) = join_listener(&mut registry, &code, "Guest");
    assert!(registry.control(&code, host_conn, state_frame(true, 5_000)));
    drain(&mut listener_rx);

    registry.leave(&code, host_conn);
    let frozen = drain(&mut listener_rx)
        .into_iter()
        .find(|f| f["t"] == "state")
        .expect("freeze broadcast");
    assert_eq!(frozen["state"]["playing"], false);
    assert!(frozen["state"]["position_ms"].as_u64().expect("position") >= 5_000);

    // Not expired yet: the host may still reconnect.
    registry.cleanup();
    let late = drain(&mut listener_rx);
    assert!(late.iter().all(|f| f["t"] != "closed"));

    // Past the grace window, but a listener is still here: the room stays
    // frozen instead of throwing the remaining guests out with the host.
    registry.rooms.get_mut(&code).expect("room").host_deadline =
        Some(Instant::now() - Duration::from_secs(1));
    registry.cleanup();
    let late = drain(&mut listener_rx);
    assert!(late.iter().all(|f| f["t"] != "closed"));
    assert!(registry.rooms.contains_key(&code));

    // The last listener leaving ends it: nobody is left to hear the room.
    registry.leave(&code, listener_conn);
    registry.cleanup();
    assert!(!registry.rooms.contains_key(&code));
}

#[test]
fn host_token_reclaims_the_room_and_evicts_the_old_socket() {
    let (mut registry, code, host_conn, host_token, _host_rx) = room_with_host("Host");
    let (_, mut listener_rx) = join_listener(&mut registry, &code, "Guest");

    let (tx, mut new_rx) = mpsc::channel(64);
    let JoinOutcome::Joined { conn, role, .. } =
        registry.join(&code, "Host".into(), None, tx, &host_token)
    else {
        panic!("host must reconnect");
    };
    assert_eq!(role, Role::Host);
    assert_ne!(conn, host_conn);

    let members = drain(&mut listener_rx)
        .into_iter()
        .rfind(|f| f["t"] == "members")
        .expect("members");
    assert_eq!(members["members"].as_array().expect("array").len(), 2);
    let host_ids: Vec<u64> = members["members"]
        .as_array()
        .expect("array")
        .iter()
        .filter(|m| m["is_host"] == true)
        .filter_map(|m| m["id"].as_u64())
        .collect();
    assert_eq!(host_ids, vec![conn]);

    let evicted = drain(&mut new_rx);
    assert!(evicted.iter().all(|f| f["t"] != "closed"));
}

#[test]
fn an_empty_room_outlives_its_host_for_the_grace_window() {
    let (mut registry, code, host_conn, host_token, _host_rx) = room_with_host("Host");
    registry.leave(&code, host_conn);

    // No listeners, but the host may still come back.
    assert!(registry.rooms.contains_key(&code));
    let (tx, _rx) = mpsc::channel(8);
    let JoinOutcome::Joined { role, .. } =
        registry.join(&code, "Host".into(), None, tx, &host_token)
    else {
        panic!("host must reclaim an empty room");
    };
    assert_eq!(role, Role::Host);
}

#[test]
fn ping_is_reported_once_the_probe_returns() {
    let (mut registry, code, host_conn, _, mut host_rx) = room_with_host("Host");
    let (listener_conn, mut listener_rx) = join_listener(&mut registry, &code, "Guest");
    drain(&mut host_rx);
    drain(&mut listener_rx);

    registry.record_latency(&code, host_conn, 40);
    let first = drain(&mut listener_rx)
        .into_iter()
        .find(|f| f["t"] == "latency")
        .expect("latency frame");
    assert_eq!(first["entries"][0]["id"].as_u64(), Some(host_conn));
    assert_eq!(first["entries"][0]["ms"].as_u64(), Some(40));
    // Only the number travels, not the whole member list.
    assert_eq!(first["entries"].as_array().expect("array").len(), 1);

    // Below the step: nothing is sent.
    registry.record_latency(&code, host_conn, 50);
    assert!(drain(&mut listener_rx).is_empty());

    // A new member's first value is not held back by the batch window.
    registry.record_latency(&code, listener_conn, 120);
    let second = drain(&mut listener_rx)
        .into_iter()
        .find(|f| f["t"] == "latency")
        .expect("latency frame");
    assert!(
        second["entries"]
            .as_array()
            .expect("array")
            .iter()
            .any(|e| e["id"].as_u64() == Some(listener_conn))
    );
}

#[test]
fn connection_budget_is_enforced_and_released() {
    let mut registry = Registry::with_limits(3, u64::MAX);
    let (tx, _rx) = mpsc::channel(8);
    let Some(JoinOutcome::Joined { code, .. }) = registry.create("Host".into(), None, tx) else {
        panic!("host must join");
    };
    assert_eq!(registry.connections(), 1);

    let mut conns = Vec::new();
    for name in ["A", "B"] {
        let (tx, _rx) = mpsc::channel(8);
        let (conn, _rx) = {
            let JoinOutcome::Joined { conn, .. } = registry.join(&code, name.into(), None, tx, "")
            else {
                panic!("listener must join");
            };
            (conn, _rx)
        };
        conns.push(conn);
    }
    assert_eq!(registry.connections(), 3);

    let (tx, _rx) = mpsc::channel(8);
    assert!(matches!(
        registry.join(&code, "C".into(), None, tx, ""),
        JoinOutcome::Busy
    ));

    // Everything else works while at capacity: control, latency, leave.
    registry.leave(&code, conns[0]);
    assert_eq!(registry.connections(), 2);
    let (tx, _rx) = mpsc::channel(8);
    assert!(matches!(
        registry.join(&code, "C".into(), None, tx, ""),
        JoinOutcome::Joined { .. }
    ));
    assert_eq!(registry.connections(), 3);
}

#[test]
fn host_reclaim_does_not_double_count_a_connection() {
    let (mut registry, code, _host_conn, host_token, _host_rx) = room_with_host("Host");
    let (tx, _rx) = mpsc::channel(8);
    let JoinOutcome::Joined { .. } = registry.join(&code, "Host".into(), None, tx, &host_token)
    else {
        panic!("host must reconnect");
    };
    // The replaced socket is gone, so the count is still one.
    assert_eq!(registry.connections(), 1);
}

#[test]
fn avatar_ids_reject_urls_and_smuggled_paths() {
    assert_eq!(
        sanitize_avatar_id(" 4f0f2a1b-9c3d  ".into()),
        Some("4f0f2a1b-9c3d".to_string())
    );
    assert_eq!(
        sanitize_avatar_id("a_b-9".into()),
        Some("a_b-9".to_string())
    );
    // Real accounts carry a two-segment id; it must survive for the
    // avatar to render in every client.
    assert_eq!(
        sanitize_avatar_id("12345/avatar-PLACEHOLDER-1".into()),
        Some("12345/avatar-PLACEHOLDER-1".to_string())
    );
    // A whole URL, a path traversal, and empty or dotted segments are out.
    assert_eq!(
        sanitize_avatar_id("https://evil.example/x.png".into()),
        None
    );
    assert_eq!(sanitize_avatar_id("../../etc/passwd".into()), None);
    assert_eq!(sanitize_avatar_id("12345/..".into()), None);
    assert_eq!(sanitize_avatar_id("12345/".into()), None);
    assert_eq!(sanitize_avatar_id("/12345/x".into()), None);
    assert_eq!(sanitize_avatar_id("12345//x".into()), None);
    assert_eq!(sanitize_avatar_id("abc?x=1".into()), None);
    assert_eq!(sanitize_avatar_id("".into()), None);
    assert_eq!(sanitize_avatar_id("x".repeat(65)), None);
    assert_eq!(sanitize_avatar_id("y".repeat(97)), None);
}

#[test]
fn text_cannot_carry_control_or_bidi_characters() {
    assert_eq!(printable("Аня", 32), "Аня");
    // Bidi override, zero-width joiner, newline and a NUL.
    assert_eq!(printable("a\u{202e}b\u{200d}c\nd\0e", 32), "abcde");
    assert_eq!(printable("abcdef", 3), "abc");
    // Length is counted in characters, not bytes, so a name is not cut in half.
    assert_eq!(printable("Привет", 6), "Привет");
    // The queue's caps are bytes, so a long Cyrillic title is cut at 32
    // characters and never splits one.
    assert_eq!(printable_bytes("Привет", 6), "При");
    assert_eq!(printable_bytes("Привет", 12), "Привет");
}

#[test]
fn latency_is_clamped_to_something_plausible() {
    let (mut registry, code, host_conn, _, mut host_rx) = room_with_host("Host");
    drain(&mut host_rx);
    registry.record_latency(&code, host_conn, u32::MAX);
    let frame = drain(&mut host_rx)
        .into_iter()
        .rfind(|f| f["t"] == "latency")
        .expect("latency frame");
    assert_eq!(frame["entries"][0]["ms"].as_u64(), Some(5_000));
}

#[test]
fn the_state_frame_matches_the_shared_fixture() {
    let snapshot = Snapshot {
        track_id: "12345".into(),
        title: "Город".into(),
        artists: "Кино".into(),
        duration_ms: 240_000,
        playing: true,
        position_ms: 5_000,
        updated_at: 1_000,
        fade_ms: 0,
        repeat_single: false,
    };
    let emitted: serde_json::Value = serde_json::from_str(&frame(&ServerMsg::State {
        state: snapshot,
        server_ms: 6_000,
    }))
    .expect("state frame is json");
    let fixture: serde_json::Value =
        serde_json::from_str(include_str!("../../fixtures/state_frame.json")).expect("fixture");
    // The client crate parses this same file, so a field added here and not
    // there fails both sides instead of silently stopping the sync.
    assert_eq!(emitted, fixture, "update fixtures/state_frame.json");
}

#[test]
fn projected_position_is_capped_by_duration() {
    let snapshot = Snapshot {
        track_id: "1".into(),
        title: "T".into(),
        artists: "A".into(),
        duration_ms: 10_000,
        playing: true,
        position_ms: 9_000,
        updated_at: 1_000,
        fade_ms: 0,
        repeat_single: false,
    };
    assert_eq!(projected(&snapshot, 1_500), 9_500);
    assert_eq!(projected(&snapshot, 60_000), 10_000);
}

#[test]
fn missing_room_is_reported_instead_of_created() {
    let mut registry = Registry::new();
    let (tx, _rx) = mpsc::channel(8);
    assert!(matches!(
        registry.join("00000000", "Guest".into(), None, tx, ""),
        JoinOutcome::NotFound
    ));
    assert_eq!(registry.failed_lookups, 1);

    // Garbage that normalizes to nothing is not a guess and is not counted.
    let (tx, _rx) = mpsc::channel(8);
    assert!(matches!(
        registry.join("abc", "Guest".into(), None, tx, ""),
        JoinOutcome::NotFound
    ));
    assert_eq!(registry.failed_lookups, 1);
}

#[test]
fn closing_the_room_wakes_each_socket() {
    let mut registry = Registry::new();
    let (tx, _rx) = mpsc::channel(8);
    let JoinOutcome::Joined {
        code, conn, closed, ..
    } = registry.create("Host".into(), None, tx).expect("create")
    else {
        panic!("create must join");
    };
    registry.close(&code, conn);
    assert!(
        closed.notified().now_or_never().is_some(),
        "the socket handler must be woken so close/cleanup cannot leak it"
    );
}

#[test]
fn a_full_outbox_wakes_the_member_instead_of_losing_a_frame() {
    let (mut registry, code, host_conn, _, _host_rx) = room_with_host("Host");
    let (ltx, _lrx) = mpsc::channel(1);
    let JoinOutcome::Joined {
        closed: listener_closed,
        ..
    } = registry.join(&code, "Guest".into(), None, ltx, "")
    else {
        panic!("listener must join");
    };
    // One state broadcast fills the one-slot outbox, so the next one cannot
    // be delivered.
    assert!(registry.control(&code, host_conn, state_frame(true, 1_000)));
    assert!(registry.control(&code, host_conn, state_frame(true, 2_000)));
    assert!(
        listener_closed.notified().now_or_never().is_some(),
        "a stuck client must be disconnected, not silently skipped"
    );
}

#[test]
fn a_probe_that_changed_nothing_does_not_spend_a_broadcast() {
    let (mut registry, code, host_conn, _, mut host_rx) = room_with_host("Host");
    drain(&mut host_rx);
    registry.record_latency(&code, host_conn, 40);
    drain(&mut host_rx);

    // Inside the window and below the step: nothing to send, and nothing may
    // be left pending that `flush_pending` would turn into an empty frame.
    registry.record_latency(&code, host_conn, 45);
    registry.flush_pending();
    let room = registry.rooms.get(&code).expect("room");
    assert!(
        !room.pending_latency,
        "an empty latency frame is not deferred"
    );
    assert!(drain(&mut host_rx).iter().all(|f| f["t"] != "latency"));

    // Nothing is stuck pending: the next real change still goes out.
    registry.rooms.get_mut(&code).expect("room").last_latency =
        Some(Instant::now() - LATENCY_INTERVAL);
    registry.record_latency(&code, host_conn, 200);
    assert!(drain(&mut host_rx).into_iter().any(|f| f["t"] == "latency"));
}

#[test]
fn a_socket_that_was_never_a_member_does_not_broadcast() {
    let (mut registry, code, _host_conn, _, mut host_rx) = room_with_host("Host");
    let (listener_conn, mut listener_rx) = join_listener(&mut registry, &code, "Guest");
    drain(&mut host_rx);
    drain(&mut listener_rx);

    // A replaced host's old socket still reaches `leave`; it must not cost the
    // room one of its two frames per second.
    registry.leave(&code, listener_conn + 1_000);
    assert!(drain(&mut host_rx).is_empty());
    assert!(drain(&mut listener_rx).is_empty());
    assert_eq!(registry.rooms.get(&code).expect("room").members.len(), 2);
}

#[test]
fn a_latency_change_inside_the_window_is_not_lost() {
    let (mut registry, code, host_conn, _, mut host_rx) = room_with_host("Host");
    drain(&mut host_rx);
    registry.record_latency(&code, host_conn, 40);
    drain(&mut host_rx);

    // Moved by more than the step, but inside the one-minute window.
    registry.record_latency(&code, host_conn, 120);
    assert!(drain(&mut host_rx).is_empty());

    // The window opens; the same stable value must still go out.
    registry.rooms.get_mut(&code).expect("room").last_latency =
        Some(Instant::now() - LATENCY_INTERVAL);
    registry.record_latency(&code, host_conn, 120);
    let frame = drain(&mut host_rx)
        .into_iter()
        .rfind(|f| f["t"] == "latency")
        .expect("delayed latency frame");
    assert_eq!(frame["entries"][0]["ms"].as_u64(), Some(120));
}

#[test]
fn a_request_the_host_never_saw_does_not_block_the_inbox() {
    let mut registry = Registry::new();
    // One-slot outbox: publishing the queue fills it.
    let (tx, _rx) = mpsc::channel(1);
    let JoinOutcome::Joined { code, conn, .. } =
        registry.create("Host".into(), None, tx).expect("create")
    else {
        panic!("create must join");
    };
    registry.publish_queue(
        &code,
        conn,
        QueueState {
            items: vec![QueueItem {
                track_id: "1".into(),
                ..Default::default()
            }],
            total: 1,
            ..Default::default()
        },
    );
    assert_eq!(
        registry.queue_op(
            &code,
            conn,
            QueueOp::Remove {
                track_id: "1".into()
            }
        ),
        Err("queue_busy")
    );
    assert!(
        registry.rooms[&code].queue_requests.is_empty(),
        "a request that never reached the host must not stay queued"
    );
}

#[test]
fn queue_publishes_share_the_broadcast_budget() {
    let (mut registry, code, host_conn, _, _host_rx) = room_with_host("Host");
    let (_, mut listener_rx) = join_listener(&mut registry, &code, "Guest");
    drain(&mut listener_rx);

    for total in 1..=20u32 {
        assert!(registry.publish_queue(
            &code,
            host_conn,
            QueueState {
                total,
                ..Default::default()
            },
        ));
    }
    let sent = drain(&mut listener_rx)
        .into_iter()
        .filter(|f| f["t"] == "queue")
        .count();
    assert_eq!(
        sent,
        BROADCAST_BURST as usize - 1,
        "the burst must go out, then the rest must be deferred; the listener's \
         own join already spent one token on its member list"
    );

    // Open the budget and flush: the latest queue must land, not a stale
    // one from the middle of the burst.
    registry
        .rooms
        .get_mut(&code)
        .expect("room")
        .broadcast_tokens = 1.0;
    registry.flush_pending();
    let last = drain(&mut listener_rx)
        .into_iter()
        .rfind(|f| f["t"] == "queue")
        .expect("last queue must be flushed");
    assert_eq!(last["queue"]["total"].as_u64(), Some(20));
}

#[test]
fn one_large_frame_is_shared_not_copied_per_listener() {
    let (mut registry, code, host_conn, _, mut host_rx) = room_with_host("Host");
    let (_, mut first_rx) = join_listener(&mut registry, &code, "A");
    let (_, mut second_rx) = join_listener(&mut registry, &code, "B");
    drain(&mut first_rx);
    drain(&mut second_rx);
    drain(&mut host_rx);

    let long = "Ж".repeat(64);
    let queue = QueueState {
        items: (0..MAX_QUEUE_ITEMS)
            .map(|i| QueueItem {
                track_id: i.to_string(),
                title: long.clone(),
                artists: long.clone(),
                duration_ms: 214_000,
                cover: String::new(),
            })
            .collect(),
        total: MAX_QUEUE_ITEMS as u32,
        ..Default::default()
    };
    assert!(registry.publish_queue(&code, host_conn, queue));

    let to_first = first_rx.try_recv().expect("first listener got the queue");
    let to_second = second_rx.try_recv().expect("second listener got the queue");
    assert!(
        Arc::ptr_eq(&to_first, &to_second),
        "a broadcast must be one allocation shared by every member"
    );
}

#[test]
fn a_joining_socket_does_not_get_the_member_list_twice() {
    let (mut registry, code, _, _, mut host_rx) = room_with_host("Host");
    drain(&mut host_rx);
    let (_, mut listener_rx) = join_listener(&mut registry, &code, "Guest");

    // The newcomer already has the list in `joined`; only the members already
    // in the room need the broadcast.
    assert!(drain(&mut listener_rx).is_empty());
    let host_frames = drain(&mut host_rx);
    assert!(
        host_frames.iter().any(|f| f["t"] == "members"),
        "existing members must still learn about the newcomer"
    );
}

#[test]
fn a_join_flood_cannot_outrun_the_broadcast_budget() {
    let (mut registry, code, _host_conn, _, _host_rx) = room_with_host("Host");
    let (_, mut listener_rx) = join_listener(&mut registry, &code, "Guest");
    drain(&mut listener_rx);

    // Anyone who knows the code can cycle sockets. Two member lists per cycle
    // would fill the listener's outbox and get it disconnected, so joins and
    // leaves must spend the room's budget like every other broadcast.
    for _ in 0..40 {
        let (conn, _rx) = join_listener(&mut registry, &code, "Flooder");
        registry.leave(&code, conn);
    }
    let sent = drain(&mut listener_rx)
        .into_iter()
        .filter(|f| f["t"] == "members")
        .count();
    assert!(
        sent <= BROADCAST_BURST as usize,
        "a join flood sent {sent} member lists, past the budget"
    );

    // The last list still lands once the budget refills.
    registry
        .rooms
        .get_mut(&code)
        .expect("room")
        .broadcast_tokens = 1.0;
    registry.flush_pending();
    let last = drain(&mut listener_rx)
        .into_iter()
        .rfind(|f| f["t"] == "members")
        .expect("the last member list must be flushed");
    assert_eq!(last["members"].as_array().expect("array").len(), 2);
}

#[test]
fn a_host_leaving_answers_the_pending_edits() {
    let (mut registry, code, host_conn, _, mut host_rx) = room_with_host("Host");
    let (listener_conn, mut listener_rx) = join_listener(&mut registry, &code, "Guest");
    drain(&mut host_rx);
    registry.publish_queue(
        &code,
        host_conn,
        QueueState {
            items: vec![QueueItem {
                track_id: "1".into(),
                ..Default::default()
            }],
            total: 1,
            ..Default::default()
        },
    );
    registry
        .queue_op(
            &code,
            listener_conn,
            QueueOp::Remove {
                track_id: "1".into(),
            },
        )
        .expect("request accepted");
    drain(&mut listener_rx);

    registry.leave(&code, host_conn);
    let refused = drain(&mut listener_rx)
        .into_iter()
        .find(|f| f["t"] == "queueresolved" && f["accept"] == false)
        .expect("a request nobody can approve must be answered");
    assert_eq!(refused["from_id"].as_u64(), Some(listener_conn));
}

#[test]
fn an_empty_room_nobody_uses_is_closed() {
    // Alone, nothing playing, nothing published for the whole window: the room
    // must not hold one of MAX_ROOMS slots.
    let (mut registry, code, _host_conn, _, mut host_rx) = room_with_host("Host");
    registry.rooms.get_mut(&code).expect("room").last_activity = Instant::now() - IDLE_EMPTY_ROOM;
    registry.cleanup();
    assert!(
        !registry.rooms.contains_key(&code),
        "an unused room must go"
    );
    let closed = drain(&mut host_rx)
        .into_iter()
        .find(|f| f["t"] == "closed")
        .expect("the host is told why");
    assert_eq!(closed["reason"], "idle");

    // Playing alone keeps the room: the host is using it.
    let (mut registry, code, host_conn, _, _rx) = room_with_host("Host");
    registry.control(&code, host_conn, state_frame(true, 0));
    registry.rooms.get_mut(&code).expect("room").last_activity = Instant::now() - IDLE_EMPTY_ROOM;
    registry.cleanup();
    assert!(
        registry.rooms.contains_key(&code),
        "a playing room must survive"
    );

    // So does a listener being in it.
    let (mut registry, code, _host_conn, _, _rx) = room_with_host("Host");
    join_listener(&mut registry, &code, "Guest");
    registry.rooms.get_mut(&code).expect("room").last_activity = Instant::now() - IDLE_EMPTY_ROOM;
    registry.cleanup();
    assert!(
        registry.rooms.contains_key(&code),
        "a room with a listener must survive"
    );
}

#[test]
fn member_ids_are_per_room_not_process_wide() {
    let (mut registry, code, host_conn, _, _) = room_with_host("Host");
    assert_eq!(host_conn, 1);
    let (listener, _) = join_listener(&mut registry, &code, "Guest");
    assert_eq!(listener, 2);

    // A new room starts from 1 again: watching its own id must not tell a
    // client how many connections the whole server has accepted.
    let (tx, _rx) = mpsc::channel(8);
    let JoinOutcome::Joined { conn, .. } =
        registry.create("Other".into(), None, tx).expect("create")
    else {
        panic!("create must join");
    };
    assert_eq!(conn, 1);
}
