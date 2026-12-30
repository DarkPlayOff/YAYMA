//! Bridge methods for persisted settings, FckCensor spoofs and cache
//! maintenance. All logic lives in `crate::settings`, `crate::spoof::manual`
//! and the cache services.

use crate::app::AppContext;
use crate::error::AppError;
use crate::model::{EntitySpoofDto, InitialSettingsDto, SpoofInfoDto, SpoofKind, VibeStyle};

/// Loads all persisted user-facing settings needed for the first frame.
pub async fn get_initial_settings() -> InitialSettingsDto {
    crate::settings::load_initial_settings().await
}

/// Number of tracks/albums/replacement audios in the cached automatic
/// FckCensor list.
pub fn spoof_info() -> SpoofInfoDto {
    crate::spoof::manual::spoof_info()
}

impl AppContext {
    /// Whether Discord Rich Presence is enabled.
    #[flutter_rust_bridge::frb(sync, getter)]
    pub fn discord_rpc_enabled(&self) -> bool {
        crate::settings::discord_rpc_enabled(self)
    }

    /// Enables or disables Discord Rich Presence and persists the choice.
    pub async fn set_discord_rpc_enabled(&self, enabled: bool) -> Result<(), AppError> {
        crate::settings::set_discord_rpc_enabled(self, enabled).await
    }

    /// Whether the custom in-app title bar is enabled (default true).
    pub async fn custom_titlebar_enabled(&self) -> Result<bool, AppError> {
        crate::settings::custom_titlebar_enabled(self).await
    }

    /// Enables or disables the custom title bar (takes effect on restart).
    pub async fn set_custom_titlebar_enabled(&self, enabled: bool) -> Result<(), AppError> {
        crate::settings::set_custom_titlebar_enabled(self, enabled).await
    }

    /// Enables or disables auto-hiding the navigation bar.
    pub async fn set_auto_hide_navbar_enabled(&self, enabled: bool) -> Result<(), AppError> {
        crate::settings::set_auto_hide_navbar_enabled(self, enabled).await
    }

    /// Enables or disables hiding to the tray on window close.
    pub async fn set_close_to_tray_enabled(&self, enabled: bool) -> Result<(), AppError> {
        crate::settings::set_close_to_tray_enabled(self, enabled).await
    }

    /// Whether update checks are enabled (default true).
    pub async fn update_check_enabled(&self) -> Result<bool, AppError> {
        crate::settings::update_check_enabled(self).await
    }

    /// Enables or disables update checks.
    pub async fn set_update_check_enabled(&self, enabled: bool) -> Result<(), AppError> {
        crate::settings::set_update_check_enabled(self, enabled).await
    }

    /// Enables or disables the vibe background shader.
    pub async fn set_vibe_animation_enabled(&self, enabled: bool) -> Result<(), AppError> {
        crate::settings::set_vibe_animation_enabled(self, enabled).await
    }

    /// Sets the vibe render scale (clamped to 0.25..=0.75) and persists it.
    pub async fn set_vibe_render_scale(&self, scale: f64) -> Result<(), AppError> {
        crate::settings::set_vibe_render_scale(self, scale).await
    }

    /// Sets the wave shader blob size (clamped to 0.5..=2.0) and persists it.
    pub async fn set_vibe_wave_scale(&self, scale: f64) -> Result<(), AppError> {
        crate::settings::set_vibe_wave_scale(self, scale).await
    }

    /// Selects the vibe background shader style and persists it.
    pub async fn set_vibe_style(&self, style: VibeStyle) -> Result<(), AppError> {
        crate::settings::set_vibe_style(self, style).await
    }

    /// Enables or disables crossfade (off = strict gapless) and persists it.
    pub async fn set_crossfade(&self, enabled: bool) -> Result<(), AppError> {
        crate::settings::set_crossfade(self, enabled).await
    }

    /// Sets the room server override (`""` resets to the build default).
    /// Only `ws://`/`wss://` URLs with a path are accepted; validation errors
    /// are returned as `AppError::InvalidInput` with a user-facing message.
    pub async fn set_room_server(&self, url: String) -> Result<(), AppError> {
        crate::settings::set_room_server(self, url).await
    }

    /// Enables or disables "Меньше ИИ" both locally and on the account.
    pub async fn set_ai_content_reduction(&self, enabled: bool) -> Result<(), AppError> {
        crate::settings::set_ai_content_reduction(self, enabled).await
    }

    /// Pulls "Меньше ИИ" from the account, falling back to the cached value
    /// when offline.
    pub async fn sync_ai_content_reduction(&self) -> Result<bool, AppError> {
        crate::settings::sync_ai_content_reduction(self).await
    }

    /// Master toggle for automatic FckCensor substitutions.
    pub async fn set_spoof_enabled(&self, enabled: bool) -> Result<(), AppError> {
        crate::spoof::manual::set_enabled(self, enabled).await
    }

    /// Lite mode: only audio replacements apply, metadata patches don't.
    pub async fn set_spoof_lite_mode(&self, enabled: bool) -> Result<(), AppError> {
        crate::spoof::manual::set_lite(self, enabled).await
    }

    /// Fetches the latest automatic substitution list from FckCensorData.
    pub async fn refresh_spoof_remote_list(&self) -> Result<(), AppError> {
        crate::spoof::manual::refresh_remote_list(self).await
    }

    /// The manual spoof stored for an entity, plus remote-layer flags.
    pub fn entity_spoof(&self, kind: SpoofKind, id: String) -> EntitySpoofDto {
        crate::spoof::manual::get_entity_spoof(kind, id)
    }

    /// Stores a manual spoof. When `audio_file_path` names a picked file it
    /// is copied into the app-owned spoof storage; an empty string removes
    /// the previously stored file.
    pub async fn set_entity_spoof(
        &self,
        spoof: EntitySpoofDto,
        audio_file_path: Option<String>,
    ) -> Result<(), AppError> {
        crate::spoof::manual::set_entity_spoof(self, spoof, audio_file_path).await
    }

    /// Removes the manual spoof and its managed audio file, if any.
    pub async fn clear_entity_spoof(&self, kind: SpoofKind, id: String) -> Result<(), AppError> {
        crate::spoof::manual::clear_entity_spoof(self, kind, id).await
    }

    /// Opts an entity out of (or back into) the remote automatic layer.
    pub async fn set_spoof_auto_disabled(
        &self,
        kind: SpoofKind,
        id: String,
        disabled: bool,
    ) -> Result<(), AppError> {
        crate::spoof::manual::set_spoof_auto_disabled(self, kind, id, disabled).await
    }
}
