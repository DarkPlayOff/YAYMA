import 'dart:async';

import 'package:flutter/scheduler.dart';
import 'package:material_ui/material_ui.dart';
import 'package:signals_flutter/signals_flutter.dart';
import 'package:yayma/src/app/session.dart';
import 'package:yayma/src/features/auth/views/auth/auth_screens.dart';
import 'package:yayma/src/features/core/services/app_logger.dart';
import 'package:yayma/src/features/core/services/rust_bridge.dart';
import 'package:yayma/src/features/core/views/widgets/ui_components.dart';
import 'package:yayma/src/features/playback/providers/playback_provider.dart';
import 'package:yayma/src/features/playback/theme/cover_palette.dart';
import 'package:yayma/src/features/settings/services/update_service.dart';
import 'package:yayma/src/features/settings/views/update_dialog.dart';
import 'package:yayma/src/features/shell/views/app_shell.dart';

/// Cold-start placeholder: the app logo on black, matching the iOS launch
/// screen (same background and logo size) so native splash, auth loading
/// and the startup gate read as one continuous splash.
class _StartupSplash extends StatelessWidget {
  const _StartupSplash();

  @override
  Widget build(BuildContext context) {
    return const ColoredBox(
      color: Colors.black,
      child: Center(
        child: Image(
          image: AssetImage('assets/icons/logo.webp'),
          width: 120,
          height: 120,
        ),
      ),
    );
  }
}

class RootScreen extends StatefulWidget {
  const RootScreen({super.key});
  @override
  State<RootScreen> createState() => _RootScreenState();
}

class _RootScreenState extends State<RootScreen> {
  bool _hasLoadedState = false;

  /// Gates the first frame until the restored track (if any) and its cover
  /// palette are ready, so the default theme never flashes before the
  /// cover colours land and rebuild the whole app.
  final FlutterSignal<bool> _startupReady = signal(false);

  /// Waits for the first playback state event after restore, then yields
  /// the current track's cover URL (null for the empty state). The palette
  /// that matters is the current track's, whichever track restore settled
  /// on, so waiting for an exact id match would only burn the timeout.
  /// Bounded: a missing event must not strand the gate.
  Future<String?> _waitForRestoredCoverUrl() async {
    final state = playerStateSignal.peek();
    if (state != null) return state.currentTrack?.coverUrl;
    final completer = Completer<String?>();
    final dispose = effect(() {
      final current = playerStateSignal()?.currentTrack;
      if (playerStateSignal.peek() != null && !completer.isCompleted) {
        completer.complete(current?.coverUrl);
      }
    });
    try {
      return await completer.future.timeout(
        const Duration(seconds: 2),
        onTimeout: () => null,
      );
    } finally {
      dispose();
    }
  }

  @override
  Widget build(BuildContext context) {
    return SignalBuilder(
      builder: (context) {
        final authState = authSignal.value;

        return authState.map(
          data: (isLoggedIn) {
            if (isLoggedIn) {
              if (!_hasLoadedState) {
                _hasLoadedState = true;
                unawaited(
                  Future.microtask(() {
                    unawaited(() async {
                      try {
                        final ctx = appContextSignal.value;
                        if (ctx == null) return;
                        final state = await runRustFetch(
                          (ctx) => ctx.restoreSavedState(),
                          notifyErrors: false,
                        );
                        // A logout/login during the fetch must not restore
                        // playback into the session that replaced this one.
                        if (state == null ||
                            !identical(appContextSignal.value, ctx)) {
                          return;
                        }
                        await runRustFetch(
                          (ctx) => ctx.restoreAndPlay(
                            trackId: state.trackId,
                            positionMs: state.positionMs,
                            isPlaying: false,
                          ),
                          notifyErrors: false,
                        );
                        if (!identical(appContextSignal.value, ctx)) {
                          return;
                        }
                        // Hold the first frame until the restored track's
                        // palette lands, so the default theme never flashes
                        // before the cover colours rebuild the app. Bounded:
                        // a stalled cover fetch must not strand the gate.
                        final coverUrl = await _waitForRestoredCoverUrl();
                        if (coverUrl != null) {
                          await prepareCoverScheme(coverUrl).timeout(
                            const Duration(seconds: 3),
                            onTimeout: () => null,
                          );
                          await SchedulerBinding.instance.endOfFrame;
                        }

                        // Auto check for updates on launch if enabled
                        unawaited(() async {
                          try {
                            final isUpdateCheckEnabled = await ctx
                                .updateCheckEnabled();
                            if (isUpdateCheckEnabled) {
                              final info =
                                  await UpdateService.checkForUpdates();
                              if (info != null &&
                                  info.hasUpdate &&
                                  context.mounted) {
                                UpdateDialog.show(context, initialInfo: info);
                              }
                            }
                          } on Object catch (e) {
                            appLog(AppLogLevel.warn, 'update check failed: $e');
                          }
                        }());
                      } finally {
                        _startupReady.value = true;
                      }
                    }());
                  }),
                );
              }
              if (!_startupReady.value) {
                return const _StartupSplash();
              }
              return const AppLayout();
            }
            return const LoginScreen();
          },
          // Single nullable parameter, see the note in CommonAsyncView.
          // No retry button: the failures that reach this screen (bridge,
          // data dir, db) are persistent, and the transient ones never get
          // here — auto-login errors collapse into the login screen.
          error: (Object? e) => Scaffold(body: CommonErrorWidget(error: e!)),
          loading: () => const _StartupSplash(),
        );
      },
    );
  }
}
