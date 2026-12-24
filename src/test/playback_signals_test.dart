import 'package:flutter_test/flutter_test.dart';
import 'package:yayma/src/features/playback/providers/playback_provider.dart';
import 'package:yayma/src/rust_models.dart';

PlaybackState _state({
  int volume = 100,
  bool isPlaying = true,
  bool isShuffled = false,
  RepeatModeDto repeat = RepeatModeDto.none,
  int queueCount = 1,
  int queueIndex = 0,
  int queueRevision = 0,
  String trackId = 't1',
  bool liked = false,
  bool disliked = false,
  List<String> seeds = const [],
  bool canResetWave = false,
}) => PlaybackState(
  isPlaying: isPlaying,
  isBuffering: false,
  volume: volume,
  repeatMode: repeat,
  isShuffled: isShuffled,
  queueCount: queueCount,
  queueIndex: queueIndex,
  queueRevision: queueRevision,
  currentTrack: SimpleTrackDto(
    id: trackId,
    title: 'Track',
    artists: const [],
    durationMs: 180000,
    isLiked: liked,
    isDisliked: disliked,
    isSpoofed: false,
  ),
  currentWaveSeeds: seeds,
  canResetWave: canResetWave,
);

void main() {
  tearDown(() {
    playerStateSignal.value = null;
    playerProgressSignal.value = null;
  });

  test('derived signals fall back to defaults with no state', () {
    expect(playerVolumeSignal(), 100);
    expect(isPlayingSignal(), isFalse);
    expect(isShuffledSignal(), isFalse);
    expect(repeatModeSignal(), RepeatModeDto.none);
    expect(isLikedSignal(), isFalse);
    expect(isDislikedSignal(), isFalse);
    expect(currentTrackIdSignal(), isNull);
    expect(queueCountSignal(), 0);
    expect(queueIndexSignal(), 0);
    expect(queueRevisionSignal(), 0);
    expect(isWaveActiveSignal(), isFalse);
    expect(waveCanResetSignal(), isFalse);
    expect(playerPositionMsSignal(), 0);
    // Duration defaults to 1 (not 0) so consumers dividing by it stay safe.
    expect(trackProgressSignal().durationMs, 1);
    expect(trackProgressSignal().positionMs, 0);
  });

  test('derived signals pass state through', () {
    playerStateSignal.value = _state(
      volume: 42,
      isShuffled: true,
      repeat: RepeatModeDto.all,
      queueCount: 7,
      queueIndex: 3,
      queueRevision: 9,
      trackId: 't9',
      liked: true,
      disliked: true,
      seeds: const ['mood:1'],
      canResetWave: true,
    );

    expect(playerVolumeSignal(), 42);
    expect(isPlayingSignal(), isTrue);
    expect(isShuffledSignal(), isTrue);
    expect(repeatModeSignal(), RepeatModeDto.all);
    expect(isLikedSignal(), isTrue);
    expect(isDislikedSignal(), isTrue);
    expect(currentTrackIdSignal(), 't9');
    expect(queueCountSignal(), 7);
    expect(queueIndexSignal(), 3);
    expect(queueRevisionSignal(), 9);
    expect(isWaveActiveSignal(), isTrue);
    expect(waveCanResetSignal(), isTrue);
  });

  test('progress signals pass the snapshot through', () {
    playerProgressSignal.value = const PlaybackProgressDto(
      positionMs: 1500,
      durationMs: 60000,
    );

    final progress = trackProgressSignal();
    expect(progress.positionMs, 1500);
    expect(progress.durationMs, 60000);
    expect(playerPositionMsSignal(), 1500);
  });

  test('named debounce delays', () {
    expect(stablePlayingDelay, const Duration(seconds: 1));
    expect(bufferingIndicatorDelay, const Duration(seconds: 3));
  });
}
