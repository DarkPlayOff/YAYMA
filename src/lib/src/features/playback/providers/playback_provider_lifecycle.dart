part of 'playback_provider.dart';

StreamSubscription<AppEvent>? _eventSub;

/// Deduplicates concurrent [initPlayback] calls (login + auto-login racing).
Future<void>? _initPlaybackFuture;

/// Track the last progress snapshot belongs to. Used to tell a real track
/// change from a pause/like/volume update that must not reset the position.
String? _progressTrackId;

Future<void> initPlayback() {
  final ongoing = _initPlaybackFuture;
  if (ongoing != null) return ongoing;
  final future = _initPlaybackUnsafe();
  _initPlaybackFuture = future;
  unawaited(
    future.then(
      (_) {
        if (identical(_initPlaybackFuture, future)) _initPlaybackFuture = null;
      },
      onError: (_) {
        if (identical(_initPlaybackFuture, future)) _initPlaybackFuture = null;
      },
    ),
  );
  return future;
}

/// Explicit teardown for logout/app shutdown: cancels the Rust event stream
/// and resets playback-owned signals to their initial values so a later
/// [initPlayback] starts clean. Idempotent.
Future<void> disposePlayback() async {
  _initPlaybackFuture = null;
  _progressTrackId = null;
  // Clear the handle first and don't await the cancel: an FFI stream cancel
  // may never complete and must not stall logout before it reaches the UI.
  final sub = _eventSub;
  _eventSub = null;
  unawaited(sub?.cancel());

  _bufferingDelayDebouncer.dispose();
  _stablePlayingDebouncer.dispose();
  stablePlayingSignal.value = false;
  userPausePending = false;

  playerStateSignal.value = null;
  _lastCurrentTrack = null;
  _lastTrackMetadata = null;
  playerProgressSignal.value = null;
  vibeTickSignal.value = F32Array26.init();
  audioQualitySignal.value = AudioQuality.normal;
  audioDevicesSignal.value = [];
  selectedAudioDeviceSignal.value = null;
  colorSchemeSignal.value = null;
  appThemeSignal.value = null;
  showBufferingIndicatorSignal.value = false;
  showLyricsSignal.value = false;
  hideLyricsOverlaySignal.value = false;
  lyricsSuppressDimSignal.value = false;
  equalizerSignal.value = null;
  audioEffectsSignal.value = [];

  clearCoverPalettes();
  // In-flight preparations finish harmlessly; clearing drops the handles so
  // stale futures are not held across login sessions.
}

Future<void> _initPlaybackUnsafe() async {
  final ctx = appContextSignal.value;
  if (ctx == null) return;

  // The mobile UI has no wave shader, so keep Rust from computing ticks
  // for a frame nobody draws.
  if (AppPlatform.isMobile) {
    vibeVisibleSignal.value = false;
    unawaited(ctx.setVibeAnimationEnabled(enabled: false));
  }

  final previousSub = _eventSub;
  _eventSub = null;
  unawaited(previousSub?.cancel());

  // Initialize app event stream
  final subscription = ctx.appEventStream().listen((event) {
    switch (event) {
      case AppEvent_PlaybackStateChanged(:final state):
        playerStateSignal.value = state;
        final trackId = state.currentTrack?.id;
        if (trackId != _progressTrackId) {
          // Progress events belong to one track and stop while it is swapped;
          // snap to the new track's duration so the seek bar, notification and
          // lyrics stop showing the previous track's values.
          _progressTrackId = trackId;
          final track = state.currentTrack;
          playerProgressSignal.value = track == null
              ? null
              : PlaybackProgressDto(
                  positionMs: 0,
                  durationMs: track.durationMs,
                );
        }
      case AppEvent_PlaybackProgress(:final progress):
        playerProgressSignal.value = progress;
      case AppEvent_VibeTick(:final uniforms):
        if (vibeVisibleSignal.value) {
          vibeTickSignal.value = uniforms;
        }
      case AppEvent_AccountUpdated(:final account):
        accountSignal.value = account;
      case AppEvent_Notification(:final message):
        showAppWarning(message);
      case AppEvent_Error(:final error):
        if (isSessionExpired(error)) {
          // Rust sends a typed auth error; confirm before logging out so a
          // transient 401 keeps the session.
          unawaited(confirmedLogout(ctx, error));
        } else if (error is AppError_Unknown) {
          // Actionable worker reason ("Buffering timed out after 15s",
          // "Failed to play track: …"): keep it visible.
          showAppError('Ошибка воспроизведения: ${error.field0}');
        } else {
          showAppError('Ошибка воспроизведения: ${humanizeError(error)}');
        }
      case AppEvent_TrackDownloadStarted(:final trackId):
        downloadingTracksSignal.value = {
          ...downloadingTracksSignal.value,
          trackId,
        };
      case AppEvent_TrackDownloadFinished(:final trackId):
        downloadingTracksSignal.value = {...downloadingTracksSignal.value}
          ..remove(trackId);
        unawaited(refreshDownloadedTracks());
      case AppEvent_TrackDownloadFailed(:final trackId, :final error):
        downloadingTracksSignal.value = {...downloadingTracksSignal.value}
          ..remove(trackId);
        showAppError('Ошибка загрузки трека: $error');
    }
  });
  _eventSub = subscription;

  final quality = ctx.audioQuality;

  // A logout (or a login as another account) may have landed while awaiting.
  // Installing effects and theme now would bind them to the dead context.
  if (!identical(appContextSignal.value, ctx)) {
    // Cancel only our own subscription: a new init may have replaced it
    // while this one was awaiting. Not awaited — an FFI cancel may never
    // complete.
    unawaited(subscription.cancel());
    if (identical(_eventSub, subscription)) _eventSub = null;
    return;
  }

  audioQualitySignal.value = quality;
  activateCoverTheme();
  _activateEffects();
}

/// Reading a lazy top-level effect initializes it and starts it listening.
final List<EffectCleanup> _playbackEffects = [
  _vibePaletteEffect,
  _bufferingDelayEffect,
  _stablePlayingEffect,
  _lyricsOverlayResetEffect,
  _roomLocalPauseResetEffect,
  _wifiLockEffect,
];

void _activateEffects() => _playbackEffects;

const _wifiLockChannel = MethodChannel('io.github.darkplayoff.yayma/wifilock');

/// Prompts the user (once, via the system dialog) to exempt the app from
/// battery optimizations, so Android doesn't throttle/kill the background
/// audio engine independently of the wake lock held during playback.
Future<void> requestIgnoreBatteryOptimizations() async {
  if (!AppPlatform.isAndroid) return;
  await _wifiLockChannel
      .invokeMethod('requestIgnoreBatteryOptimizations')
      .catchError((_) {});
}

final EffectCleanup _wifiLockEffect = effect(() {
  if (!AppPlatform.isAndroid) return;

  final state = playerStateSignal();
  final shouldHold =
      (state?.isBuffering ?? false) || (state?.isPlaying ?? false);

  if (shouldHold) {
    unawaited(_wifiLockChannel.invokeMethod('acquire').catchError((e) {}));
  } else {
    unawaited(_wifiLockChannel.invokeMethod('release').catchError((e) {}));
  }
});
