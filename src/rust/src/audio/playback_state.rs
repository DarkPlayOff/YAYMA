//! Projects the live audio signals into the `PlaybackState` bridge model.

use crate::audio::liked::LikedCache;
use crate::audio::signals::AudioSignals;
use crate::audio::wave;
use crate::model::SimpleTrackDto;
use crate::model::playback::{PlaybackState, RepeatModeDto};

/// Builds the snapshot for callers that already hold a [`LikedCache`].
pub(crate) fn playback_state(signals: &AudioSignals, liked: &LikedCache) -> PlaybackState {
    let (liked_ids, disliked_ids) = liked.sets();
    playback_state_with_sets(signals, liked_ids, disliked_ids)
}

fn playback_state_with_sets<S: std::hash::BuildHasher>(
    signals: &AudioSignals,
    liked_ids: &std::collections::HashSet<String, S>,
    disliked_ids: &std::collections::HashSet<String, S>,
) -> PlaybackState {
    let wave_seeds = signals.current_wave_seeds.get();
    PlaybackState {
        is_playing: signals.is_playing.get(),
        is_buffering: signals.is_buffering.get(),
        volume: signals.volume.get(),
        repeat_mode: match signals.repeat_mode.get() {
            crate::audio::enums::RepeatMode::None => RepeatModeDto::None,
            crate::audio::enums::RepeatMode::All => RepeatModeDto::All,
            crate::audio::enums::RepeatMode::Single => RepeatModeDto::Single,
        },
        is_shuffled: signals.is_shuffled.get(),
        queue_count: signals.queue_length.get() as u32,
        queue_index: signals.queue_index.get() as u32,
        queue_revision: signals.queue_revision.get(),
        can_reset_wave: wave::can_reset(&wave_seeds),
        active_extra_station: wave::active_extra_station(&wave_seeds),
        current_wave_seeds: wave_seeds,
        codec: signals.stream_info.with(|i| i.codec.clone()),
        bitrate_kbps: signals.stream_info.with(|i| i.bitrate_kbps),
        bits_per_sample: signals.stream_info.with(|i| i.bits_per_sample),
        playback_context: signals.playback_context.get(),
        current_track: signals.current_track.with(|t| {
            t.as_ref()
                .map(|t| SimpleTrackDto::from_yandex(t, liked_ids, disliked_ids))
        }),
    }
}
