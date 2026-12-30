//! Persisted application settings snapshot loaded at startup.

use serde::{Deserialize, Serialize};

use super::audio::VibeStyle;

/// Vibe render scale bounds; shared by load-time clamping and the setter.
pub(crate) const MIN_VIBE_RENDER_SCALE: f64 = 0.25;
pub(crate) const MAX_VIBE_RENDER_SCALE: f64 = 0.75;
pub(crate) const DEFAULT_VIBE_RENDER_SCALE: f64 = 0.50;

/// Wave shader blob size bounds, as a multiplier of the default size.
pub(crate) const MIN_VIBE_WAVE_SCALE: f64 = 0.5;
pub(crate) const MAX_VIBE_WAVE_SCALE: f64 = 2.0;
pub(crate) const DEFAULT_VIBE_WAVE_SCALE: f64 = 1.0;

/// Default room server baked into the build. `--dart-define=YAYMA_ROOM_SERVER`
/// still overrides it once at startup through `configure_room_server_default`.
pub(crate) const DEFAULT_ROOM_SERVER: &str =
    "wss://0w1su7sko6zg-production-ccsu2i8g.europe-west1.suga.run/ws";

/// All persisted user-facing settings needed to paint the first frame before
/// any asynchronous worker starts.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct InitialSettingsDto {
    /// Show the custom in-app title bar instead of the native one (desktop).
    pub custom_titlebar: bool,
    /// Hide the navigation bar automatically while the player is open.
    pub auto_hide_navbar: bool,
    /// Closing the window hides it to the tray instead of quitting.
    pub close_to_tray: bool,
    /// Render the vibe background shader at all.
    pub vibe_animation_enabled: bool,
    /// Vibe background render scale, 0.25..=0.75 of screen pixels.
    pub vibe_render_scale: f64,
    /// Which background shader to show.
    pub vibe_style: VibeStyle,
    /// Wave shader blob size, 0.5..=2.0 multiplier of the default size.
    pub vibe_wave_scale: f64,
    /// Crossfade toggle: on = fixed-length overlap, off = strict gapless.
    pub crossfade_enabled: bool,
    /// "Меньше ИИ": fewer AI-generated tracks in recommendations.
    pub ai_content_reduction: bool,
    /// Room server override as stored by the user; empty means "use the
    /// default server".
    pub room_server: String,
    /// Effective default room server address (build default or the
    /// compile-time override supplied at startup).
    pub room_server_default: String,
    /// FckCensor automatic substitutions (uncensored tracks/albums): master
    /// toggle.
    pub spoof_enabled: bool,
    /// FckCensor lite mode: only audio replacements apply, metadata patches
    /// don't.
    pub spoof_lite_mode: bool,
}

/// Single source of truth for the first-launch/default settings values.
pub(crate) fn default_initial_settings() -> InitialSettingsDto {
    InitialSettingsDto {
        custom_titlebar: true,
        auto_hide_navbar: false,
        close_to_tray: true,
        vibe_animation_enabled: true,
        vibe_render_scale: DEFAULT_VIBE_RENDER_SCALE,
        vibe_style: VibeStyle::Aurora,
        vibe_wave_scale: DEFAULT_VIBE_WAVE_SCALE,
        crossfade_enabled: true,
        ai_content_reduction: false,
        room_server: String::new(),
        room_server_default: DEFAULT_ROOM_SERVER.to_string(),
        spoof_enabled: true,
        spoof_lite_mode: false,
    }
}
