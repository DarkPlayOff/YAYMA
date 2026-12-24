part of 'library_view.dart';

class _LikedTracksTab extends StatefulWidget {
  final TextEditingController searchController;
  const _LikedTracksTab({required this.searchController});

  @override
  State<_LikedTracksTab> createState() => _LikedTracksTabState();
}

class _LikedTracksTabState extends State<_LikedTracksTab> {
  static const _bulkDownloadConfirmThreshold = 20;
  static String _estimateDownloadSize(List<SimpleTrackDto> tracks) {
    var totalMs = 0;
    for (final t in tracks) {
      totalMs += t.durationMs;
    }
    final bytes = totalMs ~/ 1000 * 20000;
    if (bytes >= 1073741824) {
      return '${(bytes / 1073741824).toStringAsFixed(1)} ГБ';
    }
    return '${(bytes / 1048576).toStringAsFixed(0)} МБ';
  }

  Future<bool> _confirmBulkDownload(
    BuildContext context,
    List<SimpleTrackDto> tracks,
  ) async {
    final result = await showDialog<bool>(
      context: context,
      builder: (context) {
        final cs = Theme.of(context).colorScheme;
        return AppDialog(
          title: 'Скачать ${tracks.length} треков?',
          content: Text(
            'Примерный размер — ${_estimateDownloadSize(tracks)}.',
            style: TextStyle(color: cs.onSurfaceVariant),
          ),
          actions: [
            AppDialog.cancelButton(context),
            M3EElevatedButton(
              onPressed: () => Navigator.pop(context, true),
              child: const Text('Скачать'),
            ),
          ],
        );
      },
    );
    return result ?? false;
  }

  Future<void> _downloadLikedTracks(
    BuildContext context,
    List<SimpleTrackDto> tracks,
    DownloadMode mode,
  ) async {
    if (tracks.length > _bulkDownloadConfirmThreshold) {
      final confirmed = await _confirmBulkDownload(context, tracks);
      if (!mounted || !confirmed) return;
    }
    showAppSuccess('Скачивание ${tracks.length} треков началось...');
    try {
      final paths = await downloadLikedTracksAction(
        tracks,
        toCache: mode == DownloadMode.cache,
      );
      if (!mounted) return;
      showAppSuccess(
        mode == DownloadMode.cache
            ? '\u041b\u044e\u0431\u0438\u043c\u044b\u0435 \u0442\u0440\u0435\u043a\u0438 \u0441\u043e\u0445\u0440\u0430\u043d\u0435\u043d\u044b \u0432 \u043a\u044d\u0448'
            : '\u0421\u043e\u0445\u0440\u0430\u043d\u0435\u043d\u043e \u0444\u0430\u0439\u043b\u043e\u0432: ${paths.length}',
      );
    } on Object catch (e) {
      if (!mounted) return;
      showAppError('Ошибка при скачивании: ${humanizeError(e)}');
    }
  }

  Future<void> _deleteAllLikedTracks(List<SimpleTrackDto> tracks) async {
    try {
      final deleted = await deleteAllLikedTracksAction(tracks);
      if (!mounted) return;
      if (deleted > 0) {
        showAppSuccess('Удалено треков: $deleted');
      }
    } on Object catch (e) {
      if (!mounted) return;
      showAppError('Ошибка при удалении: ${humanizeError(e)}');
    }
  }

  void _showDeleteAllConfirmation(
    BuildContext context,
    List<SimpleTrackDto> tracks,
  ) {
    showDialog<void>(
      context: context,
      builder: (context) {
        final cs = Theme.of(context).colorScheme;
        return AppDialog(
          title: 'Удалить всё?',
          content: Text(
            'Вы действительно хотите удалить все скачанные любимые треки?',
            style: TextStyle(color: cs.onSurfaceVariant),
          ),
          actions: [
            AppDialog.cancelButton(context),
            M3ETextButton(
              onPressed: () {
                Navigator.pop(context);
                unawaited(_deleteAllLikedTracks(tracks));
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

  Future<void> _handleRefresh() async {
    final query = librarySearchQuerySignal.value;
    await refreshLikedTracks(query: query.isEmpty ? null : query, force: true);
    // refreshLikedTracks only subscribes to the stream, so wait for
    // the actual load to finish to keep the spinner visible (huge
    // libraries stream for a while).
    for (var i = 0; i < 300; i++) {
      await Future<void>.delayed(const Duration(milliseconds: 100));
      if (!isLibraryLoadingSignal.value) break;
    }
  }

  @override
  Widget build(BuildContext context) {
    final isNarrow = context.isNarrow;

    // Separate builders per section: only the loading label subscribes to
    // the loaded counter, so per-chunk updates don't rebuild the whole tab.
    return SmoothScroll(
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          SignalBuilder(
            builder: (context) => _buildSearchRow(context, isNarrow),
          ),
          SignalBuilder(
            builder: (context) => _buildLoadingLabel(context, isNarrow),
          ),
          Expanded(
            child: SignalBuilder(
              builder: (context) => _buildTrackList(context, isNarrow),
            ),
          ),
        ],
      ),
    );
  }

  Widget _buildSearchRow(BuildContext context, bool isNarrow) {
    final cs = Theme.of(context).colorScheme;
    // No subscriptions while the tab is hidden.
    final tracks = visibleSignal(context, likedTracksSignal);

    return Padding(
      padding: EdgeInsets.fromLTRB(
        context.horizontalPadding,
        8,
        context.horizontalPadding,
        16,
      ),
      child: Row(
        children: [
          Expanded(
            child: ValueListenableBuilder<TextEditingValue>(
              valueListenable: widget.searchController,
              builder: (context, value, _) => TextField(
                controller: widget.searchController,
                onChanged: setLibrarySearchQuery,
                style: TextStyle(color: cs.onSurface, fontSize: 14),
                decoration: InputDecoration(
                  hintText: 'Поиск в любимых треках...',
                  hintStyle: TextStyle(
                    color: cs.onSurface.withValues(alpha: 0.24),
                  ),
                  prefixIcon: Icon(
                    Icons.search,
                    color: cs.onSurface.withValues(alpha: 0.38),
                    size: 20,
                  ),
                  suffixIcon: value.text.isEmpty
                      ? null
                      : IconButton(
                          icon: Icon(
                            Icons.clear,
                            color: cs.onSurface.withValues(alpha: 0.38),
                            size: 18,
                          ),
                          onPressed: () {
                            widget.searchController.clear();
                            setLibrarySearchQuery('');
                          },
                        ),
                  filled: true,
                  fillColor: cs.onSurface.withValues(alpha: 0.05),
                  isDense: true,
                  border: OutlineInputBorder(
                    borderRadius: BorderRadius.circular(AppRadius.sm),
                    borderSide: BorderSide.none,
                  ),
                  contentPadding: const EdgeInsets.symmetric(
                    horizontal: 16,
                    vertical: 10,
                  ),
                ),
              ),
            ),
          ),
          const SizedBox(width: 12),
          SignalBuilder(
            builder: (context) {
              // No subscriptions while the tab is hidden.
              final isDownloading = visibleSignal(
                context,
                isDownloadingAllLikedTracksSignal,
              );
              final downloadedTracks = visibleSignal(
                context,
                downloadedTracksSignal,
              );
              final allDownloaded =
                  tracks.isNotEmpty &&
                  tracks.every((t) => downloadedTracks.contains(t.id));

              if (allDownloaded) {
                return _LikedTracksCompletedActions(
                  onSelected: (mode) =>
                      unawaited(_downloadLikedTracks(context, tracks, mode)),
                  onPressed: () => _showDeleteAllConfirmation(context, tracks),
                  icon: const Icon(Icons.delete_sweep_rounded),
                  label: 'Удалить всё из кэша',
                  style: IconButton.styleFrom(
                    backgroundColor: cs.onSurface.withValues(alpha: 0.05),
                    foregroundColor: cs.error,
                  ),
                );
              }

              return _LikedTracksDownloadButton(
                onSelected: (mode) =>
                    unawaited(_downloadLikedTracks(context, tracks, mode)),
                onPressed: isDownloading || tracks.isEmpty ? null : () {},
                icon: isDownloading
                    ? const M3ECircularWavyProgressIndicator(
                        strokeWidth: 2,
                        size: 20,
                      )
                    : const Icon(Icons.download_rounded),
                label: 'Скачать всё',
                style: IconButton.styleFrom(
                  backgroundColor: cs.onSurface.withValues(alpha: 0.05),
                  foregroundColor: cs.primary,
                ),
              );
            },
          ),
        ],
      ),
    );
  }

  /// Progress line while more liked tracks are still being loaded.
  Widget _buildLoadingLabel(BuildContext context, bool isNarrow) {
    final cs = Theme.of(context).colorScheme;
    final tracks = visibleSignal(context, likedTracksSignal);
    final isLoading = visibleSignal(context, isLibraryLoadingSignal);
    final loaded = visibleSignal(context, likedTracksLoadedSignal);
    final expected = visibleSignal(context, likedTracksExpectedSignal);
    if (!isLoading || tracks.isEmpty) return const SizedBox.shrink();

    return Padding(
      padding: EdgeInsets.fromLTRB(
        context.horizontalPadding,
        0,
        context.horizontalPadding,
        8,
      ),
      child: Text(
        'Загрузка… $loaded${expected > 0 ? ' / $expected' : ''}',
        style: TextStyle(
          color: cs.onSurface.withValues(alpha: 0.38),
          fontSize: 12,
        ),
      ),
    );
  }

  Widget _buildTrackList(BuildContext context, bool isNarrow) {
    final tracks = visibleSignal(context, likedTracksSignal);
    final query = visibleSignal(context, librarySearchQuerySignal);
    final isLoading = visibleSignal(context, isLibraryLoadingSignal);

    if (tracks.isEmpty) {
      // Peek the counter: only the loading label subscribes to it. The list
      // still refreshes per chunk via likedTracksSignal above.
      final loaded = likedTracksLoadedSignal.peek();
      final expected = likedTracksExpectedSignal.peek();
      return _EmptyState(
        onRefresh: _handleRefresh,
        message: isLoading
            ? 'Загрузка… $loaded${expected > 0 ? ' / $expected' : ''}'
            : query.isEmpty
            ? 'Нет любимых треков'
            : 'Ничего не найдено',
      );
    }

    return AppRefreshIndicator(
      onRefresh: _handleRefresh,
      child: _TrackList(
        tracks: tracks,
        isNarrow: isNarrow,
        onTap: (track) =>
            unawaited(PlaybackController.playLikedTrack(track.id)),
      ),
    );
  }
}

class _LikedTracksCompletedActions extends StatelessWidget {
  final VoidCallback? onPressed;
  final Widget icon;
  final String label;
  final ButtonStyle? style;
  final void Function(DownloadMode mode) onSelected;

  const _LikedTracksCompletedActions({
    required this.onPressed,
    required this.icon,
    required this.label,
    required this.style,
    required this.onSelected,
  });

  @override
  Widget build(BuildContext context) {
    return Row(
      mainAxisSize: MainAxisSize.min,
      children: [
        IconButton(
          onPressed: onPressed,
          icon: Semantics(label: label, child: icon),
          style: style,
        ),
        DownloadTargetMenu(
          compact: true,
          isLoading: false,
          onSelected: onSelected,
        ),
      ],
    );
  }
}

class _LikedTracksDownloadButton extends StatelessWidget {
  final VoidCallback? onPressed;
  final Widget icon;
  final String label;
  final ButtonStyle? style;
  final void Function(DownloadMode mode) onSelected;

  const _LikedTracksDownloadButton({
    required this.onPressed,
    required this.icon,
    required this.label,
    required this.style,
    required this.onSelected,
  });

  @override
  Widget build(BuildContext context) {
    final isEnabled = onPressed != null;
    return IgnorePointer(
      ignoring: !isEnabled,
      child: AppContextMenu<DownloadMode>(
        items: const [
          AppContextMenuItem(
            value: DownloadMode.cache,
            label: 'В кэш приложения',
            icon: Icons.offline_bolt_rounded,
          ),
          AppContextMenuItem(
            value: DownloadMode.files,
            label: 'В отдельные файлы',
            icon: Icons.file_download_rounded,
          ),
          /*
          AppContextMenuItem(
            value: DownloadMode.cache,
            label: 'Р’ РєСЌС€ РїСЂРёР»РѕР¶РµРЅРёСЏ',
            icon: Icons.offline_bolt_rounded,
          ),
          AppContextMenuItem(
            value: DownloadMode.files,
            label: 'Р’ РѕС‚РґРµР»СЊРЅС‹Рµ С„Р°Р№Р»С‹',
            icon: Icons.file_download_rounded,
          ),
          */
        ],
        onSelected: onSelected,
        child: IgnorePointer(
          child: IconButton(
            onPressed: onPressed,
            icon: Semantics(label: label, child: icon),
            style: style,
          ),
        ),
      ),
    );
  }
}

class _PlaylistsTab extends StatelessWidget {
  const _PlaylistsTab();

  @override
  Widget build(BuildContext context) {
    final isNarrow = context.isNarrow;

    final body = SignalBuilder(
      builder: (context) {
        // No subscription while the tab is hidden.
        final playlists = visibleSignal(context, playlistsSignal);

        return AppRefreshIndicator(
          onRefresh: refreshPlaylists,
          child: GridView.builder(
            physics: const AlwaysScrollableScrollPhysics(),
            addAutomaticKeepAlives: false,
            scrollCacheExtent: const ScrollCacheExtent.pixels(500),
            padding: EdgeInsets.fromLTRB(
              context.horizontalPadding,
              context.horizontalPadding,
              context.horizontalPadding,
              140,
            ),
            gridDelegate: SliverGridDelegateWithMaxCrossAxisExtent(
              maxCrossAxisExtent: isNarrow ? 180 : 200,
              mainAxisSpacing: isNarrow ? 16 : 24,
              crossAxisSpacing: isNarrow ? 16 : 24,
              childAspectRatio: isNarrow ? 0.7 : 0.75,
            ),
            // The last tile creates a playlist, so adding one is always at the
            // end of the list the user already has.
            itemCount: playlists.length + 1,
            itemBuilder: (context, index) {
              if (index == playlists.length) return const _CreatePlaylistCard();
              return _PlaylistCard(playlist: playlists[index]);
            },
          ),
        );
      },
    );
    return SmoothScroll(child: body);
  }
}

class _DislikedTracksTab extends StatefulWidget {
  const _DislikedTracksTab();

  @override
  State<_DislikedTracksTab> createState() => _DislikedTracksTabState();
}

class _DislikedTracksTabState extends State<_DislikedTracksTab> {
  @override
  void initState() {
    super.initState();
    unawaited(refreshDislikedTracks());
  }

  @override
  Widget build(BuildContext context) {
    final isNarrow = context.isNarrow;

    final body = SignalBuilder(
      builder: (context) {
        // No subscription while the tab is hidden.
        final tracks = visibleSignal(context, dislikedTracksSignal);
        final isLoading = visibleSignal(context, isDislikedTracksLoadingSignal);

        if (tracks.isEmpty) {
          return _EmptyState(
            onRefresh: refreshDislikedTracks,
            message: isLoading ? 'Загрузка…' : 'Нет нелюбимых треков',
          );
        }

        return AppRefreshIndicator(
          onRefresh: refreshDislikedTracks,
          child: _TrackList(
            tracks: tracks,
            isNarrow: isNarrow,
            onTap: (track) => unawaited(PlaybackController.playTrack(track.id)),
          ),
        );
      },
    );
    return SmoothScroll(child: body);
  }
}

class _LikedAlbumsTab extends StatelessWidget {
  const _LikedAlbumsTab();

  @override
  Widget build(BuildContext context) {
    final isNarrow = context.isNarrow;

    final body = SignalBuilder(
      builder: (context) {
        // No subscription while the tab is hidden.
        final albums = visibleSignal(context, likedAlbumsSignal);

        if (albums.isEmpty) {
          return const _EmptyState(
            onRefresh: refreshLikedAlbums,
            message: 'Нет любимых альбомов',
          );
        }

        return AppRefreshIndicator(
          onRefresh: refreshLikedAlbums,
          child: GridView.builder(
            physics: const AlwaysScrollableScrollPhysics(),
            addAutomaticKeepAlives: false,
            scrollCacheExtent: const ScrollCacheExtent.pixels(500),
            padding: EdgeInsets.fromLTRB(
              isNarrow ? 12 : 32,
              isNarrow ? 12 : 24,
              isNarrow ? 12 : 32,
              140,
            ),
            gridDelegate: SliverGridDelegateWithMaxCrossAxisExtent(
              maxCrossAxisExtent: isNarrow ? 160 : 200,
              mainAxisSpacing: 16,
              crossAxisSpacing: 16,
              childAspectRatio: 0.75,
            ),
            itemCount: albums.length,
            itemBuilder: (context, index) {
              final album = albums[index];
              return CommonMediaCard(
                title: album.title,
                artists: album.artists,
                coverUrl: album.coverUrl,
                onTap: () => navigateTo(AppSection.album, album.id),
              );
            },
          ),
        );
      },
    );
    return SmoothScroll(child: body);
  }
}

class _LikedArtistsTab extends StatelessWidget {
  const _LikedArtistsTab();

  static Future<void> _removeLikedArtist(
    BuildContext context,
    String artistId,
  ) async {
    final success = await removeLikedArtistAction(artistId);
    if (!context.mounted) return;
    if (success) {
      likedArtistsSignal.value = likedArtistsSignal.value
          .where((a) => a.id != artistId)
          .toList();
      showAppSuccess('Исполнитель удалён из любимых');
    } else {
      showAppError('Ошибка при обновлении любимых исполнителей');
    }
  }

  @override
  Widget build(BuildContext context) {
    final isNarrow = context.isNarrow;

    final body = SignalBuilder(
      builder: (context) {
        // No subscription while the tab is hidden.
        final artists = visibleSignal(context, likedArtistsSignal);

        if (artists.isEmpty) {
          return const _EmptyState(
            onRefresh: refreshLikedArtists,
            message: 'Нет любимых исполнителей',
          );
        }

        return AppRefreshIndicator(
          onRefresh: refreshLikedArtists,
          child: GridView.builder(
            physics: const AlwaysScrollableScrollPhysics(),
            addAutomaticKeepAlives: false,
            scrollCacheExtent: const ScrollCacheExtent.pixels(500),
            padding: EdgeInsets.fromLTRB(
              isNarrow ? 12 : 32,
              isNarrow ? 12 : 24,
              isNarrow ? 12 : 32,
              140,
            ),
            gridDelegate: SliverGridDelegateWithMaxCrossAxisExtent(
              maxCrossAxisExtent: isNarrow ? 160 : 200,
              mainAxisSpacing: 16,
              crossAxisSpacing: 16,
              childAspectRatio: 0.75,
            ),
            itemCount: artists.length,
            itemBuilder: (context, index) {
              final artist = artists[index];
              return Stack(
                children: [
                  CommonMediaCard(
                    title: artist.name,
                    subtitle: formatArtistCardSubtitle(
                      monthlyListeners: artist.monthlyListeners,
                      likesCount: artist.likesCount,
                    ),
                    coverUrl: artist.coverUrl,
                    isCircle: true,
                    size: 140,
                    onTap: () => navigateTo(AppSection.artist, artist.id),
                  ),
                  Positioned(
                    top: 4,
                    right: 4,
                    child: IconButton(
                      onPressed: () =>
                          unawaited(_removeLikedArtist(context, artist.id)),
                      icon: const Icon(
                        Icons.favorite_rounded,
                        size: 18,
                        semanticLabel: 'Убрать из любимых',
                      ),
                      style: IconButton.styleFrom(
                        minimumSize: const Size(36, 36),
                        iconSize: 18,
                        backgroundColor: Theme.of(
                          context,
                        ).colorScheme.surface.withValues(alpha: 0.85),
                        foregroundColor: Theme.of(context).colorScheme.primary,
                      ),
                    ),
                  ),
                ],
              );
            },
          ),
        );
      },
    );
    return SmoothScroll(child: body);
  }
}

class _CreatePlaylistCard extends StatelessWidget {
  const _CreatePlaylistCard();

  @override
  Widget build(BuildContext context) {
    final cs = Theme.of(context).colorScheme;

    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        AspectRatio(
          aspectRatio: 1,
          child: M3EButton(
            onPressed: () => showDialog<void>(
              context: context,
              builder: (context) => const _CreatePlaylistDialog(),
            ),
            style: M3EButtonStyle.text,
            semanticLabel: 'Создать плейлист',
            // The button is the cover only, so the tile reads like its
            // neighbours: title below the square, no highlight over it.
            decoration: const M3EButtonDecoration(
              padding: EdgeInsets.zero,
              minimumSize: Size.zero,
              borderRadius: AppRadius.md,
              hoveredRadius: AppRadius.md,
              pressedRadius: AppRadius.md,
              tapTargetSize: MaterialTapTargetSize.shrinkWrap,
            ),
            child: Container(
              decoration: BoxDecoration(
                color: cs.onSurface.withValues(alpha: 0.05),
                borderRadius: BorderRadius.circular(AppRadius.md),
                border: Border.all(color: cs.onSurface.withValues(alpha: 0.12)),
              ),
              // The button centers its child at intrinsic size; stretch the
              // plate to the whole cover.
              child: SizedBox.expand(
                child: Icon(Icons.add_rounded, size: 40, color: cs.primary),
              ),
            ),
          ),
        ),
        const SizedBox(height: 12),
        Text(
          'Создать плейлист',
          style: TextStyle(
            color: cs.onSurface,
            fontWeight: FontWeight.bold,
            fontSize: 16,
          ),
          maxLines: 1,
          overflow: TextOverflow.ellipsis,
        ),
      ],
    );
  }
}

class _PlaylistCard extends StatelessWidget {
  final SimplePlaylistDto playlist;
  const _PlaylistCard({required this.playlist});

  @override
  Widget build(BuildContext context) {
    final cs = Theme.of(context).colorScheme;

    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        AspectRatio(
          aspectRatio: 1,
          child: M3EButton(
            onPressed: () => navigateTo(
              AppSection.playlist,
              '${playlist.uid}:${playlist.kind}',
            ),
            style: M3EButtonStyle.text,
            semanticLabel: '${playlist.title}, ${playlist.trackCount} треков',
            // The button is the cover only, so the highlight stops at the
            // square and the title below stays plain.
            decoration: const M3EButtonDecoration(
              padding: EdgeInsets.zero,
              minimumSize: Size.zero,
              borderRadius: AppRadius.md,
              hoveredRadius: AppRadius.md,
              pressedRadius: AppRadius.md,
              tapTargetSize: MaterialTapTargetSize.shrinkWrap,
            ),
            child: Container(
              decoration: BoxDecoration(
                borderRadius: BorderRadius.circular(AppRadius.md),
                boxShadow: [
                  BoxShadow(
                    color: Colors.black.withValues(alpha: 0.4),
                    blurRadius: 12,
                    offset: const Offset(0, 6),
                  ),
                ],
              ),
              // The button centers its child at intrinsic size; stretch the
              // cover to the whole tile.
              child: SizedBox.expand(
                child: AppCover(
                  coverUrl: playlist.coverUrl,
                  size: 200,
                  borderRadius: AppRadius.md,
                ),
              ),
            ),
          ),
        ),
        const SizedBox(height: 12),
        Text(
          playlist.title,
          style: TextStyle(
            color: cs.onSurface,
            fontWeight: FontWeight.bold,
            fontSize: 16,
          ),
          maxLines: 1,
          overflow: TextOverflow.ellipsis,
        ),
        const SizedBox(height: 4),
        Text(
          '${playlist.trackCount} треков',
          style: TextStyle(
            color: cs.onSurface.withValues(alpha: 0.38),
            fontSize: 13,
          ),
        ),
      ],
    );
  }
}

/// Owns its [TextEditingController] so it dies with the dialog widget, not on
/// pop: the exiting dialog still rebuilds (e.g. when the keyboard closes) and
/// a disposed controller then throws "used after being disposed".
class _CreatePlaylistDialog extends StatefulWidget {
  const _CreatePlaylistDialog();

  @override
  State<_CreatePlaylistDialog> createState() => _CreatePlaylistDialogState();
}

class _CreatePlaylistDialogState extends State<_CreatePlaylistDialog> {
  final TextEditingController _controller = TextEditingController();
  bool _isPublic = false;

  @override
  void dispose() {
    _controller.dispose();
    super.dispose();
  }

  Future<void> _create() async {
    final title = _controller.text;
    if (title.isEmpty) return;

    final success = await createPlaylistAction(title, isPublic: _isPublic);
    if (!mounted) return;
    Navigator.pop(context);
    if (!success) {
      showAppError('Ошибка при создании плейлиста');
    } else {
      showAppSuccess('Плейлист "$title" создан');
    }
  }

  @override
  Widget build(BuildContext context) {
    final cs = Theme.of(context).colorScheme;

    return AppDialog(
      title: 'Новый плейлист',
      content: Column(
        mainAxisSize: MainAxisSize.min,
        children: [
          TextField(
            controller: _controller,
            style: TextStyle(color: cs.onSurface),
            decoration: InputDecoration(
              hintText: 'Название',
              hintStyle: TextStyle(color: cs.onSurface.withValues(alpha: 0.24)),
              filled: true,
              fillColor: cs.onSurface.withValues(alpha: 0.05),
              border: OutlineInputBorder(
                borderRadius: BorderRadius.circular(AppRadius.sm),
                borderSide: BorderSide.none,
              ),
            ),
          ),
          const SizedBox(height: 16),
          SwitchListTile(
            title: Text(
              'Публичный',
              style: TextStyle(color: cs.onSurfaceVariant),
            ),
            value: _isPublic,
            onChanged: (val) => setState(() => _isPublic = val),
          ),
        ],
      ),
      actions: [
        AppDialog.cancelButton(context),
        M3EElevatedButton(onPressed: _create, child: const Text('Создать')),
      ],
    );
  }
}
