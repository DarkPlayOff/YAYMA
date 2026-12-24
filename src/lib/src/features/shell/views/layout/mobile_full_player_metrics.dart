part of 'mobile_full_player.dart';

class _FullPlayerMetrics {
  final Rect coverRect;
  final double coverSpace;
  final double headerHeight;
  final double infoHeight;
  final double progressHeight;
  final double controlsHeight;
  final double actionsHeight;
  final double bottomGap;
  final double sectionWidth;
  final double horizontalPadding;

  const _FullPlayerMetrics({
    required this.coverRect,
    required this.coverSpace,
    required this.headerHeight,
    required this.infoHeight,
    required this.progressHeight,
    required this.controlsHeight,
    required this.actionsHeight,
    required this.bottomGap,
    required this.sectionWidth,
    required this.horizontalPadding,
  });

  factory _FullPlayerMetrics.resolve(Size size, EdgeInsets padding) {
    final compact = size.height < 700;
    final headerHeight = compact ? 48.0 : 56.0;
    final infoHeight = compact ? 68.0 : 78.0;
    const progressHeight = 68.0;
    final controlsHeight = compact ? 76.0 : 88.0;
    final actionsHeight = compact ? 52.0 : 58.0;
    final bottomGap = compact ? 4.0 : 8.0;
    final minPadding = size.width < 420 ? 20.0 : 28.0;
    final sectionWidth = math.min<double>(size.width - minPadding * 2, 520);
    // On wide windows (tablets, landscape) the phone-wide column is centred
    // instead of hugging the left edge while the header above it is centred.
    final horizontalPadding = math.max<double>(
      minPadding,
      (size.width - sectionWidth) / 2,
    );
    final safeHeight = math.max<double>(
      0,
      size.height - padding.top - padding.bottom,
    );
    final fixedHeight =
        headerHeight +
        infoHeight +
        progressHeight +
        controlsHeight +
        actionsHeight +
        bottomGap;
    // The column spends these two gaps around the cover, so they come out of
    // the cover budget — otherwise the column overflows by exactly their sum.
    const coverGap = 12.0;
    const coverTopGap = 12.0;
    final availableForCover = math.max<double>(
      0,
      safeHeight - fixedHeight - coverGap - coverTopGap,
    );
    final coverSide = math.max<double>(
      1,
      math.min<double>(sectionWidth, availableForCover),
    );
    // The cover sits right under the header and the title right under the
    // cover; the height that is left over goes between the title and the
    // progress bar, so the controls stay anchored to the bottom.
    final coverTop = padding.top + headerHeight + coverTopGap;
    // The cover is centred in the section: it is height-limited on wide
    // windows and would otherwise hang on the left of a centred column.
    final coverLeft = horizontalPadding + (sectionWidth - coverSide) / 2;

    return _FullPlayerMetrics(
      coverRect: Rect.fromLTWH(coverLeft, coverTop, coverSide, coverSide),
      coverSpace: coverSide + coverGap + coverTopGap,
      headerHeight: headerHeight,
      infoHeight: infoHeight,
      progressHeight: progressHeight,
      controlsHeight: controlsHeight,
      actionsHeight: actionsHeight,
      bottomGap: bottomGap,
      sectionWidth: sectionWidth,
      horizontalPadding: horizontalPadding,
    );
  }
}
