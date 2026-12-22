//! Audio quality, output device, equalizer and DSP effect payloads.

use serde::{Deserialize, Serialize};

/// Streaming quality preference. Persisted as JSON in the settings table, so
/// variant names must stay stable.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub enum AudioQuality {
    /// Low bitrate (LQ).
    Low,
    /// Standard bitrate (NQ, ~192 kbps); the default.
    Normal,
    /// High quality: lossless when available (HQ, 320 kbps or FLAC).
    High,
}

#[flutter_rust_bridge::frb(ignore)]
impl Default for AudioQuality {
    fn default() -> Self {
        Self::Normal
    }
}

/// Background visualizer shader style. Persisted lowercase in settings.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum VibeStyle {
    /// Aurora ribbons.
    Aurora,
    /// Reactive wave blobs.
    Wave,
    /// Falling snowflakes.
    Snow,
}

impl VibeStyle {
    /// Parses the persisted/string form; unknown values are rejected so a
    /// bad setting can never leave the UI without a shader.
    pub(crate) fn parse(value: &str) -> Option<Self> {
        match value {
            "aurora" => Some(Self::Aurora),
            "wave" => Some(Self::Wave),
            "snow" => Some(Self::Snow),
            _ => None,
        }
    }

    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Aurora => "aurora",
            Self::Wave => "wave",
            Self::Snow => "snow",
        }
    }
}

/// One selectable audio output device. `id` is the stable selector passed
/// back to `set_audio_device`; `name` is the human-readable label.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AudioDeviceDto {
    /// Opaque selector understood by the audio engine.
    pub id: String,
    /// Display name shown in the device picker.
    pub name: String,
}

/// One band of the built-in 10-band equalizer.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BandDto {
    /// Center frequency of the band in Hz (bass to treble order).
    pub frequency: f32,
    /// Current gain in dB.
    pub gain_db: f32,
    /// Band index passed back to `set_equalizer_band`.
    pub index: u32,
}

/// Snapshot of the built-in equalizer.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EqualizerDto {
    /// Whether the equalizer is currently active.
    pub enabled: bool,
    /// Bands in display order.
    pub bands: Vec<BandDto>,
}

/// One adjustable parameter of a DSP effect.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EffectParamDto {
    /// Parameter key/display name.
    pub name: String,
    /// Current value in `unit`.
    pub value: f32,
    /// Factory default value in `unit`.
    pub default_value: f32,
    /// Minimum allowed value in `unit`.
    pub min: f32,
    /// Maximum allowed value in `unit`.
    pub max: f32,
    /// Slider step in `unit`.
    pub step: f32,
    /// Unit label ("ms", "dB", "%", ...).
    pub unit: String,
    /// Parameter index passed back to `set_effect_param`.
    pub index: u32,
}

/// Snapshot of one DSP effect (chorus, compressor, reverb, ...).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AudioEffectDto {
    /// Stable effect key ("reverb", "compressor", ...).
    pub id: String,
    /// Display name.
    pub name: String,
    /// Whether the effect is currently active.
    pub enabled: bool,
    /// Adjustable parameters in display order.
    pub params: Vec<EffectParamDto>,
}
