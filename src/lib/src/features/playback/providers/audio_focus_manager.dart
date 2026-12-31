import 'dart:async';

import 'package:audio_session/audio_session.dart';
import 'package:signals_flutter/signals_flutter.dart';
import 'package:yayma/src/app/app_platform.dart';
import 'package:yayma/src/features/core/services/app_logger.dart';
import 'package:yayma/src/features/playback/providers/playback_provider.dart';

/// One side-effect [AudioFocusManager] must perform, in the order returned
/// by [AudioFocusStateMachine]. `duck` fades the transient gain to the duck
/// level; `restoreGain` fades it back to full.
enum AudioFocusAction {
  duck,
  restoreGain,
  pauseForSystem,
  resumeForSystem,
  releaseSystemPause,
}

/// Pure interruption state machine behind [AudioFocusManager]: it only
/// tracks state and decides which [AudioFocusAction]s an event requires, in
/// order. Executing them (fades, Rust calls, session activation) stays in
/// the manager, as does the queue serialization around them.
///
/// The transitions mirror Media3/ExoPlayer: permanent loss stops playback
/// without resuming, transient loss pauses and resumes only if playback was
/// active before the interruption, and ducking applies a 0.2 multiplier.
class AudioFocusStateMachine {
  AudioFocusStateMachine();

  bool _resumeAfterTransient = false;
  bool _transientPauseActive = false;
  bool _ducked = false;
  bool _lastObservedPlaying = false;

  /// Whether playback was active when the current transient loss began, so
  /// its end knows whether to resume.
  bool get resumeAfterTransient => _resumeAfterTransient;

  /// Whether a transient pause is currently in effect.
  bool get transientPauseActive => _transientPauseActive;

  /// Whether the output is currently ducked.
  bool get ducked => _ducked;

  /// Last playing flag seen by [onPlayingObserved].
  bool get lastObservedPlaying => _lastObservedPlaying;

  /// Back to the initial state, as on teardown.
  void reset() {
    _resumeAfterTransient = false;
    _transientPauseActive = false;
    _ducked = false;
    _lastObservedPlaying = false;
  }

  /// While a transient interruption has the player paused, only a manual
  /// action can RAISE the playing flag: this machine resumes after clearing
  /// the transient state, and its own begin-pause only ever lowers it. An
  /// observed rise (not just a re-run with `true`, which any unrelated
  /// state event can cause) therefore means the user acted during the call
  /// — they take over, and the interruption-end must not auto-resume on
  /// top of a later explicit pause. State-only: always returns no actions.
  List<AudioFocusAction> onPlayingObserved(bool isPlaying) {
    if (isPlaying && !_lastObservedPlaying && _transientPauseActive) {
      _transientPauseActive = false;
      _resumeAfterTransient = false;
    }
    _lastObservedPlaying = isPlaying;
    return const [];
  }

  /// Decides the actions for one interruption [type]/[begin] pair.
  /// [stablePlaying] is only read on a transient-loss begin and frozen as
  /// the resume intent (stablePlaying, not isPlaying: an interruption
  /// landing on a track swap would otherwise see the momentary false and
  /// skip the resume the user never cancelled).
  List<AudioFocusAction> onInterruption(
    AudioInterruptionType type, {
    required bool begin,
    bool stablePlaying = false,
  }) {
    switch (type) {
      case AudioInterruptionType.duck:
        if (begin) {
          if (_ducked) return const [];
          _ducked = true;
          return const [AudioFocusAction.duck];
        }
        if (!_ducked) return const [];
        _ducked = false;
        return const [AudioFocusAction.restoreGain];
      case AudioInterruptionType.pause:
        if (begin) {
          // Focus systems report state changes, not stacks: while a
          // transient loss is already active, Android delivers no event
          // for another identical loss, so a second begin is a platform
          // echo. Keeping the first begin's frozen resume intent keeps it
          // paired with the single pause-end that will follow.
          if (_transientPauseActive) return const [];
          final actions = <AudioFocusAction>[];
          // A stronger interruption supersedes ducking. Android clears its
          // duck state here and later sends pause-end, not duck-end, so the
          // transient gain must be restored before pausing.
          if (_ducked) {
            _ducked = false;
            actions.add(AudioFocusAction.restoreGain);
          }
          _transientPauseActive = true;
          _resumeAfterTransient = stablePlaying;
          actions.add(AudioFocusAction.pauseForSystem);
          return actions;
        }
        if (!_transientPauseActive) return const [];
        _transientPauseActive = false;
        final shouldResume = _resumeAfterTransient;
        _resumeAfterTransient = false;
        final actions = <AudioFocusAction>[];
        // Newer duck can land between the pause and its end; no duck-end
        // follows that, so resuming at the ducked gain would stay quiet.
        if (_ducked) {
          _ducked = false;
          actions.add(AudioFocusAction.restoreGain);
        }
        actions.add(
          shouldResume
              ? AudioFocusAction.resumeForSystem
              : AudioFocusAction.releaseSystemPause,
        );
        return actions;
      case AudioInterruptionType.unknown:
        // Android sends this for permanent focus loss and abandons focus.
        // Do not resume automatically after it.
        if (!begin) return const [];
        _transientPauseActive = false;
        _resumeAfterTransient = false;
        final actions = <AudioFocusAction>[];
        if (_ducked) {
          _ducked = false;
          actions.add(AudioFocusAction.restoreGain);
        }
        actions.add(AudioFocusAction.pauseForSystem);
        return actions;
    }
  }

  /// Headphones unplugged etc.: cancel any pending resume, restore the
  /// gain, and pause without resuming.
  List<AudioFocusAction> onBecomingNoisy() {
    _resumeAfterTransient = false;
    _transientPauseActive = false;
    final actions = <AudioFocusAction>[];
    if (_ducked) {
      _ducked = false;
      actions.add(AudioFocusAction.restoreGain);
    }
    actions.add(AudioFocusAction.pauseForSystem);
    return actions;
  }
}

/// Bridges audio_session interruptions to the Rust playback engine by
/// executing the actions [AudioFocusStateMachine] decides on.
class AudioFocusManager {
  AudioFocusManager._();

  static StreamSubscription<AudioInterruptionEvent>? _interruptionSub;
  static StreamSubscription<void>? _becomingNoisySub;
  static EffectCleanup? _disposeSessionActiveEffect;
  static Future<void> _interruptionQueue = Future.value();
  static Future<void> _sessionQueue = Future.value();
  static final AudioFocusStateMachine _stateMachine = AudioFocusStateMachine();
  static bool _sessionActive = false;
  static int _transientGain = 100;

  static const _duckGain = 20;
  static const _duckFadeDuration = Duration(milliseconds: 200);
  static const _duckFadeSteps = 10;

  static Future<void> initialize(AudioSession session) async {
    await dispose();
    await PlaybackController.changeTransientVolumeGain(100);

    _interruptionSub = session.interruptionEventStream.listen(
      (event) {
        _interruptionQueue = _interruptionQueue.then(
          (_) => _handleInterruption(event),
        );
      },
      onError: (Object e, StackTrace st) {
        appLog(AppLogLevel.warn, 'audio interruption stream error: $e');
      },
    );

    // ExoPlayer pauses when the audio route becomes noisy, for example when
    // wired headphones are unplugged, and does not resume automatically.
    _becomingNoisySub = session.becomingNoisyEventStream.listen(
      (_) {
        _interruptionQueue = _interruptionQueue.then(
          (_) => _handleBecomingNoisy(),
        );
      },
      onError: (Object e, StackTrace st) {
        appLog(AppLogLevel.warn, 'audio becoming-noisy stream error: $e');
      },
    );

    _disposeSessionActiveEffect?.call();
    _disposeSessionActiveEffect = effect(() {
      final isPlaying = playerStateSignal()?.isPlaying ?? false;
      _stateMachine.onPlayingObserved(isPlaying);
      _sessionQueue = _sessionQueue.then(
        (_) => _syncSessionActive(session, isPlaying),
      );
    });
  }

  /// Explicit teardown for app shutdown: cancels interruption/noisy
  /// subscriptions and the session-sync effect, then resets in-memory state
  /// so a later [initialize] starts clean. Idempotent; makes no Rust calls
  /// so it is safe to invoke after logout when there is no app context.
  static Future<void> dispose() async {
    await _interruptionSub?.cancel();
    _interruptionSub = null;
    await _becomingNoisySub?.cancel();
    _becomingNoisySub = null;
    _disposeSessionActiveEffect?.call();
    _disposeSessionActiveEffect = null;
    _interruptionQueue = Future.value();
    _sessionQueue = Future.value();
    _stateMachine.reset();
    _sessionActive = false;
    _transientGain = 100;
  }

  static Future<void> _executeActions(List<AudioFocusAction> actions) async {
    for (final action in actions) {
      switch (action) {
        case AudioFocusAction.duck:
          await _fadeGainTo(_duckGain);
        case AudioFocusAction.restoreGain:
          await _fadeGainTo(100);
        case AudioFocusAction.pauseForSystem:
          await PlaybackController.pauseForSystem();
        case AudioFocusAction.resumeForSystem:
          await PlaybackController.resumeForSystem();
        case AudioFocusAction.releaseSystemPause:
          await PlaybackController.releaseSystemPause();
      }
    }
  }

  static Future<void> _handleInterruption(AudioInterruptionEvent event) async {
    try {
      await _executeActions(
        _stateMachine.onInterruption(
          event.type,
          begin: event.begin,
          stablePlaying: stablePlayingSignal.peek(),
        ),
      );
    } on Object catch (e, st) {
      appLog(AppLogLevel.warn, 'audio interruption handling failed: $e $st');
    }
  }

  static Future<void> _handleBecomingNoisy() async {
    try {
      await _executeActions(_stateMachine.onBecomingNoisy());
    } on Object catch (e, st) {
      appLog(AppLogLevel.warn, 'audio becoming-noisy handling failed: $e $st');
    }
  }

  static Future<void> _fadeGainTo(int target) async {
    final start = _transientGain;
    if (start == target) return;

    final stepDelay = _duckFadeDuration ~/ _duckFadeSteps;
    for (var step = 1; step <= _duckFadeSteps; step++) {
      final progress = step / _duckFadeSteps;
      _transientGain = (start + (target - start) * progress).round().clamp(
        0,
        100,
      );
      await PlaybackController.changeTransientVolumeGain(_transientGain);
      if (step < _duckFadeSteps) await Future<void>.delayed(stepDelay);
    }
  }

  static Future<void> _syncSessionActive(
    AudioSession session,
    bool isPlaying,
  ) async {
    try {
      if (isPlaying) {
        if (_sessionActive) return;
        final granted = await session.setActive(true);
        _sessionActive = granted;
        if (!granted) await PlaybackController.pauseForSystem();
      } else {
        // Keep the session active during transient interruption so the
        // matching focus-gain callback can arrive.
        if (_stateMachine.transientPauseActive || !_sessionActive) return;
        // iOS: deactivating the session stops the CoreAudio unit under the
        // rodio/cpal stream, and unpausing the player does not restart it —
        // playback then hangs silent (progress frozen, next track dead too).
        // Keep the session active for the engine's lifetime; the paused
        // player already yields silence. Android still releases focus.
        if (AppPlatform.isIOS) return;
        await session.setActive(false);
        _sessionActive = false;
      }
    } on Object catch (e, st) {
      appLog(AppLogLevel.warn, 'audio session active sync failed: $e $st');
    }
  }
}
