//! Global hotkey configuration payloads.

use serde::{Deserialize, Serialize};

/// User-configurable global hotkey action. Persisted camelCase; the Dart enum
/// uses the same camelCase variant names.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum HotkeyAction {
    /// Toggle playback.
    PlayPause,
    /// Go to the previous track.
    PreviousTrack,
    /// Go to the next track.
    NextTrack,
    /// Seek backward five seconds.
    SeekBackward,
    /// Seek forward five seconds.
    SeekForward,
    /// Like the current track.
    LikeTrack,
    /// Dislike the current track.
    DislikeTrack,
}

/// A captured combo straight from the keyboard recorder: USB HID usage of the
/// physical key plus held modifiers. Rust maps it to a `keyboard_types::Code`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct HotkeyChordDto {
    /// Flutter `PhysicalKeyboardKey.usbHidUsage`
    /// (`usage page << 16 | usage id`).
    pub usb_hid_usage: u64,
    /// Ctrl/Cmd modifier held.
    pub ctrl: bool,
    /// Alt/Option modifier held.
    pub alt: bool,
    /// Shift modifier held.
    pub shift: bool,
    /// Meta/Windows modifier held.
    pub meta: bool,
}

/// One persisted hotkey binding. `key` is a `keyboard_types::Code` variant
/// name ("Space", "ArrowLeft", "KeyL", ...), the same names the W3C code table
/// and Flutter's USB HID usages map onto.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HotkeyBindingDto {
    /// Action triggered by this combo.
    pub action: HotkeyAction,
    /// Whether the binding is active.
    pub enabled: bool,
    /// `keyboard_types::Code` variant name of the main key.
    pub key: String,
    /// Ctrl/Cmd modifier.
    pub ctrl: bool,
    /// Alt/Option modifier.
    pub alt: bool,
    /// Shift modifier.
    pub shift: bool,
    /// Meta/Windows modifier.
    pub meta: bool,
}

/// Full hotkey configuration table.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HotkeySettingsDto {
    /// Master switch for all global hotkeys.
    pub enabled: bool,
    /// One binding per known action, in display order.
    pub bindings: Vec<HotkeyBindingDto>,
}

/// Outcome of recording a new combo for an action.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum HotkeyUpdateResultDto {
    /// The binding was validated, persisted and applied.
    Updated(HotkeySettingsDto),
    /// Another action already owns the combo.
    Conflict {
        /// Action that currently owns the requested combo.
        action: HotkeyAction,
    },
    /// The captured key cannot be mapped to a hotkey code.
    InvalidKey,
}
