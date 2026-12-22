import 'package:flutter_test/flutter_test.dart';
import 'package:yayma/src/features/playback/providers/playback_provider.dart';
import 'package:yayma/src/rust_models.dart';

PlaybackState _state({
  int volume = 100,
  bool isPlaying = true,
  String title = 'Track',
  bool liked = false,
}) => PlaybackState(
  isPlaying: isPlaying,
  isBuffering: false,
  volume: volume,
  repeatMode: RepeatModeDto.none,
  isShuffled: false,
  queueCount: 1,
  queueIndex: 0,
  queueRevision: 0,
  currentTrack: SimpleTrackDto(
    id: 't1',
    title: title,
    artists: [const TrackArtistDto(id: 'a1', name: 'Artist')],
    durationMs: 180000,
    isLiked: liked,
    isDisliked: false,
    isSpoofed: false,
  ),
  currentWaveSeeds: const [],
  canResetWave: false,
);

void main() {
  tearDown(() => playerStateSignal.value = null);

  test('metadata and current track do not notify on volume/pause ticks', () {
    var trackCalls = 0;
    var metaCalls = 0;
    final stopTrack = currentTrackSignal.subscribe((_) => trackCalls++);
    final stopMeta = trackMetadataSignal.subscribe((_) => metaCalls++);
    addTearDown(stopTrack);
    addTearDown(stopMeta);

    playerStateSignal.value = _state();
    expect(trackCalls, greaterThan(0));
    expect(metaCalls, greaterThan(0));
    final beforeTrackCalls = trackCalls;
    final beforeMetaCalls = metaCalls;

    playerStateSignal.value = _state(volume: 50, isPlaying: false);
    expect(trackCalls, beforeTrackCalls);
    expect(metaCalls, beforeMetaCalls);

    playerStateSignal.value = _state(liked: true);
    expect(metaCalls, beforeMetaCalls);

    playerStateSignal.value = _state(title: 'Next');
    expect(trackCalls, greaterThan(beforeTrackCalls));
    expect(metaCalls, greaterThan(beforeMetaCalls));
  });
}
