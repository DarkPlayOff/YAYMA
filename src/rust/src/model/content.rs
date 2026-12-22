//! Radio-station catalog payloads.

use serde::{Deserialize, Serialize};

/// Station catalogue group rendered as a section in the wave picker.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StationCategoryDto {
    /// Category title ("Моя волна", "Mood", "Activity", ...).
    pub title: String,
    /// Stations in the category, sorted by label.
    pub items: Vec<StationItemDto>,
}

/// One selectable station. `seed` is an opaque token produced by Rust and
/// passed back unchanged to `start_wave_station` / `toggle_wave_station`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StationItemDto {
    /// Human-readable station name.
    pub label: String,
    /// Opaque station seed understood by the Rust wave engine.
    pub seed: String,
}
