//! What the host sends: its playhead, but only when the room cannot project it.

use super::*;

pub(super) const HOST_POSITION_EPSILON_MS: u64 = 1_000;

pub(super) struct Published {
    track_id: String,
    title: String,
    artists: String,
    playing: bool,
    position_ms: u64,
    duration_ms: u32,
    fade_ms: u32,
    repeat_single: bool,
    at: Instant,
}

/// What to send: the host reports a track/play change, or a playhead that
/// moved by more than a second from where the room expects it (a seek).
pub(super) fn next_publish(
    signals: &crate::audio::signals::AudioSignals,
    published: &mut Option<Published>,
) -> Option<proto::TrackState> {
    let Some(track_id) = signals.current_track_id.get() else {
        // A stop must reach the room, or listeners keep playing the last
        // track to its projected end. Publish it once, like any transition;
        // a fresh connection also publishes it so a reconnect cannot leave a
        // stale playing snapshot behind.
        if published
            .as_ref()
            .is_some_and(|last| last.track_id.is_empty())
        {
            return None;
        }
        *published = Some(Published {
            track_id: String::new(),
            title: String::new(),
            artists: String::new(),
            playing: false,
            position_ms: 0,
            duration_ms: 0,
            fade_ms: 0,
            repeat_single: false,
            at: Instant::now(),
        });
        return Some(proto::TrackState {
            track_id: String::new(),
            title: String::new(),
            artists: String::new(),
            duration_ms: 0,
            playing: false,
            position_ms: 0,
            fade_ms: 0,
            repeat_single: false,
        });
    };
    let title = signals.title.get().unwrap_or_default();
    let artists = signals.artists.get().unwrap_or_default();
    let playing = signals.is_playing.get();
    let position_ms = signals.position_ms.get();
    let duration_ms = signals.duration_ms.get().min(u32::MAX as u64) as u32;
    // The room transitions the way its host does: a listener applies the same
    // overlap, so both sides stay on one timeline.
    let fade_ms = signals.crossfade_ms.get();
    let repeat_single = matches!(
        signals.repeat_mode.get(),
        crate::audio::enums::RepeatMode::Single
    );

    if let Some(last) = published {
        let projected = if last.playing {
            last.position_ms + last.at.elapsed().as_millis() as u64
        } else {
            last.position_ms
        };
        // Title, artists and duration are compared too: metadata for the
        // same id can arrive after the first publish, and the room would
        // keep showing the old row (and projecting past the end) without it.
        let unchanged = last.track_id == track_id
            && last.title == title
            && last.artists == artists
            && last.playing == playing
            && last.duration_ms == duration_ms
            && last.fade_ms == fade_ms
            && last.repeat_single == repeat_single
            && position_ms.abs_diff(projected) < HOST_POSITION_EPSILON_MS;
        if unchanged {
            return None;
        }
    }

    let state = proto::TrackState {
        track_id: track_id.clone(),
        title: title.clone(),
        artists: artists.clone(),
        duration_ms,
        playing,
        position_ms,
        fade_ms,
        repeat_single,
    };
    *published = Some(Published {
        track_id,
        title,
        artists,
        playing,
        position_ms,
        duration_ms,
        fade_ms,
        repeat_single,
        at: Instant::now(),
    });
    Some(state)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::signals::AudioSignals;

    #[test]
    fn published_state_ignores_plain_playback_progress() {
        let signals = AudioSignals::new();
        signals.set_current_track(Some(crate::util::track::test_track("7")));
        signals.set_playing(true);
        signals.update_progress(10_000, 200_000);

        let mut published = None;
        assert!(next_publish(&signals, &mut published).is_some());
        assert!(next_publish(&signals, &mut published).is_none());

        // A real seek changes the playhead by far more than the threshold.
        signals.update_progress(80_000, 200_000);
        let seek = next_publish(&signals, &mut published).expect("seek publishes");
        assert_eq!(seek.position_ms, 80_000);
        assert_eq!(seek.track_id, "7");
    }

    #[test]
    fn a_late_duration_republishes() {
        let signals = AudioSignals::new();
        signals.set_current_track(Some(crate::util::track::test_track("7")));
        signals.set_playing(true);
        // First publish races ahead of the monitor: duration still unknown.
        signals.update_progress(10_000, 0);

        let mut published = None;
        let first = next_publish(&signals, &mut published).expect("first publish");
        assert_eq!(first.duration_ms, 0);

        signals.update_progress(10_000, 200_000);
        let second = next_publish(&signals, &mut published).expect("duration publishes");
        assert_eq!(second.duration_ms, 200_000);
        assert!(next_publish(&signals, &mut published).is_none());
    }

    #[test]
    fn a_fresh_host_without_a_track_publishes_a_stop_once() {
        let signals = AudioSignals::new();
        let mut published = None;
        let stopped = next_publish(&signals, &mut published).expect("stop must publish");
        assert!(stopped.track_id.is_empty());
        assert!(next_publish(&signals, &mut published).is_none());
    }

    #[test]
    fn a_stop_is_published_once() {
        let signals = AudioSignals::new();
        signals.set_current_track(Some(crate::util::track::test_track("7")));
        signals.set_playing(true);
        signals.update_progress(10_000, 200_000);

        let mut published = None;
        assert!(next_publish(&signals, &mut published).is_some());

        signals.set_current_track(None);
        signals.set_playing(false);
        let stopped = next_publish(&signals, &mut published).expect("stop must publish");
        assert!(stopped.track_id.is_empty());
        assert!(!stopped.playing);
        assert_eq!(stopped.position_ms, 0);
        assert!(next_publish(&signals, &mut published).is_none());
    }
}
