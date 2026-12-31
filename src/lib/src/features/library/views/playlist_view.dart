import 'dart:async';

import 'package:file_picker/file_picker.dart';
import 'package:m3e_core/m3e_core.dart';
import 'package:material_ui/material_ui.dart';
import 'package:signals_flutter/signals_flutter.dart';
import 'package:yayma/src/app/app_platform.dart';
import 'package:yayma/src/app/session.dart';
import 'package:yayma/src/features/core/providers/navigation_provider.dart';
import 'package:yayma/src/features/core/providers/notification_provider.dart';
import 'package:yayma/src/features/core/services/app_error.dart';
import 'package:yayma/src/features/core/services/debouncer.dart';
import 'package:yayma/src/features/core/theme/app_tokens.dart';
import 'package:yayma/src/features/core/views/widgets/app_context_menu.dart';
import 'package:yayma/src/features/core/views/widgets/app_cover.dart';
import 'package:yayma/src/features/core/views/widgets/download_menu.dart';
import 'package:yayma/src/features/core/views/widgets/responsive.dart';
import 'package:yayma/src/features/core/views/widgets/tab_visibility.dart';
import 'package:yayma/src/features/core/views/widgets/ui_components.dart';
import 'package:yayma/src/features/library/providers/library_provider.dart';
import 'package:yayma/src/features/library/views/track_context_sheet.dart';
import 'package:yayma/src/features/library/views/track_tile.dart';
import 'package:yayma/src/features/playback/providers/playback_provider.dart';
import 'package:yayma/src/features/playback/providers/wave_provider.dart';
import 'package:yayma/src/rust_models.dart';

class PlaylistView extends StatefulWidget {
  final String? uid;
  final String? kind;
  const PlaylistView({super.key, this.uid, this.kind});

  @override
  State<PlaylistView> createState() => _PlaylistViewState();
}

class _PlaylistViewState extends State<PlaylistView> {
  static const _searchDebounceDelay = Duration(milliseconds: 300);
  late final FutureSignal<PlaylistDetailsDto?> _playlistAsync;
  // Signal to store metadata (title), so it doesn't disappear during search
  final FlutterSignal<PlaylistDetailsDto?> _playlistMetadata =
      signal<PlaylistDetailsDto?>(null);
  final FlutterSignal<String> _searchQuery = signal('');
  final _searchController = TextEditingController();
  final Debouncer _searchDebouncer = Debouncer();
  // Monotonic fetch sequence: only the latest fetch may publish metadata;
  // FutureSignal itself drops stale results via its _currentFuture check.
  var _fetchSeq = 0;
  EffectCleanup? _refreshSub;
  var _lastRefreshSeen = 0;

  @override
  void initState() {
    super.initState();
    final uStr = widget.uid;
    final kStr = widget.kind;

    _playlistAsync = futureSignal(() async {
      if (uStr == null || kStr == null) return null;
      final u = int.tryParse(uStr);
      final k = int.tryParse(kStr);
      if (u == null || k == null) return null;
      final ctx = appContextSignal.value;
      if (ctx == null) return null;

      final seq = ++_fetchSeq;
      final query = _searchQuery.value;

      final result = await ctx.getPlaylistDetails(
        uid: u,
        kind: k,
        query: query.isEmpty ? null : query,
      );

      // Store metadata for the unfiltered view, but only from the latest
      // fetch: a slow earlier one must not overwrite a newer result.
      if (seq == _fetchSeq && query.isEmpty) {
        _playlistMetadata.value = result;
      }

      return result;
    });

    // Debounce before publishing (search_provider pattern): the fetch only
    // reruns once typing pauses, not once per keystroke.
    _searchController.addListener(() {
      _searchDebouncer.run(() {
        _searchQuery.value = _searchController.text;
      }, _searchDebounceDelay);
    });

    _lastRefreshSeen = refreshRequestSignal.peek();
    _refreshSub = refreshRequestSignal.subscribe((count) {
      if (count == _lastRefreshSeen) return;
      _lastRefreshSeen = count;
      final nav = currentNavStateSignal.peek();
      if (nav.section == AppSection.playlist &&
          nav.id == '${widget.uid}:${widget.kind}') {
        unawaited(_playlistAsync.refresh());
      }
    });
  }

  @override
  void dispose() {
    _refreshSub?.call();
    _searchDebouncer.dispose();
    _searchController.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    if (widget.uid == null || widget.kind == null) {
      return const Center(child: Text('Плейлист не выбран'));
    }

    return SignalBuilder(
      builder: (context) {
        // No subscriptions while the screen is hidden (local signals keep
        // loading in the background, the UI just doesn't rebuild for it).
        final meta = visibleSignal(context, _playlistMetadata);
        final state = visibleSignal(context, _playlistAsync);

        // Show full loader only if we have NO data yet
        if (meta == null && state.isLoading) {
          return const Center(child: CommonLoadingWidget());
        }

        if (state.hasError && meta == null) {
          return Center(
            child: CommonErrorWidget(
              error: state.error!,
              onRetry: requestGlobalRefresh,
            ),
          );
        }

        if (meta == null) {
          return const Center(child: Text('Плейлист не найден'));
        }

        return _PlaylistContent(
          playlist: meta,
          tracks: state.value?.tracks ?? [],
          isLoading: state.isLoading,
          refresh: () => _playlistAsync.refresh(),
          searchController: _searchController,
        );
      },
    );
  }
}

class _PlaylistContent extends StatefulWidget {
  final PlaylistDetailsDto playlist;
  final List<SimpleTrackDto> tracks;
  final bool isLoading;
  final Future<void> Function() refresh;
  final TextEditingController searchController;

  const _PlaylistContent({
    required this.playlist,
    required this.tracks,
    required this.isLoading,
    required this.refresh,
    required this.searchController,
  });

  @override
  State<_PlaylistContent> createState() => _PlaylistContentState();
}

class _PlaylistContentState extends State<_PlaylistContent> {
  // List of tracks for local manipulations (reorder)
  late List<SimpleTrackDto> _localTracks;
  bool _isDownloading = false;

  @override
  void initState() {
    super.initState();
    _localTracks = List.from(widget.tracks);
  }

  @override
  void didUpdateWidget(_PlaylistContent oldWidget) {
    super.didUpdateWidget(oldWidget);
    // Update local list only when new data arrives
    if (widget.tracks != oldWidget.tracks) {
      _localTracks = List.from(widget.tracks);
    }
  }

  // Foreign playlists (from search) are read-only in this view: every edit
  // action addresses the signed-in account by `kind` only, which would hit
  // our own playlist sharing that kind.
  bool get _isOwn => widget.playlist.uid == accountSignal.value?.uid;

  Future<void> _handleUpload(BuildContext context) async {
    final files = await FilePicker.pickFiles(
      type: FileType.custom,
      allowedExtensions: ['mp3', 'flac'],
    );

    if (files.isEmpty || files.single.path == null) return;

    final filePath = files.single.path!;
    if (context.mounted) {
      showAppSuccess('Загрузка трека началась...');
    }

    final success = await uploadTrackAction(
      filePath,
      playlistKind: widget.playlist.kind,
    );

    if (context.mounted) {
      if (success) {
        showAppSuccess('Трек успешно загружен');
        unawaited(widget.refresh());
      } else {
        showAppError('Ошибка при загрузке трека');
      }
    }
  }

  Future<void> _handlePlaylistAction(String value) async {
    switch (value) {
      case 'wave':
        await WaveController.playStation(
          'playlist:${widget.playlist.uid}:${widget.playlist.kind}',
        );
      case 'rename':
        await _showRenameDialog(context, widget.playlist);
      case 'visibility':
        await setPlaylistVisibilityAction(
          widget.playlist.kind,
          isPublic: !widget.playlist.isPublic,
        );
        unawaited(widget.refresh());
      case 'delete':
        await _showDeleteConfirm(context, widget.playlist);
    }
  }

  /// Android: the same options as the desktop popup, as a bottom sheet.
  Future<void> _showPlaylistSheet() {
    return showTrackSubActionSheet(
      context,
      title: 'Плейлист',
      actionsBuilder: () => [
        const TrackSheetAction(
          value: 'wave',
          label: 'Моя волна по плейлисту',
          icon: Icons.waves_rounded,
        ),
        if (_isOwn) ...[
          const TrackSheetAction(
            value: 'rename',
            label: 'Переименовать',
            icon: Icons.edit_rounded,
          ),
          TrackSheetAction(
            value: 'visibility',
            label: widget.playlist.isPublic
                ? 'Сделать приватным'
                : 'Сделать публичным',
            icon: widget.playlist.isPublic
                ? Icons.lock_outline_rounded
                : Icons.public_rounded,
          ),
          TrackSheetAction(
            value: 'delete',
            label: 'Удалить плейлист',
            icon: Icons.delete_forever_rounded,
            color: Theme.of(context).colorScheme.error,
          ),
        ],
      ],
      onSelected: (value) => unawaited(_handlePlaylistAction(value)),
    );
  }

  Future<void> _downloadPlaylist(DownloadMode mode) async {
    if (_isDownloading || widget.playlist.tracks.isEmpty) return;

    setState(() => _isDownloading = true);
    showAppSuccess(
      mode == DownloadMode.cache
          ? 'Скачивание плейлиста в кэш началось...'
          : 'Скачивание плейлиста в файлы началось...',
    );

    try {
      if (mode == DownloadMode.cache) {
        final ctx = appContextSignal.value;
        if (ctx == null) return;
        final trackIds = widget.playlist.tracks
            .where((track) => !downloadedTracksSignal.value.contains(track.id))
            .map((track) => track.id)
            .toList();
        if (trackIds.isNotEmpty) {
          await ctx.downloadTracks(trackIds: trackIds, toCache: true);
          unawaited(refreshDownloadedTracks());
        }
        if (!mounted) return;
        showAppSuccess('Плейлист сохранён в кэш');
      } else {
        final paths = await downloadCollectionToFilesAction(
          widget.playlist.tracks,
          collectionName: 'Плейлист - ${widget.playlist.title}',
        );

        if (!mounted) return;
        showAppSuccess('Сохранено файлов: ${paths.length}');
      }
    } on Object catch (e) {
      if (!mounted) return;
      showAppError('Ошибка при скачивании плейлиста: ${humanizeError(e)}');
    } finally {
      if (mounted) setState(() => _isDownloading = false);
    }
  }

  @override
  Widget build(BuildContext context) {
    final cs = Theme.of(context).colorScheme;
    final searchActive = widget.searchController.text.isNotEmpty;
    final isMobile = AppPlatform.isMobile;
    final isOwn = _isOwn;

    return CommonDetailSliverLayout(
      onRefresh: widget.refresh,
      header: CommonDetailHeader(
        type: 'Плейлист',
        title: widget.playlist.title,
        coverUrl: widget.playlist.coverUrl,
        titleTrailing: isMobile
            ? IconButton(
                icon: Icon(
                  Icons.more_vert_rounded,
                  color: cs.onSurfaceVariant,
                  size: 32,
                  semanticLabel: 'Опции плейлиста',
                ),
                onPressed: _showPlaylistSheet,
              )
            : AppContextMenu<String>(
                onSelected: (value) => unawaited(_handlePlaylistAction(value)),
                items: [
                  const AppContextMenuItem(
                    value: 'wave',
                    label: 'Моя волна по плейлисту',
                    icon: Icons.waves_rounded,
                  ),
                  if (isOwn) ...[
                    const AppContextMenuItem(
                      value: 'rename',
                      label: 'Переименовать',
                      icon: Icons.edit_rounded,
                    ),
                    AppContextMenuItem(
                      value: 'visibility',
                      label: widget.playlist.isPublic
                          ? 'Сделать приватным'
                          : 'Сделать публичным',
                      icon: widget.playlist.isPublic
                          ? Icons.lock_outline_rounded
                          : Icons.public_rounded,
                    ),
                    AppContextMenuItem(
                      value: 'delete',
                      label: 'Удалить плейлист',
                      icon: Icons.delete_forever_rounded,
                      color: cs.error,
                    ),
                  ],
                ],
                child: IconButton(
                  icon: Icon(
                    Icons.more_vert_rounded,
                    color: cs.onSurfaceVariant,
                    size: 32,
                    semanticLabel: 'Опции плейлиста',
                  ),
                  onPressed: null,
                ),
              ),
        actions: isMobile
            ? [
                Row(
                  mainAxisSize: MainAxisSize.min,
                  children: [
                    IconButton(
                      onPressed: () => PlaybackController.playPlaylist(
                        widget.playlist.uid,
                        widget.playlist.kind,
                      ),
                      icon: const Icon(
                        Icons.play_arrow_rounded,
                        semanticLabel: 'Слушать',
                      ),
                      style: IconButton.styleFrom(
                        minimumSize: const Size(64, 56),
                        iconSize: 26,
                        backgroundColor: cs.onSurface.withValues(alpha: 0.1),
                        foregroundColor: cs.onSurface,
                        side: BorderSide(color: cs.outlineVariant),
                      ),
                    ),
                    if (isOwn) ...[
                      const SizedBox(width: 8),
                      IconButton(
                        onPressed: () => _handleUpload(context),
                        icon: const Icon(
                          Icons.upload_rounded,
                          semanticLabel: 'Загрузить трек',
                        ),
                        style: IconButton.styleFrom(
                          minimumSize: const Size(64, 56),
                          iconSize: 26,
                          backgroundColor: cs.onSurface.withValues(alpha: 0.1),
                          foregroundColor: cs.onSurface,
                          side: BorderSide(color: cs.outlineVariant),
                        ),
                      ),
                    ],
                    const SizedBox(width: 8),
                    DownloadTargetMenu(
                      compact: true,
                      isLoading: _isDownloading,
                      onSelected: (mode) => unawaited(_downloadPlaylist(mode)),
                    ),
                  ],
                ),
              ]
            : [
                M3EButton.icon(
                  onPressed: () => PlaybackController.playPlaylist(
                    widget.playlist.uid,
                    widget.playlist.kind,
                  ),
                  icon: const Icon(Icons.play_arrow_rounded),
                  label: const Text('Слушать'),
                  size: M3EButtonSize.md,
                ),
                if (isOwn) ...[
                  const SizedBox(width: 12),
                  M3EButton.icon(
                    onPressed: () => _handleUpload(context),
                    icon: const Icon(Icons.upload_rounded),
                    label: const Text('Загрузить трек'),
                    style: M3EButtonStyle.outlined,
                    size: M3EButtonSize.md,
                    decoration: M3EButtonDecoration.styleFrom(
                      backgroundColor: cs.onSurface.withValues(alpha: 0.1),
                      foregroundColor: cs.onSurface,
                    ),
                  ),
                ],
                const SizedBox(width: 12),
                DownloadTargetMenu(
                  compact: false,
                  isLoading: _isDownloading,
                  onSelected: (mode) => unawaited(_downloadPlaylist(mode)),
                ),
              ],
      ),
      slivers: [
        SliverToBoxAdapter(
          child: Padding(
            padding: const EdgeInsets.fromLTRB(40, 0, 40, 16),
            child: TextField(
              controller: widget.searchController,
              style: TextStyle(color: cs.onSurface),
              decoration: InputDecoration(
                hintText: 'Поиск в плейлисте...',
                hintStyle: TextStyle(
                  color: cs.onSurface.withValues(alpha: 0.24),
                ),
                prefixIcon: Icon(
                  Icons.search,
                  color: cs.onSurface.withValues(alpha: 0.38),
                ),
                suffixIcon: widget.searchController.text.isNotEmpty
                    ? IconButton(
                        icon: Icon(
                          Icons.clear,
                          color: cs.onSurface.withValues(alpha: 0.38),
                        ),
                        onPressed: () {
                          widget.searchController.clear();
                        },
                      )
                    : null,
                filled: true,
                fillColor: cs.onSurface.withValues(alpha: 0.05),
                border: OutlineInputBorder(
                  borderRadius: BorderRadius.circular(AppRadius.lg),
                  borderSide: BorderSide.none,
                ),
                contentPadding: const EdgeInsets.symmetric(
                  horizontal: 16,
                  vertical: 12,
                ),
              ),
            ),
          ),
        ),
        if (widget.isLoading)
          const SliverFillRemaining(
            hasScrollBody: false,
            child: Center(child: CommonLoadingWidget()),
          )
        else if (_localTracks.isEmpty)
          SliverFillRemaining(
            hasScrollBody: false,
            child: Center(
              child: Text(
                'Ничего не найдено',
                style: TextStyle(color: cs.onSurface.withValues(alpha: 0.38)),
              ),
            ),
          )
        else if (searchActive || !isOwn)
          SliverM3ESegmentedList(
            haptic: M3EHapticFeedback.light,
            itemCount: _localTracks.length,
            addAutomaticKeepAlives: false,
            color: Colors.transparent,
            padding: EdgeInsets.symmetric(
              horizontal: context.isNarrow ? 0 : 40,
              vertical: 4,
            ),
            itemBuilder: (context, index) {
              final track = _localTracks[index];
              return _TrackTile(
                track: track,
                index: index,
                playlist: widget.playlist,
                canEdit: isOwn,
                onRemove: () async {
                  final success = await removeTrackFromPlaylistAction(
                    widget.playlist.kind,
                    track.id,
                    track.albumId,
                  );
                  if (success) unawaited(widget.refresh());
                },
              );
            },
          )
        else
          SliverReorderableList(
            itemBuilder: (context, index) {
              final track = _localTracks[index];
              return KeyedSubtree(
                key: ValueKey('${track.id}_$index'),
                child: _TrackTile(
                  track: track,
                  index: index,
                  playlist: widget.playlist,
                  dragEnabled: true,
                  onRemove: () async {
                    final success = await removeTrackFromPlaylistAction(
                      widget.playlist.kind,
                      track.id,
                      track.albumId,
                    );
                    if (success) unawaited(widget.refresh());
                  },
                ),
              );
            },
            itemCount: _localTracks.length,
            // onReorderItem already shifts newIndex down for items moved
            // downward; subtracting again here made reordering a no-op.
            onReorderItem: (oldIndex, newIndex) async {
              setState(() {
                final item = _localTracks.removeAt(oldIndex);
                _localTracks.insert(newIndex, item);
              });

              final track = _localTracks[newIndex];
              final success = await moveTrackInPlaylistAction(
                widget.playlist.kind,
                oldIndex,
                newIndex,
                track.id,
                track.albumId,
              );

              if (!success) {
                unawaited(widget.refresh());
              }
            },
          ),
      ],
    );
  }

  Future<void> _showRenameDialog(
    BuildContext context,
    PlaylistDetailsDto playlist,
  ) async {
    final title = await showTextPromptDialog(
      context,
      title: 'Переименовать плейлист',
      initial: playlist.title,
      autofocus: true,
      confirmLabel: 'Сохранить',
    );
    if (title == null || title.isEmpty) return;

    await renamePlaylistAction(playlist.kind, title);
    unawaited(widget.refresh());
  }

  Future<void> _showDeleteConfirm(
    BuildContext context,
    PlaylistDetailsDto playlist,
  ) async {
    await showDialog<void>(
      context: context,
      builder: (context) {
        final cs = Theme.of(context).colorScheme;
        return AppDialog(
          title: 'Удалить плейлист?',
          content: Text(
            "Вы уверены, что хотите удалить '${playlist.title}'? Это действие нельзя отменить.",
            style: TextStyle(color: cs.onSurfaceVariant),
          ),
          actions: [
            AppDialog.cancelButton(context),
            M3ETextButton(
              onPressed: () async {
                await deletePlaylistAction(playlist.kind);
                if (context.mounted) {
                  Navigator.pop(context);
                  setSection(AppSection.liked);
                }
              },
              child: Text(
                'Удалить',
                style: TextStyle(color: cs.error, fontWeight: FontWeight.w700),
              ),
            ),
          ],
        );
      },
    );
  }
}

class _TrackTile extends StatelessWidget {
  final SimpleTrackDto track;
  final int index;
  final PlaylistDetailsDto playlist;
  final VoidCallback onRemove;
  final bool dragEnabled;
  final bool canEdit;

  const _TrackTile({
    required this.track,
    required this.index,
    required this.playlist,
    required this.onRemove,
    this.dragEnabled = false,
    this.canEdit = true,
  });

  @override
  Widget build(BuildContext context) {
    final cs = Theme.of(context).colorScheme;
    final dragIndicator = Icon(
      Icons.drag_indicator_rounded,
      color: cs.onSurface.withValues(alpha: 0.38),
      size: 20,
    );
    // No grip dots in read-only (foreign) playlists — nothing to reorder.
    final dragHandle = !canEdit
        ? const SizedBox.shrink()
        : dragEnabled
        ? ReorderableDragStartListener(index: index, child: dragIndicator)
        : dragIndicator;
    return CommonTrackTile(
      trackId: track.id,
      title: track.title,
      version: track.version,
      isSpoofed: track.isSpoofed,
      artists: track.artists,
      albumId: track.albumId,
      sheetCoverUrl: track.coverUrl,
      leading: SizedBox(
        width: 84,
        child: Row(
          children: [
            dragHandle,
            AppCover(coverUrl: track.coverUrl),
          ],
        ),
      ),
      trailing: Text(
        formatDuration(track.durationMs),
        style: TextStyle(color: cs.onSurface.withValues(alpha: 0.38)),
      ),
      hoverActions: [
        if (canEdit)
          IconButton(
            icon: Icon(
              Icons.playlist_remove_rounded,
              color: cs.error,
              semanticLabel: 'Удалить из плейлиста',
            ),
            onPressed: onRemove,
          ),
      ],
      onTap: () => PlaybackController.playPlaylistTrack(
        playlist.uid,
        playlist.kind,
        track.id,
      ),
      onTitleTap: () {
        if (track.albumId != null) {
          navigateTo(AppSection.album, track.albumId?.toString());
        }
      },
    );
  }
}
