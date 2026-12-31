import 'dart:async';

import 'package:audio_service/audio_service.dart';
import 'package:audio_session/audio_session.dart';
import 'package:flutter/foundation.dart' show debugPrint;
import 'package:path_provider/path_provider.dart';
import 'package:signals_flutter/signals_flutter.dart';
import 'package:yayma/src/app/app_platform.dart';
import 'package:yayma/src/app/audio_handler.dart';
import 'package:yayma/src/app/session.dart';
import 'package:yayma/src/features/core/providers/navigation_provider.dart';
import 'package:yayma/src/features/core/providers/visual_effects_provider.dart';
import 'package:yayma/src/features/core/services/app_error.dart';
import 'package:yayma/src/features/core/services/app_logger.dart';
import 'package:yayma/src/features/library/providers/library_provider.dart';
import 'package:yayma/src/features/playback/providers/audio_focus_manager.dart';
import 'package:yayma/src/features/playback/providers/lyrics_provider.dart';
import 'package:yayma/src/features/playback/providers/playback_provider.dart';
import 'package:yayma/src/features/rooms/providers/room_provider.dart';
import 'package:yayma/src/features/search/providers/search_provider.dart';
import 'package:yayma/src/features/settings/services/update_service.dart';
import 'package:yayma/src/rust/api/auth.dart';
import 'package:yayma/src/rust/api/bootstrap.dart';
import 'package:yayma/src/rust/api/settings.dart';
import 'package:yayma/src/rust/app/context.dart';
import 'package:yayma/src/rust/frb_generated.dart';

/// Centralized application initialization module
class AppInit {
  /// Bumped on every login/logout. An async step that finishes after the
  /// session changed compares its captured value and drops its result, so a
  /// slow init can't write the previous account's data into the new session.
  static int _authEpoch = 0;

  static Future<void> initialize() async {
    try {
      SignalsObserver.instance = null;

      await RustLib.init();

      unawaited(UpdateService.cleanupDownloadedApk());

      final appDir = await getApplicationSupportDirectory();
      // Audio service init talks only to the platform channel (its one
      // Rust call no-ops until a context exists), so run it alongside the
      // Rust infrastructure init instead of serializing the two.
      await Future.wait([
        if (AppPlatform.supportsAudioService) _initAudioService(),
        initAppInfrastructure(
          basePath: appDir.path,
          roomServerDefault: const String.fromEnvironment('YAYMA_ROOM_SERVER'),
        ),
      ]);

      try {
        final settings = await getInitialSettings();
        autoHideNavbarSignal.value = settings.autoHideNavbar;
        closeToTraySignal.value = settings.closeToTray;
        customTitlebarSignal.value = settings.customTitlebar;
        vibeVisibleSignal.value = settings.vibeAnimationEnabled;
        setVibeRenderScale(settings.vibeRenderScale);
        vibeStyleSignal.value = settings.vibeStyle;
        setVibeWaveScale(settings.vibeWaveScale);
        crossfadeEnabledSignal.value = settings.crossfadeEnabled;
        aiContentReductionSignal.value = settings.aiContentReduction;
        fckEnabledSignal.value = settings.spoofEnabled;
        fckLiteModeSignal.value = settings.spoofLiteMode;
        roomServerSignal.value = settings.roomServer;
        roomServerDefaultSignal.value = settings.roomServerDefault;
      } on Object catch (e) {
        // Defaults are fine, but the failure should be visible in the log.
        appLog(AppLogLevel.warn, 'initial settings load failed: $e');
      }

      unawaited(_initializeAuthAndServices());
    } on Object catch (e, st) {
      // RootScreen renders AsyncError, so a failed startup surfaces a message
      // instead of spinning forever. Both sinks: when the bridge itself died
      // appLog is swallowed, so debugPrint is the only trace (run from a
      // terminal to see it).
      debugPrint('Startup failed: $e\n$st');
      appLog(AppLogLevel.error, 'startup failed: $e | ${_stackExcerpt(st)}');
      authSignal.value = AsyncError(e, st);
    }
  }

  /// First frames only: appLog flattens newlines, and a full stack would
  /// flood the single-line file entry.
  static String _stackExcerpt(StackTrace st) =>
      st.toString().split('\n').take(4).join(' ');

  static Future<void> _initAudioService() async {
    final session = await AudioSession.instance;
    await session.configure(const AudioSessionConfiguration.music());

    await AudioFocusManager.initialize(session);

    await AudioService.init(
      builder: YaymaAudioHandler.new,
      config: const AudioServiceConfig(
        androidNotificationChannelId: 'io.github.darkplayoff.yayma.playback',
        androidNotificationChannelName: 'YAYMA Playback',
        androidNotificationOngoing: true,
        androidShowNotificationBadge: true,
        androidNotificationIcon: 'drawable/ic_notification',
      ),
    );

    unawaited(requestIgnoreBatteryOptimizations());
  }

  static Future<void> _initializeAuthAndServices() async {
    final epoch = _authEpoch;
    try {
      final AppContext? context;
      try {
        context = await tryAutoLogin();
      } on Object catch (e) {
        if (epoch != _authEpoch) return;
        appLog(AppLogLevel.warn, 'auto-login failed: $e');
        if (isSessionExpired(e)) {
          try {
            await clearToken();
          } on Object {
            // A dead token should still land on the login screen.
          }
        }
        authSignal.value = const AsyncData(false);
        return;
      }
      if (epoch != _authEpoch) return;
      appContextSignal.value = context;

      if (context == null) {
        authSignal.value = const AsyncData(false);
        return;
      }

      // Initialize playback locally before showing UI
      await initPlayback();
      if (epoch != _authEpoch) return;
      await initRooms();

      // Fetch network-dependent data in the background
      unawaited(_loadAccountInfo(context, epoch));
      unawaited(_syncAiContentReduction(context, epoch));
      unawaited(initLibrary());

      authSignal.value = const AsyncData(true);
    } on Object catch (e, st) {
      if (epoch != _authEpoch) return;
      debugPrint('Auto-login failed: $e\n$st');
      appLog(AppLogLevel.error, 'auto-login failed: $e | ${_stackExcerpt(st)}');
      authSignal.value = AsyncError(e, st);
    }
  }

  /// "Меньше ИИ" lives in the account settings, so another client may have
  /// changed it since the last launch.
  static Future<void> _syncAiContentReduction(
    AppContext context,
    int epoch,
  ) async {
    try {
      final enabled = await context.syncAiContentReduction();
      if (epoch != _authEpoch) return;
      aiContentReductionSignal.value = enabled;
    } on Object catch (e) {
      if (epoch != _authEpoch) return;
      appLog(AppLogLevel.warn, 'ai content reduction sync failed: $e');
    }
  }

  static Future<void> _loadAccountInfo(AppContext context, int epoch) async {
    try {
      final account = await context.getAccountInfo();
      if (epoch != _authEpoch) return;
      accountSignal.value = account;
    } on Exception {
      if (epoch != _authEpoch) return;
      accountSignal.value = null;
    }
  }

  static Future<void> login(String token) async {
    final epoch = ++_authEpoch;
    authSignal.value = const AsyncLoading();
    try {
      final context = await loginWithToken(token: token);
      if (epoch != _authEpoch) return;
      appContextSignal.value = context;

      await initPlayback();
      if (epoch != _authEpoch) return;
      await initRooms();

      unawaited(_loadAccountInfo(context, epoch));
      unawaited(_syncAiContentReduction(context, epoch));
      unawaited(initLibrary());

      authSignal.value = const AsyncData(true);
    } on Object catch (e, st) {
      if (epoch != _authEpoch) return;
      debugPrint('Login failed: $e\n$st');
      appLog(AppLogLevel.error, 'login failed: $e | ${_stackExcerpt(st)}');
      authSignal.value = AsyncError(e, st);
    }
  }

  static Future<void> logout() async {
    _authEpoch++;

    // Each step is independent and bounded: one failed or stuck cancel must not
    // skip the rest (a skipped clearToken would auto-login the next launch) nor
    // leave the UI in the account, which forced the user to press "log out"
    // twice.
    Future<void> step(Future<void> Function() action) async {
      try {
        await action().timeout(const Duration(seconds: 5));
      } on Object catch (e) {
        appLog(AppLogLevel.error, 'logout teardown failed: $e');
      }
    }

    await step(() => PlaybackController.stop(force: true));
    await step(disposePlayback);
    await step(disposeRooms);
    await step(disposeLibrary);
    await step(() async => clearLyricsCache());
    await step(disposeSearch);
    await step(clearToken);
    accountSignal.value = null;
    appContextSignal.value = null;
    // Drop the previous account's open album/playlist stack.
    resetNavigation();
    authSignal.value = const AsyncData(false);
  }
}
