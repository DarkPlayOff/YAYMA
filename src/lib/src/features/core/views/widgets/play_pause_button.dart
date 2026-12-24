import 'package:m3e_core/m3e_core.dart';
import 'package:material_ui/material_ui.dart';

/// Share of `size` the filled circle covers. The rest is the transparent
/// inset the material icon glyphs it replaced had, so the button reads the same
/// size it did before while keeping the full box tappable.
const double _fillScale = 0.9;

/// Play/pause button: a filled circle with the play/pause glyph on top.
class PlayPauseButton extends StatefulWidget {
  final bool isPlaying;
  final bool isBuffering;
  final double size;
  final double iconSize;
  final Color color;
  final VoidCallback? onPressed;

  const PlayPauseButton({
    required this.isPlaying,
    required this.size,
    required this.color,
    required this.onPressed,
    super.key,
    this.isBuffering = false,
    this.iconSize = 24,
  });

  @override
  State<PlayPauseButton> createState() => _PlayPauseButtonState();
}

class _PlayPauseButtonState extends State<PlayPauseButton> {
  var _pressed = false;

  @override
  Widget build(BuildContext context) {
    final iconColor =
        ThemeData.estimateBrightnessForColor(widget.color) == Brightness.dark
        ? Colors.white
        : Colors.black;

    final glyph = widget.isBuffering
        ? M3ECircularWavyProgressIndicator(
            strokeWidth: 3,
            size: widget.size * 0.63,
            color: iconColor,
          )
        : AnimatedSwitcher(
            duration: const Duration(milliseconds: 250),
            switchInCurve: Curves.easeOutBack,
            switchOutCurve: Curves.easeIn,
            transitionBuilder: (child, animation) {
              return FadeTransition(
                opacity: animation,
                child: ScaleTransition(scale: animation, child: child),
              );
            },
            child: Icon(
              widget.isPlaying ? Icons.pause_rounded : Icons.play_arrow_rounded,
              key: ValueKey<bool>(widget.isPlaying),
              size: widget.iconSize,
              color: iconColor,
            ),
          );

    return Semantics(
      button: true,
      label: widget.isPlaying ? 'Пауза' : 'Воспроизвести',
      child: MouseRegion(
        cursor: widget.onPressed == null
            ? SystemMouseCursors.basic
            : SystemMouseCursors.click,
        child: GestureDetector(
          behavior: HitTestBehavior.opaque,
          onTap: widget.onPressed,
          onTapDown: (_) => setState(() => _pressed = true),
          onTapUp: (_) => setState(() => _pressed = false),
          onTapCancel: () => setState(() => _pressed = false),
          child: AnimatedScale(
            scale: _pressed ? 0.9 : 1,
            duration: const Duration(milliseconds: 120),
            child: SizedBox.square(
              dimension: widget.size,
              child: Stack(
                alignment: Alignment.center,
                children: [
                  DecoratedBox(
                    decoration: BoxDecoration(
                      shape: BoxShape.circle,
                      color: widget.color,
                    ),
                    child: SizedBox.square(dimension: widget.size * _fillScale),
                  ),
                  glyph,
                ],
              ),
            ),
          ),
        ),
      ),
    );
  }
}
