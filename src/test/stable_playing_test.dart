import 'package:flutter_test/flutter_test.dart';
import 'package:yayma/src/features/playback/providers/playback_provider.dart';

void main() {
  group('stableValueAfter', () {
    test('a true sample always shows immediately', () {
      expect(
        stableValueAfter(current: false, sample: true, held: Duration.zero),
        isTrue,
      );
      expect(
        stableValueAfter(current: true, sample: true, held: Duration.zero),
        isTrue,
      );
      expect(
        stableValueAfter(
          current: false,
          sample: true,
          held: const Duration(days: 1),
          flush: true,
        ),
        isTrue,
      );
      expect(
        stableValueAfter(
          current: true,
          sample: true,
          held: stablePlayingDelay,
          flush: true,
        ),
        isTrue,
      );
    });

    test('false stays false when nothing is currently shown', () {
      expect(
        stableValueAfter(current: false, sample: false, held: Duration.zero),
        isFalse,
      );
      expect(
        stableValueAfter(
          current: false,
          sample: false,
          held: const Duration(days: 1),
        ),
        isFalse,
      );
      expect(
        stableValueAfter(
          current: false,
          sample: false,
          held: Duration.zero,
          flush: true,
        ),
        isFalse,
      );
    });

    test('flush drops a shown true immediately, however fresh the sample', () {
      expect(
        stableValueAfter(
          current: true,
          sample: false,
          held: Duration.zero,
          flush: true,
        ),
        isFalse,
      );
      expect(
        stableValueAfter(
          current: true,
          sample: false,
          held: const Duration(milliseconds: 1),
          flush: true,
        ),
        isFalse,
      );
    });

    test('without flush, a false sample is held for the default delay', () {
      // Default delay is stablePlayingDelay (1s).
      expect(
        stableValueAfter(current: true, sample: false, held: Duration.zero),
        isTrue,
      );
      expect(
        stableValueAfter(
          current: true,
          sample: false,
          held: stablePlayingDelay - const Duration(milliseconds: 1),
        ),
        isTrue,
      );
      expect(
        stableValueAfter(
          current: true,
          sample: false,
          held: stablePlayingDelay,
        ),
        isFalse,
      );
      expect(
        stableValueAfter(
          current: true,
          sample: false,
          held: stablePlayingDelay + const Duration(seconds: 1),
        ),
        isFalse,
      );
    });

    test('honours a custom delay, including the exact boundary', () {
      const delay = Duration(seconds: 5);
      expect(
        stableValueAfter(
          current: true,
          sample: false,
          held: const Duration(seconds: 4),
          delay: delay,
        ),
        isTrue,
      );
      expect(
        stableValueAfter(
          current: true,
          sample: false,
          held: delay,
          delay: delay,
        ),
        isFalse,
      );
      expect(
        stableValueAfter(
          current: true,
          sample: false,
          held: Duration.zero,
          delay: Duration.zero,
        ),
        isFalse,
      );
    });
  });
}
