import 'package:m3e_core/m3e_core.dart';
import 'package:material_ui/material_ui.dart';
import 'package:yayma/src/features/core/views/widgets/app_cover.dart';
import 'package:yayma/src/features/core/views/widgets/track_elements.dart';
import 'package:yayma/src/rust_models.dart';

class CommonMediaCard extends StatefulWidget {
  final String title;
  final List<TrackArtistDto>? artists;
  final String? subtitle;
  final String? coverUrl;
  final VoidCallback onTap;
  final double size;
  final bool isCircle;
  // Mirror the slanted cover shape horizontally (playlists vs albums).
  final bool mirrorCoverShape;

  const CommonMediaCard({
    required this.title,
    required this.onTap,
    super.key,
    this.artists,
    this.subtitle,
    this.coverUrl,
    this.size = 160,
    this.isCircle = false,
    this.mirrorCoverShape = false,
  });

  @override
  State<CommonMediaCard> createState() => _CommonMediaCardState();
}

class _CommonMediaCardState extends State<CommonMediaCard> {
  final ValueNotifier<bool> _isHovered = ValueNotifier(false);
  final ValueNotifier<bool> _isPressed = ValueNotifier(false);

  @override
  void dispose() {
    _isHovered.dispose();
    _isPressed.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    return MouseRegion(
      onEnter: (_) => _isHovered.value = true,
      onExit: (_) => _isHovered.value = false,
      child: InkWell(
        onTap: widget.onTap,
        onHighlightChanged: (value) => _isPressed.value = value,
        borderRadius: BorderRadius.circular(
          widget.isCircle ? widget.size / 2 : 20,
        ),
        splashColor: Theme.of(
          context,
        ).colorScheme.primary.withValues(alpha: 0.06),
        child: Container(
          width: widget.size,
          padding: const EdgeInsets.all(8),
          child: ValueListenableBuilder<bool>(
            valueListenable: _isHovered,
            builder: (context, hovered, _) {
              return ValueListenableBuilder<bool>(
                valueListenable: _isPressed,
                builder: (context, pressed, _) {
                  return AnimatedScale(
                    scale: pressed ? 0.95 : (hovered ? 1.02 : 1.0),
                    duration: Duration(milliseconds: pressed ? 90 : 220),
                    curve: pressed ? Curves.easeOutCubic : Curves.easeOutBack,
                    child: Column(
                      crossAxisAlignment: widget.isCircle
                          ? CrossAxisAlignment.center
                          : CrossAxisAlignment.start,
                      children: [
                        AnimatedContainer(
                          duration: const Duration(milliseconds: 200),
                          curve: Curves.easeOut,
                          decoration: BoxDecoration(
                            borderRadius: BorderRadius.circular(
                              widget.isCircle ? widget.size / 2 : 16,
                            ),
                            boxShadow: hovered
                                ? [
                                    BoxShadow(
                                      color: Theme.of(context)
                                          .colorScheme
                                          .primary
                                          .withValues(alpha: 0.22),
                                      blurRadius: 28,
                                      offset: const Offset(0, 14),
                                    ),
                                  ]
                                : const [BoxShadow(color: Colors.transparent)],
                          ),
                          child: AnimatedScale(
                            duration: const Duration(milliseconds: 200),
                            curve: Curves.easeOutBack,
                            scale: hovered ? 1.05 : 1.0,
                            child: widget.mirrorCoverShape && !widget.isCircle
                                ? ClipPath(
                                    clipper: const _MirroredSlantedClipper(),
                                    child: AppCover(
                                      coverUrl: widget.coverUrl,
                                      size: widget.size - 16,
                                      radius: 0,
                                    ),
                                  )
                                : AppCover(
                                    coverUrl: widget.coverUrl,
                                    size: widget.size - 16,
                                    radius: 16,
                                    circle: widget.isCircle,
                                    shape: widget.isCircle
                                        ? null
                                        : Shapes.slanted,
                                  ),
                          ),
                        ),
                        const SizedBox(height: 12),
                        Text(
                          widget.title,
                          style: TextStyle(
                            color: Theme.of(context).colorScheme.onSurface,
                            fontWeight: FontWeight.bold,
                            fontSize: 15,
                            decoration: hovered
                                ? TextDecoration.underline
                                : null,
                          ),
                          maxLines: 1,
                          overflow: TextOverflow.ellipsis,
                          textAlign: widget.isCircle
                              ? TextAlign.center
                              : TextAlign.start,
                        ),
                        if (widget.artists != null) ...[
                          const SizedBox(height: 4),
                          ArtistNamesWidget(
                            artists: widget.artists!,
                            fontSize: 13,
                            color: Theme.of(
                              context,
                            ).colorScheme.onSurface.withValues(alpha: 0.55),
                          ),
                        ] else if (widget.subtitle != null) ...[
                          const SizedBox(height: 4),
                          Text(
                            widget.subtitle!,
                            style: TextStyle(
                              color: Theme.of(
                                context,
                              ).colorScheme.onSurface.withValues(alpha: 0.55),
                              fontSize: 13,
                            ),
                            maxLines: 1,
                            overflow: TextOverflow.ellipsis,
                            textAlign: widget.isCircle
                                ? TextAlign.center
                                : TextAlign.start,
                          ),
                        ],
                      ],
                    ),
                  );
                },
              );
            },
          ),
        ),
      ),
    );
  }
}

/// Horizontal mirror of m3e_core's `Shapes.slanted` outline (its SVG path
/// with x -> maxX+minX-x, normalized to the unit square). Clipping with it
/// mirrors only the silhouette — the cover image itself is not flipped,
/// unlike wrapping the cover in a scale(-1, 1) transform.
class _MirroredSlantedClipper extends CustomClipper<Path> {
  const _MirroredSlantedClipper();

  @override
  Path getClip(Size size) {
    final w = size.width;
    final h = size.height;
    final path = Path()
      ..moveTo(w * 0.946639, h * 0.268477)
      ..cubicTo(
        w * 0.938670,
        h * 0.186547,
        w * 0.934686,
        h * 0.145583,
        w * 0.920055,
        h * 0.113259,
      )
      ..cubicTo(
        w * 0.898883,
        h * 0.066484,
        w * 0.861938,
        h * 0.030367,
        w * 0.816895,
        h * 0.012410,
      )
      ..cubicTo(
        w * 0.785768,
        h * 0.000000,
        w * 0.747849,
        h * 0.000000,
        w * 0.672012,
        h * 0.000000,
      )
      ..lineTo(w * 0.289079, 0)
      ..cubicTo(
        w * 0.197368,
        h * 0.000000,
        w * 0.151511,
        h * 0.000000,
        w * 0.116503,
        h * 0.016180,
      )
      ..cubicTo(
        w * 0.065817,
        h * 0.039606,
        w * 0.027250,
        h * 0.086165,
        w * 0.011132,
        h * 0.143384,
      )
      ..cubicTo(
        w * 0.000000,
        h * 0.182903,
        w * 0.004817,
        h * 0.232443,
        w * 0.014453,
        h * 0.331523,
      )
      ..lineTo(w * 0.053361, h * 0.731523)
      ..cubicTo(
        w * 0.061329,
        h * 0.813453,
        w * 0.065313,
        h * 0.854417,
        w * 0.079945,
        h * 0.886740,
      )
      ..cubicTo(
        w * 0.101115,
        h * 0.933517,
        w * 0.138061,
        h * 0.969633,
        w * 0.183104,
        h * 0.987590,
      )
      ..cubicTo(
        w * 0.214229,
        h * 1.000000,
        w * 0.252149,
        h * 1.000000,
        w * 0.327987,
        h * 1.000000,
      )
      ..lineTo(w * 0.710919, h)
      ..cubicTo(
        w * 0.802631,
        h * 1.000000,
        w * 0.848487,
        h * 1.000000,
        w * 0.883494,
        h * 0.983820,
      )
      ..cubicTo(
        w * 0.934180,
        h * 0.960393,
        w * 0.972748,
        h * 0.913837,
        w * 0.988867,
        h * 0.856617,
      )
      ..cubicTo(
        w * 1.000000,
        h * 0.817097,
        w * 0.995181,
        h * 0.767557,
        w * 0.985544,
        h * 0.668477,
      )
      ..lineTo(w * 0.946639, h * 0.268477)
      ..close();
    return path;
  }

  @override
  bool shouldReclip(_MirroredSlantedClipper oldClipper) => false;
}
