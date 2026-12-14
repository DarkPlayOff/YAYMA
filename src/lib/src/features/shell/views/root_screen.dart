import 'dart:async';

import 'package:m3e_core/m3e_core.dart';
import 'package:material_ui/material_ui.dart';
import 'package:signals_flutter/signals_flutter.dart';
import 'package:yayma/src/app/session.dart';
import 'package:yayma/src/features/auth/views/auth/auth_screens.dart';
import 'package:yayma/src/features/core/services/app_logger.dart';
import 'package:yayma/src/features/core/services/rust_bridge.dart';
import 'package:yayma/src/features/core/views/widgets/common_ui.dart';
import 'package:yayma/src/features/settings/services/update_service.dart';
import 'package:yayma/src/features/settings/views/update_dialog.dart';
import 'package:yayma/src/features/shell/views/layout.dart';
import 'package:yayma/src/rust/api/auth.dart' as rust_auth;
import 'package:yayma/src/rust/api/playback.dart' as rust;
import 'package:yayma/src/rust/api/simple.dart' as simple;

class RootScreen extends StatefulWidget {
  const RootScreen({super.key});
  @override
  State<RootScreen> createState() => _RootScreenState();
}

class _RootScreenState extends State<RootScreen> {
  bool _hasLoadedState = false;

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
                      final ctx = appContextSignal.value;
                      if (ctx == null) return;
                      final state = await runRustFetch(
                        (ctx) => rust_auth.restoreSavedState(ctx: ctx),
                        notifyErrors: false,
                      );
                      // A logout/login during the fetch must not restore
                      // playback into the session that replaced this one.
                      if (state == null ||
                          !identical(appContextSignal.value, ctx)) {
                        return;
                      }
                      await runRustFetch(
                        (ctx) => rust.restoreAndPlay(
                          ctx: ctx,
                          trackId: state.trackId,
                          positionMs: state.positionMs,
                          isPlaying: false,
                        ),
                        notifyErrors: false,
                      );

                      // Auto check for updates on launch if enabled
                      unawaited(() async {
                        try {
                          final isUpdateCheckEnabled = await simple
                              .isUpdateCheckEnabled(ctx: ctx);
                          if (isUpdateCheckEnabled) {
                            final info = await UpdateService.checkForUpdates();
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
                    }());
                  }),
                );
              }
              return const AppLayout();
            }
            return const LoginScreen();
          },
          // Single nullable parameter, see the note in CommonAsyncView.
          // No retry button: the failures that reach this screen (bridge,
          // data dir, db) are persistent, and the transient ones never get
          // here — auto-login errors collapse into the login screen.
          error: (Object? e) =>
              Scaffold(body: CommonErrorWidget(error: e!)),
          loading: () =>
              const Scaffold(body: Center(child: M3ELoadingIndicator())),
        );
      },
    );
  }
}
