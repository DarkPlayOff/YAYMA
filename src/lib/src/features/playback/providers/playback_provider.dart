import 'dart:async';
import 'dart:io' show Platform;
import 'dart:typed_data';

import 'package:flutter/foundation.dart' show listEquals;
import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';
import 'package:signals_flutter/signals_flutter.dart';
import 'package:yayma/src/app/session.dart';
import 'package:yayma/src/features/core/providers/download_provider.dart';
import 'package:yayma/src/features/core/providers/notification_provider.dart';
import 'package:yayma/src/features/core/providers/visual_effects_provider.dart';
import 'package:yayma/src/features/core/services/app_error.dart';
import 'package:yayma/src/features/core/services/debouncer.dart';
import 'package:yayma/src/features/core/services/rust_bridge.dart';
import 'package:yayma/src/features/core/theme/app_theme.dart';
import 'package:yayma/src/features/playback/theme/cover_palette.dart';
import 'package:yayma/src/features/rooms/providers/room_provider.dart';
import 'package:yayma/src/rust/lib.dart';
import 'package:yayma/src/rust_models.dart';

// Actions live in their own library; re-exported so existing importers of
// this file keep seeing `PlaybackController` without an extra import.
export 'playback_controller.dart';

// Player state signals
final FlutterSignal<PlaybackState?> playerStateSignal = signal<PlaybackState?>(
  null,
);
final FlutterSignal<PlaybackProgressDto?> playerProgressSignal =
    signal<PlaybackProgressDto?>(null);
final FlutterSignal<F32Array26> vibeTickSignal = signal<F32Array26>(
  F32Array26.init(),
);

final FlutterSignal<AudioQuality> audioQualitySignal = signal<AudioQuality>(
  AudioQuality.normal,
);

/// Crossfade toggle: on = fixed-length overlap between tracks, off = strict
/// gapless transition without overlap. Mirrors the persisted Rust setting;
/// the audio engine reads the same value through its own signals.
final FlutterSignal<bool> crossfadeEnabledSignal = signal(true);

/// "Меньше ИИ": ask Yandex for fewer AI-generated tracks in recommendations.
final FlutterSignal<bool> aiContentReductionSignal = signal(false);

/// FckCensor: automatic uncensored substitutions (remote list + manual).
final FlutterSignal<bool> fckEnabledSignal = signal(true);

/// FckCensor lite mode: only audio replacements apply, no metadata patches.
final FlutterSignal<bool> fckLiteModeSignal = signal(false);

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

  // The Android UI has no wave shader, so keep Rust from computing ticks
  // for a frame nobody draws.
  if (Platform.isAndroid) {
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
  if (!Platform.isAndroid) return;
  await _wifiLockChannel
      .invokeMethod('requestIgnoreBatteryOptimizations')
      .catchError((_) {});
}

final EffectCleanup _wifiLockEffect = effect(() {
  if (!Platform.isAndroid) return;

  final state = playerStateSignal();
  final shouldHold =
      (state?.isBuffering ?? false) || (state?.isPlaying ?? false);

  if (shouldHold) {
    unawaited(_wifiLockChannel.invokeMethod('acquire').catchError((e) {}));
  } else {
    unawaited(_wifiLockChannel.invokeMethod('release').catchError((e) {}));
  }
});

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

final EffectCleanup _stablePlayingEffect = effect(() {
  if (isPlayingSignal()) {
    userPausePending = false;
    _stablePlayingDebouncer.cancel();
    stablePlayingSignal.value = true;
    return;
  }
  if (!stablePlayingSignal.peek()) return;
  if (userPausePending) {
    userPausePending = false;
    _stablePlayingDebouncer.cancel();
    stablePlayingSignal.value = false;
    return;
  }
  // runOnce: repeated false pushes must not restart the countdown.
  _stablePlayingDebouncer.runOnce(
    () => stablePlayingSignal.value = false,
    stablePlayingDelay,
  );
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

// Signal for audio output devices
final FlutterSignal<List<AudioDeviceDto>> audioDevicesSignal =
    signal<List<AudioDeviceDto>>([]);
final FlutterSignal<String?> selectedAudioDeviceSignal = signal<String?>(null);

Future<void> refreshAudioDevices() async {
  final ctx = appContextSignal.value;
  if (ctx == null) return;
  audioDevicesSignal.value = await ctx.getAudioDevices();
}

Future<void> setAudioDevice(String? deviceId) async {
  // Mirrors the Rust side, which commits its selection only after the
  // engine switch succeeds: write the signal after the call, not before,
  // so the menu never claims a device the engine did not accept.
  final ok = await runRustAction(
    (ctx) => ctx.setAudioDevice(deviceId: deviceId),
  );
  if (ok) {
    selectedAudioDeviceSignal.value = deviceId;
  }
}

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
  if (Platform.isAndroid) return; // no wave shader on Android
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
  }, const Duration(seconds: 3));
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

final FlutterSignal<EqualizerDto?> equalizerSignal = signal<EqualizerDto?>(
  null,
);
final FlutterSignal<List<AudioEffectDto>> audioEffectsSignal =
    signal<List<AudioEffectDto>>([]);

Future<void> refreshEqualizer() async {
  final eq = await runRustFetch<EqualizerDto>((ctx) => ctx.getEqualizer());
  if (eq != null) equalizerSignal.value = eq;
}

Future<void> refreshAudioEffects() async {
  final effects = await runRustFetch<List<AudioEffectDto>>(
    (ctx) => ctx.getAudioEffects(),
  );
  if (effects != null) audioEffectsSignal.value = effects;
}

// A stale "paused by me" must not survive into the next room.
final EffectCleanup _roomLocalPauseResetEffect = effect(() {
  if (roomSessionSignal.value?.role != RoomRole.listener) {
    localRoomPause = false;
  }
});
