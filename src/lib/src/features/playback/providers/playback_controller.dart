import 'dart:async';

import 'package:yayma/src/features/core/providers/notification_provider.dart';
import 'package:yayma/src/features/core/services/optimistic.dart';
import 'package:yayma/src/features/core/services/rust_bridge.dart';
import 'package:yayma/src/features/playback/providers/playback_provider.dart';
import 'package:yayma/src/features/rooms/providers/room_provider.dart';
import 'package:yayma/src/rust/api/rooms.dart' as rust;
import 'package:yayma/src/rust_models.dart';

// Global playback control methods
class PlaybackController {
  /// Listeners follow the room, so next/previous/seek are refused up front:
  /// the next snapshot would undo them (drift correction is the backstop for
  /// media keys, which bypass this layer). Pause is allowed.
  static bool get _roomLocked =>
      roomSessionSignal.value?.role == RoomRole.listener;

  static bool _blockedByRoom() {
    if (!_roomLocked) return false;
    showAppWarning('В комнате воспроизведением управляет ведущий');
    return true;
  }

  /// Play after a pause (system or this device's own) rejoins the room.
  /// Returns true when the action was consumed.
  static bool _rejoinRoomIfPaused() {
    if (!_roomLocked || !roomFollowPausedSignal.peek()) return false;
    localRoomPause = false;
    roomFollowPausedSignal.value = false;
    unawaited(rust.roomSetFollowPaused(paused: false));
    if (roomStateSignal.value?.playing == false) {
      showAppWarning('В комнате сейчас пауза');
    }
    return true;
  }

  static Future<void> playTrack(String trackId) {
    if (_blockedByRoom()) return Future.value();
    return runRustAction((ctx) => ctx.playTrack(trackId: trackId));
  }

  static Future<void> playLikedTrack(String trackId) {
    if (_blockedByRoom()) return Future.value();
    return runRustAction((ctx) => ctx.playLikedTrack(trackId: trackId));
  }

  static Future<void> playAlbumTrack(int albumId, String trackId) {
    if (_blockedByRoom()) return Future.value();
    return runRustAction(
      (ctx) => ctx.playAlbumTrack(albumId: albumId, trackId: trackId),
    );
  }

  static Future<void> playArtistTrack(String artistId, String trackId) {
    if (_blockedByRoom()) return Future.value();
    return runRustAction(
      (ctx) => ctx.playArtistTrack(artistId: artistId, trackId: trackId),
    );
  }

  static Future<void> playPlaylistTrack(int uid, int kind, String trackId) {
    if (_blockedByRoom()) return Future.value();
    return runRustAction(
      (ctx) => ctx.playPlaylistTrack(uid: uid, kind: kind, trackId: trackId),
    );
  }

  static Future<void> playPlaylist(int uid, int kind) {
    if (_blockedByRoom()) return Future.value();
    return runRustAction((ctx) => ctx.playPlaylist(uid: uid, kind: kind));
  }

  static Future<void> togglePlay() {
    if (_rejoinRoomIfPaused()) return Future.value();
    // Decide from what the button shows, not from Rust's momentary flag: while
    // a track is being swapped Rust reports isPlaying=false, so a plain toggle
    // would resume instead of pausing the track the user is looking at.
    if (stablePlayingSignal.peek()) return pause();
    if (_blockedByRoom()) return Future.value();
    userPausePending = false;
    return runRustAction((ctx) => ctx.play());
  }

  static Future<void> play() {
    if (_rejoinRoomIfPaused()) return Future.value();
    if (_blockedByRoom()) return Future.value();
    return _playNow();
  }

  static Future<void> pause() {
    // A listener may pause: the room keeps playing, this device does not.
    // Following is suspended until play, which rejoins at the host position.
    if (_roomLocked) {
      if (!stablePlayingSignal.peek()) return Future.value();
      return _pauseInRoom();
    }
    return _pauseNow();
  }

  /// Pauses this device without leaving the room. Following is suspended so
  /// the 1 s sync cannot resume it.
  static Future<void> _pauseInRoom() async {
    localRoomPause = true;
    roomFollowPausedSignal.value = true;
    await rust.roomSetFollowPaused(paused: true);
    await _pauseNow();
  }

  static Future<void> _playNow() {
    userPausePending = false;
    return runRustAction((ctx) => ctx.play());
  }

  static Future<void> _pauseNow() {
    final wasPlaying = stablePlayingSignal.peek();
    if (wasPlaying) userPausePending = true;
    return runRustAction((ctx) => ctx.pause()).then((ok) {
      if (wasPlaying && !ok) userPausePending = false;
    });
  }

  /// A system interruption (call, focus loss, unplugged headphones) must pause
  /// even a room listener. Room following is suspended first, otherwise the
  /// 1 s sync would resume over the interruption.
  static Future<void> pauseForSystem() async {
    // The listener already paused on purpose; a call must not change that.
    if (localRoomPause) return;
    if (_roomLocked) {
      await rust.roomSetFollowPaused(paused: true);
      roomFollowPausedSignal.value = true;
      // Even with the playing flag false, a room-driven load may be in
      // flight; Pause makes it land paused instead of starting mid-call.
      await _pauseNow();
      return;
    }
    // No playing-flag guard: during a load or a track swap isPlaying is
    // false, yet the track would start mid-call. Pause arms pause_requested
    // so the load lands paused.
    await _pauseNow();
  }

  /// Ends an interruption that paused playback: a listener only resumes when
  /// the room is playing (the next sync tick), other devices resume locally.
  static Future<void> resumeForSystem() async {
    if (_roomLocked) {
      if (localRoomPause) return;
      await rust.roomSetFollowPaused(paused: false);
      roomFollowPausedSignal.value = false;
      return;
    }
    await _playNow();
  }

  /// Ends an interruption that did not pause playback, so a listener is not
  /// left out of sync when the room later starts.
  static Future<void> releaseSystemPause() async {
    if (!_roomLocked || localRoomPause) return;
    await rust.roomSetFollowPaused(paused: false);
    roomFollowPausedSignal.value = false;
  }

  static Future<void> next() {
    if (_blockedByRoom()) return Future.value();
    return runRustAction((ctx) => ctx.nextTrack());
  }

  static Future<void> prev() {
    if (_blockedByRoom()) return Future.value();
    return runRustAction((ctx) => ctx.previousTrackOrRestart());
  }

  /// Always moves to the previous queue track, unlike [prev] which restarts
  /// the current track once it has been playing for a while.
  static Future<void> previousTrack() {
    if (_blockedByRoom()) return Future.value();
    return runRustAction((ctx) => ctx.skipToPreviousTrack());
  }

  /// Jumps straight to the queue track at absolute [index]. No optimistic
  /// updates: Rust emits PlaybackStateChanged, which refreshes
  /// [playerStateSignal] and (via the queueRevision bump)
  /// [queueNeighborhoodSignal].
  static Future<void> jumpToQueueIndex(int index) {
    if (_blockedByRoom()) return Future.value();
    return runRustAction((ctx) => ctx.queueJumpTo(index: index));
  }

  /// Removes the queue track at absolute [index]. The queue list refetches
  /// itself through the queueRevision bump in the emitted state.
  static Future<void> removeFromQueueAt(int index) =>
      runRustAction((ctx) => ctx.queueRemoveAt(index: index));

  /// Moves the queue track from absolute index [from] to [to]. [to] is the
  /// final position of the item in the list after the removal, matching the
  /// `onReorderItem` semantics used by the queue panel.
  static Future<bool> reorderQueue(int from, int to) =>
      runRustAction((ctx) => ctx.queueReorder(from: from, to: to));

  /// Appends [trackId] to the end of the playback queue. Returns whether the
  /// call succeeded, so callers can show their own success feedback.
  static Future<bool> addTrackToQueue(String trackId) =>
      runRustAction((ctx) => ctx.queueAddLast(trackId: trackId));

  /// Drops every upcoming track; the current one keeps playing. The queue
  /// list refetches itself through the queueRevision bump in the emitted
  /// state.
  static Future<bool> clearQueue() => runRustAction((ctx) => ctx.queueClear());

  static Future<void> toggleShuffle() {
    if (_blockedByRoom()) return Future.value();
    return runRustAction((ctx) => ctx.toggleShuffle());
  }

  static Future<void> toggleRepeat() {
    if (_blockedByRoom()) return Future.value();
    return runRustAction((ctx) => ctx.toggleRepeatMode());
  }

  /// Sets the repeat mode to an exact value instead of cycling it. Used where
  /// the target mode is known precisely, e.g. the Android media notification
  /// (AudioServiceRepeatMode has none/all/one and no toggle semantics).
  static Future<void> setRepeatMode(RepeatModeDto mode) {
    if (_blockedByRoom()) return Future.value();
    return runRustAction((ctx) => ctx.setRepeatMode(mode: mode));
  }

  /// Enables or disables shuffle directly instead of toggling, mirroring
  /// [setRepeatMode] for the Android media notification.
  static Future<void> setShuffle({required bool enabled}) {
    if (_blockedByRoom()) return Future.value();
    return runRustAction((ctx) => ctx.setShuffle(enabled: enabled));
  }

  /// Stops playback. Blocked for room listeners like the other transport
  /// actions, unless [force] is set: teardown paths (logout, the media
  /// notification's stop) stop playback even for a listener.
  static Future<void> stop({bool force = false}) {
    if (!force && _blockedByRoom()) return Future.value();
    return runRustAction((ctx) => ctx.stop());
  }

  static Future<void> toggleDislike({required String trackId}) =>
      runRustAction((ctx) => ctx.toggleDislike(trackId: trackId));

  static Future<void> startTrackWave(String trackId, [String? title]) {
    if (_blockedByRoom()) return Future.value();
    return runRustAction(
      (ctx) => ctx.startTrackWave(trackId: trackId, title: title),
    );
  }

  static Future<void> changeVolume(int volume) =>
      runRustAction((ctx) => ctx.setVolume(volume: volume));
  static Future<void> changeTransientVolumeGain(int gain) =>
      runRustAction((ctx) => ctx.setTransientVolumeGain(gain: gain));

  static Future<void> seekTo(Duration duration) async {
    if (_blockedByRoom()) return;
    // Optimistic update so the timeline stays at the new position even while
    // paused (progress events only tick during playback, and the seek echo
    // from Rust may take a moment to arrive). Rolls back on failure.
    final current = playerProgressSignal.peek();
    if (current == null) {
      await runRustAction(
        (ctx) => ctx.seek(positionMs: duration.inMilliseconds),
      );
      return;
    }
    final pos = duration.inMilliseconds.clamp(0, current.durationMs);
    await optimisticSignal(
      playerProgressSignal,
      PlaybackProgressDto(positionMs: pos, durationMs: current.durationMs),
      () => runRustAction((ctx) => ctx.seek(positionMs: pos)),
    );
  }

  static Future<void> setQuality(AudioQuality quality) =>
      runRustAction((ctx) async {
        await ctx.setAudioQuality(quality: quality);
        audioQualitySignal.value = quality;
      });

  static Future<void> setEqualizerEnabled({required bool enabled}) =>
      runRustAction((ctx) async {
        equalizerSignal.value = await ctx.setEqualizerEnabled(enabled: enabled);
      });

  static Future<void> setEqualizerBand(int index, double gainDb) =>
      runRustAction((ctx) async {
        equalizerSignal.value = await ctx.setEqualizerBand(
          index: index,
          gainDb: gainDb,
        );
      });

  static Future<void> resetEqualizer() => runRustAction((ctx) async {
    equalizerSignal.value = await ctx.resetEqualizer();
  });

  static Future<void> setEffectEnabled(String id, {required bool enabled}) =>
      runRustAction((ctx) async {
        _upsertEffect(await ctx.setEffectEnabled(id: id, enabled: enabled));
      });

  static Future<void> setEffectParam(String id, int index, double value) =>
      runRustAction((ctx) async {
        _upsertEffect(
          await ctx.setEffectParam(id: id, index: index, value: value),
        );
      });

  static Future<void> resetEffect(String id) => runRustAction((ctx) async {
    _upsertEffect(await ctx.resetEffect(id: id));
  });

  static void _upsertEffect(AudioEffectDto effect) {
    final effects = [...audioEffectsSignal.value];
    final index = effects.indexWhere((e) => e.id == effect.id);
    if (index == -1) {
      effects.add(effect);
    } else {
      effects[index] = effect;
    }
    effects.sort((a, b) => a.name.compareTo(b.name));
    audioEffectsSignal.value = effects;
  }
}
