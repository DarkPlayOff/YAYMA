part of 'player_lyrics.dart';

/// Runs the list's own scroll tween, but starting later the further the line is
/// from the active one.
class _CascadeRow extends StatelessWidget {
  final Animation<double> animation;
  final int distance;
  final double scrollDelta;
  final Widget child;

  const _CascadeRow({
    required this.animation,
    required this.distance,
    required this.scrollDelta,
    required this.child,
  });

  static const double _delayPerDistance = 0.027; // 20 ms of 750 ms
  static const double _maxDelay = 0.267; // 200 ms of 750 ms

  @override
  Widget build(BuildContext context) {
    final delay = (distance * _delayPerDistance).clamp(0.0, _maxDelay);
    return AnimatedBuilder(
      animation: animation,
      child: child,
      builder: (context, child) {
        final t = animation.value;
        final delayed = delay >= 1
            ? 1.0
            : ((t - delay) / (1 - delay)).clamp(0.0, 1.0);
        // Only the difference from the shared motion; zero at both ends, so a
        // line change never jumps.
        final lag =
            scrollDelta *
            (Curves.fastOutSlowIn.transform(delayed) -
                Curves.fastOutSlowIn.transform(t));
        return Transform.translate(offset: Offset(0, lag), child: child);
      },
    );
  }
}

class _LineRow extends StatelessWidget {
  final LyricLine line;
  final TextAlign textAlign;
  final bool active;
  final bool animated;
  final double alpha;
  final Color accent;
  final ValueListenable<double> clock;
  final VoidCallback onTap;

  const _LineRow({
    required this.line,
    required this.textAlign,
    required this.active,
    required this.animated,
    required this.alpha,
    required this.accent,
    required this.clock,
    required this.onTap,
  });

  /// Every line uses the same metrics: resizing the active one re-wrapped it
  /// and made the whole list jump.
  static const double _fontSize = 36;
  static const TextStyle _style = TextStyle(
    fontSize: _fontSize,
    fontWeight: FontWeight.w700,
    height: 1.3,
    letterSpacing: -0.5,
  );

  @override
  Widget build(BuildContext context) {
    final words = line.words ?? synthLyricWords(line);
    return GestureDetector(
      behavior: HitTestBehavior.opaque,
      onTap: onTap,
      child: DefaultTextStyle(
        style: _style,
        // The explicit colours below defeat DefaultTextStyle's own animation,
        // so the 250 ms fade is driven here.
        child: TweenAnimationBuilder<double>(
          tween: Tween(begin: alpha, end: alpha),
          duration: const Duration(milliseconds: 250),
          curve: Curves.easeOut,
          builder: (context, faded, _) {
            final color = accent.withValues(alpha: faded);
            if (words.isEmpty) {
              return Text(
                line.text,
                textAlign: textAlign,
                style: TextStyle(color: color),
              );
            }
            if (!animated) {
              return _LineWords(
                words: words,
                color: color,
                textAlign: textAlign,
              );
            }
            return ValueListenableBuilder<double>(
              valueListenable: clock,
              builder: (context, ms, _) {
                final springs = _wordSprings(words, ms);
                return _LineWords(
                  words: words,
                  color: color,
                  textAlign: textAlign,
                  springs: springs,
                  nowMs: active ? ms : null,
                  unsung: accent.withValues(alpha: faded * 0.45),
                );
              },
            );
          },
        ),
      ),
    );
  }
}

/// A line-level LRC has no word timings, so the text is split and they are
/// invented — otherwise word animation never runs. Unlike Metrolist's fixed
/// 0.18 s, the words span the real line duration so the fill tracks the song.
List<LyricWord> synthLyricWords(LyricLine line) {
  final parts = line.text
      .split(RegExp(r'\s+'))
      .where((part) => part.isNotEmpty)
      .toList();
  if (parts.isEmpty) return const [];
  final span = line.duration.inMilliseconds;
  final step = span > 0 ? span / parts.length : 300.0;
  return [
    for (var i = 0; i < parts.length; i++)
      LyricWord(
        text: parts[i],
        start: line.time + Duration(milliseconds: (i * step).round()),
        end: line.time + Duration(milliseconds: ((i + 1) * step).round()),
      ),
  ];
}

/// Laid out identically in every state, so switching between dim, sung and
/// idle never re-wraps the line.
class _LineWords extends StatelessWidget {
  final List<LyricWord> words;
  final Color color;
  final TextAlign textAlign;
  final List<_WordSpring>? springs;

  /// When set, each word fills on its own timing: a line wrapping into three
  /// rows then fills row after row instead of all three at the same x.
  final double? nowMs;
  final Color? unsung;

  const _LineWords({
    required this.words,
    required this.color,
    required this.textAlign,
    this.springs,
    this.nowMs,
    this.unsung,
  });

  /// Width of the soft leading edge, in logical pixels.
  static const double _softEdge = 12;

  @override
  Widget build(BuildContext context) {
    return Wrap(
      alignment: switch (textAlign) {
        TextAlign.center => WrapAlignment.center,
        TextAlign.right || TextAlign.end => WrapAlignment.end,
        _ => WrapAlignment.start,
      },
      children: [
        for (var i = 0; i < words.length; i++)
          Padding(
            padding: EdgeInsets.only(right: i == words.length - 1 ? 0 : 9),
            child: Transform.translate(
              offset: Offset(0, springs?[i].dy ?? 0),
              child: Transform.scale(
                scaleX: springs?[i].scaleX ?? 1,
                scaleY: springs?[i].scaleY ?? 1,
                alignment: Alignment.bottomLeft,
                child: _FillingWord(
                  word: words[i],
                  color: color,
                  unsung: unsung,
                  fill: nowMs == null ? null : _fillProgress(words[i], nowMs!),
                ),
              ),
            ),
          ),
      ],
    );
  }
}

/// Dim, fully sung, or mid-fill with a soft edge. The dim copy stays underneath
/// so the un-sung half remains readable; at most one word is mid-fill at a time,
/// so this costs one small `saveLayer`.
class _FillingWord extends StatelessWidget {
  final LyricWord word;
  final Color color;
  final Color? unsung;
  final double? fill;

  const _FillingWord({
    required this.word,
    required this.color,
    required this.unsung,
    required this.fill,
  });

  @override
  Widget build(BuildContext context) {
    final progress = fill;
    final dim = unsung ?? color;
    if (progress == null || progress >= 1) {
      return Text(word.text, style: TextStyle(color: color));
    }
    return Stack(
      children: [
        Text(word.text, style: TextStyle(color: dim)),
        if (progress > 0)
          ShaderMask(
            blendMode: BlendMode.dstIn,
            shaderCallback: (rect) {
              final edge = rect.width <= 0
                  ? 0.0
                  : (_LineWords._softEdge / rect.width).clamp(0.0, 1.0);
              return LinearGradient(
                colors: const [
                  Colors.white,
                  Colors.white,
                  Colors.transparent,
                  Colors.transparent,
                ],
                stops: [0, progress, (progress + edge).clamp(0.0, 1.0), 1],
              ).createShader(rect);
            },
            child: Text(word.text, style: TextStyle(color: color)),
          ),
      ],
    );
  }
}

/// 0 → not sung yet, 1 → done.
double _fillProgress(LyricWord word, double nowMs) {
  final start = word.start.inMilliseconds;
  final end = word.end.inMilliseconds;
  if (nowMs <= start) return 0;
  if (nowMs >= end) return 1;
  final span = end - start;
  return span <= 0 ? 1 : (nowMs - start) / span;
}

class _WordSpring {
  final double scaleX;
  final double scaleY;
  final double dy;

  const _WordSpring({
    required this.scaleX,
    required this.scaleY,
    required this.dy,
  });
}

/// Per-word spring: the word being sung springs once, the next one leans in
/// just before its turn, and a held word breathes.
List<_WordSpring> _wordSprings(List<LyricWord> words, double nowMs) {
  final springs = <_WordSpring>[];

  for (var i = 0; i < words.length; i++) {
    final word = words[i];
    final start = word.start.inMilliseconds;
    final end = word.end.inMilliseconds;
    final duration = math.max(100, end - start);
    final p = ((nowMs - start) / duration).clamp(0.0, 1.0);
    final pOut = ((nowMs - end) / 600).clamp(0.0, 1.0);

    // Only the word being sung springs: Metrolist re-lays its glyphs to make
    // room for an accumulating push, we scale in place.
    const peak = 0.06;
    var push = 0.0;
    if (pOut > 0) {
      push =
          peak *
          math.exp(-3.5 * pOut) *
          math.cos(5 * math.pi * pOut) *
          (1 - pOut);
    } else if (nowMs >= start) {
      push =
          peak * (1 - math.exp(-3.5 * p) * math.cos(5 * math.pi * p) * (1 - p));
    }

    final wait = ((nowMs - (start - 400)) / 400).clamp(0.0, 1.0);
    final nudge = nowMs < start ? 0.038 * math.sin(wait * math.pi) : 0.0;

    final held = nowMs >= start && nowMs <= end;
    final wave = held
        ? math.sin(nowMs * 0.006 + i * 0.4) *
              3.24 *
              ((nowMs - start) / 200).clamp(0.0, 1.0) *
              ((end - nowMs) / 200).clamp(0.0, 1.0)
        : 0.0;

    springs.add(
      _WordSpring(
        // Paint-only transforms: uncapped they would let a word overlap its
        // neighbour instead of widening the line.
        scaleX: (1 + push + nudge * 0.3).clamp(1.0, 1.07),
        scaleY: (1 + push + nudge).clamp(1.0, 1.07),
        dy: wave,
      ),
    );
  }
  return springs;
}

/// Instrumental break: a Material shape counts the seconds down to the next
/// line. Inactive gaps keep the same height, so the list does not shift when
/// one starts.
class _GapIndicator extends StatelessWidget {
  final LyricTimer timer;
  final bool active;
  final Color accent;
  final ValueListenable<double> clock;
  final VoidCallback onTap;

  const _GapIndicator({
    required this.timer,
    required this.active,
    required this.accent,
    required this.clock,
    required this.onTap,
  });

  /// Matches a lyric line's height, so the shape reads as part of the text.
  static const double _androidHeight = _LineRow._fontSize * 2;
  static const double _compactHeight = 40;

  @override
  Widget build(BuildContext context) {
    if (Platform.isAndroid) return _buildAndroid();
    if (!active) return const SizedBox(height: _compactHeight);
    return SizedBox(
      height: _compactHeight,
      child: ValueListenableBuilder<double>(
        valueListenable: clock,
        builder: (context, ms, _) => LyricsPauseIndicator(
          time: timer.time,
          duration: timer.duration,
          positionMs: ms,
          color: accent,
          onTap: onTap,
        ),
      ),
    );
  }

  /// Android full-screen: a shape the size of a text line, flush with the left
  /// edge, with the countdown drawn inside it.
  Widget _buildAndroid() {
    if (!active) return const SizedBox(height: _androidHeight);
    return SizedBox(
      height: _androidHeight,
      child: ValueListenableBuilder<double>(
        valueListenable: clock,
        builder: (context, ms, _) {
          final remaining = pauseRemaining(timer.time, timer.duration, ms);
          return GestureDetector(
            behavior: HitTestBehavior.opaque,
            onTap: onTap,
            child: Align(
              alignment: Alignment.centerLeft,
              child: Opacity(
                opacity: pauseFade(remaining),
                child: SizedBox.square(
                  dimension: _androidHeight,
                  child: Stack(
                    alignment: Alignment.center,
                    children: [
                      M3ELoadingIndicator(
                        value: pauseProgress(timer.time, timer.duration, ms),
                        color: accent.withValues(alpha: 0.22),
                        constraints: const BoxConstraints.tightFor(
                          width: _androidHeight,
                          height: _androidHeight,
                        ),
                      ),
                      Text(
                        formatPauseRemaining(remaining),
                        style: TextStyle(
                          color: accent,
                          fontSize: 24,
                          // Bolder than the lyric text's w700 so the smaller
                          // digits read with the same weight.
                          fontWeight: FontWeight.w800,
                          letterSpacing: -0.5,
                          height: 1,
                        ),
                      ),
                    ],
                  ),
                ),
              ),
            ),
          );
        },
      ),
    );
  }
}

class _BackToLineButton extends StatelessWidget {
  final Color accent;
  final VoidCallback onPressed;

  const _BackToLineButton({required this.accent, required this.onPressed});

  @override
  Widget build(BuildContext context) {
    return Material(
      color: accent,
      shape: const StadiumBorder(),
      clipBehavior: Clip.antiAlias,
      child: InkWell(
        onTap: onPressed,
        child: Padding(
          padding: const EdgeInsets.fromLTRB(14, 8, 16, 8),
          child: Row(
            mainAxisSize: MainAxisSize.min,
            children: [
              Icon(
                Icons.keyboard_arrow_down_rounded,
                size: 18,
                color: Theme.of(context).colorScheme.onPrimary,
              ),
              const SizedBox(width: 4),
              Text(
                'К текущей строке',
                style: TextStyle(
                  color: Theme.of(context).colorScheme.onPrimary,
                  fontSize: 13,
                  fontWeight: FontWeight.w600,
                ),
              ),
            ],
          ),
        ),
      ),
    );
  }
}
