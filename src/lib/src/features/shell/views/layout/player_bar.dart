import 'dart:async';
import 'dart:io';

import 'package:material_ui/material_ui.dart';
import 'package:signals_flutter/signals_flutter.dart';
import 'package:yayma/src/features/core/providers/navigation_provider.dart';
import 'package:yayma/src/features/core/theme/app_tokens.dart';
import 'package:yayma/src/features/core/views/widgets/app_cover.dart';
import 'package:yayma/src/features/core/views/widgets/common_ui.dart';
import 'package:yayma/src/features/core/views/widgets/hover_scale.dart';
import 'package:yayma/src/features/core/views/widgets/morphing_play_button.dart';
import 'package:yayma/src/features/core/views/widgets/responsive.dart';
import 'package:yayma/src/features/core/views/widgets/track_elements.dart';
import 'package:yayma/src/features/library/providers/library_provider.dart';
import 'package:yayma/src/features/library/views/track_context_actions.dart';
import 'package:yayma/src/features/playback/providers/playback_provider.dart';
import 'package:yayma/src/features/playback/views/player_sliders.dart';
import 'package:yayma/src/features/playback/views/quality_selector.dart';
import 'package:yayma/src/features/playback/views/queue_panel.dart';
import 'package:yayma/src/features/rooms/providers/room_provider.dart';
import 'package:yayma/src/features/shell/views/layout/mobile_mini_player.dart';
import 'package:yayma/src/rust/api/models.dart';

class PlayerBar extends StatelessWidget {
  const PlayerBar({super.key});

  @override
  Widget build(BuildContext context) {
    return SignalBuilder(
      builder: (context) {
        final theme = Theme.of(context);
        final colorScheme = theme.colorScheme;

        // Dynamic background color based on theme
        final barColor =
            Color.lerp(
              colorScheme.surfaceContainerHighest,
              Colors.black,
              0.4,
            ) ??
            colorScheme.surface;

        return LayoutBuilder(
          builder: (context, constraints) {
            final width = constraints.maxWidth;
            // Touch layout: Android only, since the desktop window minimum is
            // wider than the compact breakpoint.
            if (context.isNarrow) {
              return const MobileMiniPlayer();
            }

            final accentColor = colorScheme.primary;
            double coverSize = 75;
            double volumeWidth = 120;

            // Only reachable from 800dp up: the desktop window minimum is
            // 800x600, so there is no step below 900.
            if (width < wideBreakpoint) {
              coverSize = 64;
              volumeWidth = 100;
            }
            if (width < mediumBreakpoint) {
              coverSize = 56;
              volumeWidth = 80;
            }

            return AnimatedContainer(
              duration: const Duration(milliseconds: 600),
              height: 100,
              padding: const EdgeInsets.symmetric(horizontal: 24),
              margin: const EdgeInsets.fromLTRB(16, 0, 16, 16),
              decoration: BoxDecoration(
                color: barColor,
                borderRadius: BorderRadius.circular(AppRadius.xl),
                border: Border.all(
                  color: colorScheme.onSurface.withValues(alpha: 0.08),
                ),
              ),
              child: Row(
                children: [
                  Expanded(flex: 3, child: _TrackInfo(coverSize: coverSize)),
                  Expanded(
                    flex: 4,
                    child: _PlayerControls(accentColor: accentColor),
                  ),
                  Expanded(
                    flex: 3,
                    child: _VolumeAndQuality(
                      accentColor: accentColor,
                      volumeWidth: volumeWidth,
                    ),
                  ),
                ],
              ),
            );
          },
        );
      },
    );
  }
}

class _TrackInfo extends StatefulWidget {
  final double coverSize;
  const _TrackInfo({required this.coverSize});

  @override
  State<_TrackInfo> createState() => _TrackInfoState();
}

class _TrackInfoState extends State<_TrackInfo> {
  final ValueNotifier<bool> _isTitleHovered = ValueNotifier(false);
  final ValueNotifier<bool> _isCoverHovered = ValueNotifier(false);

  @override
  void dispose() {
    _isTitleHovered.dispose();
    _isCoverHovered.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    return SignalBuilder(
      builder: (context) {
        final meta = trackMetadataSignal();
        final isPlaying = isPlayingSignal();
        if (meta.id == null) return const SizedBox();
        final cs = Theme.of(context).colorScheme;

        final hasAlbum = meta.albumId != null;

        return Row(
          children: [
            HoverScale(
              cursor: hasAlbum
                  ? SystemMouseCursors.click
                  : SystemMouseCursors.basic,
              hoverScale: 1,
              duration: const Duration(milliseconds: 150),
              curve: Curves.easeOut,
              onTap: hasAlbum
                  ? () => navigateTo(AppSection.album, meta.albumId)
                  : null,
              onHoverChanged: (h) => _isCoverHovered.value = h,
              child: AnimatedScale(
                scale: isPlaying ? 1.0 : AppCoverMotion.smallPausedScale,
                duration: AppCoverMotion.duration,
                curve: AppCoverMotion.curve,
                child: AnimatedSwitcher(
                  duration: const Duration(milliseconds: 400),
                  child: Stack(
                    key: ValueKey(meta.coverUrl),
                    children: [
                      AppCover(
                        coverUrl: meta.coverUrl,
                        size: widget.coverSize,
                        radius: AppRadius.sm,
                      ),
                      if (hasAlbum)
                        Positioned.fill(
                          child: ValueListenableBuilder<bool>(
                            valueListenable: _isCoverHovered,
                            builder: (context, hovered, _) {
                              return AnimatedOpacity(
                                duration: const Duration(milliseconds: 150),
                                opacity: hovered ? 1 : 0,
                                child: Container(
                                  decoration: BoxDecoration(
                                    color: Colors.black.withValues(alpha: 0.45),
                                    borderRadius: BorderRadius.circular(
                                      AppRadius.sm,
                                    ),
                                  ),
                                  alignment: Alignment.center,
                                  child: Icon(
                                    Icons.album_rounded,
                                    color: cs.onSurface,
                                    size: 24,
                                  ),
                                ),
                              );
                            },
                          ),
                        ),
                    ],
                  ),
                ),
              ),
            ),
            const SizedBox(width: 16),
            Expanded(
              child: Column(
                mainAxisAlignment: MainAxisAlignment.center,
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  Row(
                    children: [
                      Flexible(
                        child: MouseRegion(
                          onEnter: (_) => _isTitleHovered.value = true,
                          onExit: (_) => _isTitleHovered.value = false,
                          cursor: meta.albumId != null
                              ? SystemMouseCursors.click
                              : SystemMouseCursors.basic,
                          child: ValueListenableBuilder<bool>(
                            valueListenable: _isTitleHovered,
                            builder: (context, hovered, _) {
                              return GestureDetector(
                                onTap: () {
                                  if (meta.albumId != null) {
                                    navigateTo(AppSection.album, meta.albumId);
                                  }
                                },
                                child: Text.rich(
                                  trackTitleSpan(
                                    context,
                                    title: meta.title,
                                    version: meta.version,
                                    versionFontSize: 12,
                                    style: TextStyle(
                                      fontWeight: FontWeight.w800,
                                      fontSize: 17,
                                      height: 1.15,
                                      letterSpacing: -0.4,
                                      decoration:
                                          hovered && meta.albumId != null
                                          ? TextDecoration.underline
                                          : null,
                                    ),
                                  ),
                                  maxLines: 1,
                                  overflow: TextOverflow.ellipsis,
                                ),
                              );
                            },
                          ),
                        ),
                      ),
                      SpoofBadge(isSpoofed: meta.isSpoofed, size: 17),
                      if (meta.id != null) ...[
                        const SizedBox(width: 6),
                        IconButton(
                          icon: const Icon(
                            Icons.more_vert_rounded,
                            semanticLabel: 'Действия',
                          ),
                          iconSize: 20,
                          color: cs.onSurfaceVariant,
                          // Square-rounded hover backdrop, like the
                          // neighbouring player buttons (theme radius 14).
                          style: IconButton.styleFrom(
                            shape: RoundedRectangleBorder(
                              borderRadius: BorderRadius.circular(14),
                            ),
                          ),
                          onPressed: () => unawaited(
                            TrackContextActions(
                              trackId: meta.id!,
                              title: meta.title,
                              version: meta.version,
                              artists: meta.artists,
                              albumId: meta.albumId,
                              coverUrl: meta.coverUrl,
                            ).showSheet(context),
                          ),
                        ),
                      ],
                    ],
                  ),
                  ArtistNamesWidget(artists: meta.artists, maxLines: 1),
                ],
              ),
            ),
          ],
        );
      },
    );
  }
}

class _PlayerControls extends StatelessWidget {
  final Color accentColor;
  const _PlayerControls({required this.accentColor});

  @override
  Widget build(BuildContext context) {
    return SignalBuilder(
      builder: (context) {
        final trackId = trackMetadataSignal().id;
        final isPlaying = isPlayingSignal();
        final isLiked = isLikedSignal();
        final isDisliked = isDislikedSignal();
        final isShuffled = isShuffledSignal();
        final repeatMode = repeatModeSignal();
        final showBuffering = showBufferingIndicatorSignal.value;
        final onSurfaceVariant = Theme.of(context).colorScheme.onSurfaceVariant;
        // The rotor session owns the wave queue: shuffle/repeat are disabled.
        final isWaveActive = isWaveActiveSignal();
        final roomLocked = !roomCanControlSignal();

        var repeatIcon = Icons.repeat;
        if (repeatMode == RepeatModeDto.single) {
          repeatIcon = Icons.repeat_one;
        }

        return Column(
          mainAxisAlignment: MainAxisAlignment.center,
          children: [
            Expanded(
              child: Center(
                child: FittedBox(
                  fit: BoxFit.scaleDown,
                  child: Row(
                    mainAxisSize: MainAxisSize.min,
                    children: [
                      IconButton(
                        icon: Icon(
                          Icons.lyrics_rounded,
                          size: 20,
                          color: showLyricsSignal.value
                              ? accentColor
                              : onSurfaceVariant,
                        ),
                        onPressed: () =>
                            showLyricsSignal.value = !showLyricsSignal.value,
                      ),
                      IconButton(
                        icon: Icon(
                          Icons.shuffle,
                          size: 20,
                          color: isWaveActive
                              ? onSurfaceVariant.withValues(alpha: 0.38)
                              : isShuffled
                              ? accentColor
                              : onSurfaceVariant,
                        ),
                        onPressed: isWaveActive
                            ? null
                            : PlaybackController.toggleShuffle,
                      ),
                      IconButton(
                        icon: Icon(
                          isDisliked
                              ? Icons.heart_broken
                              : Icons.heart_broken_outlined,
                          size: 20,
                          color: isDisliked
                              ? Colors.blueGrey
                              : onSurfaceVariant,
                        ),
                        onPressed: () => trackId != null
                            ? PlaybackController.toggleDislike(trackId: trackId)
                            : null,
                      ),
                      IconButton(
                        icon: const Icon(Icons.skip_previous_rounded, size: 28),
                        onPressed: roomLocked ? null : PlaybackController.prev,
                      ),
                      MorphingPlayPauseButton(
                        isPlaying: isPlaying,
                        isBuffering: showBuffering,
                        size: 48,
                        color: accentColorSignal.value,
                        // A listener may pause locally and play to rejoin, so
                        // this button stays live in a room.
                        onPressed: PlaybackController.togglePlay,
                      ),
                      IconButton(
                        icon: const Icon(Icons.skip_next_rounded, size: 28),
                        onPressed: roomLocked ? null : PlaybackController.next,
                      ),
                      AnimatedLikeButton(
                        isLiked: isLiked,
                        size: 20,
                        onTap: trackId != null
                            ? () => toggleLikeAction(
                                trackId: trackId,
                              )
                            : null,
                      ),
                      IconButton(
                        icon: Icon(
                          repeatIcon,
                          size: 20,
                          color: isWaveActive
                              ? onSurfaceVariant.withValues(alpha: 0.38)
                              : repeatMode != RepeatModeDto.none
                              ? accentColor
                              : onSurfaceVariant,
                        ),
                        onPressed: isWaveActive
                            ? null
                            : PlaybackController.toggleRepeat,
                      ),
                      IconButton(
                        icon: Icon(
                          Icons.queue_music_rounded,
                          size: 20,
                          color: onSurfaceVariant,
                        ),
                        onPressed: () => unawaited(showQueuePanel(context)),
                      ),
                    ],
                  ),
                ),
              ),
            ),
            CommonProgressSlider(accentColor: accentColor, compact: true),
            const SizedBox(height: 6),
          ],
        );
      },
    );
  }
}

class _VolumeAndQuality extends StatelessWidget {
  final Color accentColor;
  final double volumeWidth;
  const _VolumeAndQuality({
    required this.accentColor,
    required this.volumeWidth,
  });

  @override
  Widget build(BuildContext context) {
    final showVolume = !Platform.isAndroid;
    final onSurfaceVariant = Theme.of(context).colorScheme.onSurfaceVariant;

    return FittedBox(
      fit: BoxFit.scaleDown,
      alignment: Alignment.centerRight,
      child: Row(
        mainAxisAlignment: MainAxisAlignment.end,
        children: [
          if (showVolume) ...[
            Icon(Icons.volume_up_rounded, size: 18, color: onSurfaceVariant),
            CommonVolumeSlider(width: volumeWidth, activeColor: accentColor),
            const SizedBox(width: 8),
          ],
          // Sound settings (quality + output device) in the corner, where
          // the standalone device button used to sit.
          CommonQualitySelector(accentColor: accentColor),
        ],
      ),
    );
  }
}
