part of 'playback_provider.dart';

/// How long buffering must stall before the indicator appears, so short
/// hiccups don't flicker it.
const Duration bufferingIndicatorDelay = Duration(seconds: 3);

// Player state signals
final FlutterSignal<PlaybackState?> playerStateSignal = signal<PlaybackState?>(
  null,
);
final FlutterSignal<PlaybackProgressDto?> playerProgressSignal =
    signal<PlaybackProgressDto?>(null);
final FlutterSignal<F32Array26> vibeTickSignal = signal<F32Array26>(
  F32Array26.init(),
);

// Signal for current track ID only
final FlutterComputed<String?> currentTrackIdSignal = computed(
  () => playerStateSignal.value?.currentTrack?.id,
  options: const ComputedOptions(name: 'currentTrackIdSignal'),
);

// FFI hands over a fresh DTO (with fresh artist lists) on every state event,
// so DTO `==` misses unchanged tracks. Reuse the previous value when fields
// match, otherwise volume/pause ticks would notify every metadata listener.
bool _sameTrack(SimpleTrackDto? a, SimpleTrackDto? b) {
  if (identical(a, b)) return true;
  if (a == null || b == null) return false;
  return a.id == b.id &&
      a.title == b.title &&
      a.version == b.version &&
      listEquals(a.artists, b.artists) &&
      a.album == b.album &&
      a.albumId == b.albumId &&
      a.durationMs == b.durationMs &&
      a.coverUrl == b.coverUrl &&
      a.isLiked == b.isLiked &&
      a.isDisliked == b.isDisliked &&
      a.isSpoofed == b.isSpoofed;
}

SimpleTrackDto? _lastCurrentTrack;

// Signal for the current track only
final FlutterComputed<SimpleTrackDto?> currentTrackSignal = computed(() {
  final track = playerStateSignal.value?.currentTrack;
  if (_sameTrack(track, _lastCurrentTrack)) return _lastCurrentTrack;
  return _lastCurrentTrack = track;
}, options: const ComputedOptions(name: 'currentTrackSignal'));

// Signal for volume only
final FlutterComputed<int> playerVolumeSignal = computed(
  () => playerStateSignal.value?.volume ?? 100,
  options: const ComputedOptions(name: 'playerVolumeSignal'),
);

// Signal for playback status only
final FlutterComputed<bool> isPlayingSignal = computed(
  () => playerStateSignal.value?.isPlaying ?? false,
  options: const ComputedOptions(name: 'isPlayingSignal'),
);

// A track switch briefly reports `isPlaying = false` while the engine swaps
// sources. Propagating that directly flickers the play/pause button and
// shrinks the cover for the length of the transition. [stablePlayingSignal]
// delays every false transition by [stablePlayingDelay]: if playback resumes
// within the window, the pause never becomes visible. A pause the user asked
// for flushes the delay immediately (see PlaybackController.togglePlay
// and PlaybackController.pause in playback_controller.dart).
const Duration stablePlayingDelay = Duration(seconds: 1);
final FlutterSignal<bool> stablePlayingSignal = signal(false);
final Debouncer _stablePlayingDebouncer = Debouncer();
// Set when the user asks for a pause, so the matching false transition skips
// the delay instead of leaving the button unresponsive for a second.
bool userPausePending = false;

/// True while the listener paused on purpose, unlike a system interruption:
/// a call ending must not resume their music, only play does. Shared with
/// PlaybackController, which sets it on pause and reads it on interruptions.
bool localRoomPause = false;

/// Pure decision behind [_stablePlayingEffect]: what the visible playing
/// value should be, given the currently shown [current] value, the latest
/// raw [sample], and how long that sample has [held].
///
/// A true sample shows immediately. A false sample keeps [current] while it
/// has held for less than [delay], drops to false once held for at least
/// [delay], and drops immediately when [flush] is set (a user-requested
/// pause) or when [current] is already false.
bool stableValueAfter({
  required bool current,
  required bool sample,
  required Duration held,
  bool flush = false,
  Duration delay = stablePlayingDelay,
}) {
  if (sample) return true;
  if (!current || flush) return false;
  return held < delay;
}

final EffectCleanup _stablePlayingEffect = effect(() {
  final sample = isPlayingSignal();
  final current = stablePlayingSignal.peek();
  // A user pause flushes only a visible true; like a true sample it clears
  // the pending flag, while an already-false sample leaves it untouched.
  final flush = !sample && current && userPausePending;
  if (sample || flush) userPausePending = false;
  final next = stableValueAfter(
    current: current,
    sample: sample,
    held: Duration.zero,
    flush: flush,
  );
  stablePlayingSignal.value = next;
  if (next && !sample) {
    // runOnce: repeated false pushes must not restart the countdown. The
    // timer firing is the sample having held for the full delay.
    _stablePlayingDebouncer.runOnce(() {
      stablePlayingSignal.value = stableValueAfter(
        current: stablePlayingSignal.peek(),
        sample: false,
        held: stablePlayingDelay,
      );
    }, stablePlayingDelay);
  } else {
    _stablePlayingDebouncer.cancel();
  }
});

// Shuffle signal
final FlutterComputed<bool> isShuffledSignal = computed(
  () => playerStateSignal.value?.isShuffled ?? false,
  options: const ComputedOptions(name: 'isShuffledSignal'),
);

// Repeat mode signal
final FlutterComputed<RepeatModeDto> repeatModeSignal = computed(
  () => playerStateSignal.value?.repeatMode ?? RepeatModeDto.none,
  options: const ComputedOptions(name: 'repeatModeSignal'),
);

// Signals for liking/disliking the current track
final FlutterComputed<bool> isLikedSignal = computed(
  () => playerStateSignal.value?.currentTrack?.isLiked ?? false,
  options: const ComputedOptions(name: 'isLikedSignal'),
);

final FlutterComputed<bool> isDislikedSignal = computed(
  () => playerStateSignal.value?.currentTrack?.isDisliked ?? false,
  options: const ComputedOptions(name: 'isDislikedSignal'),
);

// Signal for current wave seeds
final FlutterComputed<List<String>> currentWaveSeedsSignal = computed(
  () => playerStateSignal.value?.currentWaveSeeds ?? [],
  options: const ComputedOptions(name: 'currentWaveSeedsSignal'),
);

/// True while the queue is owned by the rotor session ("Моя волна"):
/// shuffle/repeat are disabled there, desktop-client parity.
final FlutterComputed<bool> isWaveActiveSignal = computed(
  () => currentWaveSeedsSignal().isNotEmpty,
  options: const ComputedOptions(name: 'isWaveActiveSignal'),
);

/// Whether the wave differs from the default seed and can be reset.
final FlutterComputed<bool> waveCanResetSignal = computed(
  () => playerStateSignal.value?.canResetWave ?? false,
  options: const ComputedOptions(name: 'waveCanResetSignal'),
);

/// Active non-catalog station chip resolved by Rust (seed parsing, labels).
final FlutterComputed<StationItemDto?> waveActiveExtraStationSignal = computed(
  () => playerStateSignal.value?.activeExtraStation,
  options: const ComputedOptions(name: 'waveActiveExtraStationSignal'),
);

// Track metadata (static data only)
typedef _TrackMetadata = ({
  String? id,
  String title,
  String? version,
  List<TrackArtistDto> artists,
  String? album,
  int? albumId,
  String? coverUrl,
  int durationMs,
  String? codec,
  int? bitrateKbps,
  int? bitsPerSample,
  bool isSpoofed,
});
_TrackMetadata? _lastTrackMetadata;

final FlutterComputed<
  ({
    String? id,
    String title,
    String? version,
    List<TrackArtistDto> artists,
    String? album,
    int? albumId,
    String? coverUrl,
    int durationMs,
    String? codec,
    int? bitrateKbps,
    int? bitsPerSample,
    bool isSpoofed,
  })
>
trackMetadataSignal = computed(() {
  final state = playerStateSignal.value;
  final rawCodec = state?.codec;
  // Yandex serves FLAC/AAC in an MP4 container ("flac-mp4"/"aac-mp4");
  // the container is not part of what the user picked, so display the
  // codec alone.
  final codec = rawCodec != null && rawCodec.toLowerCase().endsWith('-mp4')
      ? rawCodec.substring(0, rawCodec.length - 4)
      : rawCodec;
  final next = (
    id: state?.currentTrack?.id,
    title: state?.currentTrack?.title ?? 'Тишина',
    version: state?.currentTrack?.version,
    artists: state?.currentTrack?.artists ?? <TrackArtistDto>[],
    album: state?.currentTrack?.album,
    albumId: state?.currentTrack?.albumId,
    coverUrl: state?.currentTrack?.coverUrl,
    durationMs: state?.currentTrack?.durationMs ?? 0,
    codec: codec,
    bitrateKbps: state?.bitrateKbps,
    bitsPerSample: state?.bitsPerSample,
    isSpoofed: state?.currentTrack?.isSpoofed ?? false,
  );
  final prev = _lastTrackMetadata;
  if (prev != null &&
      prev.id == next.id &&
      prev.title == next.title &&
      prev.version == next.version &&
      listEquals(prev.artists, next.artists) &&
      prev.album == next.album &&
      prev.albumId == next.albumId &&
      prev.coverUrl == next.coverUrl &&
      prev.durationMs == next.durationMs &&
      prev.codec == next.codec &&
      prev.bitrateKbps == next.bitrateKbps &&
      prev.bitsPerSample == next.bitsPerSample &&
      prev.isSpoofed == next.isSpoofed) {
    return prev;
  }
  return _lastTrackMetadata = next;
}, options: const ComputedOptions(name: 'trackMetadataSignal'));

// Track progress (updates frequently)
final FlutterComputed<({double durationMs, double positionMs})>
trackProgressSignal = computed(() {
  final progress = playerProgressSignal.value;
  return (
    durationMs: (progress?.durationMs ?? 1).toDouble(),
    positionMs: (progress?.positionMs ?? 0).toDouble(),
  );
}, options: const ComputedOptions(name: 'trackProgressSignal'));

// Signal for cover URL only to avoid re-calculating on pause/likes
final FlutterComputed<String?> currentCoverUrlSignal = computed(
  () => playerStateSignal.value?.currentTrack?.coverUrl,
);

// Signal for local cover URI from Rust cache
final FutureSignal<Uri?> localCoverUriSignal = computedAsync(() async {
  final url = currentCoverUrlSignal();
  final ctx = appContextSignal.value;
  if (url == null || ctx == null) return null;

  final path = await ctx.getCachedImagePath(url: url);
  if (path != null) return Uri.file(path);
  return Uri.parse(url); // Fallback to remote if not yet cached
}, options: const AsyncSignalOptions(name: 'localCoverUriSignal'));

// Queue shape only: recomputed when the queue size or order changes, not on
// every pause/volume/like, each of which would otherwise copy the whole queue
// over FFI and query the DB again.
final FlutterComputed<int> queueCountSignal = computed(
  () => playerStateSignal.value?.queueCount ?? 0,
  options: const ComputedOptions(name: 'queueCountSignal'),
);

// Queue position only: the queue panel subscribes to this instead of the
// whole playback state, so volume/pause ticks do not rebuild the O(n) list.
final FlutterComputed<int> queueIndexSignal = computed(
  () => playerStateSignal.value?.queueIndex ?? 0,
  options: const ComputedOptions(name: 'queueIndexSignal'),
);

// Playback source context only (for the "Сейчас играет из …" header line).
final FlutterComputed<PlaybackContextDto?> playbackContextSignal = computed(
  () => playerStateSignal.value?.playbackContext,
  options: const ComputedOptions(name: 'playbackContextSignal'),
);

// Queue identity only: bumped by Rust whenever the queue is replaced or
// reordered. Count alone misses a replacement with the same queue length.
final FlutterComputed<int> queueRevisionSignal = computed(
  () => playerStateSignal.value?.queueRevision ?? 0,
  options: const ComputedOptions(name: 'queueRevisionSignal'),
);

/// Narrow neighbourhood of the playhead for the cover-swipe previews:
/// [queueIndex-1 .. queueIndex+1], plus the previous/next tracks already
/// resolved in Rust under the real repeat policy. One call covers both the
/// window and the hints, so they refresh together and cannot drift.
final FutureSignal<QueueNeighborhoodDto> queueNeighborhoodSignal =
    computedAsync(() async {
      final ctx = appContextSignal();
      final queueCount = queueCountSignal();
      queueIndexSignal();
      repeatModeSignal();
      // Refetch when the queue itself changes, including a same-length swap
      // (album A → album B) and a shuffle that reorders the same tracks.
      final _ = queueRevisionSignal();
      if (ctx == null || queueCount == 0) {
        return const QueueNeighborhoodDto(tracks: []);
      }

      return await ctx.queueNeighborhood();
    }, options: const AsyncSignalOptions(name: 'queueNeighborhoodSignal'));

/// Tracks around the playhead, for optimistic like inserts.
final FlutterComputed<List<SimpleTrackDto>> queueTracksSignal = computed(
  () => queueNeighborhoodSignal.value.value?.tracks ?? const [],
  options: const ComputedOptions(name: 'queueTracksSignal'),
);

/// How many upcoming tracks the queue panel fetches and shows at most, like
/// the desktop client caps its queue view. The rest is summarised in a
/// footer line.
const int queueWindowLength = 200;

/// Upcoming queue window for the panel: the [queueWindowLength] tracks after
/// the current one, so large queues are not copied whole on every change.
/// Refetched on queue revisions and on queue position moves (the window
/// follows the playhead).
final FutureSignal<List<SimpleTrackDto>> queueWindowSignal = computedAsync(
  () async {
    final ctx = appContextSignal();
    final count = queueCountSignal();
    final start = queueIndexSignal() + 1;
    // Refetch on queue mutations, same as queueTracksSignal.
    final _ = queueRevisionSignal();
    if (ctx == null || start >= count) return const [];

    return await ctx.queueWindow(offset: start, len: queueWindowLength);
  },
  options: const AsyncSignalOptions(name: 'queueWindowSignal'),
);

/// How many already-played tracks the queue panel keeps visible.
const int queuePlayedWindowLength = 50;

/// Already-played queue window for the panel: up to
/// [queuePlayedWindowLength] tracks right before the playhead. The absolute
/// index of the first track travels with the list, so a stale value (kept
/// while a move refetches) can still be placed correctly.
final FutureSignal<({int start, List<SimpleTrackDto> tracks})>
queuePlayedWindowSignal = computedAsync(() async {
  final ctx = appContextSignal();
  final index = queueIndexSignal();
  // Refetch on queue mutations, same as queueWindowSignal.
  final _ = queueRevisionSignal();
  if (ctx == null || index == 0) {
    return (start: 0, tracks: const <SimpleTrackDto>[]);
  }
  final start = index > queuePlayedWindowLength
      ? index - queuePlayedWindowLength
      : 0;
  return (
    start: start,
    tracks: await ctx.queueWindow(offset: start, len: index - start),
  );
}, options: const AsyncSignalOptions(name: 'queuePlayedWindowSignal'));

// Signal for previous track in queue
final FlutterComputed<SimpleTrackDto?> previousTrackSignal = computed(
  () => queueNeighborhoodSignal().value?.previous,
  options: const ComputedOptions(name: 'previousTrackSignal'),
);

// Signal for next track in queue
final FlutterComputed<SimpleTrackDto?> nextTrackSignal = computed(
  () => queueNeighborhoodSignal().value?.next,
  options: const ComputedOptions(name: 'nextTrackSignal'),
);

// Store color scheme, updated automatically when local cover URI changes
final FlutterSignal<ColorScheme?> colorSchemeSignal = signal<ColorScheme?>(
  null,
);

// ThemeData built together with [colorSchemeSignal], so the app's root build
// only swaps an object instead of running the colour math per track.
final FlutterSignal<ThemeData?> appThemeSignal = signal<ThemeData?>(null);

// Accent color
final FlutterComputed<Color> accentColorSignal = computed(
  () => colorSchemeSignal()?.primary ?? defaultAccentColor,
  options: const ComputedOptions(name: 'accentColorSignal'),
);

// Player bar background color
final FlutterComputed<Color> playerBarColorSignal = computed(
  () => surfaceOverlay(colorSchemeSignal()?.surfaceContainerHighest),
  options: const ComputedOptions(name: 'playerBarColorSignal'),
);

// Sync palette with Rust for Vibe effect
final EffectCleanup _vibePaletteEffect = effect(() {
  if (AppPlatform.isMobile) {
    return; // no wave shader on mobile
  }
  final scheme = colorSchemeSignal();
  final ctx = appContextSignal.value;
  if (scheme != null && ctx != null) {
    unawaited(
      ctx.setVibePalette(colors: Float32List.fromList(vibePalette(scheme))),
    );
  }
});

// Buffering indicator that only shows once the track has been stalled > 3s,
// to avoid flickering on short buffering hiccups.
final Debouncer _bufferingDelayDebouncer = Debouncer();
final FlutterSignal<bool> showBufferingIndicatorSignal = signal(false);
final EffectCleanup _bufferingDelayEffect = effect(() {
  final state = playerStateSignal();
  final stalled = state != null && !state.isPlaying && state.isBuffering;

  if (!stalled) {
    _bufferingDelayDebouncer.cancel();
    showBufferingIndicatorSignal.value = false;
    return;
  }

  _bufferingDelayDebouncer.runOnce(() {
    showBufferingIndicatorSignal.value = true;
  }, bufferingIndicatorDelay);
});

// Windows taskbar thumbnail toolbar is handled natively in Rust
// (src/rust/src/audio/taskbar.rs): button state is derived from audio signals
// there, and WM_COMMAND actions go straight to the audio actor / library
// logic without crossing the FFI boundary.

// Track position from progress
final FlutterComputed<double> playerPositionMsSignal = computed(
  () => (playerProgressSignal.value?.positionMs ?? 0).toDouble(),
  options: const ComputedOptions(name: 'playerPositionMsSignal'),
);

final FlutterSignal<bool> showLyricsSignal = signal<bool>(false);
final FlutterSignal<bool> hideLyricsOverlaySignal = signal<bool>(false);

/// True while the lyrics text for the currently displayed track is still
/// being fetched, or once fetched turns out empty. Used to keep the
/// background scrim off in both cases — dimming only comes back once
/// actual lyrics lines have loaded.
final FlutterSignal<bool> lyricsSuppressDimSignal = signal<bool>(false);

// Reset overlay visibility on track change
final EffectCleanup _lyricsOverlayResetEffect = effect(() {
  currentTrackIdSignal(); // Just call to track dependency
  hideLyricsOverlaySignal.value = false;
  lyricsSuppressDimSignal.value = false;
});

// A stale "paused by me" must not survive into the next room.
final EffectCleanup _roomLocalPauseResetEffect = effect(() {
  if (roomSessionSignal.value?.role != RoomRole.listener) {
    localRoomPause = false;
  }
});
