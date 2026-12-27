import 'dart:async';

import 'package:m3e_core/m3e_core.dart';
import 'package:material_ui/material_ui.dart';
import 'package:signals_flutter/signals_flutter.dart';
import 'package:yayma/src/app/app_platform.dart';
import 'package:yayma/src/features/core/theme/app_tokens.dart';
import 'package:yayma/src/features/core/views/widgets/app_cover.dart';
import 'package:yayma/src/features/core/views/widgets/responsive.dart';
import 'package:yayma/src/features/core/views/widgets/tab_visibility.dart';
import 'package:yayma/src/features/core/views/widgets/track_elements.dart';
import 'package:yayma/src/features/library/providers/library_provider.dart';
import 'package:yayma/src/features/library/views/track_context_actions.dart';
import 'package:yayma/src/features/playback/providers/playback_provider.dart';
import 'package:yayma/src/rust_models.dart';

class CommonTrackTile extends StatefulWidget {
  final String trackId;
  final String title;
  final String? version;
  final List<TrackArtistDto> artists;
  final Widget? leading;
  final Widget? trailing;
  final List<Widget>? hoverActions;
  final VoidCallback? onTap;
  final VoidCallback? onTitleTap;
  final EdgeInsetsGeometry? contentPadding;
  final int? albumId;

  /// True when a FckCensor substitution applies to this track; shows a
  /// marker right after the title.
  final bool isSpoofed;

  /// Cover for the sheet menu header on Android, when [leading] is
  /// not a cover (e.g. the track number in an album).
  final String? sheetCoverUrl;

  const CommonTrackTile({
    required this.trackId,
    required this.title,
    required this.artists,
    super.key,
    this.version,
    this.leading,
    this.trailing,
    this.hoverActions,
    this.onTap,
    this.onTitleTap,
    this.contentPadding,
    this.albumId,
    this.isSpoofed = false,
    this.sheetCoverUrl,
  });

  @override
  State<CommonTrackTile> createState() => _CommonTrackTileState();
}

/// Per-tile derived bools: a computed only notifies its tile when that
/// tile's own value flips, instead of every tile rebuilding on any change
/// to the whole downloaded/downloading sets or the current track id.
FlutterComputed<bool> _isCurrentTrackComputed(String trackId) =>
    computed(() => currentTrackIdSignal.value == trackId);

FlutterComputed<bool> _trackSetComputed(
  ReadonlySignal<Set<String>> source,
  String trackId,
) => computed(() => source.value.contains(trackId));

/// Reads [computed] with a subscription only while the hosting tab is
/// visible (see [visibleSignal]); [TabVisibility.of] subscribes the
/// builder to visibility flips so it re-reads fresh once the tab opens.
bool _visibleComputed(BuildContext context, FlutterComputed<bool> computed) {
  return TabVisibility.of(context) ? computed.value : computed.peek();
}

class _CommonTrackTileState extends State<CommonTrackTile> {
  final ValueNotifier<bool> _isHovered = ValueNotifier(false);
  final ValueNotifier<bool> _isPressed = ValueNotifier(false);

  @override
  void dispose() {
    _isHovered.dispose();
    _isPressed.dispose();
    super.dispose();
  }

  void _handleTap() {
    widget.onTap?.call();
  }

  Widget _adjustLeading(Widget leading, bool isNarrow) {
    if (isNarrow && leading is AppCover && leading.size == 64) {
      return AppCover(
        key: leading.key,
        coverUrl: leading.coverUrl ?? leading.url,
        url: leading.url,
        localUri: leading.localUri,
        size: 48,
        circle: leading.circle,
        heroTag: leading.heroTag,
        onTap: leading.onTap,
        borderRadius: leading.borderRadius,
        radius: leading.radius,
        shape: leading.shape,
        canExpand: leading.canExpand,
        hoverEnabled: leading.hoverEnabled,
        hoverScale: leading.hoverScale,
        fit: leading.fit,
        placeholderIcon: leading.placeholderIcon,
      );
    }
    return leading;
  }

  /// Actions shared with the full player menu.
  TrackContextActions get _trackActions {
    final leading = widget.leading;
    final cover = leading is AppCover ? leading : null;
    return TrackContextActions(
      trackId: widget.trackId,
      title: widget.title,
      version: widget.version,
      artists: widget.artists,
      albumId: widget.albumId,
      coverUrl: cover?.coverUrl ?? cover?.url ?? widget.sheetCoverUrl,
      localCoverUri: cover?.localUri,
    );
  }

  /// Open the track menu: a bottom sheet on Android, a floating panel
  /// dialog on desktop (see `showTrackContextSheet`).
  Future<void> _showTrackBottomSheet() => _trackActions.showSheet(context);

  @override
  Widget build(BuildContext context) {
    final isNarrow = context.isNarrow;

    final effectivePadding =
        widget.contentPadding ??
        EdgeInsets.symmetric(
          horizontal: isNarrow ? 8 : 12,
          vertical: isNarrow ? 4 : 8,
        );

    return Material(
      color: Colors.transparent,
      child: InkWell(
        onTap: _handleTap,
        onHover: (value) => _isHovered.value = value,
        onHighlightChanged: (value) => _isPressed.value = value,
        hoverColor: Theme.of(
          context,
        ).colorScheme.onSurface.withValues(alpha: 0.06),
        focusColor: Colors.transparent,
        highlightColor: Colors.transparent,
        splashColor: Theme.of(
          context,
        ).colorScheme.primary.withValues(alpha: 0.06),
        borderRadius: BorderRadius.circular(AppRadius.sm),
        child: AnimatedBuilder(
          animation: Listenable.merge([_isHovered, _isPressed]),
          builder: (context, _) {
            final isPressed = _isPressed.value;
            final showHighlighted = _isHovered.value;
            return AnimatedScale(
              scale: isPressed ? 0.98 : 1.0,
              duration: Duration(milliseconds: isPressed ? 80 : 180),
              curve: isPressed ? Curves.easeOutCubic : Curves.easeOutBack,
              child: AnimatedContainer(
                duration: const Duration(milliseconds: 150),
                padding: effectivePadding,
                decoration: BoxDecoration(
                  color: showHighlighted
                      ? Theme.of(
                          context,
                        ).colorScheme.onSurface.withValues(alpha: 0.08)
                      : Colors.transparent,
                  borderRadius: BorderRadius.circular(AppRadius.sm),
                ),
                child: Row(
                  children: [
                    if (widget.leading != null) ...[
                      _LeadingPlayingBadge(
                        trackId: widget.trackId,
                        child: _adjustLeading(widget.leading!, isNarrow),
                      ),
                      SizedBox(width: isNarrow ? 12 : 16),
                    ],
                    Expanded(
                      child: Column(
                        mainAxisSize: MainAxisSize.min,
                        crossAxisAlignment: CrossAxisAlignment.start,
                        children: [
                          Row(
                            children: [
                              Flexible(
                                child: _TrackTileTitle(
                                  trackId: widget.trackId,
                                  title: widget.title,
                                  version: widget.version,
                                  isNarrow: isNarrow,
                                  onTap: widget.onTitleTap,
                                ),
                              ),
                              SpoofBadge(
                                isSpoofed: widget.isSpoofed,
                                size: isNarrow ? 14 : 16,
                              ),
                              _TrackTileDownloadBadge(
                                trackId: widget.trackId,
                                isNarrow: isNarrow,
                              ),
                            ],
                          ),
                          const SizedBox(height: 2),
                          ArtistNamesWidget(
                            artists: widget.artists,
                            fontSize: isNarrow ? 13 : 15,
                          ),
                        ],
                      ),
                    ),
                    SizedBox(width: isNarrow ? 12 : 16),
                    _TrackTileActions(
                      showHighlighted: showHighlighted,
                      trailing: widget.trailing,
                      hoverActions: widget.hoverActions,
                      onShowSheet: _showTrackBottomSheet,
                    ),
                  ],
                ),
              ),
            );
          },
        ),
      ),
    );
  }
}

/// Right side of a track row: the "more" button (always on Android, on
/// hover on desktop), trailing widget and hover actions. The button opens
/// the track menu — a sheet on Android, a floating panel on desktop.
class _TrackTileActions extends StatelessWidget {
  final bool showHighlighted;
  final Widget? trailing;
  final List<Widget>? hoverActions;
  final VoidCallback onShowSheet;

  const _TrackTileActions({
    required this.showHighlighted,
    required this.onShowSheet,
    this.trailing,
    this.hoverActions,
  });

  Widget _menuButton(BuildContext context) {
    return IconButton(
      icon: Icon(
        Icons.more_horiz_rounded,
        color: Theme.of(context).colorScheme.onSurfaceVariant,
        semanticLabel: 'Действия',
      ),
      onPressed: onShowSheet,
    );
  }

  @override
  Widget build(BuildContext context) {
    if (AppPlatform.isMobile) return _menuButton(context);

    return Row(
      mainAxisSize: MainAxisSize.min,
      children: [
        if (!showHighlighted && trailing != null) trailing!,
        if (showHighlighted) ...[...?hoverActions, _menuButton(context)],
      ],
    );
  }
}

/// Title line of a track row: the title with its version appended, plus the
/// hover underline and the accent colour of the current track.
class _TrackTileTitle extends StatefulWidget {
  final String trackId;
  final String title;
  final String? version;
  final bool isNarrow;
  final VoidCallback? onTap;

  const _TrackTileTitle({
    required this.trackId,
    required this.title,
    required this.isNarrow,
    this.version,
    this.onTap,
  });

  @override
  State<_TrackTileTitle> createState() => _TrackTileTitleState();
}

class _TrackTileTitleState extends State<_TrackTileTitle> {
  bool _hovered = false;
  late FlutterComputed<bool> _isCurrent;

  @override
  void initState() {
    super.initState();
    _isCurrent = _isCurrentTrackComputed(widget.trackId);
  }

  @override
  void didUpdateWidget(_TrackTileTitle oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.trackId != widget.trackId) {
      _isCurrent.dispose();
      _isCurrent = _isCurrentTrackComputed(widget.trackId);
    }
  }

  @override
  void dispose() {
    _isCurrent.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    return MouseRegion(
      onEnter: (_) => setState(() => _hovered = true),
      onExit: (_) => setState(() => _hovered = false),
      cursor: widget.onTap != null
          ? SystemMouseCursors.click
          : SystemMouseCursors.basic,
      child: GestureDetector(
        behavior: HitTestBehavior.opaque,
        onTap: widget.onTap,
        child: SignalBuilder(
          builder: (context) {
            final isCurrent = _visibleComputed(context, _isCurrent);
            return Text.rich(
              trackTitleSpan(
                context,
                title: widget.title,
                version: widget.version,
                versionFontSize: widget.isNarrow ? 12 : 14,
                style: TextStyle(
                  color: isCurrent
                      ? Theme.of(context).colorScheme.primary
                      : Theme.of(context).colorScheme.onSurface,
                  fontWeight: isCurrent ? FontWeight.bold : FontWeight.w400,
                  fontSize: widget.isNarrow ? 14 : 16,
                  decoration: _hovered && widget.onTap != null
                      ? TextDecoration.underline
                      : null,
                ),
              ),
              maxLines: 1,
              overflow: TextOverflow.ellipsis,
            );
          },
        ),
      ),
    );
  }
}

/// Download state of the track, shown right after the title.
class _TrackTileDownloadBadge extends StatefulWidget {
  final String trackId;
  final bool isNarrow;

  const _TrackTileDownloadBadge({
    required this.trackId,
    required this.isNarrow,
  });

  @override
  State<_TrackTileDownloadBadge> createState() =>
      _TrackTileDownloadBadgeState();
}

class _TrackTileDownloadBadgeState extends State<_TrackTileDownloadBadge> {
  late FlutterComputed<bool> _isDownloading;
  late FlutterComputed<bool> _isDownloaded;

  @override
  void initState() {
    super.initState();
    _isDownloading = _trackSetComputed(downloadingTracksSignal, widget.trackId);
    _isDownloaded = _trackSetComputed(downloadedTracksSignal, widget.trackId);
  }

  @override
  void didUpdateWidget(_TrackTileDownloadBadge oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.trackId != widget.trackId) {
      _isDownloading.dispose();
      _isDownloaded.dispose();
      _isDownloading = _trackSetComputed(
        downloadingTracksSignal,
        widget.trackId,
      );
      _isDownloaded = _trackSetComputed(downloadedTracksSignal, widget.trackId);
    }
  }

  @override
  void dispose() {
    _isDownloading.dispose();
    _isDownloaded.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    return SignalBuilder(
      builder: (context) {
        final isDownloading = _visibleComputed(context, _isDownloading);
        final isDownloaded = _visibleComputed(context, _isDownloaded);
        if (!isDownloading && !isDownloaded) return const SizedBox.shrink();
        return Padding(
          padding: const EdgeInsets.only(left: 6),
          child: isDownloading
              ? M3ECircularWavyProgressIndicator(
                  strokeWidth: 2,
                  size: widget.isNarrow ? 12 : 14,
                )
              : Icon(
                  Icons.download_done_rounded,
                  size: widget.isNarrow ? 14 : 16,
                  color: Theme.of(context).colorScheme.primary,
                ),
        );
      },
    );
  }
}

/// Badge over leading (usually the cover): visible only on the current track.
/// While playing — animated equalizer, while paused — static.
class _LeadingPlayingBadge extends StatefulWidget {
  final String trackId;
  final Widget child;

  const _LeadingPlayingBadge({required this.trackId, required this.child});

  @override
  State<_LeadingPlayingBadge> createState() => _LeadingPlayingBadgeState();
}

class _LeadingPlayingBadgeState extends State<_LeadingPlayingBadge> {
  late FlutterComputed<bool> _isCurrent;
  late final FlutterComputed<bool> _isPlaying = computed(
    () => isPlayingSignal.value,
  );

  @override
  void initState() {
    super.initState();
    _isCurrent = _isCurrentTrackComputed(widget.trackId);
  }

  @override
  void didUpdateWidget(_LeadingPlayingBadge oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.trackId != widget.trackId) {
      _isCurrent.dispose();
      _isCurrent = _isCurrentTrackComputed(widget.trackId);
    }
  }

  @override
  void dispose() {
    _isCurrent.dispose();
    _isPlaying.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    return SignalBuilder(
      builder: (context) {
        final isCurrent = _visibleComputed(context, _isCurrent);
        if (!isCurrent) return widget.child;
        final isPlaying = _visibleComputed(context, _isPlaying);
        final scheme = Theme.of(context).colorScheme;
        return Stack(
          clipBehavior: Clip.none,
          children: [
            widget.child,
            Positioned(
              right: -6,
              bottom: -6,
              child: Semantics(
                label: isPlaying ? 'Сейчас играет' : 'Текущий трек на паузе',
                child: Container(
                  width: 28,
                  height: 28,
                  alignment: Alignment.center,
                  decoration: BoxDecoration(
                    color: scheme.primary,
                    borderRadius: BorderRadius.circular(10),
                    border: Border.all(color: scheme.surface, width: 2),
                    boxShadow: [
                      BoxShadow(
                        color: Colors.black.withValues(alpha: 0.3),
                        blurRadius: 6,
                        offset: const Offset(0, 2),
                      ),
                    ],
                  ),
                  child: TrackPlayingIndicator(
                    isPlaying: isPlaying,
                    height: 12,
                    color: scheme.onPrimary,
                  ),
                ),
              ),
            ),
          ],
        );
      },
    );
  }
}
