// Thanks Metrolist's for reference lyrics view — ExperimentalLyrics.kt and
// LyricsLine.kt (github.com/MetrolistGroup/Metrolist).

import 'dart:async';
import 'dart:math' as math;

import 'package:flutter/foundation.dart' show ValueListenable;
import 'package:flutter/rendering.dart'
    show RenderAbstractViewport, ScrollDirection;
import 'package:flutter/scheduler.dart' show Ticker;
import 'package:m3e_core/m3e_core.dart';
import 'package:material_ui/material_ui.dart';
import 'package:signals_flutter/signals_flutter.dart';
import 'package:yayma/src/app/app_platform.dart';
import 'package:yayma/src/features/core/views/widgets/lyrics_pause_indicator.dart';
import 'package:yayma/src/features/core/views/widgets/ui_components.dart';
import 'package:yayma/src/features/playback/providers/lyrics_provider.dart';
import 'package:yayma/src/features/playback/providers/playback_provider.dart';

part 'player_lyrics_rows.dart';

/// Synced lyrics: the active line sits at 35% of the viewport, the list glides
/// there with a per-line stagger, and every line is tinted with the cover
/// accent, fading with distance. The sung line fills word by word.
class PlayerLyrics extends StatefulWidget {
  final String trackId;
  final Color? accent;

  /// Touch screens read the lyrics left-aligned; the desktop pane centers them.
  final TextAlign textAlign;

  const PlayerLyrics({
    required this.trackId,
    this.accent,
    this.textAlign = TextAlign.left,
    super.key,
  });

  @override
  State<PlayerLyrics> createState() => _PlayerLyricsState();
}

class _PlayerLyricsState extends State<PlayerLyrics>
    with TickerProviderStateMixin {
  final ScrollController _scroll = ScrollController();
  final Map<int, GlobalKey> _keys = {};

  int _activeIndex = -1;

  /// Index of the item playing right now: a line, or a pause between lines.
  int _currentIndex = -1;

  /// Distance of the last auto-scroll: the cascade is scaled by it.
  double _scrollDelta = 0;

  bool _follow = true;
  EffectCleanup? _cleanup;
  EffectCleanup? _dimCleanup;

  /// Programmatic scrolls add no entry here, so the scrollbar can stay hidden
  /// while the lyrics follow the song.
  int _autoScrolls = 0;

  /// Item count of the last reported lyrics, used to estimate a scroll offset.
  int _itemCount = 0;

  late final AnimationController _cascade;

  /// Rust reports the position every 125 ms, so a ticker extrapolates between
  /// reports to keep the word animation at display rate.
  late final Ticker _ticker;
  final ValueNotifier<double> _clock = ValueNotifier(0);
  Duration _elapsed = Duration.zero;

  /// Smoothed difference between the ticker clock and the reported position,
  /// so a report nudges the clock instead of snapping it backwards.
  double _offsetMs = 0;

  static const double _anchor = 0.35;
  static const Duration _scrollDuration = Duration(milliseconds: 750);
  static const Duration _cascadeWindow = Duration(milliseconds: 750);

  @override
  void initState() {
    super.initState();
    _cascade = AnimationController(vsync: this, duration: _cascadeWindow)
      ..value = 1;
    _ticker = createTicker(_onTick);
    _cleanup = effect(() {
      final lyrics = lyricsSignal(widget.trackId).value;
      if (!lyrics.hasValue) return;
      final items = lyrics.value!.items;
      if (items.isEmpty) return;
      _itemCount = items.length;

      final ms = trackProgressSignal.value.positionMs.toInt();
      final playing = isPlayingSignal.value;

      final elapsedMs = _elapsed.inMicroseconds / 1000;
      if (playing) {
        if (!_ticker.isActive) {
          // A ticker restarts its clock at zero on every start().
          _elapsed = Duration.zero;
          _offsetMs = ms.toDouble();
          _ticker.start();
        } else {
          final error = ms - elapsedMs - _offsetMs;
          // A seek moves the position far faster than playback: follow it at
          // once, or the fill replays from the old spot. Everything else is
          // smoothed so a jittery report does not snap the clock backwards.
          _offsetMs += error * (error.abs() > 500 ? 1 : 0.5);
        }
      } else {
        if (_ticker.isActive) _ticker.stop();
        _clock.value = ms.toDouble();
      }

      var index = upperBoundByTime(items, ms) - 1;
      if (index < 0) index = 0;

      final current = index < items.length && items[index] is LyricLine
          ? index
          : -1;
      if (current == _activeIndex && index == _currentIndex) return;
      setState(() {
        _activeIndex = current;
        _currentIndex = index;
      });
      if (_follow) {
        _cascade.forward(from: 0);
        _bringIntoView(index);
      }
    });
    // Loading or empty lyrics leave nothing to read over a darkened backdrop,
    // so the dim is held off until there is text to show.
    _dimCleanup = effect(() {
      final lyrics = lyricsSignal(widget.trackId).value;
      _suppressDim(lyrics.isLoading || (lyrics.value?.items.isEmpty ?? false));
    });
  }

  /// This widget mounts and unmounts inside a build, so writing the dim signal
  /// there would mark the dim overlay dirty mid-build. Defer one frame.
  void _suppressDim(bool suppress) {
    WidgetsBinding.instance.addPostFrameCallback(
      (_) => lyricsSuppressDimSignal.value = suppress,
    );
  }

  void _onTick(Duration elapsed) {
    _elapsed = elapsed;
    _clock.value = elapsed.inMicroseconds / 1000 + _offsetMs;
  }

  /// Our own `animateTo` emits no [UserScrollNotification], so only a real
  /// drag can pause the follow.
  bool _handleUserScroll(UserScrollNotification notification) {
    if (_follow && notification.direction != ScrollDirection.idle) {
      setState(() => _follow = false);
    }
    return false;
  }

  void _snapToCurrentLine() {
    setState(() => _follow = true);
    _cascade.forward(from: 0);
    _bringIntoView(_currentIndex < 0 ? 0 : _currentIndex);
  }

  void _jumpToLine(LyricItem item) {
    setState(() => _follow = true);
    unawaited(PlaybackController.seekTo(item.time));
  }

  void _bringIntoView(int index) {
    WidgetsBinding.instance.addPostFrameCallback(
      (_) => _bringIntoViewNow(index),
    );
  }

  void _bringIntoViewNow(int index, {bool cascade = true, bool retry = true}) {
    if (!mounted || !_scroll.hasClients) return;
    final renderObject = _keys[index]?.currentContext?.findRenderObject();
    if (renderObject == null) {
      // Opening mid-song leaves the active line outside the lazy range: jump
      // once to its share of the list so it gets built, then anchor it for
      // real. Row heights vary with wrapping, so a guess in pixels can land
      // where the line is still not built; in that case stop instead of
      // re-posting the same jump every frame.
      final position = _scroll.position;
      final target = _itemCount <= 0
          ? 0.0
          : position.maxScrollExtent * index / _itemCount;
      if (!retry || (target - position.pixels).abs() < 1) return;
      _autoScrolls++;
      _scroll.jumpTo(
        target.clamp(position.minScrollExtent, position.maxScrollExtent),
      );
      _autoScrolls--;
      WidgetsBinding.instance.addPostFrameCallback(
        (_) => _bringIntoViewNow(index, cascade: false, retry: false),
      );
      return;
    }
    final position = _scroll.position;
    final target = RenderAbstractViewport.of(renderObject)
        .getOffsetToReveal(renderObject, _anchor)
        .offset
        .clamp(position.minScrollExtent, position.maxScrollExtent);
    final delta = position.pixels - target;
    if (cascade && delta.abs() > 1) setState(() => _scrollDelta = delta);
    _autoScrolls++;
    unawaited(
      _scroll
          .animateTo(
            target,
            duration: _scrollDuration,
            curve: Curves.fastOutSlowIn,
          )
          .whenComplete(() => _autoScrolls--),
    );
  }

  @override
  void dispose() {
    _cleanup?.call();
    _dimCleanup?.call();
    _suppressDim(false);
    _ticker.dispose();
    _clock.dispose();
    _cascade.dispose();
    _scroll.dispose();
    super.dispose();
  }

  /// The sung line is solid, neighbours fade out fast so only a couple of lines
  /// compete with it.
  double _lineAlpha(int index) {
    if (index == _activeIndex) return 1;
    if (!_follow) return 0.2;
    if (_activeIndex < 0) return 0.5;
    return switch ((index - _activeIndex).abs()) {
      1 => 0.45,
      2 => 0.3,
      3 => 0.2,
      4 => 0.14,
      _ => 0.09,
    };
  }

  @override
  Widget build(BuildContext context) {
    final cs = Theme.of(context).colorScheme;
    final accent = widget.accent ?? cs.primary;

    return SignalBuilder(
      builder: (context) {
        final lyrics = lyricsSignal(widget.trackId).value;
        return lyrics.map(
          data: (result) {
            final items = result.items;
            if (items.isEmpty) {
              return Center(
                child: Text(
                  'Текст не найден',
                  style: TextStyle(color: cs.onSurfaceVariant),
                ),
              );
            }
            return Stack(
              children: [
                ShaderMask(
                  // Alpha fade only: a colour scrim in the panel tone showed as
                  // a dark band, because the panel is accent-tinted there.
                  shaderCallback: (rect) => const LinearGradient(
                    begin: Alignment.topCenter,
                    end: Alignment.bottomCenter,
                    colors: [
                      Colors.transparent,
                      Colors.white,
                      Colors.white,
                      Colors.transparent,
                    ],
                    stops: [0, 0.1, 0.82, 1],
                  ).createShader(rect),
                  blendMode: BlendMode.dstIn,
                  child: RepaintBoundary(
                    child: ScrollConfiguration(
                      // The platform scrollbar also appears on programmatic
                      // scrolls; ours only reacts to the user's own.
                      behavior: ScrollConfiguration.of(
                        context,
                      ).copyWith(scrollbars: false),
                      child: Scrollbar(
                        controller: _scroll,
                        notificationPredicate: (_) => _autoScrolls == 0,
                        child: NotificationListener<UserScrollNotification>(
                          onNotification: _handleUserScroll,
                          child: ListView.builder(
                            controller: _scroll,
                            physics: const BouncingScrollPhysics(),
                            padding: EdgeInsets.symmetric(
                              vertical: MediaQuery.sizeOf(context).height * 0.1,
                            ),
                            itemCount: items.length,
                            itemBuilder: (context, index) {
                              _keys.putIfAbsent(index, GlobalKey.new);
                              final item = items[index];
                              return _CascadeRow(
                                animation: _cascade,
                                scrollDelta: _scrollDelta,
                                distance:
                                    (_activeIndex < 0
                                            ? 0
                                            : index - _activeIndex)
                                        .abs(),
                                child: Padding(
                                  key: _keys[index],
                                  padding: const EdgeInsets.symmetric(
                                    vertical: 8,
                                  ),
                                  child: item is LyricLine
                                      ? _LineRow(
                                          line: item,
                                          textAlign: widget.textAlign,
                                          active: index == _activeIndex,
                                          // Only the sung line and the one about
                                          // to be sung still move; further rows
                                          // would re-layout per frame for
                                          // nothing.
                                          animated:
                                              _activeIndex >= 0 &&
                                              index >= _activeIndex &&
                                              index <= _activeIndex + 1,
                                          alpha: _lineAlpha(index),
                                          accent: accent,
                                          clock: _clock,
                                          onTap: () => _jumpToLine(item),
                                        )
                                      : _GapIndicator(
                                          timer: item as LyricTimer,
                                          active: index == _currentIndex,
                                          accent: accent,
                                          clock: _clock,
                                          onTap: () => _jumpToLine(item),
                                        ),
                                ),
                              );
                            },
                          ),
                        ),
                      ),
                    ),
                  ),
                ),
                if (!_follow)
                  Positioned(
                    right: 4,
                    bottom: 12,
                    child: _BackToLineButton(
                      accent: accent,
                      onPressed: _snapToCurrentLine,
                    ),
                  ),
              ],
            );
          },
          loading: () => const CommonLoadingWidget(),
          error: (Object? e) => CommonErrorWidget(error: e!),
        );
      },
    );
  }
}
