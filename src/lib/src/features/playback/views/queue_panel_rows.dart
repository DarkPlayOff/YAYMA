part of 'queue_panel.dart';

/// True on touch-first platforms, where long-press is the natural reorder
/// gesture; desktop drags by the cover instead.
final bool _isTouchPlatform = Platform.isAndroid || Platform.isIOS;

/// One queue row. Full-width card: cover, title/artists, duration. The current
/// track is highlighted and shows a live indicator instead of the duration;
/// it has no remove button. Tapping a row jumps to it.
class _QueueTrackRow extends StatelessWidget {
  final SimpleTrackDto track;

  /// Jump target; null for the current track (it is already playing).
  final int? absoluteIndex;

  final bool isCurrent;
  final bool isPlaying;

  /// Already played: dimmed, tapping replays it.
  final bool isPlayed;

  /// Offset inside the reorderable list; set for upcoming rows only. On
  /// desktop the cover doubles as the drag handle (long-press drag is not
  /// discoverable with a mouse).
  final int? dragIndex;

  /// A room listener sees the host's queue: tapping does not jump and the row
  /// cannot be dragged. Removal still works, but as a request.
  final bool readOnly;

  /// Overrides the default local removal, which a listener must not do.
  final VoidCallback? onRemove;

  const _QueueTrackRow({
    required this.track,
    this.absoluteIndex,
    this.isCurrent = false,
    this.isPlaying = false,
    this.isPlayed = false,
    this.dragIndex,
    this.readOnly = false,
    this.onRemove,
  });

  @override
  Widget build(BuildContext context) {
    final cs = Theme.of(context).colorScheme;

    Widget cover = AppCover(
      coverUrl: track.coverUrl,
      size: 52,
      radius: AppRadius.sm,
      // A 52px row lands on the coarse 80px preset at 1x; floor at 2x.
      minPixelRatio: 2,
    );
    final dragIndex = this.dragIndex;
    if (dragIndex != null && !_isTouchPlatform) {
      cover = MouseRegion(
        cursor: SystemMouseCursors.grab,
        child: ReorderableDragStartListener(index: dragIndex, child: cover),
      );
    }

    final row = Row(
      children: [
        cover,
        const SizedBox(width: 14),
        Expanded(
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Text.rich(
                trackTitleSpan(
                  context,
                  title: track.title,
                  version: track.version,
                  versionFontSize: 12,
                  style: TextStyle(
                    color: isCurrent
                        ? cs.primary
                        : isPlayed
                        ? cs.onSurfaceVariant
                        : cs.onSurface,
                    fontSize: 15,
                    fontWeight: FontWeight.w600,
                    height: 1.15,
                  ),
                ),
                maxLines: 1,
                overflow: TextOverflow.ellipsis,
              ),
              const SizedBox(height: 3),
              ArtistNamesWidget(
                artists: track.artists,
                fontSize: 13,
                color: cs.onSurfaceVariant.withValues(alpha: 0.8),
                maxLines: 1,
              ),
            ],
          ),
        ),
        const SizedBox(width: 8),
        if (isCurrent)
          TrackPlayingIndicator(isPlaying: isPlaying, color: cs.primary)
        else ...[
          Text(
            formatDuration(track.durationMs),
            style: TextStyle(
              color: cs.onSurfaceVariant,
              fontSize: 13,
              fontFeatures: const [FontFeature.tabularFigures()],
            ),
          ),
          IconButton(
            icon: Icon(
              Icons.close_rounded,
              size: 18,
              color: cs.onSurfaceVariant.withValues(alpha: 0.65),
            ),
            onPressed:
                onRemove ??
                () => unawaited(
                  PlaybackController.removeFromQueueAt(absoluteIndex!),
                ),
          ),
        ],
      ],
    );

    if (isCurrent) {
      return Container(
        margin: const EdgeInsets.symmetric(horizontal: 12),
        padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 10),
        decoration: BoxDecoration(
          color: cs.primary.withValues(alpha: 0.12),
          borderRadius: BorderRadius.circular(AppRadius.md),
        ),
        child: row,
      );
    }
    // Local Material: ink must paint inside the row. On the dialog's Material
    // the hover highlight of a row at the list edge is clipped to the dialog
    // instead of the viewport, so it spills over the panel's actions.
    return Padding(
      padding: const EdgeInsets.symmetric(horizontal: 4),
      child: Material(
        color: Colors.transparent,
        borderRadius: BorderRadius.circular(AppRadius.sm),
        clipBehavior: Clip.antiAlias,
        child: InkWell(
          borderRadius: BorderRadius.circular(AppRadius.sm),
          onTap: readOnly || absoluteIndex == null
              ? null
              : () => unawaited(
                  PlaybackController.jumpToQueueIndex(absoluteIndex!),
                ),
          child: Padding(
            padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 10),
            child: row,
          ),
        ),
      ),
    );
  }
}

class _EmptyQueue extends StatelessWidget {
  const _EmptyQueue();

  @override
  Widget build(BuildContext context) {
    final cs = Theme.of(context).colorScheme;
    return Padding(
      padding: const EdgeInsets.symmetric(vertical: 40),
      child: Column(
        children: [
          Icon(
            Icons.queue_music_rounded,
            size: 40,
            color: cs.onSurfaceVariant.withValues(alpha: 0.4),
          ),
          const SizedBox(height: 12),
          Text(
            'Очередь пуста',
            style: TextStyle(
              color: cs.onSurface,
              fontWeight: FontWeight.w800,
              fontSize: 15,
            ),
          ),
          const SizedBox(height: 4),
          Text(
            'Запустите трек — здесь появится очередь воспроизведения',
            textAlign: TextAlign.center,
            style: TextStyle(
              color: cs.onSurfaceVariant.withValues(alpha: 0.6),
              fontSize: 13,
            ),
          ),
        ],
      ),
    );
  }
}

class _ErrorRow extends StatelessWidget {
  final Object error;
  const _ErrorRow({required this.error});

  @override
  Widget build(BuildContext context) {
    final cs = Theme.of(context).colorScheme;
    return Padding(
      padding: const EdgeInsets.symmetric(horizontal: 24, vertical: 16),
      child: Row(
        children: [
          Icon(Icons.error_outline_rounded, color: cs.error, size: 20),
          const SizedBox(width: 12),
          Expanded(
            child: Text(
              'Не удалось загрузить очередь: ${humanizeError(error)}',
              style: TextStyle(color: cs.error, fontSize: 13),
              maxLines: 2,
              overflow: TextOverflow.ellipsis,
            ),
          ),
          const SizedBox(width: 8),
          M3ETextButton(
            onPressed: () => unawaited(queueWindowSignal.refresh()),
            child: const Text('Повторить'),
          ),
        ],
      ),
    );
  }
}
