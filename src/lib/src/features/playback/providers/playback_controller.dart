import 'dart:async';

import 'package:yayma/src/features/core/providers/notification_provider.dart';
import 'package:yayma/src/features/core/services/rust_bridge.dart';
import 'package:yayma/src/features/core/utils/track_ids.dart';
import 'package:yayma/src/features/library/providers/library_provider.dart';
import 'package:yayma/src/features/playback/providers/playback_provider.dart';
import 'package:yayma/src/features/rooms/providers/room_provider.dart';
import 'package:yayma/src/rust/api/audio_fx.dart' as rust;
import 'package:yayma/src/rust/api/library.dart' as rust;
import 'package:yayma/src/rust/api/models.dart';
import 'package:yayma/src/rust/api/playback.dart' as rust;
import 'package:yayma/src/rust/api/rooms.dart' as rust;

// Global playback control methods
class PlaybackController {
  /// Listeners follow the room, so next/previous/seek are refused up front:
  /// the next snapshot would undo them (drift correction is the backstop for
  /// media keys, which bypass this layer). Pause is allowed.
  static bool get _roomLocked => roomSessionSignal.value?.role == 'listener';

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
    return runRustAction((ctx) => rust.playTrack(ctx: ctx, trackId: trackId));
  }

  static Future<void> playLikedTrack(String trackId) {
    if (_blockedByRoom()) return Future.value();
    return runRustAction(
      (ctx) => rust.playLikedTrack(ctx: ctx, trackId: trackId),
    );
  }

  static Future<void> playAlbumTrack(int albumId, String trackId) {
    if (_blockedByRoom()) return Future.value();
    return runRustAction(
      (ctx) =>
          rust.playAlbumTrack(ctx: ctx, albumId: albumId, trackId: trackId),
    );
  }

  static Future<void> playArtistTrack(String artistId, String trackId) {
    if (_blockedByRoom()) return Future.value();
    return runRustAction(
      (ctx) =>
          rust.playArtistTrack(ctx: ctx, artistId: artistId, trackId: trackId),
    );
  }

  static Future<void> playPlaylistTrack(String uid, int kind, String trackId) {
    if (_blockedByRoom()) return Future.value();
    return runRustAction(
      (ctx) => rust.playPlaylistTrack(
        ctx: ctx,
        uid: uid,
        kind: kind,
        trackId: trackId,
      ),
    );
  }

  static Future<void> playPlaylist(String uid, int kind) {
    if (_blockedByRoom()) return Future.value();
    return runRustAction(
      (ctx) => rust.playPlaylist(ctx: ctx, uid: uid, kind: kind),
    );
  }

  static Future<void> togglePlay() {
    if (_rejoinRoomIfPaused()) return Future.value();
    // Decide from what the button shows, not from Rust's momentary flag: while
    // a track is being swapped Rust reports isPlaying=false, so a plain toggle
    // would resume instead of pausing the track the user is looking at.
    if (stablePlayingSignal.peek()) return pause();
    if (_blockedByRoom()) return Future.value();
    userPausePending = false;
    return runRustAction((ctx) => rust.play(ctx: ctx));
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
    return runRustAction((ctx) => rust.play(ctx: ctx));
  }

  static Future<void> _pauseNow() {
    final wasPlaying = stablePlayingSignal.peek();
    if (wasPlaying) userPausePending = true;
    return runRustAction((ctx) => rust.pause(ctx: ctx)).then((ok) {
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
    return runRustAction((ctx) => rust.playNext(ctx: ctx));
  }

  static Future<void> prev() {
    if (_blockedByRoom()) return Future.value();
    return runRustAction((ctx) => rust.playPrev(ctx: ctx));
  }

  /// Always moves to the previous queue track, unlike [prev] which restarts
  /// the current track once it has been playing for a while.
  static Future<void> previousTrack() {
    if (_blockedByRoom()) return Future.value();
    return runRustAction((ctx) => rust.playPreviousTrack(ctx: ctx));
  }

  /// Jumps straight to the queue track at absolute [index]. No optimistic
  /// updates: Rust emits PlaybackStateChanged, which refreshes
  /// [playerStateSignal] and (via the queueRevision bump)
  /// [queueNeighborhoodSignal].
  static Future<void> jumpToQueueIndex(int index) {
    if (_blockedByRoom()) return Future.value();
    return runRustAction((ctx) => rust.queueJumpTo(ctx: ctx, index: index));
  }

  /// Removes the queue track at absolute [index]. The queue list refetches
  /// itself through the queueRevision bump in the emitted state.
  static Future<void> removeFromQueueAt(int index) =>
      runRustAction((ctx) => rust.queueRemoveAt(ctx: ctx, index: index));

  /// Moves the queue track from absolute index [from] to [to]. [to] is the
  /// final position of the item in the list after the removal, matching the
  /// `onReorderItem` semantics used by the queue panel.
  static Future<void> reorderQueue(int from, int to) =>
      runRustAction((ctx) => rust.queueReorder(ctx: ctx, from: from, to: to));

  /// Puts [trackId] right after the currently playing track. Returns whether
  /// the call succeeded, so callers can show their own success feedback.
  static Future<bool> playTrackNextInQueue(String trackId) =>
      runRustAction((ctx) => rust.queueAddNext(ctx: ctx, trackId: trackId));

  /// Appends [trackId] to the end of the playback queue. Returns whether the
  /// call succeeded, so callers can show their own success feedback.
  static Future<bool> addTrackToQueue(String trackId) =>
      runRustAction((ctx) => rust.queueAddLast(ctx: ctx, trackId: trackId));

  /// Drops every upcoming track; the current one keeps playing. The queue
  /// list refetches itself through the queueRevision bump in the emitted
  /// state.
  static Future<bool> clearQueue() =>
      runRustAction((ctx) => rust.queueClear(ctx: ctx));

  static Future<void> toggleShuffle() =>
      runRustAction((ctx) => rust.toggleShuffle(ctx: ctx));
  static Future<void> toggleRepeat() =>
      runRustAction((ctx) => rust.toggleRepeatMode(ctx: ctx));

  /// Sets the repeat mode to an exact value instead of cycling it. Used where
  /// the target mode is known precisely, e.g. the Android media notification
  /// (AudioServiceRepeatMode has none/all/one and no toggle semantics).
  static Future<void> setRepeatMode(RepeatModeDto mode) =>
      runRustAction((ctx) => rust.setRepeatMode(ctx: ctx, mode: mode));

  /// Enables or disables shuffle directly instead of toggling, mirroring
  /// [setRepeatMode] for the Android media notification.
  static Future<void> setShuffle({required bool enabled}) =>
      runRustAction((ctx) => rust.setShuffle(ctx: ctx, enabled: enabled));
  static Future<void> stop() => runRustAction((ctx) => rust.stop(ctx: ctx));
  static Future<bool> toggleLike({required String trackId}) async {
    // Optimistic list update (instant); the Rust stream reconciles after.
    // Unlike works by id; insertion needs the DTO: the playhead neighbourhood
    // first, then the liked cache (re-like). A fresh like of a track outside
    // that neighbourhood skips the optimistic insert — the confirmed update
    // still lands via the liked-tracks stream.
    final baseId = baseTrackId(trackId);
    SimpleTrackDto? dto;
    for (final t in queueTracksSignal.value) {
      if (baseTrackId(t.id) == baseId) {
        dto = t;
        break;
      }
    }
    dto ??= findLikedDto(baseId);
    final applied = applyLikeOptimistic(trackId: trackId, track: dto);
    final confirmed = await runRustAction(
      (ctx) => rust.toggleLike(ctx: ctx, trackId: trackId),
    );
    // Rust rolled its state back; undo the optimistic list edit as well so
    // both sides show the same (server) truth.
    if (!confirmed) {
      applyLikeOptimistic(trackId: trackId, track: dto, liked: !applied);
    }
    return confirmed;
  }

  static Future<void> toggleDislike({required String trackId}) =>
      runRustAction((ctx) => rust.toggleDislike(ctx: ctx, trackId: trackId));

  static Future<void> startTrackWave(String trackId, [String? title]) {
    if (_blockedByRoom()) return Future.value();
    return runRustAction(
      (ctx) => rust.startWave(
        ctx: ctx,
        seeds: [
          if (title != null) 'track:$trackId:$title' else 'track:$trackId',
        ],
      ),
    );
  }

  static Future<void> changeVolume(int volume) =>
      runRustAction((ctx) => rust.setVolume(ctx: ctx, volume: volume));
  static Future<void> changeTransientVolumeGain(int gain) =>
      runRustAction((ctx) => rust.setTransientVolumeGain(ctx: ctx, gain: gain));

  static Future<void> seekTo(Duration duration) {
    if (_blockedByRoom()) return Future.value();
    // Optimistic update so the timeline stays at the new position even while
    // paused (progress events only tick during playback, and the seek echo
    // from Rust may take a moment to arrive).
    final current = playerProgressSignal.peek();
    if (current != null) {
      final pos = duration.inMilliseconds.clamp(0, current.durationMs);
      playerProgressSignal.value = PlaybackProgressDto(
        positionMs: pos,
        durationMs: current.durationMs,
      );
    }
    return runRustAction(
      (ctx) => rust.seek(ctx: ctx, positionMs: duration.inMilliseconds),
    );
  }

  static Future<void> setQuality(AudioQuality quality) =>
      runRustAction((ctx) async {
        await rust.setAudioQuality(ctx: ctx, quality: quality);
        audioQualitySignal.value = quality;
      });

  static Future<void> setEqualizerEnabled({required bool enabled}) =>
      runRustAction((ctx) async {
        await rust.setEqualizerEnabled(ctx: ctx, enabled: enabled);
        await refreshEqualizer();
      });

  static Future<void> setEqualizerBand(int index, double gainDb) =>
      runRustAction((ctx) async {
        await rust.setEqualizerBand(ctx: ctx, index: index, gainDb: gainDb);
        // Local update for smoothness
        final current = equalizerSignal.value;
        if (current != null) {
          final newBands = List<BandDto>.from(current.bands);
          newBands[index] = BandDto(
            frequency: current.bands[index].frequency,
            gainDb: gainDb,
            index: index,
          );
          equalizerSignal.value = EqualizerDto(
            enabled: current.enabled,
            bands: newBands,
          );
        }
      });

  static Future<void> resetEqualizer() => runRustAction((ctx) async {
    final current = equalizerSignal.value;
    if (current != null) {
      for (var i = 0; i < current.bands.length; i++) {
        await rust.setEqualizerBand(ctx: ctx, index: i, gainDb: 0);
      }
      await refreshEqualizer();
    }
  });

  static Future<void> setEffectEnabled(String id, {required bool enabled}) =>
      runRustAction((ctx) async {
        await rust.setEffectEnabled(ctx: ctx, id: id, enabled: enabled);
        await refreshAudioEffects();
      });

  static Future<void> setEffectParam(String id, int index, double value) =>
      runRustAction((ctx) async {
        await rust.setEffectParam(ctx: ctx, id: id, index: index, value: value);
        // Local update for smoothness
        final currentEffects = List<AudioEffectDto>.from(
          audioEffectsSignal.value,
        );
        final effectIndex = currentEffects.indexWhere((e) => e.id == id);
        if (effectIndex != -1) {
          final effect = currentEffects[effectIndex];
          final newParams = List<EffectParamDto>.from(effect.params);
          final param = newParams[index];
          newParams[index] = EffectParamDto(
            name: param.name,
            value: value,
            defaultValue: param.defaultValue,
            min: param.min,
            max: param.max,
            step: param.step,
            unit: param.unit,
            index: index,
          );
          currentEffects[effectIndex] = AudioEffectDto(
            id: effect.id,
            name: effect.name,
            enabled: effect.enabled,
            params: newParams,
          );
          audioEffectsSignal.value = currentEffects;
        }
      });

  static Future<void> resetEffect(String id) => runRustAction((ctx) async {
    await rust.resetEffect(ctx: ctx, id: id);
    await refreshAudioEffects();
  });
}
