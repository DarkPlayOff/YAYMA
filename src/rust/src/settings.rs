//! Persisted application settings: defaults, loading, validation and
//! save-through setters. The bridge methods in `api/settings` only forward
//! here.

use crate::app::AppContext;
use crate::app::settings::parse_setting;
use crate::error::AppError;
use crate::model::settings::{
    DEFAULT_VIBE_RENDER_SCALE, DEFAULT_VIBE_WAVE_SCALE, MAX_VIBE_RENDER_SCALE,
    MAX_VIBE_WAVE_SCALE, MIN_VIBE_RENDER_SCALE, MIN_VIBE_WAVE_SCALE,
    default_initial_settings,
};
use crate::model::{InitialSettingsDto, VibeStyle};
use std::collections::HashMap;

async fn save_setting(
    ctx: &AppContext,
    key: &str,
    value: &impl serde::Serialize,
) -> Result<(), AppError> {
    if let Err(e) = ctx.core.db.lock().await.save_setting(key, value).await {
        tracing::error!(key, error = ?e, "save_setting_failed");
        return Err(e);
    }
    Ok(())
}

async fn load_setting<T: serde::de::DeserializeOwned>(
    ctx: &AppContext,
    key: &str,
) -> Result<Option<T>, AppError> {
    ctx.core.db.lock().await.load_setting(key).await
}

fn from_map(settings: &HashMap<String, String>) -> InitialSettingsDto {
    let defaults = default_initial_settings();
    InitialSettingsDto {
        custom_titlebar: parse_setting(settings, "custom_titlebar")
            .unwrap_or(defaults.custom_titlebar),
        auto_hide_navbar: parse_setting(settings, "auto_hide_navbar")
            .unwrap_or(defaults.auto_hide_navbar),
        close_to_tray: parse_setting(settings, "close_to_tray").unwrap_or(defaults.close_to_tray),
        vibe_animation_enabled: parse_setting(settings, "vibe_animation_enabled")
            .unwrap_or(defaults.vibe_animation_enabled),
        vibe_render_scale: parse_setting::<f64>(settings, "vibe_render_scale")
            .unwrap_or(DEFAULT_VIBE_RENDER_SCALE)
            .clamp(MIN_VIBE_RENDER_SCALE, MAX_VIBE_RENDER_SCALE),
        vibe_style: parse_setting::<String>(settings, "vibe_style")
            .and_then(|s| VibeStyle::parse(&s))
            .unwrap_or(defaults.vibe_style),
        vibe_wave_scale: parse_setting::<f64>(settings, "vibe_wave_scale")
            .unwrap_or(DEFAULT_VIBE_WAVE_SCALE)
            .clamp(MIN_VIBE_WAVE_SCALE, MAX_VIBE_WAVE_SCALE),
        crossfade_enabled: parse_setting(settings, "crossfade_enabled")
            .unwrap_or(defaults.crossfade_enabled),
        ai_content_reduction: parse_setting(settings, "ai_content_reduction")
            .unwrap_or(defaults.ai_content_reduction),
        room_server: parse_setting(settings, "room_server").unwrap_or(defaults.room_server),
        room_server_default: crate::rooms::default_room_server(),
        // Persisted keys keep their historical `fck_*` names for compatibility.
        spoof_enabled: parse_setting(settings, "fck_enabled").unwrap_or(defaults.spoof_enabled),
        spoof_lite_mode: parse_setting(settings, "fck_lite_mode")
            .unwrap_or(defaults.spoof_lite_mode),
    }
}

/// Loads every startup setting; falls back to defaults when the database is
/// not available yet.
pub async fn load_initial_settings() -> InitialSettingsDto {
    let Ok(database) = crate::app::get_database().await else {
        return default_initial_settings();
    };
    let mut db = database.lock().await;
    let settings = db.load_all_settings().await.unwrap_or_default();
    from_map(&settings)
}

pub fn discord_rpc_enabled(ctx: &AppContext) -> bool {
    ctx.audio.signals.discord_rpc.get()
}

pub async fn set_discord_rpc_enabled(ctx: &AppContext, enabled: bool) -> Result<(), AppError> {
    ctx.audio.signals.discord_rpc.set(enabled);
    save_setting(ctx, "discord_rpc", &enabled).await
}

pub async fn custom_titlebar_enabled(ctx: &AppContext) -> Result<bool, AppError> {
    Ok(load_setting(ctx, "custom_titlebar").await?.unwrap_or(true))
}

pub async fn set_custom_titlebar_enabled(ctx: &AppContext, enabled: bool) -> Result<(), AppError> {
    save_setting(ctx, "custom_titlebar", &enabled).await
}

pub async fn set_auto_hide_navbar_enabled(ctx: &AppContext, enabled: bool) -> Result<(), AppError> {
    save_setting(ctx, "auto_hide_navbar", &enabled).await
}

pub async fn set_close_to_tray_enabled(ctx: &AppContext, enabled: bool) -> Result<(), AppError> {
    save_setting(ctx, "close_to_tray", &enabled).await
}

pub async fn update_check_enabled(ctx: &AppContext) -> Result<bool, AppError> {
    Ok(load_setting(ctx, "update_check").await?.unwrap_or(true))
}

pub async fn set_update_check_enabled(ctx: &AppContext, enabled: bool) -> Result<(), AppError> {
    save_setting(ctx, "update_check", &enabled).await
}

pub async fn set_vibe_animation_enabled(ctx: &AppContext, enabled: bool) -> Result<(), AppError> {
    // Read by the bridge worker: when the shader is disabled, VibeTick
    // computation is skipped entirely rather than just dropped on Dart.
    ctx.audio.signals.vibe_enabled.set(enabled);
    // The monitor only feeds the shader, so its band split can idle too.
    ctx.audio.signals.monitor.set_enabled(enabled);
    save_setting(ctx, "vibe_animation_enabled", &enabled).await
}

pub async fn set_vibe_render_scale(ctx: &AppContext, scale: f64) -> Result<(), AppError> {
    let scale = scale.clamp(MIN_VIBE_RENDER_SCALE, MAX_VIBE_RENDER_SCALE);
    save_setting(ctx, "vibe_render_scale", &scale).await
}

pub async fn set_vibe_wave_scale(ctx: &AppContext, scale: f64) -> Result<(), AppError> {
    let scale = scale.clamp(MIN_VIBE_WAVE_SCALE, MAX_VIBE_WAVE_SCALE);
    save_setting(ctx, "vibe_wave_scale", &scale).await
}

pub async fn set_vibe_style(ctx: &AppContext, style: VibeStyle) -> Result<(), AppError> {
    save_setting(ctx, "vibe_style", &style.as_str()).await
}

/// Enables or disables crossfade (on = fixed-length overlap, off = strict
/// gapless). Applied immediately through the audio signals the controller's
/// monitor reads; persisted for the next launch.
pub async fn set_crossfade(ctx: &AppContext, enabled: bool) -> Result<(), AppError> {
    let ms = if enabled {
        crate::audio::signals::USER_CROSSFADE_MS
    } else {
        0
    };
    ctx.audio.signals.crossfade_ms.set(ms);
    save_setting(ctx, "crossfade_enabled", &enabled).await
}

/// Validates and stores the room server override. Empty resets to the build
/// default. Only `ws://` and `wss://` URLs with an explicit path are
/// accepted, so a typo fails with a precise validation message instead of a
/// connect-time error.
pub async fn set_room_server(ctx: &AppContext, url: String) -> Result<(), AppError> {
    let url = url.trim().to_string();
    if !url.is_empty() {
        if !url.starts_with("ws://") && !url.starts_with("wss://") {
            return Err(AppError::invalid_input(
                "Адрес должен начинаться с ws:// или wss://",
            ));
        }
        let parsed = reqwest::Url::parse(&url)
            .map_err(|_| AppError::invalid_input("Некорректный адрес сервера комнат"))?;
        if parsed.path().is_empty() || parsed.path() == "/" {
            return Err(AppError::invalid_input(
                "Укажите полный адрес с путём, например wss://host/ws",
            ));
        }
    }
    save_setting(ctx, "room_server", &url).await
}

/// Enables or disables "Меньше ИИ" (fewer AI-generated tracks in the
/// recommendations): mirrors the value to the account, applies it to the next
/// rotor session, and persists it for the next launch.
pub async fn set_ai_content_reduction(ctx: &AppContext, enabled: bool) -> Result<(), AppError> {
    ctx.core.api.set_ai_reduction(enabled);
    if let Err(e) = ctx.core.api.set_ai_reduction_remote(enabled).await {
        tracing::warn!(error = ?e, "ai_reduction_sync_failed");
    }
    save_setting(ctx, "ai_content_reduction", &enabled).await
}

/// Pulls "Меньше ИИ" from the account so a change made in an official client
/// shows up here too. Falls back to the cached value when offline.
pub async fn sync_ai_content_reduction(ctx: &AppContext) -> Result<bool, AppError> {
    let cached = load_setting::<bool>(ctx, "ai_content_reduction")
        .await
        .ok()
        .flatten()
        .unwrap_or(false);
    let enabled = match ctx.core.api.get_ai_reduction_remote().await {
        Ok(enabled) => enabled,
        Err(e) => {
            tracing::warn!(error = ?e, "ai_reduction_fetch_failed");
            return Ok(cached);
        }
    };
    ctx.core.api.set_ai_reduction(enabled);
    if enabled != cached {
        save_setting(ctx, "ai_content_reduction", &enabled).await?;
    }
    Ok(enabled)
}
