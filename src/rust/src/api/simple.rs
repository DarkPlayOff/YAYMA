use crate::api::models::{
    AppError, EntitySpoofDto, InitialSettingsDto, PlaybackProgressDto, PlaybackState, SpoofInfoDto,
    TrackArtistDto, UserAccountDto,
};
use crate::app::AppContext;
use crate::app::settings::parse_setting;
use crate::frb_generated::StreamSink;
#[cfg(not(target_os = "linux"))]
use std::collections::HashMap;

/// Background shader names accepted by [`set_vibe_style`]. Each maps to
/// `assets/shaders/vibe_<name>.frag` on the Dart side.
const VIBE_STYLES: [&str; 3] = ["aurora", "wave", "snow"];

const SAVE_ERR: &str = "failed to save settings";

#[derive(Debug, Clone)]
// `PlaybackState` is large, but events are sent one at a time through a channel
// and consumed immediately; boxing would add an allocation per progress tick.
#[expect(
    clippy::large_enum_variant,
    reason = "events cross a channel one at a time; boxing adds per-event allocation"
)]
pub enum AppEvent {
    PlaybackStateChanged(PlaybackState),
    PlaybackProgress(PlaybackProgressDto),
    VibeTick([f32; 26]),
    AccountUpdated(UserAccountDto),
    Notification(String, String), // Title, Message
    Error(String),
    TrackDownloadStarted(String),
    TrackDownloadFinished(String),
    TrackDownloadFailed(String, String),
}

pub fn init_app_infrastructure(base_path: Option<String>) {
    crate::app::initialize_infrastructure(base_path)
}

pub fn get_app_version() -> String {
    env!("PUBSPEC_VERSION").to_string()
}

pub fn app_event_stream(ctx: &AppContext, sink: StreamSink<AppEvent>) {
    let _ = ctx.system.event_sink.set(sink);
}

pub async fn get_cached_image_path(ctx: &AppContext, url: String) -> Option<String> {
    if let Some(path) = ctx.core.track_cache.get_cover(&url).await {
        return Some(path.to_string_lossy().into_owned());
    }
    let cache = &ctx.core.http_cache;
    cache
        .get_file(&url)
        .await
        .ok()
        .map(|p| p.to_string_lossy().into_owned())
}

pub async fn get_cache_size(ctx: &AppContext) -> i64 {
    let cache = &ctx.core.http_cache;
    cache.get_size().await.unwrap_or(0)
}

pub async fn clear_cache(ctx: &AppContext) {
    let cache = &ctx.core.http_cache;
    let _ = cache.clear().await;
}

pub async fn get_track_cache_size(ctx: &AppContext) -> i64 {
    ctx.core.track_cache.get_size().await.unwrap_or(0)
}

pub async fn clear_track_cache(ctx: &AppContext) {
    let _ = ctx.core.track_cache.clear().await;
}

pub async fn get_initial_settings() -> InitialSettingsDto {
    let Ok(database) = crate::app::get_database().await else {
        return InitialSettingsDto::default();
    };
    let mut db = database.lock().await;
    let settings = db.load_all_settings().await.unwrap_or_default();
    InitialSettingsDto {
        custom_titlebar: parse_setting(&settings, "custom_titlebar").unwrap_or(true),
        auto_hide_navbar: parse_setting(&settings, "auto_hide_navbar").unwrap_or(false),
        close_to_tray: parse_setting(&settings, "close_to_tray").unwrap_or(true),
        vibe_animation_enabled: parse_setting(&settings, "vibe_animation_enabled").unwrap_or(true),
        vibe_render_scale: parse_setting::<f64>(&settings, "vibe_render_scale")
            .unwrap_or(0.50)
            .clamp(0.25, 0.75),
        vibe_style: parse_setting::<String>(&settings, "vibe_style")
            .filter(|s| VIBE_STYLES.contains(&s.as_str()))
            .unwrap_or_else(|| "aurora".to_string()),
        crossfade_enabled: parse_setting::<bool>(&settings, "crossfade_enabled").unwrap_or(true),
        ai_content_reduction: parse_setting::<bool>(&settings, "ai_content_reduction")
            .unwrap_or(false),
        room_server: parse_setting::<String>(&settings, "room_server").unwrap_or_default(),
        fck_enabled: parse_setting::<bool>(&settings, "fck_enabled").unwrap_or(true),
        fck_lite_mode: parse_setting::<bool>(&settings, "fck_lite_mode").unwrap_or(false),
    }
}

pub fn is_discord_rpc_enabled(ctx: &AppContext) -> bool {
    ctx.audio.signals.discord_rpc.get()
}

pub async fn set_discord_rpc_enabled(ctx: &AppContext, enabled: bool) {
    ctx.audio.signals.discord_rpc.set(enabled);
    let mut db = ctx.core.db.lock().await;
    if let Err(e) = db.save_setting("discord_rpc", &enabled).await {
        tracing::error!(key = "discord_rpc", error = ?e, "save_setting_failed");
    }
}

pub async fn is_custom_titlebar_enabled(ctx: &AppContext) -> bool {
    let mut db = ctx.core.db.lock().await;
    db.load_setting("custom_titlebar")
        .await
        .unwrap_or(Some(true))
        .unwrap_or(true)
}

pub async fn set_custom_titlebar_enabled(ctx: &AppContext, enabled: bool) {
    let mut db = ctx.core.db.lock().await;
    if let Err(e) = db.save_setting("custom_titlebar", &enabled).await {
        tracing::error!(key = "custom_titlebar", error = ?e, "save_setting_failed");
    }
}

pub async fn set_auto_hide_navbar_enabled(ctx: &AppContext, enabled: bool) {
    let mut db = ctx.core.db.lock().await;
    if let Err(e) = db.save_setting("auto_hide_navbar", &enabled).await {
        tracing::error!(key = "auto_hide_navbar", error = ?e, "save_setting_failed");
    }
}

pub async fn set_close_to_tray_enabled(ctx: &AppContext, enabled: bool) {
    let mut db = ctx.core.db.lock().await;
    if let Err(e) = db.save_setting("close_to_tray", &enabled).await {
        tracing::error!(key = "close_to_tray", error = ?e, "save_setting_failed");
    }
}

#[cfg(not(target_os = "linux"))]
fn extract_display_name(raw: &str) -> String {
    if let Some(pos) = raw.find(" (") {
        let inner = &raw[pos + 2..];
        if let Some(stripped) = inner.strip_suffix(')') {
            return stripped.to_string();
        }
    }
    raw.to_string()
}

/// Linux deliberately exposes no per-app device list: routing belongs to the
/// sound server (pavucontrol, GNOME/KDE settings). Enumerating ALSA PCMs here
/// invited picks of raw hardware devices, which grab the card exclusively and
/// wedge audio for the whole desktop. Playback always follows the server
/// default.
#[cfg(target_os = "linux")]
pub fn get_audio_devices(_ctx: &AppContext) -> Vec<String> {
    Vec::new()
}

#[cfg(not(target_os = "linux"))]
pub fn get_audio_devices(_ctx: &AppContext) -> Vec<String> {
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
        if total > 1 {
            result.push(format!("{} ({})", name, idx));
        } else {
            result.push(name);
        }
    }
    result
}

pub async fn set_audio_device(ctx: &AppContext, device_name: String) {
    let device = if device_name.is_empty() {
        None
    } else {
        Some(device_name)
    };
    let tx = ctx.audio.tx.clone();
    let _ = tx
        .send(crate::audio::commands::AudioMessage::SetAudioDevice(device))
        .await;
}

pub async fn is_update_check_enabled(ctx: &AppContext) -> bool {
    let mut db = ctx.core.db.lock().await;
    db.load_setting("update_check")
        .await
        .unwrap_or(Some(true))
        .unwrap_or(true)
}

pub async fn set_update_check_enabled(ctx: &AppContext, enabled: bool) {
    let mut db = ctx.core.db.lock().await;
    if let Err(e) = db.save_setting("update_check", &enabled).await {
        tracing::error!(key = "update_check", error = ?e, "save_setting_failed");
    }
}

pub async fn set_vibe_animation_enabled(ctx: &AppContext, enabled: bool) {
    // Read by the bridge worker: when the shader is disabled, VibeTick
    // computation is skipped entirely rather than just dropped on the Dart side.
    ctx.audio.signals.vibe_enabled.set(enabled);
    // The monitor only feeds the shader, so its band split can idle too.
    ctx.audio.signals.monitor.set_enabled(enabled);
    let _ = ctx
        .core
        .db
        .lock()
        .await
        .save_setting("vibe_animation_enabled", &enabled)
        .await;
}

pub async fn set_vibe_render_scale(ctx: &AppContext, scale: f64) {
    let scale = scale.clamp(0.25, 0.75);
    let _ = ctx
        .core
        .db
        .lock()
        .await
        .save_setting("vibe_render_scale", &scale)
        .await;
}

/// Unknown names are ignored so a bad value can never leave the user without
/// a background shader.
pub async fn set_vibe_style(ctx: &AppContext, style: String) {
    if !VIBE_STYLES.contains(&style.as_str()) {
        return;
    }
    let _ = ctx
        .core
        .db
        .lock()
        .await
        .save_setting("vibe_style", &style)
        .await;
}

/// Enables or disables crossfade (on = fixed-length overlap, off = strict
/// gapless). Applied immediately through the audio signals the controller's
/// monitor reads; persisted for the next launch.
pub async fn set_crossfade(ctx: &AppContext, enabled: bool) {
    let ms = if enabled {
        crate::audio::signals::USER_CROSSFADE_MS
    } else {
        0
    };
    ctx.audio.signals.crossfade_ms.set(ms);
    let mut db = ctx.core.db.lock().await;
    if let Err(e) = db.save_setting("crossfade_enabled", &enabled).await {
        tracing::error!(key = "crossfade_enabled", error = ?e, "save_setting_failed");
    }
}

/// Room server override. Empty resets to the address baked in at build time.
/// Only `ws://` and `wss://` are accepted: a typo like `https://` would fail
/// at connect time with a message that says nothing about the URL.
pub async fn set_room_server(ctx: &AppContext, url: String) -> bool {
    let url = url.trim().to_string();
    if !url.is_empty() && !url.starts_with("ws://") && !url.starts_with("wss://") {
        return false;
    }
    let mut db = ctx.core.db.lock().await;
    if let Err(e) = db.save_setting("room_server", &url).await {
        tracing::error!(key = "room_server", error = ?e, "save_setting_failed");
        return false;
    }
    true
}

/// Enables or disables "Меньше ИИ" (fewer AI-generated tracks in the
/// recommendations): mirrors the value to the account, applies it to the next
/// rotor session, and persists it for the next launch.
pub async fn set_ai_content_reduction(ctx: &AppContext, enabled: bool) {
    ctx.core.api.set_ai_reduction(enabled);
    if let Err(e) = ctx.core.api.set_ai_reduction_remote(enabled).await {
        tracing::warn!(error = ?e, "ai_reduction_sync_failed");
    }
    let mut db = ctx.core.db.lock().await;
    if let Err(e) = db.save_setting("ai_content_reduction", &enabled).await {
        tracing::error!(key = "ai_content_reduction", error = ?e, "save_setting_failed");
    }
}

/// Pulls "Меньше ИИ" from the account so a change made in an official client
/// shows up here too. Falls back to the cached value when offline.
pub async fn sync_ai_content_reduction(ctx: &AppContext) -> bool {
    let cached = {
        let mut db = ctx.core.db.lock().await;
        db.load_setting("ai_content_reduction")
            .await
            .ok()
            .flatten()
            .unwrap_or(false)
    };
    let enabled = match ctx.core.api.get_ai_reduction_remote().await {
        Ok(enabled) => enabled,
        Err(e) => {
            tracing::warn!(error = ?e, "ai_reduction_fetch_failed");
            return cached;
        }
    };
    ctx.core.api.set_ai_reduction(enabled);
    if enabled != cached {
        let mut db = ctx.core.db.lock().await;
        if let Err(e) = db.save_setting("ai_content_reduction", &enabled).await {
            tracing::error!(key = "ai_content_reduction", error = ?e, "save_setting_failed");
        }
    }
    enabled
}

/// FckCensor master toggle: automatic substitutions on/off. Persisted for
/// the next launch.
pub async fn set_fck_enabled(ctx: &AppContext, enabled: bool) -> Result<(), AppError> {
    crate::spoof::set_enabled(enabled);
    if !crate::spoof::persist_flags(ctx).await {
        return Err(AppError::Unknown(SAVE_ERR.to_string()));
    }
    Ok(())
}

/// FckCensor lite mode: only audio replacements apply; metadata patches
/// (titles, covers, artists, volumes) are skipped.
pub async fn set_fck_lite_mode(ctx: &AppContext, enabled: bool) -> Result<(), AppError> {
    crate::spoof::set_lite(enabled);
    if !crate::spoof::persist_flags(ctx).await {
        return Err(AppError::Unknown(SAVE_ERR.to_string()));
    }
    Ok(())
}

pub fn get_spoof_info() -> SpoofInfoDto {
    let (tracks, albums, audios) = crate::spoof::remote_stats();
    SpoofInfoDto {
        remote_tracks: tracks as u32,
        remote_albums: albums as u32,
        remote_audios: audios as u32,
    }
}

/// Fetches the latest automatic-substitution list from FckCensorData.
/// Returns false when the fetch/parse failed (previous list stays).
pub async fn refresh_fck_remote_list(ctx: &AppContext) -> bool {
    crate::spoof::refresh_remote_list(ctx).await
}

/// The manual spoof stored for an entity (local layer only), plus flags
/// describing the remote automatic layer for the same entity.
pub fn get_entity_spoof(kind: String, id: String) -> EntitySpoofDto {
    let local = crate::spoof::local_spoof(&kind, &id);
    EntitySpoofDto {
        kind: kind.clone(),
        id: id.clone(),
        title: local.as_ref().and_then(|l| l.title.clone()),
        artists: local.as_ref().and_then(|l| {
            l.artists.as_ref().map(|artists| {
                artists
                    .iter()
                    .map(|a| TrackArtistDto {
                        id: a.id.clone(),
                        name: a.name.clone(),
                    })
                    .collect()
            })
        }),
        cover_url: local.as_ref().and_then(|l| l.cover_url.clone()),
        audio_url: local.as_ref().and_then(|l| l.audio_url.clone()),
        audio_path: local.as_ref().and_then(|l| l.audio_path.clone()),
        has_local: local.is_some(),
        has_auto: crate::spoof::has_auto(&kind, &id),
        auto_disabled: crate::spoof::is_disabled(&kind, &id),
    }
}

/// Stores a manual spoof. When `audio_file_path` names a picked file it is
/// copied into the app-owned spoof storage; an empty string removes the
/// previously stored file. Other tracks' files are untouched.
pub async fn set_entity_spoof(
    ctx: &AppContext,
    spoof: EntitySpoofDto,
    audio_file_path: Option<String>,
) -> Result<(), AppError> {
    let kind = spoof.kind.clone();
    let id = crate::spoof::base_id(&spoof.id);
    let mut local = crate::spoof::local_spoof(&kind, &id).unwrap_or_default();

    if let Some(title) = spoof.title.clone().filter(|t| !t.trim().is_empty()) {
        local.title = Some(title.trim().to_string());
    }
    if let Some(artists) = &spoof.artists {
        local.artists = Some(
            artists
                .iter()
                .map(|a| crate::spoof::LocalArtist {
                    id: a.id.clone(),
                    name: a.name.trim().to_string(),
                })
                .filter(|a| !a.name.is_empty())
                .collect(),
        );
    }
    if let Some(cover) = spoof.cover_url.clone().filter(|c| !c.trim().is_empty()) {
        local.cover_url = Some(cover.trim().to_string());
    }
    if let Some(url) = spoof.audio_url.clone().filter(|u| !u.trim().is_empty()) {
        local.audio_url = Some(url.trim().to_string());
    }

    if let Some(path) = &audio_file_path {
        if path.is_empty() {
            // Explicit clear of the picked file.
            if let Some(old) = local.audio_path.take() {
                let _ = tokio::fs::remove_file(old).await;
            }
            local.duration_ms = None;
        } else {
            let src = std::path::PathBuf::from(path);
            let data_dir = crate::app::get_data_dir()
                .ok_or_else(|| AppError::Unknown("data dir unavailable".to_string()))?;
            let dir = data_dir.join("spoof_audio");
            tokio::fs::create_dir_all(&dir)
                .await
                .map_err(|e| AppError::Unknown(e.to_string()))?;
            let raw_ext = src
                .extension()
                .and_then(|e| e.to_str())
                .unwrap_or("mp3")
                .to_ascii_lowercase();
            let ext = crate::storage::cache::safe_filename_component(&raw_ext, "mp3");
            // Unique destination name: copying straight over the live path
            // would truncate the file the player may currently be reading
            // (and a failed copy would destroy the previous replacement).
            let safe_id = crate::storage::cache::safe_filename_component(&id, "invalid");
            let stamp = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0);
            let dest = dir.join(format!("track_{safe_id}_{stamp}.{ext}"));
            if let Err(e) = tokio::fs::copy(&src, &dest).await {
                let _ = tokio::fs::remove_file(&dest).await;
                return Err(AppError::Unknown(e.to_string()));
            }
            if let Some(old) = &local.audio_path {
                // Best effort: on Windows this fails while the old file is
                // still playing; the orphan is harmless and the next
                // replace/clear will try again.
                let _ = tokio::fs::remove_file(old).await;
            }
            local.audio_path = Some(dest.to_string_lossy().into_owned());
            // The replacement file's real length replaces the catalog
            // duration everywhere (lists show it; the player also adopts
            // the decoder's total once the stream starts).
            let probe_path = dest.clone();
            local.duration_ms = tokio::task::spawn_blocking(move || {
                crate::spoof::probe_audio_duration_ms(&probe_path)
            })
            .await
            .ok()
            .flatten();
        }
    }

    crate::spoof::upsert_local(&kind, &id, local);
    if !crate::spoof::persist_local(ctx).await {
        return Err(AppError::Unknown(SAVE_ERR.to_string()));
    }
    Ok(())
}

/// Removes the manual spoof (and its managed audio file, if any). The
/// remote automatic layer and the per-entity opt-out are not touched.
pub async fn clear_entity_spoof(
    ctx: &AppContext,
    kind: String,
    id: String,
) -> Result<(), AppError> {
    if let Some(removed) = crate::spoof::remove_local(&kind, &id)
        && let Some(path) = removed.audio_path
    {
        let _ = tokio::fs::remove_file(path).await;
    }
    if !crate::spoof::persist_local(ctx).await {
        return Err(AppError::Unknown(SAVE_ERR.to_string()));
    }
    Ok(())
}

/// Opts an entity out of (or back into) the remote automatic layer. Manual
/// spoofs keep applying either way.
pub async fn set_spoof_auto_disabled(
    ctx: &AppContext,
    kind: String,
    id: String,
    disabled: bool,
) -> Result<(), AppError> {
    crate::spoof::set_disabled(&kind, &id, disabled);
    if !crate::spoof::persist_local(ctx).await {
        return Err(AppError::Unknown(SAVE_ERR.to_string()));
    }
    Ok(())
}

/// Forwards a Dart-side log message into the Rust tracing pipeline, so UI
/// errors land in the same rotated file log. Levels: 0=debug, 1=info,
/// 2=warn, 3=error; unknown levels fall back to info.
pub async fn log_from_dart(level: u8, message: String) {
    match level {
        0 => tracing::debug!(source = "dart", "{message}"),
        1 => tracing::info!(source = "dart", "{message}"),
        2 => tracing::warn!(source = "dart", "{message}"),
        3 => tracing::error!(source = "dart", "{message}"),
        _ => tracing::info!(source = "dart", "{message}"),
    }
}
