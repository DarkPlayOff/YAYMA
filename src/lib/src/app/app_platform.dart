import 'dart:io';

/// Single source of truth for runtime platform checks.
///
/// UI and service code asks about form factor ([isMobile] / [isDesktop]) or a
/// capability here instead of scattering `Platform.isX` comparisons.
abstract final class AppPlatform {
  static bool get isAndroid => Platform.isAndroid;
  static bool get isIOS => Platform.isIOS;
  static bool get isWindows => Platform.isWindows;
  static bool get isLinux => Platform.isLinux;
  static bool get isMacOS => Platform.isMacOS;
  static bool get isFuchsia => Platform.isFuchsia;

  /// Phone/tablet form factor: touch layout, system media controls.
  static bool get isMobile => isAndroid || isIOS;

  /// Windowed OS form factor: keyboard/mouse, desktop shell integrations.
  static bool get isDesktop => isWindows || isLinux || isMacOS;

  /// Lock-screen and background media session via audio_service.
  static bool get supportsAudioService => isMobile;

  /// System tray icon.
  static bool get supportsTray => isWindows;

  /// System-wide global hotkeys.
  static bool get supportsGlobalHotkeys => isWindows || isLinux;

  /// Downloading and installing an update in-app (Android APK sideload).
  static bool get supportsSelfUpdate => isAndroid;

  /// In-app update flow: Android APK sideload, Windows Inno Setup install.
  static bool get supportsInAppUpdate => supportsSelfUpdate || isWindows;
}
