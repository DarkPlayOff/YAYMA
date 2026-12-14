import 'dart:async';

import 'package:signals_flutter/signals_flutter.dart';
import 'package:yayma/src/app/session.dart';
import 'package:yayma/src/features/core/providers/download_provider.dart';
import 'package:yayma/src/features/core/providers/notification_provider.dart';
import 'package:yayma/src/features/core/services/debouncer.dart';
import 'package:yayma/src/features/core/services/rust_bridge.dart';
import 'package:yayma/src/features/core/utils/track_ids.dart';
import 'package:yayma/src/features/playback/providers/playback_provider.dart';
import 'package:yayma/src/rust/api/content.dart';
import 'package:yayma/src/rust/api/library.dart';
import 'package:yayma/src/rust/api/models.dart';
import 'package:yayma/src/rust/app/context.dart';

export 'package:yayma/src/features/core/providers/download_provider.dart';

final FlutterSignal<List<SimpleTrackDto>> likedTracksSignal =
    signal<List<SimpleTrackDto>>([]);
final FlutterSignal<List<SimpleTrackDto>> dislikedTracksSignal =
    signal<List<SimpleTrackDto>>([]);
final FlutterSignal<List<SimplePlaylistDto>> playlistsSignal =
    signal<List<SimplePlaylistDto>>([]);
final FlutterSignal<List<SimpleAlbumDto>> likedAlbumsSignal =
    signal<List<SimpleAlbumDto>>([]);
final FlutterSignal<List<SimpleArtistDto>> likedArtistsSignal =
    signal<List<SimpleArtistDto>>([]);
final FlutterSignal<bool> isLibraryLoadingSignal = signal<bool>(false);
final FlutterSignal<bool> isDislikedTracksLoadingSignal = signal<bool>(false);
final FlutterSignal<String> librarySearchQuerySignal = signal<String>('');

/// Number of liked tracks received in the active unfiltered sequence.
/// Drives the "Loaded N…" progress indicator.
final FlutterSignal<int> likedTracksLoadedSignal = signal<int>(0);

/// Last known full liked-tracks count (0 = unknown yet). Shown as "N / M".
final FlutterSignal<int> likedTracksExpectedSignal = signal<int>(0);

/// Cache of track membership in playlists: trackId -> set of kind.
/// Populated on demand (track context menus).
final FlutterSignal<Map<String, Set<int>>> trackPlaylistMembershipSignal =
    signal<Map<String, Set<int>>>({});

/// In-flight membership checks, so a second request for the same track waits
/// for the running one instead of returning stale cache to its caller.
final Map<String, Future<void>> _membershipFetching = {};

/// Max number of track ids kept in the membership cache. Dart maps are
/// insertion-ordered, so the oldest entries get evicted first.
const int _membershipCacheCap = 128;

/// Writes [kinds] for [trackId] into the membership cache, capping its size.
void _cacheMembership(String trackId, Set<int> kinds) {
  final map = {...trackPlaylistMembershipSignal.value, trackId: kinds};
  while (map.length > _membershipCacheCap) {
    map.remove(map.keys.first);
  }
  trackPlaylistMembershipSignal.value = map;
}

/// Checks which playlists track [trackId] is already in
/// (by fetching each playlist's details) and updates
/// [trackPlaylistMembershipSignal].
Future<void> refreshTrackPlaylistMembership(String trackId) {
  final inFlight = _membershipFetching[trackId];
  if (inFlight != null) return inFlight;

  final future = _loadMembership(trackId).whenComplete(() {
    unawaited(_membershipFetching.remove(trackId));
  });
  _membershipFetching[trackId] = future;
  return future;
}

Future<void> _loadMembership(String trackId) async {
  final ctx = appContextSignal.value;
  if (ctx == null) return;

  // An empty list means the playlists are not loaded yet (right after
  // login), not that the track is in none — caching that would stick.
  final kinds = playlistsSignal.value.map((p) => p.kind).toList();
  if (kinds.isEmpty) return;

  // One request for all playlists, ids only: checking every playlist's full
  // track list costs a `fetch_tracks(50)` round trip per 50 tracks each, and
  // only the track ids are needed here.
  final containing = await runRustFetch(
    (c) => getPlaylistsContainingTrack(ctx: c, kinds: kinds, trackId: trackId),
    notifyErrors: false,
  );
  if (containing == null) {
    showAppError('Не удалось проверить плейлисты');
    return;
  }
  _cacheMembership(trackId, containing.toSet());
}

StreamSubscription<LikedTracksEvent>? _likedSub;
final Debouncer _librarySearchDebouncer = Debouncer();
final List<SimpleTrackDto> _likedAccum = [];
final Set<String> _likedAccumIds = {};
Timer? _likedFlushTimer;
bool _likedFlushPending = false;

void _cancelLikedFlushTimer() {
  _likedFlushTimer?.cancel();
  _likedFlushTimer = null;
}

void _resetLikedAccum() {
  _cancelLikedFlushTimer();
  _likedAccum.clear();
  _likedAccumIds.clear();
  _likedFlushPending = false;
}

Future<void> initLibrary() async {
  // Load only playlists as they are lightweight and might be needed for navigation
  await refreshPlaylists();
  await refreshDownloadedTracks();
  // Liked tracks are loaded on demand when the library screen is opened
}

Future<void> disposeLibrary() async {
  _librarySearchDebouncer.dispose();
  final sub = _likedSub;
  _likedSub = null;
  // Never await: an FFI stream cancel may never complete, which used to stall
  // logout before it could show the login screen. Late chunks are dropped by
  // the `sub != _likedSub` guards.
  unawaited(sub?.cancel());
  _resetLikedAccum();
  likedTracksSignal.value = [];
  playlistsSignal.value = [];
  likedAlbumsSignal.value = [];
  likedArtistsSignal.value = [];
  dislikedTracksSignal.value = [];
  isDislikedTracksLoadingSignal.value = false;
  isLibraryLoadingSignal.value = false;
  likedTracksLoadedSignal.value = 0;
  likedTracksExpectedSignal.value = 0;
  librarySearchQuerySignal.value = '';
  downloadedTracksSignal.value = {};
  downloadingTracksSignal.value = {};
  isDownloadingAllLikedTracksSignal.value = false;
  // Playlist kinds are per account: keeping them would mark tracks as
  // belonging to another account's playlists with the same kind.
  trackPlaylistMembershipSignal.value = {};
  _membershipFetching.clear();
}

Future<void> refreshPlaylists() async {
  final playlists = await runRustFetch((ctx) => getPlaylists(ctx: ctx));
  if (playlists != null) {
    playlistsSignal.value = playlists;
  }
}

Future<void> refreshLikedAlbums() async {
  final albums = await runRustFetch((ctx) => getLikedAlbums(ctx: ctx));
  if (albums != null) {
    likedAlbumsSignal.value = albums;
  }
}

Future<void> refreshLikedArtists() async {
  final artists = await runRustFetch((ctx) => getLikedArtists(ctx: ctx));
  if (artists != null) {
    likedArtistsSignal.value = artists;
  }
}

Future<void> refreshDislikedTracks() async {
  isDislikedTracksLoadingSignal.value = true;
  final tracks = await runRustFetch((ctx) => getDislikedTracks(ctx: ctx));
  if (tracks != null) {
    dislikedTracksSignal.value = tracks;
  }
  isDislikedTracksLoadingSignal.value = false;
}

/// Runs a like/dislike mutation after parsing the id Rust expects. A malformed
/// id returns false without a request or an error notification.
Future<bool> _runIdAction<T>(
  String rawId,
  T? Function(String id) parse,
  Future<bool> Function(AppContext ctx, T id) action,
) {
  final id = parse(rawId);
  if (id == null) return Future.value(false);
  return runRustAction((ctx) => action(ctx, id));
}

String? _nonEmpty(String id) => id.isEmpty ? null : id;

Future<bool> addLikedAlbumAction(String albumId) => _runIdAction(
  albumId,
  int.tryParse,
  (ctx, id) => addLikedAlbum(ctx: ctx, albumId: id),
);

Future<bool> removeLikedAlbumAction(String albumId) => _runIdAction(
  albumId,
  int.tryParse,
  (ctx, id) => removeLikedAlbum(ctx: ctx, albumId: id),
);

Future<bool> addLikedArtistAction(String artistId) => _runIdAction(
  artistId,
  _nonEmpty,
  (ctx, id) => addLikedArtist(ctx: ctx, artistId: id),
);

Future<bool> removeLikedArtistAction(String artistId) => _runIdAction(
  artistId,
  _nonEmpty,
  (ctx, id) => removeLikedArtist(ctx: ctx, artistId: id),
);

Future<void> refreshLikedTracks({String? query, bool force = false}) async {
  if (!force &&
      query == null &&
      likedTracksSignal.value.isNotEmpty &&
      _likedSub != null) {
    return;
  }

  final ctx = appContextSignal.value;
  if (ctx == null) return;

  // The unfiltered stream performs a server sync inline on (re)subscribe
  // (see `liked_tracks_stream` in the Rust layer), so syncing again here is
  // redundant and doubles the network round-trips on pull-to-refresh.

  // Cancel previous subscription immediately
  final oldSub = _likedSub;
  _likedSub = null;
  unawaited(oldSub?.cancel());
  _resetLikedAccum();
  // Reset progress for the new run; keep `expected` as last-known total
  // so "N / M" still shows a denominator during reloads.
  likedTracksLoadedSignal.value = 0;

  // Do not clear the list immediately to avoid flickering: it is replaced by
  // the first `Tracks` chunk of the new sequence (or emptied at `Done`).
  isLibraryLoadingSignal.value = true;

  StreamSubscription<LikedTracksEvent>? sub;
  var isSequenceStart = true;
  final isSearch = query?.trim().isNotEmpty ?? false;

  void publishAccum() {
    _likedFlushPending = false;
    likedTracksSignal.value = List.of(_likedAccum);
    if (!isSearch) likedTracksLoadedSignal.value = _likedAccum.length;
  }

  void scheduleFlush() {
    if (_likedFlushTimer != null) return;
    // Huge lists: throttle UI rebuilds (each publish re-renders the list).
    final delay = _likedAccum.length > 1000
        ? const Duration(milliseconds: 1000)
        : const Duration(milliseconds: 250);
    _likedFlushTimer = Timer(delay, () {
      _likedFlushTimer = null;
      if (sub != _likedSub || !_likedFlushPending) return;
      publishAccum();
    });
  }

  sub = likedTracksStream(ctx: ctx, query: query).listen(
    (event) {
      if (sub != _likedSub) {
        unawaited(sub?.cancel());
        return;
      }
      switch (event) {
        case LikedTracksEvent_Reset():
          isSequenceStart = true;
          _resetLikedAccum();
        case LikedTracksEvent_Tracks(:final field0):
          for (final t in field0) {
            if (_likedAccumIds.add(t.id)) _likedAccum.add(t);
          }
          if (!isSearch) likedTracksLoadedSignal.value = _likedAccum.length;
          if (isSequenceStart) {
            // Fast first paint; later chunks are published throttled.
            isSequenceStart = false;
            publishAccum();
          } else {
            _likedFlushPending = true;
            scheduleFlush();
          }
        case LikedTracksEvent_Done(:final total):
          _cancelLikedFlushTimer();
          publishAccum();
          isLibraryLoadingSignal.value = false;
          // Keep the previous denominator when the list is empty.
          if (!isSearch && total > 0) {
            likedTracksExpectedSignal.value = total;
          }
      }
    },
    onDone: () {
      if (sub != _likedSub) return;
      _cancelLikedFlushTimer();
      if (_likedFlushPending) publishAccum();
      isLibraryLoadingSignal.value = false;
    },
    onError: (_) {
      if (sub != _likedSub) return;
      _cancelLikedFlushTimer();
      isLibraryLoadingSignal.value = false;
    },
  );
  _likedSub = sub;
}

/// Finds the DTO of a track that is already in the visible liked list, so an
/// optimistic re-like can insert it immediately (removal only needs the id).
SimpleTrackDto? findLikedDto(String baseId) {
  for (final t in _likedAccum) {
    if (t.id == baseId) return t;
  }
  return null;
}

/// Optimistic like/unlike for instant list feedback (mirrors the official
/// client): mutates the visible list immediately; the Rust stream reconciles
/// via reset shortly after, so a wrong guess is silently corrected. Removal
/// needs only the id; insertion needs the DTO (without it the stream brings
/// the track).
/// Returns the optimistic liked state that was applied (`true` = inserted).
bool applyLikeOptimistic({
  required String trackId,
  SimpleTrackDto? track,
  bool? liked,
}) {
  final baseId = baseTrackId(trackId);
  // Prefer the source DTO's authoritative flag (the queue DTO reflects the
  // server's liked state); fall back to the visible liked list. Without this,
  // a track liked server-side but absent from the not-yet-loaded liked list
  // would optimistically *insert* on an unlike toggle. [liked] overrides both
  // so a failed Rust toggle can restore the exact previous state.
  final effectiveLiked =
      liked ?? ((track?.isLiked ?? false) || _likedAccumIds.contains(baseId));
  if (effectiveLiked) {
    _likedAccumIds.remove(baseId);
    _likedAccum.removeWhere((t) => t.id == baseId);
    likedTracksSignal.value = likedTracksSignal.value
        .where((t) => t.id != baseId)
        .toList();
    return false;
  }
  final dto = track;
  if (dto == null) return false;
  // The source DTO (e.g. from the queue) may carry a composite id — normalize
  // it to the base id the liked list keys by.
  final normalized = SimpleTrackDto(
    id: baseId,
    title: dto.title,
    version: dto.version,
    artists: dto.artists,
    album: dto.album,
    albumId: dto.albumId,
    durationMs: dto.durationMs,
    coverUrl: dto.coverUrl,
    isLiked: true,
    isDisliked: dto.isDisliked,
    isSpoofed: dto.isSpoofed,
  );
  if (_likedAccumIds.add(baseId)) _likedAccum.insert(0, normalized);
  // With an active search filter the Rust stream re-sends the filtered
  // sequence right after the toggle, so don't guess whether it matches here.
  if (librarySearchQuerySignal.value.isEmpty) {
    likedTracksSignal.value = [
      normalized,
      ...likedTracksSignal.value.where((t) => t.id != baseId),
    ];
  }
  return true;
}

/// Toggles the current track's like, with an optimistic update of the visible
/// liked list; the Rust stream reconciles after.
Future<bool> toggleLikeAction({required String trackId}) async {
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
    (ctx) => toggleLike(ctx: ctx, trackId: trackId),
  );
  // Rust rolled its state back; undo the optimistic list edit as well so
  // both sides show the same (server) truth.
  if (!confirmed) {
    applyLikeOptimistic(trackId: trackId, track: dto, liked: !applied);
  }
  return confirmed;
}

void setLibrarySearchQuery(String query) {
  final trimmedQuery = query.trim();
  librarySearchQuerySignal.value = trimmedQuery;

  _librarySearchDebouncer.cancel();

  if (trimmedQuery.isEmpty) {
    // Immediately reset search and request the full list
    unawaited(refreshLikedTracks(force: true));
    return;
  }

  _librarySearchDebouncer.run(() {
    // Check if the query changed while waiting. The match itself lives in
    // Rust (`track_dto_matches_query`): one rule for the stream and this
    // search, at the cost of one rebuild per (debounced) query.
    if (librarySearchQuerySignal.value != trimmedQuery) return;
    unawaited(refreshLikedTracks(query: trimmedQuery, force: true));
  }, const Duration(milliseconds: 300));
}

/// Updates the membership cache: track added/removed from playlist [kind].
/// [present] = true when adding, false when removing. No-op when the track
/// has no cached entry yet (the next [refreshTrackPlaylistMembership] call
/// will fill it in).
void _updateTrackMembership(String trackId, int kind, {required bool present}) {
  final setOf = trackPlaylistMembershipSignal.value[trackId];
  if (setOf == null) return;
  final updated = {...setOf};
  if (present) {
    updated.add(kind);
  } else {
    updated.remove(kind);
  }
  _cacheMembership(trackId, updated);
}

/// Drops [kind] from every cached membership set after its playlist
/// was deleted, so stale checkmarks never resurface.
void _pruneMembershipKind(int kind) {
  final map = trackPlaylistMembershipSignal.value;
  var changed = false;
  final updatedMap = <String, Set<int>>{};
  map.forEach((trackId, kinds) {
    if (kinds.contains(kind)) {
      updatedMap[trackId] = {...kinds}..remove(kind);
      changed = true;
    } else {
      updatedMap[trackId] = kinds;
    }
  });
  if (changed) trackPlaylistMembershipSignal.value = updatedMap;
}

/// [kind] — unique playlist identifier, [trackId] — the track.
Future<bool> addTrackToPlaylistAction(
  int kind,
  String trackId,
  String? albumId,
) async {
  final success = await runRustAction(
    (ctx) => addTrackToPlaylist(
      ctx: ctx,
      kind: kind,
      trackId: trackId,
      albumId: albumId,
    ),
  );
  if (success) {
    // Refresh first: it must not clobber the membership update below.
    await refreshPlaylists();
    _updateTrackMembership(trackId, kind, present: true);
  }
  return success;
}

Future<bool> removeTrackFromPlaylistAction(
  int kind,
  String trackId,
  String? albumId,
) async {
  final success = await runRustAction(
    (ctx) => removeTrackFromPlaylist(
      ctx: ctx,
      kind: kind,
      trackId: trackId,
      albumId: albumId,
    ),
  );
  if (success) {
    // Keep the cached checkmarks in sync with the removal.
    _updateTrackMembership(trackId, kind, present: false);
    await refreshPlaylists();
  } else {
    showAppError('Не удалось удалить трек из плейлиста');
  }
  return success;
}

Future<bool> moveTrackInPlaylistAction(
  int kind,
  int fromIndex,
  int toIndex,
  String trackId,
  String? albumId,
) async {
  final success = await runRustAction(
    (ctx) => moveTrackInPlaylist(
      ctx: ctx,
      kind: kind,
      fromIndex: fromIndex,
      toIndex: toIndex,
      trackId: trackId,
      albumId: albumId ?? '',
    ),
  );
  if (success) {
    await refreshPlaylists();
  } else {
    showAppError('Не удалось переместить трек в плейлисте');
  }
  return success;
}

Future<bool> createPlaylistAction(
  String title, {
  required bool isPublic,
}) async {
  final success = await runRustAction(
    (ctx) => createPlaylist(ctx: ctx, title: title, isPublic: isPublic),
  );
  if (success) await refreshPlaylists();
  return success;
}

Future<bool> deletePlaylistAction(int kind) async {
  final success = await runRustAction(
    (ctx) => deletePlaylist(ctx: ctx, kind: kind),
  );
  if (success) {
    _pruneMembershipKind(kind);
    await refreshPlaylists();
  }
  return success;
}

Future<bool> renamePlaylistAction(int kind, String newTitle) async {
  final success = await runRustAction(
    (ctx) => renamePlaylist(ctx: ctx, kind: kind, newTitle: newTitle),
  );
  if (success) await refreshPlaylists();
  return success;
}

Future<bool> setPlaylistVisibilityAction(
  int kind, {
  required bool isPublic,
}) async {
  final success = await runRustAction(
    (ctx) => setPlaylistVisibility(ctx: ctx, kind: kind, isPublic: isPublic),
  );
  if (success) await refreshPlaylists();
  return success;
}

Future<bool> uploadTrackAction(String filePath, {int? playlistKind}) async {
  final success = await runRustAction(
    (ctx) => uploadUserTrack(
      ctx: ctx,
      filePath: filePath,
      playlistKind: playlistKind,
    ),
  );
  return success;
}

final FlutterSignal<bool> isDownloadingAllLikedTracksSignal = signal(false);

Future<List<String>> downloadLikedTracksAction(
  List<SimpleTrackDto> tracks, {
  required bool toCache,
}) async {
  if (isDownloadingAllLikedTracksSignal.value) return const [];

  final ctx = appContextSignal.value;
  if (ctx == null) return const [];

  isDownloadingAllLikedTracksSignal.value = true;

  try {
    final trackIds = toCache
        ? tracks
              .where((t) => !downloadedTracksSignal.value.contains(t.id))
              .map((t) => t.id)
              .toList()
        : tracks.map((track) => track.id).toList();

    if (trackIds.isEmpty) return const [];

    final paths = await downloadTracks(
      ctx: ctx,
      trackIds: trackIds,
      toCache: toCache,
      collectionName: toCache ? null : 'Любимые треки',
    );
    if (toCache) unawaited(refreshDownloadedTracks());
    return paths;
  } finally {
    isDownloadingAllLikedTracksSignal.value = false;
  }
}

Future<List<String>> downloadCollectionToFilesAction(
  List<SimpleTrackDto> tracks, {
  required String collectionName,
}) async {
  final ctx = appContextSignal.value;
  if (ctx == null || tracks.isEmpty) return const [];

  return await downloadTracks(
    ctx: ctx,
    trackIds: tracks.map((track) => track.id).toList(),
    toCache: false,
    collectionName: collectionName,
  );
}

Future<int> deleteAllLikedTracksAction(List<SimpleTrackDto> tracks) async {
  final downloaded = downloadedTracksSignal.value;
  final ids = tracks
      .where((track) => downloaded.contains(track.id))
      .map((track) => track.id)
      .toList();
  if (ids.isEmpty) return 0;

  // One FFI call for the whole batch instead of a round trip per track.
  final deleted =
      await runRustFetch(
        (ctx) => deleteDownloadedTracks(ctx: ctx, trackIds: ids),
      ) ??
      0;
  // Single refresh after the batch: per-track refreshes used to queue
  // thousands of redundant DB reads on large libraries.
  if (deleted > 0) unawaited(refreshDownloadedTracks());

  return deleted;
}
