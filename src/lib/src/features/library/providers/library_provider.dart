import 'dart:async';

import 'package:signals_flutter/signals_flutter.dart';
import 'package:yayma/src/app/session.dart';
import 'package:yayma/src/features/core/providers/download_provider.dart';
import 'package:yayma/src/features/core/providers/notification_provider.dart';
import 'package:yayma/src/features/core/services/debouncer.dart';
import 'package:yayma/src/features/core/services/rust_bridge.dart';
import 'package:yayma/src/features/core/utils/track_ids.dart';
import 'package:yayma/src/features/playback/providers/playback_provider.dart';
import 'package:yayma/src/rust/app/context.dart';
import 'package:yayma/src/rust_models.dart';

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
  final containing = await runRustFetch<List<int>>(
    (c) => c.getPlaylistsContainingTrack(kinds: kinds, trackId: trackId),
    notifyErrors: false,
  );
  if (containing == null) {
    showAppError('Не удалось проверить плейлисты');
    return;
  }
  _cacheMembership(trackId, containing.toSet());
}

final Debouncer _librarySearchDebouncer = Debouncer();
const _likedFlushDelay = Duration(milliseconds: 250);
const _likedFlushDelayHuge = Duration(milliseconds: 1000);
const _likedHugeListThreshold = 1000;

/// Accumulates liked-track stream chunks (deduped by id) and publishes them
/// throttled to the UI. One instance per stream run; disposing an instance
/// drops its late events instead of publishing over a newer run.
class LikedTracksLoader {
  LikedTracksLoader({
    required void Function(List<SimpleTrackDto> tracks) onPublish,
    void Function(int loaded)? onLoadedCount,
    void Function(int total)? onExpectedCount,
    void Function(bool loading)? onLoadingChanged,
    this.isSearch = false,
  }) : _onPublish = onPublish,
       _onLoadedCount = onLoadedCount,
       _onExpectedCount = onExpectedCount,
       _onLoadingChanged = onLoadingChanged;

  /// Whether a search filter is active: suppresses the loaded counter and
  /// the expected total.
  final bool isSearch;

  final void Function(List<SimpleTrackDto> tracks) _onPublish;
  final void Function(int loaded)? _onLoadedCount;
  final void Function(int total)? _onExpectedCount;
  final void Function(bool loading)? _onLoadingChanged;

  final List<SimpleTrackDto> _accum = [];
  final Set<String> _accumIds = {};
  Timer? _flushTimer;
  bool _flushPending = false;
  bool _isSequenceStart = true;
  bool _disposed = false;
  StreamSubscription<LikedTracksEvent>? _sub;

  /// Whether a stream subscription is attached.
  bool get hasSubscription => _sub != null;

  static bool isHugeBatch(int accumulatedLength) =>
      accumulatedLength > _likedHugeListThreshold;

  static Duration flushDelayFor(int accumulatedLength) =>
      isHugeBatch(accumulatedLength) ? _likedFlushDelayHuge : _likedFlushDelay;

  Future<void> start(AppContext ctx, String? query) async {
    if (_disposed) return;
    StreamSubscription<LikedTracksEvent>? sub;
    sub = ctx
        .likedTracksStream(query: query)
        .listen(
          (event) {
            if (_disposed || sub != _sub) {
              unawaited(sub?.cancel());
              return;
            }
            switch (event) {
              case LikedTracksEvent_Reset():
                _isSequenceStart = true;
                _resetAccum();
              case LikedTracksEvent_Tracks(:final tracks):
                ingest(tracks);
              case LikedTracksEvent_Done(:final total):
                _cancelFlushTimer();
                _publish();
                _onLoadingChanged?.call(false);
                // Keep the previous denominator when the list is empty.
                if (!isSearch && total > 0) _onExpectedCount?.call(total);
            }
          },
          onDone: () {
            if (_disposed || sub != _sub) return;
            _cancelFlushTimer();
            if (_flushPending) _publish();
            _onLoadingChanged?.call(false);
          },
          onError: (_) {
            if (_disposed || sub != _sub) return;
            _cancelFlushTimer();
            _onLoadingChanged?.call(false);
          },
        );
    _sub = sub;
  }

  /// Adds a chunk, deduping by track id. The first chunk of a sequence
  /// publishes immediately; later chunks are published throttled.
  void ingest(List<SimpleTrackDto> batch) {
    if (_disposed) return;
    for (final t in batch) {
      if (_accumIds.add(t.id)) _accum.add(t);
    }
    if (!isSearch) _onLoadedCount?.call(_accum.length);
    if (_isSequenceStart) {
      // Fast first paint; later chunks are published throttled.
      _isSequenceStart = false;
      _publish();
    } else {
      _flushPending = true;
      _scheduleFlush();
    }
  }

  bool containsId(String id) => _accumIds.contains(id);

  SimpleTrackDto? findById(String id) {
    for (final t in _accum) {
      if (t.id == id) return t;
    }
    return null;
  }

  void removeById(String id) {
    _accumIds.remove(id);
    _accum.removeWhere((t) => t.id == id);
  }

  /// Inserts [track] at the front unless its id is already accumulated.
  bool insertFront(SimpleTrackDto track) {
    if (!_accumIds.add(track.id)) return false;
    _accum.insert(0, track);
    return true;
  }

  /// Publishes immediately if a throttled flush is pending.
  void flushNow() {
    _cancelFlushTimer();
    if (_disposed || !_flushPending) return;
    _publish();
  }

  Future<void> dispose() async {
    if (_disposed) return;
    _disposed = true;
    _cancelFlushTimer();
    final sub = _sub;
    _sub = null;
    // Never await: an FFI stream cancel may never complete, which used to
    // stall logout/refresh. Late events are dropped by the `_disposed`
    // guards in the listener and timer callbacks.
    if (sub != null) unawaited(sub.cancel());
  }

  void _publish() {
    _flushPending = false;
    _onPublish(List.of(_accum));
    if (!isSearch) _onLoadedCount?.call(_accum.length);
  }

  void _scheduleFlush() {
    if (_flushTimer != null || _disposed) return;
    // Huge lists: throttle UI rebuilds (each publish re-renders the list).
    _flushTimer = Timer(flushDelayFor(_accum.length), () {
      _flushTimer = null;
      if (_disposed || !_flushPending) return;
      _publish();
    });
  }

  void _cancelFlushTimer() {
    _flushTimer?.cancel();
    _flushTimer = null;
  }

  void _resetAccum() {
    _cancelFlushTimer();
    _accum.clear();
    _accumIds.clear();
    _flushPending = false;
  }
}

LikedTracksLoader? _likedLoader;

LikedTracksLoader _newLikedTracksLoader({required bool isSearch}) =>
    LikedTracksLoader(
      isSearch: isSearch,
      onPublish: (tracks) => likedTracksSignal.value = tracks,
      onLoadedCount: (loaded) => likedTracksLoadedSignal.value = loaded,
      onExpectedCount: (total) => likedTracksExpectedSignal.value = total,
      onLoadingChanged: (loading) => isLibraryLoadingSignal.value = loading,
    );

Future<void> initLibrary() async {
  // Load only playlists as they are lightweight and might be needed for navigation
  await refreshPlaylists();
  await refreshDownloadedTracks();
  // Liked tracks are loaded on demand when the library screen is opened
}

Future<void> disposeLibrary() async {
  _librarySearchDebouncer.dispose();
  final loader = _likedLoader;
  _likedLoader = null;
  // The cancel is never awaited (see LikedTracksLoader.dispose): an FFI
  // stream cancel may never complete and used to stall logout.
  if (loader != null) unawaited(loader.dispose());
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
  final playlists = await runRustFetch<List<SimplePlaylistDto>>(
    (ctx) => ctx.getPlaylists(),
  );
  if (playlists != null) {
    playlistsSignal.value = playlists;
  }
}

Future<void> refreshLikedAlbums() async {
  final albums = await runRustFetch<List<SimpleAlbumDto>>(
    (ctx) => ctx.getLikedAlbums(),
  );
  if (albums != null) {
    likedAlbumsSignal.value = albums;
  }
}

Future<void> refreshLikedArtists() async {
  final artists = await runRustFetch<List<SimpleArtistDto>>(
    (ctx) => ctx.getLikedArtists(),
  );
  if (artists != null) {
    likedArtistsSignal.value = artists;
  }
}

Future<void> refreshDislikedTracks() async {
  isDislikedTracksLoadingSignal.value = true;
  final tracks = await runRustFetch<List<SimpleTrackDto>>(
    (ctx) => ctx.getDislikedTracks(),
  );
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
  Future<void> Function(AppContext ctx, T id) action,
) {
  final id = parse(rawId);
  if (id == null) return Future.syncValue(false);
  return runRustAction((ctx) => action(ctx, id));
}

String? _nonEmpty(String id) => id.isEmpty ? null : id;

Future<bool> addLikedAlbumAction(String albumId) => _runIdAction(
  albumId,
  int.tryParse,
  (ctx, id) => ctx.addLikedAlbum(albumId: id),
);

Future<bool> removeLikedAlbumAction(String albumId) => _runIdAction(
  albumId,
  int.tryParse,
  (ctx, id) => ctx.removeLikedAlbum(albumId: id),
);

Future<bool> addLikedArtistAction(String artistId) => _runIdAction(
  artistId,
  _nonEmpty,
  (ctx, id) => ctx.addLikedArtist(artistId: id),
);

Future<bool> removeLikedArtistAction(String artistId) => _runIdAction(
  artistId,
  _nonEmpty,
  (ctx, id) => ctx.removeLikedArtist(artistId: id),
);

Future<void> refreshLikedTracks({String? query, bool force = false}) async {
  if (!force &&
      query == null &&
      likedTracksSignal.value.isNotEmpty &&
      (_likedLoader?.hasSubscription ?? false)) {
    return;
  }

  final ctx = appContextSignal.value;
  if (ctx == null) return;

  // The unfiltered stream performs a server sync inline on (re)subscribe
  // (see `liked_tracks_stream` in the Rust layer), so syncing again here is
  // redundant and doubles the network round-trips on pull-to-refresh.

  final isSearch = query?.trim().isNotEmpty ?? false;
  final loader = _newLikedTracksLoader(isSearch: isSearch);
  final oldLoader = _likedLoader;
  _likedLoader = loader;
  // Dispose the previous run immediately; its late events are dropped by
  // its `_disposed` guards while the FFI cancel is still in flight.
  if (oldLoader != null) unawaited(oldLoader.dispose());
  // Reset progress for the new run; keep `expected` as last-known total
  // so "N / M" still shows a denominator during reloads.
  likedTracksLoadedSignal.value = 0;

  // Do not clear the list immediately to avoid flickering: it is replaced by
  // the first `Tracks` chunk of the new sequence (or emptied at `Done`).
  isLibraryLoadingSignal.value = true;

  await loader.start(ctx, query);
}

/// Finds the DTO of a track that is already in the visible liked list, so an
/// optimistic re-like can insert it immediately (removal only needs the id).
SimpleTrackDto? findLikedDto(String baseId) => _likedLoader?.findById(baseId);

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
      liked ??
      ((track?.isLiked ?? false) ||
          (_likedLoader?.containsId(baseId) ?? false));
  if (effectiveLiked) {
    _likedLoader?.removeById(baseId);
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
  // Lazily create the accumulator so an optimistic insert before the first
  // stream run still lands in the same cache the stream later replaces.
  (_likedLoader ??= _newLikedTracksLoader(
    isSearch: false,
  )).insertFront(normalized);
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
    (ctx) => ctx.toggleLike(trackId: trackId),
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

  _librarySearchDebouncer.cancel();

  if (trimmedQuery.isEmpty) {
    if (librarySearchQuerySignal.value.isNotEmpty) {
      librarySearchQuerySignal.value = '';
    }
    // Immediately reset search and request the full list
    unawaited(refreshLikedTracks(force: true));
    return;
  }

  _librarySearchDebouncer.run(() {
    // Publish the query only once the debounce fires: updating it per
    // keystroke rebuilt the visible list before any request was sent.
    librarySearchQuerySignal.value = trimmedQuery;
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
  int? albumId,
) async {
  final success = await runRustAction(
    (ctx) =>
        ctx.addTrackToPlaylist(kind: kind, trackId: trackId, albumId: albumId),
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
  int? albumId,
) async {
  final success = await runRustAction(
    (ctx) => ctx.removeTrackFromPlaylist(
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
  int? albumId,
) async {
  final success = await runRustAction(
    (ctx) => ctx.moveTrackInPlaylist(
      kind: kind,
      fromIndex: fromIndex,
      toIndex: toIndex,
      trackId: trackId,
      albumId: albumId,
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
    (ctx) => ctx.createPlaylist(title: title, isPublic: isPublic),
  );
  if (success) await refreshPlaylists();
  return success;
}

Future<bool> deletePlaylistAction(int kind) async {
  final success = await runRustAction((ctx) => ctx.deletePlaylist(kind: kind));
  if (success) {
    _pruneMembershipKind(kind);
    await refreshPlaylists();
  }
  return success;
}

Future<bool> renamePlaylistAction(int kind, String newTitle) async {
  final success = await runRustAction(
    (ctx) => ctx.renamePlaylist(kind: kind, newTitle: newTitle),
  );
  if (success) await refreshPlaylists();
  return success;
}

Future<bool> setPlaylistVisibilityAction(
  int kind, {
  required bool isPublic,
}) async {
  final success = await runRustAction(
    (ctx) => ctx.setPlaylistVisibility(kind: kind, isPublic: isPublic),
  );
  if (success) await refreshPlaylists();
  return success;
}

Future<bool> uploadTrackAction(String filePath, {int? playlistKind}) async {
  final success = await runRustAction(
    (ctx) =>
        ctx.uploadUserTrack(filePath: filePath, playlistKind: playlistKind),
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

    final paths = await ctx.downloadTracks(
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

  return await ctx.downloadTracks(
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
      await runRustFetch<int>(
        (ctx) => ctx.deleteDownloadedTracks(trackIds: ids),
      ) ??
      0;
  // Single refresh after the batch: per-track refreshes used to queue
  // thousands of redundant DB reads on large libraries.
  if (deleted > 0) unawaited(refreshDownloadedTracks());

  return deleted;
}
