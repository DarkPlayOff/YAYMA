//! Bridge methods for global hotkeys. Persistence and registration live in
//! `crate::app::hotkeys`.

use crate::app::AppContext;
use crate::app::hotkeys as service;
use crate::model::{
    HotkeyAction, HotkeyBindingDto, HotkeyChordDto, HotkeySettingsDto, HotkeyUpdateResultDto,
};

fn to_dto(settings: &service::HotkeySettings) -> HotkeySettingsDto {
    HotkeySettingsDto {
        enabled: settings.enabled,
        bindings: settings
            .bindings
            .iter()
            .map(|b| HotkeyBindingDto {
                action: b.action,
                enabled: b.enabled,
                key: b.key.clone(),
                ctrl: b.ctrl,
                alt: b.alt,
                shift: b.shift,
                meta: b.meta,
            })
            .collect(),
    }
}

impl AppContext {
    /// Current hotkey configuration table.
    #[flutter_rust_bridge::frb(sync, getter)]
    pub fn hotkey_settings(&self) -> HotkeySettingsDto {
        to_dto(&service::settings_snapshot())
    }

    /// Enables or disables all global hotkeys and returns the saved table.
    pub async fn set_hotkeys_enabled(&self, enabled: bool) -> HotkeySettingsDto {
        let mut settings = service::settings_snapshot();
        settings.enabled = enabled;
        service::apply_settings(self, settings).await;
        to_dto(&service::settings_snapshot())
    }

    /// Records a new combo for `action`. The captured chord is mapped from
    /// Flutter's USB HID usage to a `keyboard_types::Code` here, so the UI
    /// never deals with platform key representations. Rejections (conflict,
    /// unmappable key) are returned as structured results so the UI can show a
    /// precise message without string matching.
    pub async fn set_hotkey_binding(
        &self,
        action: HotkeyAction,
        chord: HotkeyChordDto,
    ) -> HotkeyUpdateResultDto {
        let Some(key) = service::key_from_usb_hid_usage(chord.usb_hid_usage) else {
            return HotkeyUpdateResultDto::InvalidKey;
        };

        let mut settings = service::settings_snapshot();
        if let Some(conflict) = settings.bindings.iter().find(|b| {
            b.action != action
                && b.key == key
                && b.ctrl == chord.ctrl
                && b.alt == chord.alt
                && b.shift == chord.shift
                && b.meta == chord.meta
        }) {
            return HotkeyUpdateResultDto::Conflict {
                action: conflict.action,
            };
        }

        let binding = service::HotkeyBinding {
            action,
            enabled: true,
            key,
            ctrl: chord.ctrl,
            alt: chord.alt,
            shift: chord.shift,
            meta: chord.meta,
        };
        if let Some(slot) = settings.bindings.iter_mut().find(|b| b.action == action) {
            *slot = binding;
        }
        service::apply_settings(self, settings).await;
        HotkeyUpdateResultDto::Updated(to_dto(&service::settings_snapshot()))
    }

    /// Enables or disables one action's binding and returns the saved table.
    pub async fn set_hotkey_binding_enabled(
        &self,
        action: HotkeyAction,
        enabled: bool,
    ) -> HotkeySettingsDto {
        let mut settings = service::settings_snapshot();
        if let Some(binding) = settings.bindings.iter_mut().find(|b| b.action == action) {
            binding.enabled = enabled;
        }
        service::apply_settings(self, settings).await;
        to_dto(&service::settings_snapshot())
    }

    /// Resets all hotkeys to factory defaults and returns the saved table.
    pub async fn reset_hotkey_defaults(&self) -> HotkeySettingsDto {
        let settings = service::default_settings_public();
        service::apply_settings(self, settings).await;
        to_dto(&service::settings_snapshot())
    }

    /// Unregisters every hotkey (called on app quit). Registrations die with
    /// the process anyway; this only makes shutdown explicit.
    pub async fn dispose_hotkeys(&self) {
        service::shutdown();
    }
}
