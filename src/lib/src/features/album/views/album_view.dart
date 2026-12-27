import 'dart:async';

import 'package:flutter/services.dart';
import 'package:m3e_core/m3e_core.dart';
import 'package:material_ui/material_ui.dart';
import 'package:signals_flutter/signals_flutter.dart';
import 'package:yayma/src/app/app_platform.dart';
import 'package:yayma/src/app/session.dart';
import 'package:yayma/src/features/core/providers/navigation_provider.dart';
import 'package:yayma/src/features/core/providers/notification_provider.dart';
import 'package:yayma/src/features/core/services/app_error.dart';
import 'package:yayma/src/features/core/views/widgets/download_menu.dart';
import 'package:yayma/src/features/core/views/widgets/responsive.dart';
import 'package:yayma/src/features/core/views/widgets/tab_visibility.dart';
import 'package:yayma/src/features/core/views/widgets/ui_components.dart';
import 'package:yayma/src/features/library/providers/library_provider.dart';
import 'package:yayma/src/features/library/views/track_tile.dart';
import 'package:yayma/src/features/playback/providers/playback_provider.dart';
import 'package:yayma/src/rust_models.dart';

class AlbumView extends StatefulWidget {
  final String? albumId;
  const AlbumView({super.key, this.albumId});

  @override
  State<AlbumView> createState() => _AlbumViewState();
}

class _AlbumViewState extends State<AlbumView> {
  late final FutureSignal<AlbumDetailsDto?> _albumAsync;
  final FlutterSignal<bool> _isDownloadingAlbum = signal(false);
  EffectCleanup? _refreshSub;
  var _lastRefreshSeen = 0;

  @override
  void initState() {
    super.initState();
    final idStr = widget.albumId;
    _albumAsync = futureSignal(() async {
      if (idStr == null) return null;
      final id = int.tryParse(idStr);
      if (id == null) return null;
      final ctx = appContextSignal.value;
      if (ctx == null) return null;
      return await ctx.getAlbumDetails(albumId: id);
    });
    unawaited(refreshLikedAlbums());
    _lastRefreshSeen = refreshRequestSignal.peek();
    _refreshSub = refreshRequestSignal.subscribe((count) {
      if (count == _lastRefreshSeen) return;
      _lastRefreshSeen = count;
      final nav = currentNavStateSignal.peek();
      if (nav.section == AppSection.album && nav.id == widget.albumId) {
        unawaited(_handleRefresh());
      }
    });
  }

  @override
  void dispose() {
    _refreshSub?.call();
    super.dispose();
  }

  Future<void> _handleRefresh() async {
    await Future.wait([_albumAsync.refresh(), refreshLikedAlbums()]);
  }

  Future<void> _toggleAlbumLike(AlbumDetailsDto album, bool isLiked) async {
    final success = isLiked
        ? await removeLikedAlbumAction(album.id)
        : await addLikedAlbumAction(album.id);

    if (!mounted) return;
    if (success) {
      final current = likedAlbumsSignal.value;
      if (isLiked) {
        likedAlbumsSignal.value = current
            .where((a) => a.id != album.id)
            .toList();
      } else if (!current.any((a) => a.id == album.id)) {
        likedAlbumsSignal.value = [
          SimpleAlbumDto(
            id: album.id,
            title: album.title,
            artists: album.artists,
            year: album.year,
            coverUrl: album.coverUrl,
          ),
          ...current,
        ];
      }

      showAppSuccess(
        isLiked ? 'Альбом удалён из любимых' : 'Альбом добавлен в любимые',
      );
    } else {
      showAppError('Ошибка при обновлении любимых альбомов');
    }
  }

  Future<void> _copyAlbumLink(AlbumDetailsDto album) async {
    await Clipboard.setData(
      ClipboardData(text: 'https://music.yandex.ru/album/${album.id}'),
    );
    showAppSuccess('Ссылка скопирована');
  }

  Future<void> _downloadAlbum(AlbumDetailsDto album, DownloadMode mode) async {
    if (_isDownloadingAlbum.value) return;

    final ctx = appContextSignal.value;
    if (ctx == null) return;

    _isDownloadingAlbum.value = true;
    showAppSuccess(
      mode == DownloadMode.cache
          ? 'Скачивание альбома в кэш началось...'
          : 'Скачивание альбома в файлы началось...',
    );

    try {
      if (mode == DownloadMode.cache) {
        final trackIds = album.tracks
            .where((t) => !downloadedTracksSignal.value.contains(t.id))
            .map((t) => t.id)
            .toList();

        if (trackIds.isNotEmpty) {
          await ctx.downloadTracks(trackIds: trackIds, toCache: true);
          unawaited(refreshDownloadedTracks());
        }

        if (!mounted) return;
        showAppSuccess('Альбом сохранён в кэш');
      } else {
        final paths = await downloadCollectionToFilesAction(
          album.tracks,
          collectionName: 'Альбом - ${album.title}',
        );

        if (!mounted) return;
        showAppSuccess('Сохранено файлов: ${paths.length}');
      }
    } on Object catch (e) {
      if (!mounted) return;
      showAppError('Ошибка при скачивании: ${humanizeError(e)}');
    } finally {
      _isDownloadingAlbum.value = false;
    }
  }

  @override
  Widget build(BuildContext context) {
    if (widget.albumId == null) {
      return const Center(child: Text('Альбом не выбран'));
    }

    return SignalBuilder(
      builder: (context) {
        // No subscription while the screen is hidden.
        return CommonAsyncView<AlbumDetailsDto?>(
          state: visibleSignal(context, _albumAsync),
          isEmpty: (album) => album == null,
          onRetry: requestGlobalRefresh,
          empty: const Center(child: Text('Альбом не найден')),
          builder: (context, album) {
            final albumData = album!;
            return SignalBuilder(
              builder: (context) {
                final cs = Theme.of(context).colorScheme;
                // No subscriptions while the screen is hidden.
                final isLiked = visibleSignal(
                  context,
                  likedAlbumsSignal,
                ).any((likedAlbum) => likedAlbum.id == albumData.id);
                final isDownloading = visibleSignal(
                  context,
                  _isDownloadingAlbum,
                );
                final isMobile = AppPlatform.isMobile;

                final downloadAction = DownloadTargetMenu(
                  compact: isMobile,
                  isLoading: isDownloading,
                  onSelected: (mode) =>
                      unawaited(_downloadAlbum(albumData, mode)),
                );

                return CommonDetailSliverLayout(
                  onRefresh: _handleRefresh,
                  header: CommonDetailHeader(
                    type: 'Альбом',
                    title: albumData.title,
                    artists: albumData.artists,
                    secondarySubtitle: albumData.year?.toString(),
                    coverUrl: albumData.coverUrl,
                    actions: isMobile
                        ? [
                            Row(
                              children: [
                                Expanded(
                                  child: Padding(
                                    padding: const EdgeInsets.only(right: 6),
                                    child: Center(
                                      child: IconButton(
                                        onPressed: () => unawaited(
                                          _toggleAlbumLike(albumData, isLiked),
                                        ),
                                        icon: Icon(
                                          isLiked
                                              ? Icons.favorite_rounded
                                              : Icons.favorite_border_rounded,
                                          semanticLabel: isLiked
                                              ? 'В любимых'
                                              : 'В любимые',
                                        ),
                                        style: IconButton.styleFrom(
                                          minimumSize: const Size(64, 56),
                                          iconSize: 26,
                                          backgroundColor: isLiked
                                              ? cs.primary
                                              : cs.onSurface.withValues(
                                                  alpha: 0.1,
                                                ),
                                          foregroundColor: isLiked
                                              ? cs.onPrimary
                                              : cs.onSurface,
                                          side: isLiked
                                              ? null
                                              : BorderSide(
                                                  color: cs.outlineVariant,
                                                ),
                                        ),
                                      ),
                                    ),
                                  ),
                                ),
                                Expanded(
                                  child: Padding(
                                    padding: const EdgeInsets.only(right: 6),
                                    child: Center(
                                      child: IconButton(
                                        onPressed: () => unawaited(
                                          _copyAlbumLink(albumData),
                                        ),
                                        icon: const Icon(
                                          Icons.link_rounded,
                                          semanticLabel: 'Ссылка',
                                        ),
                                        style: IconButton.styleFrom(
                                          minimumSize: const Size(64, 56),
                                          iconSize: 26,
                                          backgroundColor: cs.onSurface
                                              .withValues(alpha: 0.1),
                                          foregroundColor: cs.onSurface,
                                          side: BorderSide(
                                            color: cs.outlineVariant,
                                          ),
                                        ),
                                      ),
                                    ),
                                  ),
                                ),
                                Expanded(child: Center(child: downloadAction)),
                              ],
                            ),
                          ]
                        : [
                            M3EButton.icon(
                              onPressed: () => unawaited(
                                _toggleAlbumLike(albumData, isLiked),
                              ),
                              icon: Icon(
                                isLiked
                                    ? Icons.favorite_rounded
                                    : Icons.favorite_border_rounded,
                              ),
                              label: Text(isLiked ? 'В любимых' : 'В любимые'),
                              style: isLiked
                                  ? M3EButtonStyle.filled
                                  : M3EButtonStyle.outlined,
                              size: M3EButtonSize.md,
                              decoration: isLiked
                                  ? null
                                  : M3EButtonDecoration.styleFrom(
                                      backgroundColor: cs.onSurface.withValues(
                                        alpha: 0.1,
                                      ),
                                      foregroundColor: cs.onSurface,
                                    ),
                            ),
                            M3EButton.icon(
                              onPressed: () =>
                                  unawaited(_copyAlbumLink(albumData)),
                              icon: const Icon(Icons.link_rounded),
                              label: const Text('Ссылка'),
                              style: M3EButtonStyle.outlined,
                              size: M3EButtonSize.md,
                              decoration: M3EButtonDecoration.styleFrom(
                                backgroundColor: cs.onSurface.withValues(
                                  alpha: 0.1,
                                ),
                                foregroundColor: cs.onSurface,
                              ),
                            ),
                            downloadAction,
                          ],
                  ),
                  slivers: [
                    SliverM3ESegmentedList(
                      haptic: M3EHapticFeedback.light,
                      itemCount: albumData.tracks.length,
                      addAutomaticKeepAlives: false,
                      color: Colors.transparent,
                      padding: EdgeInsets.symmetric(
                        horizontal: context.isNarrow ? 0 : 16,
                        vertical: 4,
                      ),
                      itemBuilder: (context, index) {
                        final track = albumData.tracks[index];
                        return CommonTrackTile(
                          trackId: track.id,
                          title: track.title,
                          version: track.version,
                          isSpoofed: track.isSpoofed,
                          artists: track.artists,
                          albumId: int.tryParse(albumData.id),
                          sheetCoverUrl: albumData.coverUrl,
                          leading: SizedBox(
                            width: 32,
                            child: Center(
                              child: Text(
                                '${index + 1}',
                                style: TextStyle(
                                  color: cs.onSurface.withValues(alpha: 0.38),
                                  fontSize: 16,
                                ),
                              ),
                            ),
                          ),
                          trailing: Text(
                            formatDuration(track.durationMs),
                            style: TextStyle(
                              color: cs.onSurface.withValues(alpha: 0.38),
                            ),
                          ),
                          onTap: () => PlaybackController.playAlbumTrack(
                            int.parse(albumData.id),
                            track.id,
                          ),
                          onTitleTap: () =>
                              navigateTo(AppSection.album, albumData.id),
                        );
                      },
                    ),
                  ],
                );
              },
            );
          },
        );
      },
    );
  }
}
