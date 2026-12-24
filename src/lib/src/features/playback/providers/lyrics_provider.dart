import 'package:signals_flutter/signals_flutter.dart';
import 'package:yayma/src/app/session.dart';
import 'package:yayma/src/features/core/utils/lru_map.dart';
import 'package:yayma/src/rust_models.dart';

sealed class LyricItem {
  final Duration time;
  LyricItem(this.time);
}

class LyricWord {
  final String text;
  final Duration start;
  final Duration end;
  LyricWord({required this.text, required this.start, required this.end});
}

class LyricLine extends LyricItem {
  final String text;
  final Duration duration;
  final List<LyricWord>? words;
  LyricLine(super.time, this.text, this.duration, {this.words});
}

class LyricTimer extends LyricItem {
  final Duration duration;
  LyricTimer(super.time, this.duration);
}

/// A track's parsed lyrics plus the name of the source that provided them,
/// so the UI can show where the text came from.
class LyricsResult {
  final List<LyricItem> items;
  final String providerName;
  LyricsResult(this.items, this.providerName);
}

/// First index in [items] whose time is past [ms], or `items.length` if none.
/// `items` is time-sorted, so this binary-searches instead of scanning — it is
/// called on every progress tick (~8/sec while playing).
int upperBoundByTime(List<LyricItem> items, int ms) {
  var lo = 0;
  var hi = items.length;
  while (lo < hi) {
    final mid = (lo + hi) >> 1;
    if (items[mid].time.inMilliseconds > ms) {
      hi = mid;
    } else {
      lo = mid + 1;
    }
  }
  return lo;
}

const int _maxLyricsCacheSize = 20;

/// Bounded LRU of per-track lyrics fetches. Reads promote entries and
/// inserts past capacity evict the least-recently-used track (see [LruMap]).
final LruMap<String, FutureSignal<LyricsResult>> _lyricsCache = LruMap(
  maximumSize: _maxLyricsCacheSize,
);

/// How long a failed fetch stays cached before [lyricsSignal] retries it.
const Duration _lyricsRetryDelay = Duration(seconds: 20);

/// TTL decision for failed lyrics fetches, extracted from [lyricsSignal] so
/// it can be unit-tested with a fake clock. A failure is "fresh" for
/// [retryDelay] after [markFailed]; only then does [shouldRetry] turn true.
/// A track with no recorded failure never retries ([shouldRetry] is false)
/// and is never fresh ([isFreshFailure] is false).
class LyricsRetryCache {
  LyricsRetryCache({
    DateTime Function()? now,
    this.retryDelay = _lyricsRetryDelay,
  }) : now = now ?? DateTime.now;

  /// Clock used for every timestamp; injectable for tests.
  final DateTime Function() now;

  /// How long a recorded failure suppresses a retry.
  final Duration retryDelay;

  final Map<String, DateTime> _failedAt = {};

  /// Records a failure for [trackId] at the current clock time.
  void markFailed(String trackId) => _failedAt[trackId] = now();

  /// True while [trackId]'s failure is younger than [retryDelay].
  bool isFreshFailure(String trackId) {
    final failedAt = _failedAt[trackId];
    return failedAt != null && now().difference(failedAt) < retryDelay;
  }

  /// True once [trackId]'s failure is at least [retryDelay] old.
  bool shouldRetry(String trackId) {
    final failedAt = _failedAt[trackId];
    return failedAt != null && now().difference(failedAt) >= retryDelay;
  }

  /// Drops [trackId]'s recorded failure, if any.
  void forget(String trackId) => _failedAt.remove(trackId);

  /// Drops every recorded failure.
  void clear() => _failedAt.clear();
}

/// Last transport failure per track, so a failed fetch is retried on a later
/// read instead of being pinned as "no lyrics" for the whole session.
final LyricsRetryCache _lyricsRetryCache = LyricsRetryCache();

/// Drops every cached lyrics fetch so the next [lyricsSignal] read refetches
/// from Rust. Call this when the set of enabled lyrics providers changes —
/// otherwise a track's lyrics stay pinned to whatever source answered
/// before the toggle, even after a source is disabled.
/// Also call from logout to avoid leaking per-user data.
void clearLyricsCache() {
  _lyricsCache.clear();
  _lyricsRetryCache.clear();
}

FutureSignal<LyricsResult> lyricsSignal(String trackId) {
  final existing = _lyricsCache[trackId];
  if (existing != null && !_lyricsRetryCache.shouldRetry(trackId)) {
    return existing;
  }
  _lyricsRetryCache.forget(trackId);
  final created = futureSignal<LyricsResult>(() async {
    final ctx = appContextSignal.value;
    // No context yet: record a failure so this empty result is retried
    // after the TTL instead of being cached as a successful "no lyrics".
    if (ctx == null) {
      _lyricsRetryCache.markFailed(trackId);
      return LyricsResult([], '');
    }
    try {
      final result = await ctx.getLyrics(trackId: trackId);
      if (result == null) return LyricsResult([], '');
      return LyricsResult(_toLyricItems(result.timeline), result.providerName);
    } on Object {
      // A transient provider failure retries after the TTL instead of being
      // pinned as "no lyrics".
      _lyricsRetryCache.markFailed(trackId);
      return LyricsResult([], '');
    }
  });
  _lyricsCache[trackId] = created;
  return created;
}

/// Maps Rust's ready-built timeline (timing rules live there) onto the UI's
/// item classes. A `null` line is a pause.
List<LyricItem> _toLyricItems(List<LyricItemDto> timeline) {
  return timeline.map((item) {
    final time = Duration(milliseconds: item.timeMs);
    final duration = Duration(milliseconds: item.durationMs);
    final line = item.line;
    if (line == null) return LyricTimer(time, duration);
    return LyricLine(
      time,
      line.text,
      duration,
      words: line.words.isEmpty
          ? null
          : line.words
                .map(
                  (w) => LyricWord(
                    text: w.text,
                    start: Duration(milliseconds: w.startMs),
                    end: Duration(milliseconds: w.endMs),
                  ),
                )
                .toList(),
    );
  }).toList();
}
