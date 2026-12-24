part of 'mobile_full_player.dart';

/// Single-line title that scrolls horizontally when it does not fit the
/// available width, with a short pause at both ends. Static (clipped) when
/// it fits or when animations are disabled.
class _MarqueeTitle extends StatefulWidget {
  final String text;
  final String? version;
  final double? versionFontSize;
  final TextStyle style;

  const _MarqueeTitle({
    required this.text,
    required this.style,
    this.version,
    this.versionFontSize,
  });

  @override
  State<_MarqueeTitle> createState() => _MarqueeTitleState();
}

class _MarqueeTitleState extends State<_MarqueeTitle>
    with SingleTickerProviderStateMixin {
  static const double _gap = 48;
  static const double _speed = 40;

  late final AnimationController _controller = AnimationController(vsync: this);
  late final CurvedAnimation _position = CurvedAnimation(
    parent: _controller,
    curve: const Interval(0.08, 0.88),
  );

  double _distance = 0;

  @override
  void dispose() {
    _position.dispose();
    _controller.dispose();
    super.dispose();
  }

  void _syncAnimation({required bool scrolling, required double distance}) {
    if (!scrolling) {
      if (_controller.isAnimating) _controller.stop();
      _distance = 0;
      return;
    }
    if (_distance == distance && _controller.isAnimating) return;

    _distance = distance;
    final travelMs = distance / _speed * 1000;
    _controller.duration = Duration(
      milliseconds: (travelMs / 0.8).round().clamp(4000, 60000),
    );
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (!mounted || _distance == 0) return;
      _controller
        ..value = 0
        ..repeat();
    });
  }

  @override
  Widget build(BuildContext context) {
    final span = trackTitleSpan(
      context,
      title: widget.text,
      version: widget.version,
      versionFontSize: widget.versionFontSize,
      style: widget.style,
    );

    return LayoutBuilder(
      builder: (context, constraints) {
        final painter = TextPainter(
          text: span,
          textDirection: Directionality.of(context),
          maxLines: 1,
          textScaler: MediaQuery.textScalerOf(context),
        )..layout();
        final textWidth = painter.width;
        final textHeight = painter.height;
        painter.dispose();
        final reduceMotion = MediaQuery.of(context).disableAnimations;
        final overflow =
            constraints.hasBoundedWidth &&
            textWidth > constraints.maxWidth &&
            !reduceMotion;

        _syncAnimation(scrolling: overflow, distance: textWidth + _gap);

        final text = Text.rich(
          span,
          maxLines: 1,
          softWrap: false,
          overflow: TextOverflow.clip,
        );

        if (!overflow) {
          return Align(alignment: Alignment.centerLeft, child: text);
        }

        // The marquee animates on every frame. Without a repaint boundary
        // here the moving Transform would repaint its whole ancestry (panel
        // gradients, buttons, slider), not just the text.
        return RepaintBoundary(
          child: ClipRect(
            child: SizedBox(
              width: constraints.maxWidth,
              height: textHeight,
              child: OverflowBox(
                alignment: Alignment.centerLeft,
                minWidth: 0,
                maxWidth: double.infinity,
                child: AnimatedBuilder(
                  animation: _position,
                  builder: (context, child) => Transform.translate(
                    offset: Offset(-_position.value * _distance, 0),
                    child: child,
                  ),
                  child: RepaintBoundary(
                    // The text itself never changes, so let it scroll as a
                    // cached layer.
                    child: Row(
                      mainAxisSize: MainAxisSize.min,
                      children: [
                        text,
                        const SizedBox(width: _gap),
                        text,
                      ],
                    ),
                  ),
                ),
              ),
            ),
          ),
        );
      },
    );
  }
}
