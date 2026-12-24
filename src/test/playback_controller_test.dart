import 'package:flutter_test/flutter_test.dart';
import 'package:yayma/src/app/session.dart';
import 'package:yayma/src/features/core/providers/notification_provider.dart';
import 'package:yayma/src/features/playback/providers/playback_provider.dart';
import 'package:yayma/src/features/rooms/providers/room_provider.dart';
import 'package:yayma/src/rust_models.dart';

// With appContextSignal null, runRustAction returns false without touching
// Rust (see rust_bridge.dart), so every test below exercises the Dart-side
// optimistic / guard logic only.
const _roomWarning = 'В комнате воспроизведением управляет ведущий';
const RoomSession _listener = (code: 'ABC123', role: RoomRole.listener);

PlaybackState _state({bool isPlaying = false}) => PlaybackState(
  isPlaying: isPlaying,
  isBuffering: false,
  volume: 100,
  repeatMode: RepeatModeDto.none,
  isShuffled: false,
  queueCount: 1,
  queueIndex: 0,
  queueRevision: 0,
  currentWaveSeeds: const [],
  canResetWave: false,
);

void _expectRoomWarning() {
  expect(appNotificationSignal.value?.level, AppNotificationLevel.warning);
  expect(appNotificationSignal.value?.message, _roomWarning);
}

void _expectStillListener() {
  expect(roomSessionSignal.value?.code, 'ABC123');
  expect(roomSessionSignal.value?.role, RoomRole.listener);
}

void _resetSignals() {
  appContextSignal.value = null;
  playerProgressSignal.value = null;
  playerStateSignal.value = null;
  stablePlayingSignal.value = false;
  userPausePending = false;
  localRoomPause = false;
  roomSessionSignal.value = null;
  roomFollowPausedSignal.value = false;
  roomStateSignal.value = null;
  appNotificationSignal.value = null;
}

void main() {
  setUp(_resetSignals);
  tearDown(_resetSignals);

  group('seekTo', () {
    const original = PlaybackProgressDto(positionMs: 10000, durationMs: 60000);

    test('rolls back the optimistic position when the seek fails', () async {
      playerProgressSignal.value = original;

      await PlaybackController.seekTo(const Duration(seconds: 30));

      expect(playerProgressSignal.value, original);
    });

    test('clamps the optimistic position to the track bounds', () async {
      playerProgressSignal.value = original;

      // The optimistic value is set synchronously, before the action's
      // future completes, so the clamp is observable mid-flight.
      final beyondEnd = PlaybackController.seekTo(const Duration(seconds: 120));
      expect(playerProgressSignal.value?.positionMs, 60000);
      await beyondEnd;
      expect(playerProgressSignal.value, original);

      final beforeStart = PlaybackController.seekTo(
        const Duration(seconds: -5),
      );
      expect(playerProgressSignal.value?.positionMs, 0);
      await beforeStart;
      expect(playerProgressSignal.value, original);
    });

    test(
      'with no progress snapshot it stays null and does not throw',
      () async {
        expect(playerProgressSignal.value, isNull);

        final pending = PlaybackController.seekTo(const Duration(seconds: 30));
        expect(playerProgressSignal.value, isNull);
        await pending;

        expect(playerProgressSignal.value, isNull);
      },
    );

    test('a room listener is blocked before any optimistic update', () async {
      playerProgressSignal.value = original;
      roomSessionSignal.value = _listener;

      final pending = PlaybackController.seekTo(const Duration(seconds: 30));
      expect(playerProgressSignal.value, original);
      _expectRoomWarning();
      await pending;

      expect(playerProgressSignal.value, original);
      _expectStillListener();
    });
  });

  group('room guard', () {
    setUp(() {
      playerStateSignal.value = _state();
      roomSessionSignal.value = _listener;
    });

    test('toggleShuffle is a no-op for a listener', () async {
      await PlaybackController.toggleShuffle();

      expect(isShuffledSignal(), isFalse);
      _expectRoomWarning();
      _expectStillListener();
    });

    test('toggleRepeat is a no-op for a listener', () async {
      await PlaybackController.toggleRepeat();

      expect(repeatModeSignal(), RepeatModeDto.none);
      _expectRoomWarning();
      _expectStillListener();
    });

    test('next is a no-op for a listener', () async {
      await PlaybackController.next();

      _expectRoomWarning();
      _expectStillListener();
    });

    test('stop without force is a no-op for a listener', () async {
      await PlaybackController.stop();

      _expectRoomWarning();
      _expectStillListener();
    });

    test('stop(force: true) bypasses the room guard', () async {
      // force reaches runRustAction, which fails silently with no context:
      // no warning is the observable difference from the blocked path.
      await PlaybackController.stop(force: true);

      expect(appNotificationSignal.value, isNull);
      _expectStillListener();
    });

    test('a host is not blocked', () async {
      roomSessionSignal.value = (code: 'ABC123', role: RoomRole.host);

      await PlaybackController.toggleShuffle();

      expect(appNotificationSignal.value, isNull);
      expect(roomSessionSignal.value?.role, RoomRole.host);
    });
  });

  group('togglePlay', () {
    // stablePlayingSignal is a plain signal, so it can be forced directly;
    // togglePlay decides from it, not from the raw isPlayingSignal.

    test(
      'stable-playing pauses even when raw isPlaying is momentarily false',
      () async {
        playerStateSignal.value = _state();
        stablePlayingSignal.value = true;
        expect(isPlayingSignal(), isFalse);
        expect(stablePlayingSignal.peek(), isTrue);

        final pending = PlaybackController.togglePlay();
        // The pause path arms userPausePending synchronously; the failed
        // (no-context) pause rolls it back once the future completes.
        expect(userPausePending, isTrue);
        await pending;

        expect(userPausePending, isFalse);
        expect(appNotificationSignal.value, isNull);
      },
    );

    test('not stable-playing plays instead of pausing', () async {
      playerStateSignal.value = _state();
      stablePlayingSignal.value = false;

      final pending = PlaybackController.togglePlay();
      expect(userPausePending, isFalse);
      await pending;

      expect(userPausePending, isFalse);
      expect(appNotificationSignal.value, isNull);
    });

    test('the raw isPlaying flag alone does not trigger a pause', () async {
      playerStateSignal.value = _state(isPlaying: true);
      stablePlayingSignal.value = false;
      expect(isPlayingSignal(), isTrue);

      final pending = PlaybackController.togglePlay();
      expect(userPausePending, isFalse);
      await pending;

      expect(userPausePending, isFalse);
      expect(appNotificationSignal.value, isNull);
    });
  });
}
