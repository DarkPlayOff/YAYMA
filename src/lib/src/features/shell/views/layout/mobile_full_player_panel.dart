part of 'mobile_full_player.dart';

/// Plate-to-full-screen morph, extracted verbatim from
/// [_MobileFullPlayerState] (`_buildAnimated` + `_panelClip`).
///
/// Part file (not a standalone file) on purpose: as a standalone widget
/// this needs the plate/cover rects, closed/open cover rects, swipe
/// direction/commit/urls, cover-swipe offset, closing flag, album-open
/// and the four cover drag handlers on top of the params below (>12),
/// and the private [_FullPlayerMetrics] type. Passing the state (same
/// library) keeps the param list identical to the old method plus [state].
class _MobileFullPlayerPanelMorph extends StatelessWidget {
  final _MobileFullPlayerState state;
  final Size size;
  final _FullPlayerMetrics metrics;
  final Color accent;
  final MiniPlateSurface surface;
  final bool isPlaying;
  final double coverScale;
  final String? prevCoverUrl;
  final String? nextCoverUrl;
  final double coverFade;
  final Widget child;

  const _MobileFullPlayerPanelMorph({
    required this.state,
    required this.size,
    required this.metrics,
    required this.accent,
    required this.surface,
    required this.isPlaying,
    required this.coverScale,
    required this.prevCoverUrl,
    required this.nextCoverUrl,
    required this.coverFade,
    required this.child,
  });

  @override
  Widget build(BuildContext context) {
    final panelT = state._controller.value;
    final coverT = panelT;

    final plateRect = mobileMiniPlayerPlateRect.value ?? state.widget.plateRect;
    // The collapsed copy is laid out with the plate's content width, not with
    // the panel's: the panel is wider than the plate until the very last
    // frame, and a changing width would re-truncate the title right before
    // the real mini player takes over.
    final plateContentWidth = size.width - MiniPlateLayout.sideInset * 2;
    final closedCoverScale = AppPlatform.isMobile || isPlaying
        ? 1.0
        : AppCoverMotion.smallPausedScale;
    final closedCoverRect = state._closing
        ? Rect.fromCenter(
            center: Offset(
              plateRect.left + MiniPlateLayout.coverCenterOffset,
              plateRect.center.dy,
            ),
            width: MiniPlateLayout.coverSize * closedCoverScale,
            height: MiniPlateLayout.coverSize * closedCoverScale,
          )
        : state.widget.coverRect;

    final screenRect = Offset.zero & size;
    final panelRect = Rect.lerp(plateRect, screenRect, panelT)!;
    // The cover shrinks while the track is paused. Only the open cover is
    // scaled: the collapsed one keeps the size of the mini plate, so the two
    // still match when they replace each other.
    final openCoverRect = Rect.fromCenter(
      center: metrics.coverRect.center,
      width: metrics.coverRect.width * coverScale,
      height: metrics.coverRect.height * coverScale,
    );
    // The cover grows with the panel: the panel clips its content, so a
    // faster growing cover would be cut off at the top.
    final coverRect = Rect.lerp(closedCoverRect, openCoverRect, coverT)!;
    // The neighbour covers keep a gap from the current one, so they do not
    // look glued together while one of them slides in.
    final neighborDistance = metrics.coverRect.width + kCoverSwipeGap;
    final panelRadius = ui.lerpDouble(AppRadius.xxxl, 0, panelT)!;
    final coverRadius = ui.lerpDouble(
      closedCoverRect.width / 2,
      AppRadius.xl,
      coverT,
    )!;

    // The panel gradient fades in over this window of the progress, over
    // the opaque mini plate layer below it, so the composited background
    // stays fully opaque for the whole morph.
    const panelFadeWindow = 0.28;
    final panelOpacity = const Interval(
      0,
      panelFadeWindow,
      curve: Curves.easeOut,
    ).transform(panelT);
    final scrimOpacity =
        const Interval(0, 0.7, curve: Curves.easeOut).transform(panelT) * 0.5;

    final cs = Theme.of(context).colorScheme;
    final baseColor = Color.lerp(
      cs.surfaceContainerHighest,
      Colors.black,
      0.62,
    )!;
    final topColor = Color.alphaBlend(
      accent.withValues(alpha: 0.24),
      baseColor,
    );
    final bottomColor = Color.lerp(baseColor, Colors.black, 0.5)!;

    final miniColor = surface.color;
    // The mini plate's layers leave in order, not together. The progress
    // bar goes first and is fully gone before the growing cover's bottom
    // edge sweeps across the strip it sits in, so the cover never slides
    // underneath (or over) a live progress line; on close the same window
    // plays backwards and the bar only returns once the cover has shrunk
    // clear of the strip. The deadline is geometric: the progress at which
    // the cover's bottom edge has risen a margin above the strip (its top
    // in screen coords is the plate's bottom minus its 16px height).
    // `metrics.coverRect` is the unscaled open rect, so a paused-state
    // cover scale does not move the interval mid-flight.
    final progressTop = plateRect.bottom - 16;
    final coverTravel = closedCoverRect.bottom - metrics.coverRect.bottom;
    final progressGoneBy = coverTravel > 0
        ? ((closedCoverRect.bottom - (progressTop - 40)) / coverTravel).clamp(
            0.08,
            0.22,
          )
        : 0.12;
    final miniProgressOpacity =
        1 -
        Interval(
          0,
          progressGoneBy,
          curve: Curves.easeInOutCubic,
        ).transform(panelT);
    // Title and button follow over a wider window than before: the cover
    // sweeps over the title's left edge as it expands and centres, so the
    // title must already be on its way out when that starts.
    final miniContentOpacity =
        1 -
        const Interval(
          0.1,
          0.38,
          curve: Curves.easeInOutCubic,
        ).transform(panelT);
    final miniBottom = panelRect.bottom - plateRect.bottom;

    return Stack(
      children: [
        Positioned.fill(
          child: ColoredBox(
            color: Colors.black.withValues(alpha: scrimOpacity),
          ),
        ),
        Positioned.fromRect(
          rect: panelRect,
          child: _panelClip(
            panelRadius: panelRadius,
            panelT: panelT,
            child: Stack(
              children: [
                // Opaque underlayer: the gradient above fades in over it,
                // so the panel background never becomes translucent.
                if (panelOpacity < 1)
                  Positioned.fill(
                    child: DecoratedBox(
                      decoration: BoxDecoration(
                        color: miniColor,
                        borderRadius: BorderRadius.circular(panelRadius),
                        border: Border.all(color: surface.borderColor),
                      ),
                    ),
                  ),
                Positioned.fill(
                  // Alpha lives in the gradient stops instead of an Opacity
                  // widget: same pixels, no full-screen saveLayer per frame.
                  child: DecoratedBox(
                    decoration: BoxDecoration(
                      gradient: LinearGradient(
                        begin: Alignment.topCenter,
                        end: Alignment.bottomCenter,
                        colors: [
                          topColor.withValues(alpha: panelOpacity),
                          baseColor.withValues(alpha: panelOpacity),
                          bottomColor.withValues(alpha: panelOpacity),
                        ],
                        stops: const [0, 0.45, 1],
                      ),
                    ),
                  ),
                ),
                Positioned(
                  left: -panelRect.left,
                  top: -panelRect.top,
                  width: size.width,
                  height: size.height,
                  // The content repaints on every position tick; keep the
                  // full-screen panel gradient out of that repaint.
                  child: RepaintBoundary(
                    child: IgnorePointer(ignoring: panelT < 0.35, child: child),
                  ),
                ),
                if (miniContentOpacity > 0)
                  Positioned(
                    left: 0,
                    right: 0,
                    bottom: miniBottom,
                    height: 72,
                    child: Opacity(
                      opacity: miniContentOpacity,
                      child: Stack(
                        clipBehavior: Clip.none,
                        alignment: Alignment.centerLeft,
                        children: [
                          Positioned(
                            left: MiniPlateLayout.titleInset,
                            width: MiniPlateLayout.titleWidth(
                              plateContentWidth,
                            ),
                            child: const MiniTrackTextInfo(),
                          ),
                          const Positioned(
                            right: 8,
                            top: 0,
                            bottom: 0,
                            child: Center(child: MiniPlayPauseButton()),
                          ),
                        ],
                      ),
                    ),
                  ),
                if (coverFade < 1) ...[
                  // The neighbour covers stay mounted off-screen: that resolves,
                  // downloads and rasterises their artwork ahead of the swipe,
                  // so the cover that slides in is already there.
                  // They only become visible and interactive while they actually
                  // slide in, so the off-screen copies never paint or steal
                  // gestures.
                  for (final neighbour in [
                    (direction: -1, url: prevCoverUrl),
                    (direction: 1, url: nextCoverUrl),
                  ])
                    state._buildCover(
                      context,
                      panelRect,
                      openCoverRect,
                      coverRadius,
                      metrics.coverRect.width,
                      dx:
                          state._coverSwipe.value +
                          neighbour.direction * neighborDistance,
                      coverUrl:
                          state._swipe.direction == neighbour.direction &&
                              state._swipe.canCommit
                          ? state._swipe.incomingUrl
                          : neighbour.url,
                      opacity:
                          state._swipe.direction == neighbour.direction &&
                              state._swipe.canCommit
                          ? 1 - coverFade
                          : 0,
                      interactive:
                          coverFade == 0 &&
                          state._swipe.direction == neighbour.direction &&
                          state._swipe.canCommit,
                    ),
                  state._buildCover(
                    context,
                    panelRect,
                    coverRect,
                    coverRadius,
                    metrics.coverRect.width,
                    dx: state._coverSwipe.value,
                    coverUrl: state._swipe.holdUrl,
                    opacity: 1 - coverFade,
                    scale: 1 - 0.06 * coverFade,
                    interactive: coverFade == 0,
                    onTap: () {
                      final albumId = trackMetadataSignal().albumId;
                      if (albumId != null) state._openAlbum(albumId.toString());
                    },
                  ),
                ],
                if (miniProgressOpacity > 0)
                  Positioned(
                    left: MiniPlateLayout.sideInset,
                    width: MiniPlateLayout.progressWidth(plateContentWidth),
                    bottom: miniBottom,
                    height: 16,
                    child: Opacity(
                      opacity: miniProgressOpacity,
                      // Sliding down as it fades (and back up on close)
                      // makes the early exit read as motion, not a pop.
                      child: Transform.translate(
                        offset: Offset(0, (1 - miniProgressOpacity) * 6),
                        child: const MiniProgressSlider(),
                      ),
                    ),
                  ),
              ],
            ),
          ),
        ),
      ],
    );
  }

  /// The panel only needs a clip while it grows over the screen: when open it
  /// is the whole screen and the rounded corners are gone, so the clip layer
  /// would be pure per-frame cost.
  Widget _panelClip({
    required double panelRadius,
    required double panelT,
    required Widget child,
  }) {
    if (panelT >= 1) return child;
    return ClipRRect(
      borderRadius: BorderRadius.circular(panelRadius),
      child: child,
    );
  }
}
