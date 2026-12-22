//! Bridge methods for audio quality, equalizer, DSP effects and output
//! devices. All logic lives in `crate::audio::fx::control`.

use crate::app::AppContext;
use crate::error::AppError;
use crate::model::{AudioDeviceDto, AudioEffectDto, AudioQuality, EqualizerDto};

impl AppContext {
    /// Current streaming quality preference.
    #[flutter_rust_bridge::frb(sync, getter)]
    pub fn audio_quality(&self) -> AudioQuality {
        crate::audio::fx::control::audio_quality(self)
    }

    /// Changes the streaming quality and reloads the current track.
    pub async fn set_audio_quality(&self, quality: AudioQuality) -> Result<(), AppError> {
        crate::audio::fx::control::set_audio_quality(self, quality).await
    }

    /// Pushes a new palette (cover-derived colors) to the vibe background.
    pub async fn set_vibe_palette(&self, colors: Vec<f32>) {
        crate::audio::fx::control::set_vibe_palette(self, colors);
    }

    /// Current equalizer snapshot.
    pub async fn get_equalizer(&self) -> Result<EqualizerDto, AppError> {
        crate::audio::fx::control::get_equalizer(self)
    }

    /// Enables or disables the equalizer and returns the updated snapshot.
    pub async fn set_equalizer_enabled(&self, enabled: bool) -> Result<EqualizerDto, AppError> {
        crate::audio::fx::control::set_equalizer_enabled(self, enabled)
    }

    /// Sets one equalizer band gain (dB) and returns the updated snapshot.
    pub async fn set_equalizer_band(
        &self,
        index: u32,
        gain_db: f32,
    ) -> Result<EqualizerDto, AppError> {
        crate::audio::fx::control::set_equalizer_band(self, index, gain_db)
    }

    /// Resets all equalizer bands to defaults in one call and returns the
    /// updated snapshot.
    pub async fn reset_equalizer(&self) -> Result<EqualizerDto, AppError> {
        crate::audio::fx::control::reset_equalizer(self)
    }

    /// All user-visible DSP effects (equalizer, monitor and fade excluded).
    pub async fn get_audio_effects(&self) -> Vec<AudioEffectDto> {
        crate::audio::fx::control::get_audio_effects(self)
    }

    /// Enables or disables one DSP effect and returns its updated snapshot.
    pub async fn set_effect_enabled(
        &self,
        id: String,
        enabled: bool,
    ) -> Result<AudioEffectDto, AppError> {
        crate::audio::fx::control::set_effect_enabled(self, id, enabled)
    }

    /// Sets one DSP effect parameter and returns the effect's updated
    /// snapshot.
    pub async fn set_effect_param(
        &self,
        id: String,
        index: u32,
        value: f32,
    ) -> Result<AudioEffectDto, AppError> {
        crate::audio::fx::control::set_effect_param(self, id, index, value)
    }

    /// Resets one DSP effect to its factory defaults and returns the updated
    /// snapshot.
    pub async fn reset_effect(&self, id: String) -> Result<AudioEffectDto, AppError> {
        crate::audio::fx::control::reset_effect(self, id)
    }

    /// Available audio output devices (empty on Linux, where routing belongs
    /// to the sound server).
    pub async fn get_audio_devices(&self) -> Vec<AudioDeviceDto> {
        crate::audio::fx::control::audio_devices(self)
    }

    /// Selects an audio output device (`None` = system default).
    pub async fn set_audio_device(&self, device_id: Option<String>) -> Result<(), AppError> {
        crate::audio::fx::control::set_audio_device(self, device_id).await
    }
}
