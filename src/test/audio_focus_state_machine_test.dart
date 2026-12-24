import 'package:audio_session/audio_session.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:yayma/src/features/playback/providers/audio_focus_manager.dart';

void main() {
  const duck = AudioInterruptionType.duck;
  const pause = AudioInterruptionType.pause;
  const unknown = AudioInterruptionType.unknown;

  late AudioFocusStateMachine machine;

  setUp(() => machine = AudioFocusStateMachine());

  test('starts with no pause, duck or resume intent', () {
    expect(machine.resumeAfterTransient, isFalse);
    expect(machine.transientPauseActive, isFalse);
    expect(machine.ducked, isFalse);
    expect(machine.lastObservedPlaying, isFalse);
  });

  test('duck begin/end, with repeats as no-ops', () {
    expect(machine.onInterruption(duck, begin: true), [AudioFocusAction.duck]);
    expect(machine.ducked, isTrue);

    expect(machine.onInterruption(duck, begin: true), isEmpty);
    expect(machine.ducked, isTrue);

    expect(machine.onInterruption(duck, begin: false), [
      AudioFocusAction.restoreGain,
    ]);
    expect(machine.ducked, isFalse);

    expect(machine.onInterruption(duck, begin: false), isEmpty);
  });

  test('duck end without a duck is a no-op', () {
    expect(machine.onInterruption(duck, begin: false), isEmpty);
    expect(machine.ducked, isFalse);
  });

  test('pause begin/end while stable-playing resumes on end', () {
    expect(machine.onInterruption(pause, begin: true, stablePlaying: true), [
      AudioFocusAction.pauseForSystem,
    ]);
    expect(machine.transientPauseActive, isTrue);
    expect(machine.resumeAfterTransient, isTrue);

    expect(machine.onInterruption(pause, begin: false), [
      AudioFocusAction.resumeForSystem,
    ]);
    expect(machine.transientPauseActive, isFalse);
    expect(machine.resumeAfterTransient, isFalse);

    expect(machine.onInterruption(pause, begin: false), isEmpty);
  });

  test('pause end releases the system pause when not stable-playing', () {
    machine.onInterruption(pause, begin: true);
    expect(machine.resumeAfterTransient, isFalse);

    // stablePlaying is only read on begin: passing it on end changes nothing.
    expect(machine.onInterruption(pause, begin: false, stablePlaying: true), [
      AudioFocusAction.releaseSystemPause,
    ]);
    expect(machine.transientPauseActive, isFalse);
  });

  test('a duplicate pause begin keeps the first resume intent', () {
    machine.onInterruption(pause, begin: true, stablePlaying: true);
    expect(machine.onInterruption(pause, begin: true), isEmpty);
    expect(machine.resumeAfterTransient, isTrue);

    expect(machine.onInterruption(pause, begin: false), [
      AudioFocusAction.resumeForSystem,
    ]);
  });

  test('pause begin while ducked restores gain before pausing', () {
    machine.onInterruption(duck, begin: true);

    expect(machine.onInterruption(pause, begin: true, stablePlaying: true), [
      AudioFocusAction.restoreGain,
      AudioFocusAction.pauseForSystem,
    ]);
    expect(machine.ducked, isFalse);

    // The duck was superseded, so the pause end must not restore gain again.
    expect(machine.onInterruption(pause, begin: false), [
      AudioFocusAction.resumeForSystem,
    ]);
  });

  test('pause end while ducked restores gain before resume/release', () {
    machine
      ..onInterruption(pause, begin: true, stablePlaying: true)
      ..onInterruption(duck, begin: true);

    expect(machine.onInterruption(pause, begin: false), [
      AudioFocusAction.restoreGain,
      AudioFocusAction.resumeForSystem,
    ]);
    expect(machine.ducked, isFalse);

    final releasing = AudioFocusStateMachine()
      ..onInterruption(pause, begin: true)
      ..onInterruption(duck, begin: true);
    expect(releasing.onInterruption(pause, begin: false), [
      AudioFocusAction.restoreGain,
      AudioFocusAction.releaseSystemPause,
    ]);
  });

  test('pause end without a begin is a no-op', () {
    expect(machine.onInterruption(pause, begin: false), isEmpty);
    expect(machine.transientPauseActive, isFalse);
  });

  test('unknown begin pauses, clears transient state and never resumes', () {
    expect(machine.onInterruption(unknown, begin: true), [
      AudioFocusAction.pauseForSystem,
    ]);
    expect(machine.transientPauseActive, isFalse);
    expect(machine.resumeAfterTransient, isFalse);

    final duringPause = AudioFocusStateMachine()
      ..onInterruption(pause, begin: true, stablePlaying: true);
    expect(duringPause.onInterruption(unknown, begin: true), [
      AudioFocusAction.pauseForSystem,
    ]);
    expect(duringPause.transientPauseActive, isFalse);
    expect(duringPause.resumeAfterTransient, isFalse);
    // No auto-resume for the swallowed pause afterwards.
    expect(duringPause.onInterruption(pause, begin: false), isEmpty);
  });

  test(
    'unknown begin while ducked restores gain first; unknown end is empty',
    () {
      machine.onInterruption(duck, begin: true);
      expect(machine.onInterruption(unknown, begin: true), [
        AudioFocusAction.restoreGain,
        AudioFocusAction.pauseForSystem,
      ]);
      expect(machine.ducked, isFalse);
      expect(machine.onInterruption(unknown, begin: false), isEmpty);
    },
  );

  test('becoming noisy pauses and cancels any pending resume', () {
    expect(machine.onBecomingNoisy(), [AudioFocusAction.pauseForSystem]);

    final duringPause = AudioFocusStateMachine()
      ..onInterruption(pause, begin: true, stablePlaying: true)
      ..onInterruption(duck, begin: true);
    expect(duringPause.onBecomingNoisy(), [
      AudioFocusAction.restoreGain,
      AudioFocusAction.pauseForSystem,
    ]);
    expect(duringPause.transientPauseActive, isFalse);
    expect(duringPause.resumeAfterTransient, isFalse);
    expect(duringPause.ducked, isFalse);
    expect(duringPause.onInterruption(pause, begin: false), isEmpty);
  });

  test('onPlayingObserved always returns no actions', () {
    machine.onInterruption(pause, begin: true, stablePlaying: true);
    expect(machine.onPlayingObserved(false), isEmpty);
    expect(machine.onPlayingObserved(true), isEmpty);
    expect(machine.onPlayingObserved(true), isEmpty);
    expect(machine.onPlayingObserved(false), isEmpty);
  });

  test('a playing rise during a transient pause hands control to the user', () {
    machine.onInterruption(pause, begin: true, stablePlaying: true);

    // No rise yet: the transient pause and its resume intent survive.
    expect(machine.onPlayingObserved(false), isEmpty);
    expect(machine.transientPauseActive, isTrue);
    expect(machine.resumeAfterTransient, isTrue);

    expect(machine.onPlayingObserved(true), isEmpty);
    expect(machine.lastObservedPlaying, isTrue);
    expect(machine.transientPauseActive, isFalse);
    expect(machine.resumeAfterTransient, isFalse);

    // The interruption end must not auto-resume on top of the user.
    expect(machine.onInterruption(pause, begin: false), isEmpty);
  });

  test(
    'a repeated true is not a rise and does not clear the transient pause',
    () {
      // Already observed playing before the interruption begins.
      machine
        ..onPlayingObserved(true)
        ..onInterruption(pause, begin: true, stablePlaying: true);

      expect(machine.onPlayingObserved(true), isEmpty);
      expect(machine.transientPauseActive, isTrue);
      expect(machine.resumeAfterTransient, isTrue);
      expect(machine.onInterruption(pause, begin: false), [
        AudioFocusAction.resumeForSystem,
      ]);
    },
  );

  test('reset returns to the initial state', () {
    machine
      ..onInterruption(pause, begin: true, stablePlaying: true)
      ..onInterruption(duck, begin: true)
      ..onPlayingObserved(true)
      ..reset();

    expect(machine.resumeAfterTransient, isFalse);
    expect(machine.transientPauseActive, isFalse);
    expect(machine.ducked, isFalse);
    expect(machine.lastObservedPlaying, isFalse);
    expect(machine.onInterruption(duck, begin: false), isEmpty);
    expect(machine.onInterruption(pause, begin: false), isEmpty);
  });
}
