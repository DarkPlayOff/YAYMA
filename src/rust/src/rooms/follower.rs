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

    if let Some(generation) = follow_hold() {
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
                emit(RoomEvent::Drift { drift_ms: signed });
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
                        if follow_hold().is_some() {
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
                        // Index into the filtered tracks, not raw items:
                        // track_from_item may drop entries.
                        let tracks = room_tracks(queue);
                        let index =
                            tracks
                                .iter()
                                .position(|t| t.id == track.id)
                                .unwrap_or_else(|| {
                                    (queue.index as usize).min(tracks.len().saturating_sub(1))
                                });
                        (tracks, index)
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
                    ctx.send_event(AppEvent::Notification {
                        title: "Комната".into(),
                        message: "Трек недоступен в вашем аккаунте".into(),
                    });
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
mod tests;
