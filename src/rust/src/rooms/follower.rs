//! Following the room as a listener.
//!
//! `decide` is pure: it turns the room's snapshot and the local player into
//! one action. `sync_to_room` applies it and owns the background track fetch.

use super::*;

const DRIFT_THRESHOLD_MS: u64 = 300;
const DRIFT_REPORT_MS: i64 = 25;
const RESYNC_COOLDOWN: Duration = Duration::from_secs(3);
const TRACK_SETTLE: Duration = Duration::from_millis(800);
/// A local advance outruns the host's next publish by up to one interval; the
/// stale snapshot must not be read as "wrong track" for that long.
const LOCAL_ADVANCE_GRACE: Duration = Duration::from_millis(1500);

const FETCH_RETRY: Duration = Duration::from_secs(5);

fn expected(snapshot: &proto::Snapshot, clock: &proto::Clock) -> u64 {
    clock
        .now_ms()
        .map_or(snapshot.position_ms, |now| proto::projected(snapshot, now))
}

#[derive(Default)]
pub(super) struct Follower {
    /// Track id handed to the audio actor whose load has not landed in
    /// `current_track_id` yet. Stops the 1 s tick from reloading the same
    /// track while the fetch is still in flight.
    pending: Option<(String, Instant)>,
    loaded_at: Option<Instant>,
    last_correction: Option<Instant>,
    last_fetch_fail: Option<Instant>,
    warned_track: Option<String>,
    last_drift: Option<i64>,
    /// Interruption generation under which this device was seen paused, so a
    /// later play can be attributed to the listener. See [`follow_resumed`].
    paused_gen: Option<u64>,
    /// The local current track id as of the previous tick, and the id it
    /// replaced, so a local advance can be told from a host-side change.
    seen_id: Option<String>,
    left_id: Option<String>,
    left_at: Option<Instant>,
}

/// Pulls this device onto the room: loads the host's track when they differ,
/// mirrors play/pause, then corrects the playhead. Runs on every room update
/// and once a second, so a local pause or seek cannot survive — except during
/// a system audio interruption, when [`set_follow_paused`] holds it back.
pub(super) async fn sync_to_room(
    ctx: &AppContext,
    follower: &mut Follower,
    snapshot: &proto::Snapshot,
    clock: &proto::Clock,
    loads: &mpsc::UnboundedSender<Loaded>,
) {
    let signals = &ctx.audio.signals;

    if FOLLOW_PAUSED.load(Ordering::SeqCst) {
        let generation = FOLLOW_GEN.load(Ordering::SeqCst);
        let playing = signals.is_playing.get();
        if !playing {
            follower.paused_gen = Some(generation);
            return;
        }
        if !follow_resumed(playing, follower.paused_gen, generation) {
            return;
        }
        // Playing again while following is suspended: the listener pressed
        // play on a media key or in the tray. Rejoin instead of staying frozen
        // until the next join.
        set_follow_paused(false);
    }
    follower.paused_gen = None;

    // Track the row this device moved off on its own, so the follower can
    // ignore the host's not-yet-updated snapshot naming that same row. Skipped
    // while a load settles: the audio thread applies `RoomLoad` a moment after
    // it is sent, and that id change is not an advance.
    let settling = follower
        .loaded_at
        .is_some_and(|at| at.elapsed() < TRACK_SETTLE);
    if !settling {
        let local_id = signals.current_track_id.get();
        if follower.seen_id != local_id {
            follower.left_id = follower.seen_id.take();
            follower.left_at = Some(Instant::now());
            follower.seen_id = local_id;
        }
    }

    let timers = Timers {
        settling,
        behind_snapshot: follower.left_id.as_deref() == Some(snapshot.track_id.as_str())
            && follower
                .left_at
                .is_some_and(|at| at.elapsed() < LOCAL_ADVANCE_GRACE),
        fetch_blocked: follower
            .pending
            .as_ref()
            .is_some_and(|(id, at)| id == &snapshot.track_id && at.elapsed() < FETCH_RETRY)
            || follower
                .last_fetch_fail
                .is_some_and(|at| at.elapsed() < FETCH_RETRY),
        cooldown_over: follower
            .last_correction
            .is_none_or(|at| at.elapsed() >= RESYNC_COOLDOWN),
    };
    let expected_position = expected(snapshot, clock);

    match decide(snapshot, expected_position, signals, &timers) {
        Action::Wait => {}
        Action::Idle { drift } => {
            follower.pending = None;
            if let Some(signed) = drift
                && follower
                    .last_drift
                    .is_none_or(|last| (signed - last).abs() >= DRIFT_REPORT_MS)
            {
                follower.last_drift = Some(signed);
                emit(RoomEvent::Drift(signed));
            }
        }
        Action::Stop => {
            follower.pending = None;
            follower.loaded_at = None;
            follower.last_correction = None;
            follower.last_fetch_fail = None;
            follower.warned_track = None;
            follower.left_id = None;
            follower.left_at = None;
            if signals.current_track_id.get().is_some() {
                let _ = ctx.audio.tx.send(AudioMessage::Stop).await;
            }
        }
        Action::Load => {
            // The fetch is a network round trip with no timeout of its own.
            // Awaiting it here would stop this task from reading frames, and a
            // client that ignores its outbox for a few seconds is disconnected
            // by the server. Fetch in the background; the result comes back on
            // the loop to be applied.
            follower.pending = Some((snapshot.track_id.clone(), Instant::now()));
            let ctx = (*ctx).clone();
            let snapshot = snapshot.clone();
            let clock = clock.clone();
            let loads = loads.clone();
            tokio::spawn(async move {
                let track_id = snapshot.track_id.clone();
                let message = match ctx.core.api.fetch_tracks(vec![track_id.clone()]).await {
                    Ok(mut tracks) if !tracks.is_empty() => {
                        // An interruption may have started while the fetch was
                        // in flight; do not load the track into a paused
                        // session.
                        if FOLLOW_PAUSED.load(Ordering::SeqCst) {
                            Loaded::Failed {
                                track_id,
                                unavailable: false,
                            }
                        } else {
                            Loaded::Arrived {
                                // Fresh at dispatch time: the fetch took a
                                // moment while the room kept playing.
                                position_ms: expected(&snapshot, &clock),
                                playing: snapshot.playing,
                                track_id,
                                track: Box::new(tracks.remove(0)),
                            }
                        }
                    }
                    _ => Loaded::Failed {
                        track_id,
                        unavailable: true,
                    },
                };
                let _ = loads.send(message);
            });
        }
        Action::Pause => {
            follower.pending = None;
            let _ = ctx.audio.tx.send(AudioMessage::Pause).await;
            follower.last_correction = Some(Instant::now());
        }
        Action::Resume { seek_ms } => {
            follower.pending = None;
            if let Some(position) = seek_ms {
                let _ = ctx
                    .audio
                    .tx
                    .send(AudioMessage::Seek(
                        Duration::from_millis(position),
                        Some(snapshot.track_id.clone()),
                    ))
                    .await;
            }
            let _ = ctx.audio.tx.send(AudioMessage::Resume).await;
            follower.last_correction = Some(Instant::now());
        }
        Action::Seek { position_ms } => {
            follower.pending = None;
            let _ = ctx
                .audio
                .tx
                .send(AudioMessage::Seek(
                    Duration::from_millis(position_ms),
                    Some(snapshot.track_id.clone()),
                ))
                .await;
            follower.last_correction = Some(Instant::now());
        }
    }
}

impl Follower {
    /// Applies the result of the background track fetch sent by [`sync_to_room`].
    pub(super) async fn loaded(
        &mut self,
        ctx: &AppContext,
        loaded: Loaded,
        snapshot: Option<&proto::Snapshot>,
        published_queue: Option<&proto::QueueState>,
    ) {
        match loaded {
            Loaded::Arrived {
                track,
                track_id,
                position_ms,
                playing,
            } => {
                // The room may have moved on while the fetch was in
                // flight; loading the old track would be undone by the
                // next tick and cost another fetch.
                if snapshot
                    .as_ref()
                    .is_some_and(|state| state.track_id != track_id)
                {
                    self.pending = None;
                    return;
                }
                // Save the user's queue before the room replaces it.
                capture_pre_room(&ctx.audio.signals);
                // Load the host's track inside the published window:
                // the player then knows the next track, which is what
                // gapless, crossfade and the cover carousel need.
                let (mut tracks, index) = match published_queue.as_ref() {
                    Some(queue) if !queue.items.is_empty() => {
                        let index = (queue.index as usize).min(queue.items.len() - 1);
                        (room_tracks(queue), index)
                    }
                    // No window yet: a single-track queue still plays,
                    // and the next publish replaces it.
                    _ => (im::Vector::new(), 0),
                };
                if tracks.is_empty() {
                    tracks.push_back((*track).clone());
                } else {
                    tracks[index] = (*track).clone();
                }
                let _ = ctx
                    .audio
                    .tx
                    .send(AudioMessage::RoomLoad(
                        tracks,
                        index,
                        Duration::from_millis(position_ms),
                        playing,
                    ))
                    .await;
                self.pending = Some((track_id.clone(), Instant::now()));
                self.loaded_at = Some(Instant::now());
                self.last_correction = Some(Instant::now());
                self.last_fetch_fail = None;
                self.warned_track = None;
                // This change is the follower's own, not a local
                // advance: it must not open a "behind the snapshot"
                // window, or a host that goes back within the grace
                // would be ignored.
                self.seen_id = Some(track_id);
                self.left_id = None;
                self.left_at = None;
            }
            Loaded::Failed {
                track_id,
                unavailable,
            } => {
                self.pending = None;
                // A load skipped because the listener was interrupted
                // is not a failure: recording one would delay the
                // rejoin by the retry window once they resume.
                if unavailable {
                    self.last_fetch_fail = Some(Instant::now());
                }
                if unavailable && self.warned_track.as_deref() != Some(&track_id) {
                    self.warned_track = Some(track_id);
                    ctx.send_event(AppEvent::Notification(
                        "Комната".into(),
                        "Трек недоступен в вашем аккаунте".into(),
                    ));
                }
            }
        }
    }
}

/// Time-based gates taken from the follower's own timestamps.
struct Timers {
    /// The track was just handed to the actor; let it settle before judging
    /// play state or drift.
    settling: bool,
    /// A fetch for the room's track is in flight or failed recently.
    fetch_blocked: bool,
    /// The snapshot still names the row this device just left on its own: the
    /// host has not published the advance yet, so a load would replay it.
    behind_snapshot: bool,
    /// The anti-flicker cooldown after the last correction has elapsed.
    cooldown_over: bool,
}

/// What one tick of following should do.
#[derive(Debug, PartialEq)]
enum Action {
    /// Nothing to change. `drift` is this device's signed lag for the UI; it
    /// is absent while a track loads and cannot be compared.
    Idle {
        drift: Option<i64>,
    },
    /// A fetch for the room's track is already running or just failed; reload
    /// now would only repeat it.
    Wait,
    Stop,
    Load,
    Pause,
    /// Room is playing while this device is not. Seek first when the spot is
    /// more than [`DRIFT_THRESHOLD_MS`] off, then resume.
    Resume {
        seek_ms: Option<u64>,
    },
    /// Same play state but the playhead drifted too far.
    Seek {
        position_ms: u64,
    },
}

/// Decides one tick of room following without touching the player. `expected`
/// is the room's projected position at the moment of the call.
fn decide(
    snapshot: &proto::Snapshot,
    expected: u64,
    signals: &crate::audio::signals::AudioSignals,
    timers: &Timers,
) -> Action {
    // An empty track means the host stopped. Without this the last track
    // would keep playing to its projected end.
    if snapshot.track_id.is_empty() {
        return Action::Stop;
    }

    let local_id = signals.current_track_id.get();
    if local_id.as_deref() != Some(snapshot.track_id.as_str()) {
        if timers.fetch_blocked || timers.behind_snapshot {
            return Action::Wait;
        }
        return Action::Load;
    }

    // A track still loading has a stale position and play flag; judging it
    // would seek or pause mid-load.
    if signals.is_buffering.get() || timers.settling {
        return Action::Idle { drift: None };
    }

    // Same track, room playing, but this device is stopped at the very start:
    // a room-driven load whose stream never opened (auth, 403, no network).
    // `current_track_id` already matches, so without this the follower would
    // only ever send Resume into an empty engine — audio silent, progress
    // frozen, and the room looking dead until the session is rejoined.
    if snapshot.playing && signals.is_stopped.get() && signals.position_ms.get() == 0 {
        if timers.fetch_blocked {
            return Action::Wait;
        }
        return Action::Load;
    }

    let playing = signals.is_playing.get();
    if snapshot.playing != playing {
        if !snapshot.playing {
            return Action::Pause;
        }
        // Seeking here bypasses the cooldown on purpose: a resume would
        // otherwise start from the spot the device was paused at.
        let seek_ms =
            (expected.abs_diff(signals.position_ms.get()) > DRIFT_THRESHOLD_MS).then_some(expected);
        return Action::Resume { seek_ms };
    }

    let signed = expected as i64 - signals.position_ms.get() as i64;
    if signed.unsigned_abs() > DRIFT_THRESHOLD_MS && timers.cooldown_over {
        return Action::Seek {
            position_ms: expected,
        };
    }
    Action::Idle {
        drift: Some(signed),
    }
}

#[cfg(test)]
mod tests {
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
            if self.engine_ready
                && self.signals.is_playing.get()
                && !self.signals.is_buffering.get()
            {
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
}
