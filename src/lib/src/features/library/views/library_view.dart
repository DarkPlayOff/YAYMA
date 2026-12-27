import 'dart:async';

import 'package:m3e_core/m3e_core.dart';
import 'package:material_ui/material_ui.dart';
import 'package:signals_flutter/signals_flutter.dart';
import 'package:yayma/src/app/app_platform.dart';
import 'package:yayma/src/features/core/providers/navigation_provider.dart';
import 'package:yayma/src/features/core/providers/notification_provider.dart';
import 'package:yayma/src/features/core/services/app_error.dart';
import 'package:yayma/src/features/core/theme/app_tokens.dart';
import 'package:yayma/src/features/core/views/widgets/app_context_menu.dart';
import 'package:yayma/src/features/core/views/widgets/app_cover.dart';
import 'package:yayma/src/features/core/views/widgets/download_menu.dart';
import 'package:yayma/src/features/core/views/widgets/media_card.dart';
import 'package:yayma/src/features/core/views/widgets/responsive.dart';
import 'package:yayma/src/features/core/views/widgets/smooth_scroll.dart';
import 'package:yayma/src/features/core/views/widgets/tab_visibility.dart';
import 'package:yayma/src/features/core/views/widgets/ui_components.dart';
import 'package:yayma/src/features/library/providers/history_provider.dart';
import 'package:yayma/src/features/library/providers/library_provider.dart';
import 'package:yayma/src/features/library/views/history_view.dart';
import 'package:yayma/src/features/library/views/track_tile.dart';
import 'package:yayma/src/features/playback/providers/playback_provider.dart';
import 'package:yayma/src/rust_models.dart';

part 'library_view_tabs.dart';

class LibraryView extends StatefulWidget {
  const LibraryView({super.key});

  @override
  State<LibraryView> createState() => _LibraryViewState();
}

class _LibraryViewState extends State<LibraryView>
    with SingleTickerProviderStateMixin {
  late TabController _tabController;
  final TextEditingController _searchController = TextEditingController();
  late AppSection _root;
  bool _refreshBusy = false;
  EffectCleanup? _refreshSub;
  var _lastRefreshSeen = 0;

  Future<void> _refreshCurrentTab() async {
    if (_refreshBusy) return;
    _refreshBusy = true;
    try {
      switch (_tabController.index) {
        case 0:
          final query = librarySearchQuerySignal.value;
          await refreshLikedTracks(
            query: query.isEmpty ? null : query,
            force: true,
          );
          // refreshLikedTracks only subscribes to the stream, so wait for
          // the actual load to finish (huge libraries stream for a while).
          for (var i = 0; i < 300; i++) {
            await Future<void>.delayed(const Duration(milliseconds: 100));
            if (!isLibraryLoadingSignal.value) break;
          }
        case 1:
          await refreshPlaylists();
        case 2:
          await refreshLikedAlbums();
        case 3:
          await refreshLikedArtists();
        case 4:
          await refreshDislikedTracks();
        case 5:
          await refreshHistory();
      }
    } finally {
      _refreshBusy = false;
    }
  }

  @override
  void initState() {
    super.initState();
    final currentSection = navStackSignal.value.last.section;
    final initialIndex = currentSection == AppSection.playlists ? 1 : 0;
    _root = currentRootSignal.value;
    _tabController = TabController(
      length: 6,
      vsync: this,
      initialIndex: initialIndex,
    );
    _searchController.text = librarySearchQuerySignal.value;
    unawaited(
      refreshLikedTracks(
        query: _searchController.text.isEmpty ? null : _searchController.text,
      ),
    );
    // Playlists are loaded by initLibrary at login; retry if that failed.
    if (playlistsSignal.value.isEmpty) unawaited(refreshPlaylists());
    unawaited(refreshLikedAlbums());
    unawaited(refreshLikedArtists());
    _lastRefreshSeen = refreshRequestSignal.peek();
    _refreshSub = refreshRequestSignal.subscribe((count) {
      if (count == _lastRefreshSeen) return;
      _lastRefreshSeen = count;
      if (currentRootSignal.peek() != _root) return;
      final nav = currentNavStateSignal.peek();
      if (nav.section == AppSection.liked ||
          nav.section == AppSection.playlists) {
        unawaited(_refreshCurrentTab());
      }
    });
  }

  @override
  void dispose() {
    _refreshSub?.call();
    _tabController.dispose();
    _searchController.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final isNarrow = context.isNarrow;

    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        // Creating a playlist lives on a card in the playlists tab, so the
        // header is title-only, and Android drops it entirely.
        if (!AppPlatform.isMobile)
          Padding(
            padding: EdgeInsets.fromLTRB(
              context.horizontalPadding,
              isNarrow ? 16 : 40,
              context.horizontalPadding,
              isNarrow ? 8 : 20,
            ),
            child: const CommonPageTitle(title: 'Библиотека'),
          ),
        TabBar(
          controller: _tabController,
          isScrollable: true,
          tabAlignment: TabAlignment.start,
          padding: EdgeInsets.symmetric(horizontal: context.horizontalPadding),
          indicator: UnderlineTabIndicator(
            borderRadius: BorderRadius.circular(4),
            borderSide: BorderSide(
              width: 3,
              color: Theme.of(context).colorScheme.primary,
            ),
          ),
          splashBorderRadius: BorderRadius.circular(12),
          labelColor: Theme.of(context).colorScheme.onSurface,
          unselectedLabelColor: Theme.of(context).colorScheme.onSurfaceVariant,
          dividerColor: Colors.transparent,
          tabs: const [
            Tab(text: 'Любимые треки'),
            Tab(text: 'Плейлисты'),
            Tab(text: 'Любимые альбомы'),
            Tab(text: 'Любимые исполнители'),
            Tab(text: 'Не нравится'),
            Tab(text: 'История'),
          ],
        ),
        Expanded(
          child: TabBarView(
            controller: _tabController,
            children: [
              _LikedTracksTab(searchController: _searchController),
              const _PlaylistsTab(),
              const _LikedAlbumsTab(),
              const _LikedArtistsTab(),
              const _DislikedTracksTab(),
              const HistoryView(),
            ],
          ),
        ),
      ],
    );
  }
}

/// Empty state shared by the library tabs: a centered message in a
/// pull-to-refresh scroll view.
class _EmptyState extends StatelessWidget {
  final String message;
  final Future<void> Function() onRefresh;

  const _EmptyState({required this.message, required this.onRefresh});

  @override
  Widget build(BuildContext context) {
    final cs = Theme.of(context).colorScheme;
    return AppRefreshIndicator(
      onRefresh: onRefresh,
      child: CustomScrollView(
        physics: const AlwaysScrollableScrollPhysics(),
        slivers: [
          SliverFillRemaining(
            hasScrollBody: false,
            child: Center(
              child: Text(
                message,
                style: TextStyle(color: cs.onSurface.withValues(alpha: 0.38)),
              ),
            ),
          ),
        ],
      ),
    );
  }
}

/// Track list shared by the liked/disliked tabs; only the tap action differs.
class _TrackList extends StatelessWidget {
  final List<SimpleTrackDto> tracks;
  final bool isNarrow;
  final void Function(SimpleTrackDto track) onTap;

  const _TrackList({
    required this.tracks,
    required this.isNarrow,
    required this.onTap,
  });

  @override
  Widget build(BuildContext context) {
    final cs = Theme.of(context).colorScheme;
    return M3ESegmentedList.builder(
      haptic: M3EHapticFeedback.light,
      physics: const AlwaysScrollableScrollPhysics(),
      itemCount: tracks.length,
      addAutomaticKeepAlives: false,
      cacheExtent: 500,
      listPadding: const EdgeInsets.only(bottom: 140),
      margin: EdgeInsets.symmetric(horizontal: isNarrow ? 0 : 40),
      color: Colors.transparent,
      padding: EdgeInsets.symmetric(horizontal: isNarrow ? 0 : 40, vertical: 8),
      itemBuilder: (context, index) {
        final track = tracks[index];
        return CommonTrackTile(
          trackId: track.id,
          title: track.title,
          version: track.version,
          isSpoofed: track.isSpoofed,
          artists: track.artists,
          albumId: track.albumId,
          leading: AppCover(coverUrl: track.coverUrl),
          trailing: Text(
            formatDuration(track.durationMs),
            style: TextStyle(color: cs.onSurface.withValues(alpha: 0.38)),
          ),
          onTap: () => onTap(track),
          onTitleTap: () {
            if (track.albumId != null) {
              navigateTo(AppSection.album, track.albumId?.toString());
            }
          },
        );
      },
    );
  }
}
