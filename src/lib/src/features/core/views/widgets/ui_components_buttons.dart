part of 'ui_components.dart';

/// A like/heart toggle with a springy pop and an expanding "burst" ring.
/// Feels alive: a quick ring whoosh + pop of the heart when it's turned on.
class AnimatedLikeButton extends StatefulWidget {
  final bool isLiked;
  final double size;
  final Color? likedColor;
  final VoidCallback? onTap;

  const AnimatedLikeButton({
    required this.isLiked,
    super.key,
    this.size = 22,
    this.likedColor,
    this.onTap,
  });

  @override
  State<AnimatedLikeButton> createState() => _AnimatedLikeButtonState();
}

class _AnimatedLikeButtonState extends State<AnimatedLikeButton>
    with SingleTickerProviderStateMixin {
  late final AnimationController _burst = AnimationController(
    vsync: this,
    duration: const Duration(milliseconds: 650),
  );
  late final Animation<double> _ringGrowth = CurvedAnimation(
    parent: _burst,
    curve: const Interval(0, 0.55, curve: Curves.easeOutCubic),
  );
  late final Animation<double> _ringFade = Tween<double>(
    begin: 0.5,
    end: 0,
  ).animate(CurvedAnimation(parent: _burst, curve: Curves.easeOut));

  @override
  void didUpdateWidget(covariant AnimatedLikeButton oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (!oldWidget.isLiked && widget.isLiked) {
      _burst.forward(from: 0);
    }
  }

  @override
  void dispose() {
    _burst.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final cs = Theme.of(context).colorScheme;
    final hexSize = widget.size;
    final color = widget.isLiked
        ? (widget.likedColor ?? Colors.redAccent)
        : cs.onSurfaceVariant;

    return MouseRegion(
      cursor: SystemMouseCursors.click,
      // Local Material: ink paints here, not on a Material buried under the
      // player backdrop, where the hover layer would be invisible.
      child: Material(
        color: Colors.transparent,
        child: InkWell(
          onTap: widget.onTap,
          // Matches the global iconButtonTheme corner radius so the hover
          // backdrop looks identical to neighbouring player buttons.
          borderRadius: BorderRadius.circular(14),
          // Match the M3 IconButton state layer, otherwise hover is invisible.
          hoverColor: cs.onSurfaceVariant.withValues(alpha: 0.1),
          highlightColor: cs.onSurfaceVariant.withValues(alpha: 0.1),
          child: SizedBox(
            width: math.max<double>(hexSize + 12, 40),
            height: math.max<double>(hexSize + 12, 40),
            child: AnimatedBuilder(
              animation: _burst,
              builder: (context, child) {
                return Stack(
                  alignment: Alignment.center,
                  clipBehavior: Clip.none,
                  children: [
                    if (_burst.isAnimating || _burst.value > 0)
                      CustomPaint(
                        size: Size(hexSize * 2.4, hexSize * 2.4),
                        painter: _BurstPainter(
                          progress: _ringGrowth.value,
                          opacity: _ringFade.value,
                          color: color,
                        ),
                      ),
                    AnimatedSwitcher(
                      duration: const Duration(milliseconds: 320),
                      switchInCurve: Curves.easeOutBack,
                      switchOutCurve: Curves.easeInCubic,
                      transitionBuilder: (child, animation) {
                        return FadeTransition(
                          opacity: animation,
                          child: ScaleTransition(
                            scale: animation,
                            child: child,
                          ),
                        );
                      },
                      child: Icon(
                        widget.isLiked ? Icons.favorite : Icons.favorite_border,
                        key: ValueKey<bool>(widget.isLiked),
                        size: hexSize,
                        color: color,
                      ),
                    ),
                  ],
                );
              },
            ),
          ),
        ),
      ),
    );
  }
}

class _BurstPainter extends CustomPainter {
  final double progress;
  final double opacity;
  final Color color;

  _BurstPainter({
    required this.progress,
    required this.opacity,
    required this.color,
  });

  @override
  void paint(Canvas canvas, Size size) {
    if (progress <= 0 || opacity <= 0) return;
    final paint = Paint()
      ..style = PaintingStyle.stroke
      ..strokeWidth = 2.2
      ..color = color.withValues(alpha: opacity);
    final center = size.center(Offset.zero);
    canvas.drawCircle(center, (size.shortestSide / 2) * progress, paint);
  }

  @override
  bool shouldRepaint(covariant _BurstPainter oldDelegate) {
    return oldDelegate.progress != progress ||
        oldDelegate.opacity != opacity ||
        oldDelegate.color != color;
  }
}
