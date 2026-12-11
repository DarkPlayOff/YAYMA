use super::*;
use crate::audio::signals::AudioSignals;

#[test]
fn a_stale_resume_before_the_pause_lands_does_not_rejoin() {
    // The pause command has not reached the player yet.
    assert!(!follow_resumed(true, None, 1));
    // Playing under a different interruption says nothing about this one.
    assert!(!follow_resumed(true, Some(0), 1));
    // Paused under this interruption, then playing: the listener acted.
    assert!(follow_resumed(true, Some(1), 1));
    // Still paused: nothing to rejoin.
    assert!(!follow_resumed(false, Some(1), 1));
}

fn room_state(track_id: &str, playing: bool, position_ms: u64) -> proto::Snapshot {
    proto::Snapshot {
        track_id: track_id.into(),
        title: "Song".into(),
        artists: "Artist".into(),
        duration_ms: 200_000,
        playing,
        position_ms,
        updated_at: 0,
        fade_ms: 0,
        repeat_single: false,
    }
}

fn local(track_id: Option<&str>, playing: bool, position_ms: u64) -> AudioSignals {
    let signals = AudioSignals::new();
    signals.set_current_track(track_id.map(crate::util::track::test_track));
    signals.set_playing(playing);
    signals.update_progress(position_ms, 200_000);
    signals
}

fn timers() -> Timers {
    Timers {
        settling: false,
        behind_snapshot: false,
        fetch_blocked: false,
        cooldown_over: true,
    }
}

#[test]
fn a_stopped_room_stops_this_device() {
    let signals = local(Some("7"), true, 30_000);
    assert_eq!(
        decide(&room_state("", false, 0), 0, &signals, &timers()),
        Action::Stop
    );
}

/// A listener's device as the follower sees it: the real `decide` drives
/// this model, so a whole session runs in virtual time.
///
/// `open_after` is how long its stream takes to open; `fail_track` names a
/// track whose stream refuses to start, which is the case that used to
/// leave a listener stuck until it rejoined the room.
struct Device {
    signals: AudioSignals,
    open_after: u64,
    /// The one track whose load fails, consumed by the failure.
    fail_track: Option<&'static str>,
    /// Half-open load: the engine is not playing yet.
    opening: Option<u64>,
    fails_on_open: bool,
    /// Whether the engine actually has a stream. A `Resume` into an empty
    /// engine does nothing, which is exactly the failure being modelled.
    engine_ready: bool,
    /// When the last load failed, for the retry gate.
    failed_at: Option<u64>,
    /// Loads requested, so a test can assert a retry really happened.
    loads: u32,
    /// Whether the room wants playback right now.
    room_playing: bool,
}

impl Device {
    fn new(open_after: u64, fail_track: Option<&'static str>) -> Self {
        Self {
            signals: AudioSignals::new(),
            open_after,
            fail_track,
            opening: None,
            fails_on_open: false,
            engine_ready: false,
            failed_at: None,
            loads: 0,
            room_playing: false,
        }
    }

    fn load(&mut self, track_id: &str, now: u64) {
        self.loads += 1;
        self.engine_ready = false;
        self.signals
            .set_current_track(Some(crate::util::track::test_track(track_id)));
        self.signals.update_progress(0, 200_000);
        self.signals.set_playing(false);
        self.signals.set_buffering(true);
        self.opening = Some(now + self.open_after);
        self.fails_on_open = self.fail_track == Some(track_id);
        if self.fails_on_open {
            self.fail_track = None;
        }
    }

    /// The stream opens (or fails) and the playhead advances.
    fn tick(&mut self, now: u64, step: u64) {
        if let Some(at) = self.opening
            && now >= at
        {
            self.opening = None;
            self.signals.set_buffering(false);
            if self.fails_on_open {
                // Same signals the controller leaves behind: the id is
                // already the new track, the engine is empty.
                self.engine_ready = false;
                self.signals.is_stopped.set(true);
                self.signals.set_playing(false);
                self.signals.update_progress(0, 200_000);
                self.failed_at = Some(now);
            } else {
                self.engine_ready = true;
                self.signals.is_stopped.set(false);
                self.signals.set_playing(self.room_playing);
                self.failed_at = None;
            }
        }
        if self.engine_ready && self.signals.is_playing.get() && !self.signals.is_buffering.get() {
            let position = self.signals.position_ms.get() + step;
            self.signals
                .update_progress(position, self.signals.duration_ms.get());
        }
    }

    fn timers(&self, now: u64) -> Timers {
        Timers {
            settling: self.opening.is_some(),
            behind_snapshot: false,
            fetch_blocked: self
                .failed_at
                .is_some_and(|at| now < at + FETCH_RETRY.as_millis() as u64),
            cooldown_over: true,
        }
    }

    fn apply(&mut self, action: Action, now: u64, room_track: &str) {
        match action {
            Action::Load => self.load(room_track, now),
            Action::Seek { position_ms } => {
                self.signals.update_progress(position_ms, 200_000);
            }
            Action::Resume { seek_ms } => {
                // An empty engine ignores the resume: this is why a track
                // whose stream died looks "synced" but silent.
                if !self.engine_ready {
                    return;
                }
                if let Some(position) = seek_ms {
                    self.signals.update_progress(position, 200_000);
                }
                self.signals.is_stopped.set(false);
                self.signals.set_playing(true);
            }
            Action::Pause => self.signals.set_playing(false),
            Action::Stop => {
                self.signals.set_current_track(None);
                self.signals.set_playing(false);
            }
            Action::Idle { .. } | Action::Wait => {}
        }
    }
}

/// The room's position at `now`, projected from its last snapshot.
fn projected_at(snapshot: &proto::Snapshot, now: u64) -> u64 {
    if snapshot.playing {
        let elapsed = (now as i64 - snapshot.updated_at).max(0) as u64;
        snapshot.position_ms + elapsed
    } else {
        snapshot.position_ms
    }
}

fn host_at(track_id: &str, position_ms: u64, updated_at: i64) -> proto::Snapshot {
    proto::Snapshot {
        track_id: track_id.into(),
        title: format!("Трек {track_id}"),
        artists: "Исполнитель".into(),
        duration_ms: 200_000,
        playing: true,
        position_ms,
        updated_at,
        fade_ms: 0,
        repeat_single: false,
    }
}

/// Three listeners with different networks follow a host across three
/// tracks. One of them cannot open its stream on the second track — the
/// failure that used to freeze a listener until it rejoined the room.
#[test]
fn three_listeners_converge_after_a_skipped_track() {
    let host = [
        host_at("a", 0, 0),
        host_at("b", 0, 12_000),
        host_at("c", 0, 24_000),
    ];
    // Fast, slow, and one whose stream dies on the second track.
    let mut devices = [
        Device::new(150, None),
        Device::new(900, None),
        Device::new(150, Some("b")),
    ];
    let step = 50u64;
    // Sampled mid-track: the point of the test is that a listener is in
    // sync *during* a track, not only by the time the next one starts.
    let mut mid_track = Vec::new();

    for now in (0..40_000).step_by(step as usize) {
        let index = match now {
            0..12_000 => 0,
            12_000..24_000 => 1,
            _ => 2,
        };
        let snapshot = &host[index];
        let expected = projected_at(snapshot, now);
        for device in &mut devices {
            device.room_playing = snapshot.playing;
            // The device learns of a new track the way the follower does:
            // the snapshot reaches it, then a tick decides what to do.
            let action = decide(snapshot, expected, &device.signals, &device.timers(now));
            device.apply(action, now, &snapshot.track_id);
            device.tick(now, step);
        }
        if now == 20_000 {
            for (index, device) in devices.iter().enumerate() {
                mid_track.push((
                    index,
                    device.signals.current_track_id.get(),
                    device.signals.is_playing.get(),
                ));
            }
        }
    }

    for (index, track, playing) in mid_track {
        assert_eq!(track.as_deref(), Some("b"), "listener {index} is on `b`");
        assert!(playing, "listener {index} is playing `b`, not frozen");
    }

    for (index, device) in devices.iter().enumerate() {
        assert_eq!(
            device.signals.current_track_id.get().as_deref(),
            Some("c"),
            "listener {index} is on the host's track"
        );
        assert!(
            device.signals.is_playing.get(),
            "listener {index} is playing"
        );
        let drift = device
            .signals
            .position_ms
            .get()
            .abs_diff(projected_at(&host[2], 40_000));
        assert!(
            drift <= DRIFT_THRESHOLD_MS,
            "listener {index} drifted {drift} ms"
        );
    }
    // The broken one really did load twice, i.e. it recovered rather than
    // having never noticed the track.
    assert!(
        devices[2].loads >= devices[1].loads,
        "the failed stream was retried"
    );
}

/// A listener whose stream dies on the current track is reloaded instead
/// of sitting silent with a correct track id — the reported "one track
/// plays, then nothing updates".
#[test]
fn a_dead_stream_on_the_current_track_does_not_freeze_the_listener() {
    let snapshot = host_at("b", 5_000, 0);
    let mut device = Device::new(150, Some("b"));
    device.room_playing = true;
    device.load("b", 0);
    device.tick(1_000, 0); // stream fails: id is right, engine is empty

    // First tick inside the retry window: wait, do not hammer the API.
    let action = decide(&snapshot, 5_000, &device.signals, &device.timers(1_000));
    assert_eq!(action, Action::Wait);

    // Past the window it reloads, and then plays in sync.
    let now = 1_000 + FETCH_RETRY.as_millis() as u64 + 1;
    let action = decide(&snapshot, 6_000, &device.signals, &device.timers(now));
    assert_eq!(action, Action::Load);
    device.apply(action, now, "b");
    device.tick(now + 500, 0);
    assert!(device.signals.is_playing.get());
    assert!(!device.signals.is_stopped.get());
}

#[test]
fn a_local_advance_is_not_mistaken_for_the_wrong_track() {
    // The listener's own queue moved to the next row, while the host's
    // snapshot still names the row it just left. Reloading that row would
    // replay its tail at every track boundary.
    let signals = local(Some("8"), true, 0);
    let behind = Timers {
        behind_snapshot: true,
        ..timers()
    };
    assert_eq!(
        decide(&room_state("7", true, 0), 0, &signals, &behind),
        Action::Wait
    );
    // Once the grace expires, a host that really went back is honoured.
    assert_eq!(
        decide(&room_state("7", true, 0), 0, &signals, &timers()),
        Action::Load
    );
}

#[test]
fn a_track_whose_stream_never_opened_is_loaded_again() {
    // The reported failure: the first track plays, the next one's stream
    // fails to open. `play_track` publishes the new id before the stream
    // exists, so the ids match and the room looks synced — but the engine
    // is empty, nothing advances, and only a Resume is ever sent.
    let signals = local(Some("42"), false, 0);
    signals.is_stopped.set(true);
    assert_eq!(
        decide(&room_state("42", true, 0), 0, &signals, &timers()),
        Action::Load
    );

    // The retry gate keeps that from becoming a fetch every second.
    let blocked = Timers {
        fetch_blocked: true,
        ..timers()
    };
    assert_eq!(
        decide(&room_state("42", true, 0), 0, &signals, &blocked),
        Action::Wait
    );

    // A track that is actually running is judged on drift, not reloaded.
    let playing = local(Some("42"), true, 30_000);
    assert_eq!(
        decide(&room_state("42", true, 30_000), 30_000, &playing, &timers()),
        Action::Idle { drift: Some(0) }
    );

    // A paused room never triggers that reload: the room is not asking
    // for playback.
    assert!(matches!(
        decide(&room_state("42", false, 0), 0, &signals, &timers()),
        Action::Idle { .. }
    ));
}

#[test]
fn another_track_starts_a_load() {
    let signals = local(Some("7"), true, 30_000);
    assert_eq!(
        decide(&room_state("42", true, 0), 0, &signals, &timers()),
        Action::Load
    );
}

#[test]
fn a_fetch_in_flight_is_not_repeated() {
    let signals = local(Some("7"), true, 30_000);
    let blocked = Timers {
        fetch_blocked: true,
        ..timers()
    };
    assert_eq!(
        decide(&room_state("42", true, 0), 0, &signals, &blocked),
        Action::Wait
    );
}

#[test]
fn a_loading_track_is_left_alone() {
    // Settling after a load, and buffering mid-track: both have a stale
    // position, so judging them would seek or pause at the wrong time.
    let signals = local(Some("42"), false, 0);
    let settling = Timers {
        settling: true,
        ..timers()
    };
    assert_eq!(
        decide(&room_state("42", true, 10_000), 10_000, &signals, &settling),
        Action::Idle { drift: None }
    );

    let signals = local(Some("42"), false, 0);
    signals.is_buffering.set(true);
    assert_eq!(
        decide(&room_state("42", true, 10_000), 10_000, &signals, &timers()),
        Action::Idle { drift: None }
    );
}

#[test]
fn a_room_pause_pauses_this_device() {
    let signals = local(Some("42"), true, 10_000);
    assert_eq!(
        decide(
            &room_state("42", false, 10_000),
            10_000,
            &signals,
            &timers()
        ),
        Action::Pause
    );
}

#[test]
fn resuming_from_the_room_lands_on_its_position() {
    let signals = local(Some("42"), false, 10_000);
    // The room moved on while this device sat paused, so resuming must
    // seek instead of starting from the stale spot.
    assert_eq!(
        decide(&room_state("42", true, 10_000), 40_000, &signals, &timers()),
        Action::Resume {
            seek_ms: Some(40_000)
        }
    );
}

#[test]
fn resuming_near_the_room_position_does_not_seek() {
    let signals = local(Some("42"), false, 10_000);
    assert_eq!(
        decide(&room_state("42", true, 10_100), 10_100, &signals, &timers()),
        Action::Resume { seek_ms: None }
    );
}

#[test]
fn a_drifted_playhead_is_seeked_back() {
    let signals = local(Some("42"), true, 10_000);
    assert_eq!(
        decide(&room_state("42", true, 11_000), 11_000, &signals, &timers()),
        Action::Seek {
            position_ms: 11_000
        }
    );

    // The cooldown keeps a just-corrected device from seeking again.
    let cooling = Timers {
        cooldown_over: false,
        ..timers()
    };
    assert_eq!(
        decide(&room_state("42", true, 11_000), 11_000, &signals, &cooling),
        Action::Idle { drift: Some(1_000) }
    );
}

#[test]
fn a_small_drift_is_reported_not_corrected() {
    let signals = local(Some("42"), true, 10_000);
    assert_eq!(
        decide(&room_state("42", true, 10_150), 10_150, &signals, &timers()),
        Action::Idle { drift: Some(150) }
    );
}
