//! Audio quality, equalizer, DSP effect and output device domain logic.
//! The `api::audio_fx` bridge methods only forward here.

use crate::app::{AppContext, SETTINGS_CHANGED};
use crate::audio::commands::AudioMessage;
use crate::audio::fx::EffectHandle;
use crate::audio::fx::modules::eq::EQ_FREQUENCIES;
use crate::error::AppError;
use crate::model::{
    AudioDeviceDto, AudioEffectDto, AudioQuality, BandDto, EffectParamDto, EqualizerDto,
};
use std::collections::HashMap;

pub fn audio_quality(ctx: &AppContext) -> AudioQuality {
    ctx.core.api.get_quality()
}

pub async fn set_audio_quality(ctx: &AppContext, quality: AudioQuality) -> Result<(), AppError> {
    ctx.core.api.set_quality(quality);
    SETTINGS_CHANGED.notify_one();
    send(ctx, AudioMessage::ReloadCurrentTrack).await
}

pub fn set_vibe_palette(ctx: &AppContext, colors: Vec<f32>) {
    if let Ok(mut vibe) = ctx.audio.signals.monitor.vibe.try_lock() {
        vibe.set_palette(colors);
        // The palette is re-pushed exactly when the current track's cover
        // (and so its color scheme) changes, i.e. on every track change —
        // piggyback on that to also reset the audio-reactive envelopes so
        // the new track isn't judged against the previous one's loudness.
        vibe.reset_audio_envelopes();
    }
}

async fn send(ctx: &AppContext, message: AudioMessage) -> Result<(), AppError> {
    ctx.audio
        .tx
        .send(message)
        .await
        .map_err(|_| AppError::Unknown("audio system not initialized".to_string()))
}

fn equalizer_dto(eq: &EffectHandle) -> EqualizerDto {
    let bands = EQ_FREQUENCIES
        .iter()
        .enumerate()
        .take(eq.param_count())
        .map(|(i, &frequency)| BandDto {
            frequency,
            gain_db: eq.get_param(i),
            index: i as u32,
        })
        .collect();
    EqualizerDto {
        enabled: eq.is_enabled(),
        bands,
    }
}

pub fn get_equalizer(ctx: &AppContext) -> Result<EqualizerDto, AppError> {
    let guard = ctx.audio.effect_handles.read();
    let eq = guard
        .get("eq")
        .ok_or_else(|| AppError::NotFound("equalizer".to_string()))?;
    Ok(equalizer_dto(eq))
}

pub fn set_equalizer_enabled(ctx: &AppContext, enabled: bool) -> Result<EqualizerDto, AppError> {
    let guard = ctx.audio.effect_handles.read();
    let eq = guard
        .get("eq")
        .ok_or_else(|| AppError::NotFound("equalizer".to_string()))?;
    eq.set_enabled(enabled);
    SETTINGS_CHANGED.notify_one();
    Ok(equalizer_dto(eq))
}

pub fn set_equalizer_band(
    ctx: &AppContext,
    index: u32,
    gain_db: f32,
) -> Result<EqualizerDto, AppError> {
    let guard = ctx.audio.effect_handles.read();
    let eq = guard
        .get("eq")
        .ok_or_else(|| AppError::NotFound("equalizer".to_string()))?;
    if index as usize >= eq.param_count() {
        return Err(AppError::invalid_input("Некорректная полоса эквалайзера"));
    }
    eq.set_param(index as usize, gain_db);
    SETTINGS_CHANGED.notify_one();
    Ok(equalizer_dto(eq))
}

/// Resets every equalizer band to its factory default in one call.
pub fn reset_equalizer(ctx: &AppContext) -> Result<EqualizerDto, AppError> {
    let guard = ctx.audio.effect_handles.read();
    let eq = guard
        .get("eq")
        .ok_or_else(|| AppError::NotFound("equalizer".to_string()))?;
    let info = eq.params.info();
    for (i, p) in info.iter().enumerate() {
        eq.set_param(i, p.default);
    }
    SETTINGS_CHANGED.notify_one();
    Ok(equalizer_dto(eq))
}

fn effect_is_hidden(id: &str) -> bool {
    matches!(id, "eq" | "monitor" | "fade")
}

fn effect_dto(id: &str, handle: &EffectHandle) -> AudioEffectDto {
    let mut params = Vec::new();
    let info = handle.params.info();
    for (i, p) in info.iter().enumerate() {
        params.push(EffectParamDto {
            name: p.name.to_string(),
            value: handle.get_param(i),
            default_value: p.default,
            min: p.min,
            max: p.max,
            step: p.step,
            unit: p.unit.to_string(),
            index: i as u32,
        });
    }
    AudioEffectDto {
        id: id.to_string(),
        name: handle.name.clone(),
        enabled: handle.is_enabled(),
        params,
    }
}

pub fn get_audio_effects(ctx: &AppContext) -> Vec<AudioEffectDto> {
    let guard = ctx.audio.effect_handles.read();
    let mut effects: Vec<AudioEffectDto> = guard
        .iter()
        .filter(|(id, _)| !effect_is_hidden(id))
        .map(|(id, handle)| effect_dto(id, handle))
        .collect();
    effects.sort_by(|a, b| a.name.cmp(&b.name));
    effects
}

fn mutate_effect(
    ctx: &AppContext,
    id: &str,
    mutate: impl FnOnce(&EffectHandle) -> Result<(), AppError>,
) -> Result<AudioEffectDto, AppError> {
    let guard = ctx.audio.effect_handles.read();
    let handle = guard
        .get(id)
        .ok_or_else(|| AppError::NotFound(format!("Effect {id}")))?;
    mutate(handle)?;
    SETTINGS_CHANGED.notify_one();
    Ok(effect_dto(id, handle))
}

pub fn set_effect_enabled(
    ctx: &AppContext,
    id: String,
    enabled: bool,
) -> Result<AudioEffectDto, AppError> {
    mutate_effect(ctx, &id, |h| {
        h.set_enabled(enabled);
        Ok(())
    })
}

pub fn set_effect_param(
    ctx: &AppContext,
    id: String,
    index: u32,
    value: f32,
) -> Result<AudioEffectDto, AppError> {
    mutate_effect(ctx, &id, |h| {
        if index as usize >= h.param_count() {
            return Err(AppError::invalid_input("Некорректный параметр эффекта"));
        }
        h.set_param(index as usize, value);
        Ok(())
    })
}

pub fn reset_effect(ctx: &AppContext, id: String) -> Result<AudioEffectDto, AppError> {
    mutate_effect(ctx, &id, |h| {
        let info = h.params.info();
        for (i, p) in info.iter().enumerate() {
            h.set_param(i, p.default);
        }
        Ok(())
    })
}

fn extract_display_name(raw: &str) -> String {
    if let Some(pos) = raw.find(" (")
        && let Some(stripped) = raw[pos + 2..].strip_suffix(')')
    {
        return stripped.to_string();
    }
    raw.to_string()
}

/// Linux deliberately exposes no per-app device list: routing belongs to the
/// sound server (pavucontrol, GNOME/KDE settings). Enumerating ALSA PCMs here
/// invited picks of raw hardware devices, which grab the card exclusively and
/// wedge audio for the whole desktop. Playback always follows the server
/// default.
#[cfg(target_os = "linux")]
pub fn audio_devices(_ctx: &AppContext) -> Vec<AudioDeviceDto> {
    Vec::new()
}

#[cfg(not(target_os = "linux"))]
pub fn audio_devices(_ctx: &AppContext) -> Vec<AudioDeviceDto> {
    #[cfg(target_os = "windows")]
    let raw_names: Vec<String> = crate::audio::util::get_windows_full_device_names();

    #[cfg(not(target_os = "windows"))]
    let raw_names: Vec<String> = {
        use rodio::DeviceTrait;
        use rodio::cpal::traits::HostTrait;
        let host = rodio::cpal::default_host();
        host.output_devices()
            .map(|devs| {
                devs.filter_map(|d| d.description().ok().map(|desc| desc.name().to_string()))
                    .collect()
            })
            .unwrap_or_default()
    };

    let mut display_names: Vec<String> =
        raw_names.iter().map(|n| extract_display_name(n)).collect();
    display_names.sort();

    let mut counts: HashMap<String, usize> = HashMap::default();
    for name in &display_names {
        *counts.entry(name.clone()).or_insert(0) += 1;
    }
    let mut seen: HashMap<String, usize> = HashMap::default();
    let mut result = Vec::with_capacity(display_names.len());
    for name in display_names {
        let total = counts.get(&name).copied().unwrap_or(1);
        let idx = seen.entry(name.clone()).or_insert(0);
        *idx += 1;
        let selector = if total > 1 {
            format!("{} ({})", name, idx)
        } else {
            name
        };
        result.push(AudioDeviceDto {
            id: selector.clone(),
            name: selector,
        });
    }
    result
}

pub async fn set_audio_device(ctx: &AppContext, device_id: Option<String>) -> Result<(), AppError> {
    send(ctx, AudioMessage::SetAudioDevice(device_id)).await
}
