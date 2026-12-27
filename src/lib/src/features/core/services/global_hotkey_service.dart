import 'package:flutter/foundation.dart';
import 'package:yayma/src/app/app_platform.dart';
import 'package:yayma/src/app/session.dart';
import 'package:yayma/src/features/core/services/rust_bridge.dart';
import 'package:yayma/src/rust_models.dart' as rust;

/// Global hotkeys live entirely in Rust (`src/rust/src/app/hotkeys.rs`):
/// persistence, registration and dispatch to the audio actor / library
/// logic. This service is the settings-side facade over that API — it
/// carries no registration state of its own.
///
/// Replaces the `hotkey_manager` Flutter plugin, which had no Wayland
/// backend.
enum GlobalHotkeyAction {
  playPause,
  previousTrack,
  nextTrack,
  seekBackward,
  seekForward,
  likeTrack,
  dislikeTrack;

  rust.HotkeyAction get rustAction => switch (this) {
    GlobalHotkeyAction.playPause => rust.HotkeyAction.playPause,
    GlobalHotkeyAction.previousTrack => rust.HotkeyAction.previousTrack,
    GlobalHotkeyAction.nextTrack => rust.HotkeyAction.nextTrack,
    GlobalHotkeyAction.seekBackward => rust.HotkeyAction.seekBackward,
    GlobalHotkeyAction.seekForward => rust.HotkeyAction.seekForward,
    GlobalHotkeyAction.likeTrack => rust.HotkeyAction.likeTrack,
    GlobalHotkeyAction.dislikeTrack => rust.HotkeyAction.dislikeTrack,
  };

  String get title => switch (this) {
    GlobalHotkeyAction.playPause => 'Воспроизведение и пауза',
    GlobalHotkeyAction.previousTrack => 'Предыдущий трек',
    GlobalHotkeyAction.nextTrack => 'Следующий трек',
    GlobalHotkeyAction.seekBackward => 'Перемотка назад на 5 секунд',
    GlobalHotkeyAction.seekForward => 'Перемотка вперёд на 5 секунд',
    GlobalHotkeyAction.likeTrack => 'Лайк текущего трека',
    GlobalHotkeyAction.dislikeTrack => 'Дизлайк текущего трека',
  };
}

/// A captured combo straight from the recorder widget: the USB HID usage of
/// the physical key plus the held modifiers. Rust maps the usage to a
/// keyboard code and validates the binding.
@immutable
class RecordedHotkey {
  final int usbHidUsage;
  final bool ctrl;
  final bool alt;
  final bool shift;
  final bool meta;

  const RecordedHotkey({
    required this.usbHidUsage,
    required this.ctrl,
    required this.alt,
    required this.shift,
    required this.meta,
  });
}

@immutable
class GlobalHotkeyBinding {
  final GlobalHotkeyAction action;
  final bool enabled;

  /// A `keyboard_types::Code` variant name ("Space", "ArrowLeft", "KeyL").
  final String key;
  final bool ctrl;
  final bool alt;
  final bool shift;
  final bool meta;

  const GlobalHotkeyBinding({
    required this.action,
    required this.enabled,
    required this.key,
    required this.ctrl,
    required this.alt,
    required this.shift,
    required this.meta,
  });

  String get formattedCombo => GlobalHotkeyService.formatCombo(
    key: key,
    ctrl: ctrl,
    alt: alt,
    shift: shift,
    meta: meta,
  );
}

class GlobalHotkeyService {
  GlobalHotkeyService._();

  static final ValueNotifier<int> _changeNotifier = ValueNotifier(0);
  static List<GlobalHotkeyBinding> _bindings = const [];
  static bool _hotkeysEnabled = false;

  // macOS is intentionally not offered: the Rust side would need the
  // hotkey manager on the main thread there (see src/rust/src/app/hotkeys.rs).
  static bool get isSupported => AppPlatform.supportsGlobalHotkeys;

  static List<GlobalHotkeyBinding> get bindings => List.unmodifiable(_bindings);

  static ValueListenable<int> get changes => _changeNotifier;

  static bool get hotkeysEnabled => _hotkeysEnabled;

  static Future<void> initialize() async {
    if (!isSupported) return;

    // AppInit starts auth in the background (unawaited), so by the time
    // it is called from main() the context may not be ready yet. Previously
    // the method silently exited with empty state — after a restart settings
    // looked "unsaved". Wait for the context, then read settings from Rust.
    for (var i = 0; i < 300 && appContextSignal.value == null; i++) {
      await Future<void>.delayed(const Duration(milliseconds: 100));
    }

    await refresh();
  }

  /// Re-read settings from Rust (call when opening the settings screen,
  /// to pick up fresh state after a restart).
  static Future<void> refresh() async {
    if (!isSupported) return;
    if (appContextSignal.value == null) return;

    _syncFromRust(appContextSignal.value!.hotkeySettings);
  }

  static Future<void> setAllEnabled({required bool enabled}) async {
    final settings = await runRustFetch<rust.HotkeySettingsDto?>(
      (ctx) => ctx.setHotkeysEnabled(enabled: enabled),
    );
    if (settings == null) return;
    _syncFromRust(settings);
  }

  static Future<void> setEnabled(
    GlobalHotkeyAction action, {
    required bool enabled,
  }) async {
    final settings = await runRustFetch<rust.HotkeySettingsDto?>(
      (ctx) => ctx.setHotkeyBindingEnabled(
        action: action.rustAction,
        enabled: enabled,
      ),
    );
    if (settings == null) return;
    _syncFromRust(settings);
  }

  /// Persist a newly recorded combo. Returns null on success, otherwise a
  /// human-readable reason (combo already taken, key not usable as hotkey).
  static Future<String?> updateBinding(
    GlobalHotkeyAction action,
    RecordedHotkey combo,
  ) async {
    final result = await runRustFetch<rust.HotkeyUpdateResultDto?>(
      (ctx) => ctx.setHotkeyBinding(
        action: action.rustAction,
        chord: rust.HotkeyChordDto(
          usbHidUsage: BigInt.from(combo.usbHidUsage),
          ctrl: combo.ctrl,
          alt: combo.alt,
          shift: combo.shift,
          meta: combo.meta,
        ),
      ),
    );
    if (result == null) return 'Не удалось сохранить сочетание';
    return switch (result) {
      rust.HotkeyUpdateResultDto_Conflict(:final action) =>
        'Это сочетание уже назначено для действия «${_fromRustAction(action).title}»',
      rust.HotkeyUpdateResultDto_InvalidKey() =>
        'Эта клавиша не может использоваться в сочетании',
      rust.HotkeyUpdateResultDto_Updated(:final field0) => () {
        _syncFromRust(field0);
        return null;
      }(),
    };
  }

  static Future<void> resetDefaults() async {
    final settings = await runRustFetch<rust.HotkeySettingsDto?>(
      (ctx) => ctx.resetHotkeyDefaults(),
    );
    if (settings == null) return;
    _syncFromRust(settings);
  }

  /// Unregister everything (called on app quit). Registrations die with the
  /// process anyway; this just makes the shutdown explicit.
  static Future<void> dispose() => runRustAction((ctx) async {
    await ctx.disposeHotkeys();
  });

  static String formatCombo({
    required String key,
    required bool ctrl,
    required bool alt,
    required bool shift,
    required bool meta,
  }) {
    return [
      if (ctrl) 'Ctrl',
      if (alt) 'Alt',
      if (shift) 'Shift',
      if (meta) 'Win',
      _formatKey(key),
    ].join(' + ');
  }

  static String _formatKey(String key) {
    return switch (key) {
      'Space' => 'Пробел',
      'ArrowLeft' => '←',
      'ArrowRight' => '→',
      'ArrowUp' => '↑',
      'ArrowDown' => '↓',
      'Escape' => 'Esc',
      'Backquote' => '`',
      'Minus' => '-',
      'Equal' => '=',
      'BracketLeft' => '[',
      'BracketRight' => ']',
      'Backslash' => r'\',
      'Semicolon' => ';',
      'Quote' => "'",
      'Comma' => ',',
      'Period' => '.',
      'Slash' => '/',
      _ =>
        key.startsWith('Key')
            ? key.substring(3)
            : key.startsWith('Digit')
            ? key.substring(5)
            : key,
    };
  }

  static void _syncFromRust(rust.HotkeySettingsDto settings) {
    _hotkeysEnabled = settings.enabled;
    _bindings = [
      for (final dto in settings.bindings)
        GlobalHotkeyBinding(
          action: _fromRustAction(dto.action),
          enabled: dto.enabled,
          key: dto.key,
          ctrl: dto.ctrl,
          alt: dto.alt,
          shift: dto.shift,
          meta: dto.meta,
        ),
    ];
    _changeNotifier.value++;
  }

  static GlobalHotkeyAction _fromRustAction(rust.HotkeyAction action) =>
      switch (action) {
        rust.HotkeyAction.playPause => GlobalHotkeyAction.playPause,
        rust.HotkeyAction.previousTrack => GlobalHotkeyAction.previousTrack,
        rust.HotkeyAction.nextTrack => GlobalHotkeyAction.nextTrack,
        rust.HotkeyAction.seekBackward => GlobalHotkeyAction.seekBackward,
        rust.HotkeyAction.seekForward => GlobalHotkeyAction.seekForward,
        rust.HotkeyAction.likeTrack => GlobalHotkeyAction.likeTrack,
        rust.HotkeyAction.dislikeTrack => GlobalHotkeyAction.dislikeTrack,
      };
}
