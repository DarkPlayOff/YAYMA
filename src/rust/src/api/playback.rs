//! Bridge methods for playback transport, queue and wave control. All logic
//! lives in `crate::playback`.

use crate::app::AppContext;
use crate::error::AppError;
use crate::model::{QueueNeighborhoodDto, RepeatModeDto, SimpleTrackDto};

impl AppContext {
    /// Resumes playback.
    pub async fn play(&self) -> Result<(), AppError> {
        crate::playback::play(self).await
    }

    /// Pauses playback.
    pub async fn pause(&self) -> Result<(), AppError> {
        crate::playback::pause(self).await
    }

    /// Stops playback.
    pub async fn stop(&self) -> Result<(), AppError> {
        crate::playback::stop(self).await
    }

    /// Advances to the next queue track.
    pub async fn next_track(&self) -> Result<(), AppError> {
        crate::playback::next_track(self).await
    }

    /// Previous-track gesture: restarts the current track when it has played
    /// for a while, otherwise moves to the previous queue entry.
    pub async fn previous_track_or_restart(&self) -> Result<(), AppError> {
        crate::playback::previous_track_or_restart(self).await
    }

    /// Skips to the previous queue track regardless of the playhead position.
    pub async fn skip_to_previous_track(&self) -> Result<(), AppError> {
        crate::playback::skip_to_previous_track(self).await
    }

    /// Seeks the current track to `position_ms`.
    pub async fn seek(&self, position_ms: u32) -> Result<(), AppError> {
        crate::playback::seek(self, position_ms).await
    }

    /// Changes the user volume (0..=100) and persists it.
    pub async fn set_volume(&self, volume: u8) -> Result<(), AppError> {
        crate::playback::set_volume(self, volume).await
    }

    /// Sets a non-persistent multiplier for temporary audio-focus attenuation.
    pub async fn set_transient_volume_gain(&self, gain: u8) -> Result<(), AppError> {
        crate::playback::set_transient_volume_gain(self, gain).await
    }

    /// Appends the track to the end of the queue ("add to queue").
    pub async fn queue_add_last(&self, track_id: String) -> Result<(), AppError> {
        crate::playback::queue_add_last(self, track_id).await
    }

    /// Removes the queue entry at `index` (out-of-range indices are ignored).
    pub async fn queue_remove_at(&self, index: u32) -> Result<(), AppError> {
        crate::playback::queue_remove_at(self, index).await
    }

    /// Empties the upcoming queue without stopping the current track.
    pub async fn queue_clear(&self) -> Result<(), AppError> {
        crate::playback::queue_clear(self).await
    }

    /// Moves the queue entry at `from` to `to`.
    pub async fn queue_reorder(&self, from: u32, to: u32) -> Result<(), AppError> {
        crate::playback::queue_reorder(self, from, to).await
    }

    /// Jumps to the queue entry at `index` and starts playing it.
    pub async fn queue_jump_to(&self, index: u32) -> Result<(), AppError> {
        crate::playback::queue_jump_to(self, index).await
    }

    /// Sets the repeat mode directly and persists it.
    pub async fn set_repeat_mode(&self, mode: RepeatModeDto) -> Result<(), AppError> {
        crate::playback::set_repeat_mode(self, mode).await
    }

    /// Enables or disables shuffle and persists it.
    pub async fn set_shuffle(&self, enabled: bool) -> Result<(), AppError> {
        crate::playback::set_shuffle(self, enabled).await
    }

    /// Toggles shuffle.
    pub async fn toggle_shuffle(&self) -> Result<(), AppError> {
        crate::playback::toggle_shuffle(self).await
    }

    /// Cycles the repeat mode.
    pub async fn toggle_repeat_mode(&self) -> Result<(), AppError> {
        crate::playback::toggle_repeat_mode(self).await
    }

    /// Up to `len` queue entries starting at absolute position `offset`.
    pub async fn queue_window(&self, offset: u32, len: u32) -> Vec<SimpleTrackDto> {
        crate::playback::queue_window(self, offset, len).await
    }

    /// Playhead neighbourhood: nearby tracks plus resolved previous/next
    /// previews under the real repeat policy.
    pub async fn queue_neighborhood(&self) -> QueueNeighborhoodDto {
        crate::playback::queue_neighborhood(self).await
    }

    /// One page of the server-side listening history.
    pub async fn get_history(
        &self,
        offset: usize,
        limit: usize,
    ) -> Result<Vec<SimpleTrackDto>, AppError> {
        crate::playback::get_history(self, offset, limit).await
    }

    /// Fetches and plays one track by id.
    pub async fn play_track(&self, track_id: String) -> Result<(), AppError> {
        crate::playback::play_track(self, track_id).await
    }

    /// Restores a persisted track at `position_ms` and starts (or pauses) it.
    pub async fn restore_and_play(
        &self,
        track_id: String,
        position_ms: u32,
        is_playing: bool,
    ) -> Result<(), AppError> {
        crate::playback::restore_and_play(self, track_id, position_ms, is_playing).await
    }

    /// Plays the playlist `kind` (system kinds included, e.g. 3 = liked
    /// tracks).
    pub async fn play_playlist(&self, uid: i64, kind: u32) -> Result<(), AppError> {
        crate::playback::play_playlist(self, uid, kind).await
    }

    /// Plays `track_id` inside `album_id` as the playback context.
    pub async fn play_album_track(&self, album_id: u32, track_id: String) -> Result<(), AppError> {
        crate::playback::play_album_track(self, album_id, track_id).await
    }

    /// Plays `track_id` inside the playlist `kind` as the playback context.
    pub async fn play_playlist_track(
        &self,
        uid: i64,
        kind: u32,
        track_id: String,
    ) -> Result<(), AppError> {
        crate::playback::play_playlist_track(self, uid, kind, track_id).await
    }

    /// Plays `track_id` inside the artist page as the playback context.
    pub async fn play_artist_track(
        &self,
        artist_id: String,
        track_id: String,
    ) -> Result<(), AppError> {
        crate::playback::play_artist_track(self, artist_id, track_id).await
    }

    /// Starts the liked-tracks collection from `track_id`.
    pub async fn play_liked_track(&self, track_id: String) -> Result<(), AppError> {
        crate::playback::play_liked_track(self, track_id).await
    }

    /// Starts a single wave station by its opaque catalog seed.
    pub async fn start_wave_station(&self, seed: String) -> Result<(), AppError> {
        crate::playback::start_wave_station(self, seed).await
    }

    /// Starts a track radio; `title` is an optional display hint.
    pub async fn start_track_wave(
        &self,
        track_id: String,
        title: Option<String>,
    ) -> Result<(), AppError> {
        crate::playback::start_track_wave(self, track_id, title).await
    }

    /// (Re)starts "My wave" with the current seeds (or the default seed when
    /// empty).
    pub async fn start_my_wave(&self) -> Result<(), AppError> {
        crate::playback::start_my_wave(self).await
    }

    /// Resets "My wave" to its default seed.
    pub async fn reset_wave(&self) -> Result<(), AppError> {
        crate::playback::reset_wave(self).await
    }

    /// Toggles a station in the active wave seed list and restarts the wave.
    pub async fn toggle_wave_station(&self, seed: String) -> Result<(), AppError> {
        crate::playback::toggle_wave_station(self, seed).await
    }
}
