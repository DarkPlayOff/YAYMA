import 'package:flutter_test/flutter_test.dart';
import 'package:yayma/src/features/playback/providers/lyrics_provider.dart';

void main() {
  group('LyricsRetryCache', () {
    var now = DateTime(2026);
    late LyricsRetryCache cache;

    setUp(() {
      now = DateTime(2026);
      cache = LyricsRetryCache(now: () => now);
    });

    void advance(Duration duration) => now = now.add(duration);

    test('unknown track is neither fresh nor retryable', () {
      expect(cache.isFreshFailure('nope'), isFalse);
      expect(cache.shouldRetry('nope'), isFalse);
    });

    test('fresh until exactly the default 20s delay', () {
      expect(cache.retryDelay, const Duration(seconds: 20));

      cache.markFailed('t1');
      expect(cache.isFreshFailure('t1'), isTrue);
      expect(cache.shouldRetry('t1'), isFalse);

      advance(const Duration(seconds: 19, milliseconds: 999));
      expect(cache.isFreshFailure('t1'), isTrue);
      expect(cache.shouldRetry('t1'), isFalse);

      advance(const Duration(milliseconds: 1));
      expect(cache.isFreshFailure('t1'), isFalse);
      expect(cache.shouldRetry('t1'), isTrue);

      advance(const Duration(days: 1));
      expect(cache.isFreshFailure('t1'), isFalse);
      expect(cache.shouldRetry('t1'), isTrue);
    });

    test('honours a custom retry delay', () {
      final custom = LyricsRetryCache(
        now: () => now,
        retryDelay: const Duration(seconds: 5),
      )..markFailed('t1');

      advance(const Duration(seconds: 4, milliseconds: 999));
      expect(custom.isFreshFailure('t1'), isTrue);
      expect(custom.shouldRetry('t1'), isFalse);

      advance(const Duration(milliseconds: 1));
      expect(custom.isFreshFailure('t1'), isFalse);
      expect(custom.shouldRetry('t1'), isTrue);
    });

    test('marking again restarts the fresh window', () {
      cache.markFailed('t1');
      advance(const Duration(seconds: 15));
      cache.markFailed('t1');

      // 25s after the first failure, but only 10s after the second.
      advance(const Duration(seconds: 10));
      expect(cache.isFreshFailure('t1'), isTrue);
      expect(cache.shouldRetry('t1'), isFalse);

      advance(const Duration(seconds: 10));
      expect(cache.isFreshFailure('t1'), isFalse);
      expect(cache.shouldRetry('t1'), isTrue);
    });

    test('failures are tracked per track', () {
      cache.markFailed('t1');
      advance(const Duration(seconds: 100));

      expect(cache.shouldRetry('t1'), isTrue);
      expect(cache.isFreshFailure('t2'), isFalse);
      expect(cache.shouldRetry('t2'), isFalse);
    });

    test('forget drops one failure and tolerates unknown ids', () {
      cache
        ..markFailed('t1')
        ..forget('t1');
      expect(cache.isFreshFailure('t1'), isFalse);
      expect(cache.shouldRetry('t1'), isFalse);

      expect(() => cache.forget('nope'), returnsNormally);
      expect(cache.isFreshFailure('nope'), isFalse);
      expect(cache.shouldRetry('nope'), isFalse);
    });

    test('clear drops every failure', () {
      cache
        ..markFailed('t1')
        ..markFailed('t2')
        ..clear();

      for (final id in ['t1', 't2']) {
        expect(cache.isFreshFailure(id), isFalse, reason: id);
        expect(cache.shouldRetry(id), isFalse, reason: id);
      }
    });
  });
}
