import 'dart:async';

import 'package:m3e_core/m3e_core.dart';
import 'package:material_ui/material_ui.dart';
import 'package:signals_flutter/signals_flutter.dart';
import 'package:yayma/src/features/core/views/widgets/tab_visibility.dart';
import 'package:yayma/src/features/core/views/widgets/ui_components.dart'
    show formatDuration;
import 'package:yayma/src/features/playback/providers/playback_provider.dart';

int _lastAudibleVolume = 100;

class CommonVolumeButton extends StatefulWidget {
  final double size;
  final Color? color;
  const CommonVolumeButton({super.key, this.size = 24, this.color});

  @override
  State<CommonVolumeButton> createState() => _CommonVolumeButtonState();
}

class _CommonVolumeButtonState extends State<CommonVolumeButton> {
  bool _hovered = false;

  @override
  Widget build(BuildContext context) {
    final fallbackColor =
        widget.color ?? Theme.of(context).colorScheme.onSurfaceVariant;
    return SignalBuilder(
      builder: (context) {
        final volume = playerVolumeSignal();
        final level = volume <= 0
            ? 0
            : volume < 34
            ? 1
            : volume < 67
            ? 2
            : 3;
        final muted = volume <= 0;
        void toggle() {
          if (!muted) {
            _lastAudibleVolume = volume;
            unawaited(PlaybackController.changeVolume(0));
          } else {
            unawaited(
              PlaybackController.changeVolume(
                _lastAudibleVolume.clamp(1, 100),
              ),
            );
          }
        }

        return MouseRegion(
          onEnter: (_) => setState(() => _hovered = true),
          onExit: (_) => setState(() => _hovered = false),
          cursor: SystemMouseCursors.click,
          child: Semantics(
            button: true,
            label: muted ? 'Включить звук' : 'Заглушить',
            onTap: toggle,
            child: GestureDetector(
              behavior: HitTestBehavior.opaque,
              onTap: toggle,
              child: SizedBox(
                width: widget.size + 12,
                height: widget.size + 12,
                child: DecoratedBox(
                  decoration: BoxDecoration(
                    // Same hover backdrop as the neighbouring IconButtons
                    // (theme radius 14, M3 hover at 8% opacity).
                    color: _hovered
                        ? fallbackColor.withValues(alpha: 0.08)
                        : null,
                    borderRadius: BorderRadius.circular(14),
                  ),
                  child: Center(
                    child: AnimatedSwitcher(
                      duration: const Duration(milliseconds: 180),
                      transitionBuilder: (child, animation) => ScaleTransition(
                        scale: animation,
                        child: FadeTransition(opacity: animation, child: child),
                      ),
                      child: Icon(
                        muted
                            ? Icons.volume_off_rounded
                            : volume < 34
                            ? Icons.volume_mute_rounded
                            : volume < 67
                            ? Icons.volume_down_rounded
                            : Icons.volume_up_rounded,
                        key: ValueKey(level),
                        size: widget.size,
                        color: fallbackColor,
                      ),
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

class CommonVolumeSlider extends StatefulWidget {
  final double width;
  final Color? activeColor;
  const CommonVolumeSlider({super.key, this.width = 120, this.activeColor});

  @override
  State<CommonVolumeSlider> createState() => _CommonVolumeSliderState();
}

class _CommonVolumeSliderState extends State<CommonVolumeSlider> {
  double? _dragVolume;

  @override
  Widget build(BuildContext context) {
    final activeColor =
        widget.activeColor ?? Theme.of(context).colorScheme.primary;
    return SignalBuilder(
      builder: (context) {
        final volume = playerVolumeSignal().toDouble();
        final displayVolume = _dragVolume ?? volume;

        return SizedBox(
          width: widget.width,
          child: M3ESlider(
            value: displayVolume.clamp(0, 100),
            max: 100,
            decoration: expressSliderDecoration(
              activeColor: activeColor,
              inactiveColor: Theme.of(
                context,
              ).colorScheme.onSurface.withValues(alpha: 0.15),
            ),
            onChanged: (val) {
              if (val > 0) _lastAudibleVolume = val.toInt();
              setState(() => _dragVolume = val);
              unawaited(PlaybackController.changeVolume(val.toInt()));
            },
            onChangeEnd: (_) {
              setState(() => _dragVolume = null);
            },
          ),
        );
      },
    );
  }
}


class CommonProgressSlider extends StatefulWidget {
  final Color? accentColor;
  final double maxWidth;
  final bool compact;
  const CommonProgressSlider({
    this.accentColor,
    super.key,
    this.maxWidth = double.infinity,
    this.compact = false,
  });

  @override
  State<CommonProgressSlider> createState() => _CommonProgressSliderState();
}

class _CommonProgressSliderState extends State<CommonProgressSlider> {
  double? _dragValue;
  String? _dragTrackId;
  bool _isDragging = false;
  int _holdSeq = 0;
  Timer? _confirmTimer;

  @override
  void dispose() {
    _confirmTimer?.cancel();
    super.dispose();
  }

  /// Drops the held drag value. Never runs while the user is actively
  /// dragging, so a late seek completion or fallback timer can't yank the
  /// thumb out from under the finger.
  void _clearDrag() {
    _confirmTimer?.cancel();
    _confirmTimer = null;
    if (mounted && !_isDragging && _dragValue != null) {
      setState(() {
        _dragValue = null;
        _dragTrackId = null;
      });
    }
  }

  void _onDragStart(double val) {
    _holdSeq++; // invalidate pending seek-completion callbacks
    // Also aborts a pending deferred commit (see _onDragEnd): if a new
    // drag took over the gesture, the thumb jump must not seek.
    _confirmTimer?.cancel();
    _isDragging = true;
    setState(() {
      _dragValue = val;
      _dragTrackId = currentTrackIdSignal.peek();
    });
  }

  void _onDragUpdate(double val) {
    setState(() => _dragValue = val);
  }

  void _onDragEnd(double val) {
    _isDragging = false;
    _dragTrackId = currentTrackIdSignal.peek();
    // M3ESlider reports widget.value here, which can be one frame stale: a
    // fast press+release can complete within a single frame, so no rebuild
    // happens between onTapDown and onTapUp and widget.value is still the
    // pre-tap position — committing it makes the thumb snap back to where
    // it was and the seek looks lost. onChanged already ran with the fresh
    // tapped value and it is held in _dragValue, so prefer our own state;
    // never overwrite it with val.
    final commitValue = _dragValue ?? val;
    // M3ESlider emits onChangeEnd not only on release. When a press loses
    // the gesture arena to a drag (the user starts moving without having
    // released), flutter resolves the arena in favor of the drag by
    // rejecting the tap first (GestureArenaManager._resolveInFavorOf), so
    // M3ESlider's onTapCancel path commits onChangeEnd mid-gesture while
    // the finger is still down. Defer the actual seek by one event-loop
    // turn: if the drag took over, onChangeStart arrives within the same
    // dispatch, _onDragStart flips _isDragging back and cancels this
    // timer — nothing is seeked mid-drag. On a real release no further
    // callbacks fire and the seek proceeds as usual.
    _confirmTimer?.cancel();
    _confirmTimer = Timer(Duration.zero, () => _commitSeek(commitValue));
  }

  void _commitSeek(double val) {
    if (!mounted || _isDragging) return; // gesture kept running — preview only
    // Fallback: don't stick forever if the seek never completes at all
    // (e.g. a hung backend). The hold is normally dropped right after the
    // seek call below returns: on success the new position has been
    // applied, on failure the backend resets the position and publishes a
    // correction — so no positional heuristic is needed here.
    _confirmTimer = Timer(const Duration(seconds: 2), _clearDrag);
    final seq = ++_holdSeq;
    unawaited(
      PlaybackController.seekTo(
        Duration(milliseconds: val.toInt()),
      ).whenComplete(() {
        if (_holdSeq == seq) _clearDrag();
      }),
    );
  }

  @override
  Widget build(BuildContext context) {
    return ConstrainedBox(
      constraints: BoxConstraints(maxWidth: widget.maxWidth),
      // The position ticks rebuild and repaint this subtree several times a
      // second; keep that off the surrounding cover / background layers.
      child: RepaintBoundary(
        child: SignalBuilder(
          builder: (context) {
            final progress = trackProgressSignal();
            final trackId = currentTrackIdSignal();
            // A seek hold that is no longer anchored to the current track
            // (the track changed after the drag ended) is stale — drop it so
            // the live position of the new track takes over.
            if (_dragValue != null && !_isDragging && trackId != _dragTrackId) {
              WidgetsBinding.instance.addPostFrameCallback((_) => _clearDrag());
            }
            // Guard against a zero/unknown duration (e.g. streams). The
            // non-compact branch used to pass a raw 0 max while the compact
            // branch clamped to 1.0 — use the same guard for both.
            final maxDur = progress.durationMs > 0 ? progress.durationMs : 1.0;
            final dur = progress.durationMs;
            final displayPosition = _dragValue ?? progress.positionMs;
            final trackHeight = widget.compact ? 4.0 : 6.0;
            final thumbRadius = widget.compact ? 4.0 : 6.0;
            final fontSize = widget.compact ? 11.0 : 12.0;
            // No accent subscription while the hosting tab is hidden.
            final accentColor =
                widget.accentColor ??
                visibleSignal<Color>(context, accentColorSignal);
            final onSurfaceVariant = Theme.of(
              context,
            ).colorScheme.onSurfaceVariant;

            return widget.compact
                ? Row(
                    children: [
                      SizedBox(
                        width: 40,
                        child: Text(
                          formatDuration(displayPosition.toInt()),
                          textAlign: TextAlign.center,
                          style: TextStyle(
                            color: onSurfaceVariant,
                            fontSize: fontSize,
                            fontWeight: FontWeight.bold,
                            fontFeatures: const [FontFeature.tabularFigures()],
                          ),
                        ),
                      ),
                      Expanded(
                        child: ClipRect(
                          child: SizedBox(
                            height: 28,
                            child: M3ESlider(
                              value: displayPosition.clamp(0, maxDur),
                              max: maxDur,
                              decoration: expressSliderDecoration(
                                activeColor: accentColor,
                                trackHeight: trackHeight,
                                thumbWidth: thumbRadius,
                                thumbHeight: thumbRadius * 3.5,
                                inactiveColor: Theme.of(
                                  context,
                                ).colorScheme.onSurface.withValues(alpha: 0.15),
                              ),
                              onChangeStart: _onDragStart,
                              onChanged: _onDragUpdate,
                              onChangeEnd: _onDragEnd,
                            ),
                          ),
                        ),
                      ),
                      SizedBox(
                        width: 40,
                        child: Text(
                          formatDuration(dur.toInt()),
                          textAlign: TextAlign.center,
                          style: TextStyle(
                            color: onSurfaceVariant,
                            fontSize: fontSize,
                            fontWeight: FontWeight.bold,
                            fontFeatures: const [FontFeature.tabularFigures()],
                          ),
                        ),
                      ),
                    ],
                  )
                : Column(
                    children: [
                      M3ESlider(
                        value: displayPosition.clamp(0.0, maxDur),
                        max: maxDur,
                        decoration: expressSliderDecoration(
                          activeColor: accentColor,
                          trackHeight: trackHeight,
                          thumbWidth: thumbRadius * 1.4,
                          thumbHeight: thumbRadius * 4,
                          inactiveColor: Theme.of(
                            context,
                          ).colorScheme.onSurface.withValues(alpha: 0.15),
                        ),
                        onChangeStart: _onDragStart,
                        onChanged: _onDragUpdate,
                        onChangeEnd: _onDragEnd,
                      ),
                      Row(
                        mainAxisAlignment: MainAxisAlignment.spaceBetween,
                        children: [
                          Text(
                            formatDuration(displayPosition.toInt()),
                            style: TextStyle(
                              color: onSurfaceVariant,
                              fontSize: fontSize,
                              fontWeight: FontWeight.w600,
                              fontFeatures: const [
                                FontFeature.tabularFigures(),
                              ],
                            ),
                          ),
                          Text(
                            formatDuration(dur.toInt()),
                            style: TextStyle(
                              color: onSurfaceVariant,
                              fontSize: fontSize,
                              fontWeight: FontWeight.w600,
                              fontFeatures: const [
                                FontFeature.tabularFigures(),
                              ],
                            ),
                          ),
                        ],
                      ),
                    ],
                  );
          },
        ),
      ),
    );
  }
}


M3ESliderDecoration expressSliderDecoration({
  required Color activeColor,
  required Color inactiveColor,
  double trackHeight = 4,
  double thumbWidth = 5,
  double thumbHeight = 20,
}) {
  return M3ESliderDecoration(
    haptic: M3EHapticFeedback.light,
    hapticConfig: const M3EHapticConfig(
      deltaProgressForDragThreshold: 0.04,
      progressBasedDragMinScale: 0.05,
      progressBasedDragMaxScale: 0.45,
      additionalVelocityMaxBump: 0.05,
      minimumDragInterval: Duration(milliseconds: 45),
    ),
    trackHeight: trackHeight,
    trackCornerRadius: trackHeight / 2,
    thumbWidth: thumbWidth,
    thumbHeight: thumbHeight,
    colors: M3ESliderColors(
      thumbColor: activeColor,
      disabledThumbColor: activeColor,
      activeTrackColor: activeColor,
      inactiveTrackColor: inactiveColor,
      disabledActiveTrackColor: activeColor,
      disabledInactiveTrackColor: inactiveColor,
      activeTickColor: activeColor,
      inactiveTickColor: inactiveColor,
      disabledActiveTickColor: activeColor,
      disabledInactiveTickColor: inactiveColor,
    ),
  );
}
