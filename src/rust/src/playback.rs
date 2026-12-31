//! Playback transport, queue and wave domain logic. The `api::playback`
//! bridge methods only forward here.

use crate::app::AppContext;
use crate::audio::commands::AudioMessage;
use crate::audio::queue::preview_neighbor;
use crate::audio::wave;
use crate::error::AppError;
use crate::model::{PlaybackContextKind, QueueNeighborhoodDto, RepeatModeDto, SimpleTrackDto};
use std::time::Duration;

async fn send(ctx: &AppContext, message: AudioMessage) -> Result<(), AppError> {
    ctx.audio
        .tx
        .send(message)
        .await
        .map_err(|_| AppError::Unknown("audio system not initialized".to_string()))
}

async fn fetch_one(
    ctx: &AppContext,
    track_id: String,
) -> Result<yandex_music::model::track::Track, AppError> {
    let mut tracks = ctx.core.api.fetch_tracks(vec![track_id.clone()]).await?;
    tracks
        .pop()
        .ok_or_else(|| AppError::NotFound(format!("Track {track_id}")))
}

pub async fn play(ctx: &AppContext) -> Result<(), AppError> {
    send(ctx, AudioMessage::Resume).await
}

pub async fn pause(ctx: &AppContext) -> Result<(), AppError> {
    send(ctx, AudioMessage::Pause).await
}

pub async fn stop(ctx: &AppContext) -> Result<(), AppError> {
    send(ctx, AudioMessage::Stop).await
}

/// Advances to the next queue track.
pub async fn next_track(ctx: &AppContext) -> Result<(), AppError> {
    send(ctx, AudioMessage::Next).await
}

/// Previous-track gesture: restarts the current track when it has played for
/// a while, otherwise moves to the previous queue entry.
pub async fn previous_track_or_restart(ctx: &AppContext) -> Result<(), AppError> {
    send(ctx, AudioMessage::Prev).await
}

/// Skips to the previous queue track regardless of the playhead position.
pub async fn skip_to_previous_track(ctx: &AppContext) -> Result<(), AppError> {
    send(ctx, AudioMessage::PreviousTrack).await
}

/// Seeks the current track to `position_ms`; ignored if the track changed in
/// flight.
pub async fn seek(ctx: &AppContext, position_ms: u32) -> Result<(), AppError> {
    let Some(track_id) = ctx.audio.signals.current_track_id.get() else {
        return Ok(());
    };
    send(
        ctx,
        AudioMessage::Seek(Duration::from_millis(position_ms as u64), track_id),
    )
    .await
}

/// Changes the user volume (0..=100) and persists it.
pub async fn set_volume(ctx: &AppContext, volume: u8) -> Result<(), AppError> {
    send(ctx, AudioMessage::SetVolume(volume)).await?;
    let db = ctx.core.db.clone();
    tokio::spawn(async move {
        let mut db = db.lock().await;
        if let Err(e) = db.save_setting("volume", &volume).await {
            tracing::error!(error = ?e, "persist_volume_failed");
        }
    });
    Ok(())
}

/// Sets a non-persistent multiplier for temporary platform audio-focus
/// attenuation. This deliberately leaves the user-visible volume unchanged.
pub async fn set_transient_volume_gain(ctx: &AppContext, gain: u8) -> Result<(), AppError> {
    send(ctx, AudioMessage::SetTransientVolumeGain(gain.min(100))).await
}

/// Appends the track to the end of the queue ("add to queue").
pub async fn queue_add_last(ctx: &AppContext, track_id: String) -> Result<(), AppError> {
    let track = fetch_one(ctx, track_id).await?;
    send(ctx, AudioMessage::QueueTrack(track)).await
}

/// Removes the queue entry at `index`. Out-of-range indices are ignored.
pub async fn queue_remove_at(ctx: &AppContext, index: u32) -> Result<(), AppError> {
    send(ctx, AudioMessage::RemoveFromQueue(index as usize)).await
}

/// Empties the queue without stopping the current playback.
pub async fn queue_clear(ctx: &AppContext) -> Result<(), AppError> {
    send(ctx, AudioMessage::ClearQueue).await
}

/// Moves the queue entry at `from` to `to`, keeping the current track
/// playing when it is the one being moved.
pub async fn queue_reorder(ctx: &AppContext, from: u32, to: u32) -> Result<(), AppError> {
    send(ctx, AudioMessage::ReorderQueue(from as usize, to as usize)).await
}

/// Jumps to the queue entry at `index` and starts playing it, without
/// resetting the playback context.
pub async fn queue_jump_to(ctx: &AppContext, index: u32) -> Result<(), AppError> {
    send(ctx, AudioMessage::PlayQueueIndex(index as usize)).await
}

/// Sets the repeat mode directly and persists it.
pub async fn set_repeat_mode(ctx: &AppContext, mode: RepeatModeDto) -> Result<(), AppError> {
    let mode = match mode {
        RepeatModeDto::None => crate::audio::enums::RepeatMode::None,
        RepeatModeDto::All => crate::audio::enums::RepeatMode::All,
        RepeatModeDto::Single => crate::audio::enums::RepeatMode::Single,
    };
    send(ctx, AudioMessage::SetRepeatMode(mode)).await
}

/// Enables or disables shuffle and persists the choice.
pub async fn set_shuffle(ctx: &AppContext, enabled: bool) -> Result<(), AppError> {
    send(ctx, AudioMessage::SetShuffle(enabled)).await
}

pub async fn toggle_shuffle(ctx: &AppContext) -> Result<(), AppError> {
    send(ctx, AudioMessage::ToggleShuffle).await
}

pub async fn toggle_repeat_mode(ctx: &AppContext) -> Result<(), AppError> {
    send(ctx, AudioMessage::ToggleRepeatMode).await
}

/// Up to `len` queue entries starting at absolute position `offset`, so large
/// queues do not have to be copied whole. Out-of-range parts are clamped.
pub async fn queue_window(ctx: &AppContext, offset: u32, len: u32) -> Vec<SimpleTrackDto> {
    let (liked_ids, disliked_ids) = ctx.audio.state.read().await.liked.snapshot();
    ctx.audio.signals.queue.with(|q| {
        let start = (offset as usize).min(q.len());
        q.iter()
            .skip(start)
            .take(len as usize)
            .map(|t| SimpleTrackDto::from_yandex(t, &liked_ids, &disliked_ids))
            .collect()
    })
}

/// Preview of the queue neighbourhood for the cover hints: the tracks around
/// the playhead plus the previous/next tracks resolved with the same repeat
/// policy as real playback. Nothing advances.
pub async fn queue_neighborhood(ctx: &AppContext) -> QueueNeighborhoodDto {
    let signals = &ctx.audio.signals;
    let count = signals.queue_length.get();
    let index = signals.queue_index.get();
    let (liked_ids, disliked_ids) = ctx.audio.state.read().await.liked.snapshot();

    signals.queue.with(|q| {
        let tracks = if count == 0 {
            Vec::new()
        } else {
            let base = index.saturating_sub(1);
            q.iter()
                .skip(base)
                .take(3)
                .map(|t| SimpleTrackDto::from_yandex(t, &liked_ids, &disliked_ids))
                .collect()
        };
        // In wave the rotor owns navigation; a persisted repeat must not
        // leak into the preview (mirrors QueueManager::effective_repeat).
        let repeat = if matches!(
            signals.playback_context.get().as_ref().map(|c| c.kind),
            Some(PlaybackContextKind::Wave)
        ) {
            crate::audio::enums::RepeatMode::None
        } else {
            signals.repeat_mode.get()
        };
        let neighbor = |forward| {
            preview_neighbor(count, index, repeat, forward)
                .and_then(|i| q.get(i))
                .map(|t| SimpleTrackDto::from_yandex(t, &liked_ids, &disliked_ids))
        };
        QueueNeighborhoodDto {
            tracks,
            previous: neighbor(false),
            next: neighbor(true),
        }
    })
}

/// A page of the server-side history. The endpoint returns its whole window
/// at once, so paging happens on our side.
pub async fn get_history(
    ctx: &AppContext,
    offset: usize,
    limit: usize,
) -> Result<Vec<SimpleTrackDto>, AppError> {
    let (liked_ids, disliked_ids) = ctx.audio.state.read().await.liked.snapshot();
    let tracks = ctx.core.api.fetch_music_history(offset, limit).await?;
    Ok(tracks
        .into_iter()
        .map(|t| SimpleTrackDto::from_yandex_owned(t, &liked_ids, &disliked_ids))
        .collect())
}

pub async fn play_track(ctx: &AppContext, track_id: String) -> Result<(), AppError> {
    let track = fetch_one(ctx, track_id).await?;
    send(ctx, AudioMessage::PlayTrack(track)).await
}

pub async fn restore_and_play(
    ctx: &AppContext,
    track_id: String,
    position_ms: u32,
    is_playing: bool,
) -> Result<(), AppError> {
    let track = fetch_one(ctx, track_id).await?;
    send(
        ctx,
        AudioMessage::RestoreTrack(track, Duration::from_millis(position_ms as u64), is_playing),
    )
    .await
}

pub async fn play_playlist(ctx: &AppContext, uid: i64, kind: u32) -> Result<(), AppError> {
    send(ctx, AudioMessage::PlayPlaylist(uid, kind)).await
}

pub async fn play_album_track(
    ctx: &AppContext,
    album_id: u32,
    track_id: String,
) -> Result<(), AppError> {
    send(ctx, AudioMessage::PlayAlbumTrack(album_id, track_id)).await
}

pub async fn play_playlist_track(
    ctx: &AppContext,
    uid: i64,
    kind: u32,
    track_id: String,
) -> Result<(), AppError> {
    send(ctx, AudioMessage::PlayPlaylistTrack(uid, kind, track_id)).await
}

pub async fn play_artist_track(
    ctx: &AppContext,
    artist_id: String,
    track_id: String,
) -> Result<(), AppError> {
    send(ctx, AudioMessage::PlayArtistTrack(artist_id, track_id)).await
}

pub async fn play_liked_track(ctx: &AppContext, track_id: String) -> Result<(), AppError> {
    send(ctx, AudioMessage::PlayLikedTrack(track_id)).await
}

/// Starts a single station from the catalog by its opaque seed.
pub async fn start_wave_station(ctx: &AppContext, seed: String) -> Result<(), AppError> {
    send(ctx, AudioMessage::StartWave(vec![seed])).await
}

/// Starts a track radio from the track id (optional title is a display hint
/// encoded in the seed).
pub async fn start_track_wave(
    ctx: &AppContext,
    track_id: String,
    title: Option<String>,
) -> Result<(), AppError> {
    let seed = wave::track_seed(&track_id, title.as_deref());
    send(ctx, AudioMessage::StartWave(vec![seed])).await
}

/// (Re)starts "My wave": keeps the current seeds, defaulting to the built-in
/// seed when nothing is selected.
pub async fn start_my_wave(ctx: &AppContext) -> Result<(), AppError> {
    let seeds = wave::my_wave_seeds(ctx.audio.signals.current_wave_seeds.get());
    send(ctx, AudioMessage::StartWave(seeds)).await
}

/// Resets "My wave" to the default seed.
pub async fn reset_wave(ctx: &AppContext) -> Result<(), AppError> {
    send(ctx, AudioMessage::StartWave(wave::default_wave_seeds())).await
}

/// Toggles a station in the active seed list and (re)starts the wave.
pub async fn toggle_wave_station(ctx: &AppContext, seed: String) -> Result<(), AppError> {
    let seeds = wave::toggle_seeds(ctx.audio.signals.current_wave_seeds.get(), &seed);
    send(ctx, AudioMessage::StartWave(seeds)).await
}
