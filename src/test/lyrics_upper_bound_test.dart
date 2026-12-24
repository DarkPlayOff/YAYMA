import 'package:flutter_test/flutter_test.dart';
import 'package:yayma/src/features/playback/providers/lyrics_provider.dart';

List<LyricItem> _items() => [
  LyricLine(Duration.zero, 'a', const Duration(seconds: 1)),
  LyricLine(
    const Duration(milliseconds: 1000),
    'b',
    const Duration(seconds: 1),
  ),
  LyricTimer(const Duration(milliseconds: 2500), const Duration(seconds: 1)),
  LyricLine(
    const Duration(milliseconds: 2500),
    'd',
    const Duration(seconds: 1),
  ),
  LyricLine(
    const Duration(milliseconds: 5000),
    'e',
    const Duration(seconds: 1),
  ),
];

void main() {
  test('empty list', () {
    expect(upperBoundByTime(const [], 0), 0);
    expect(upperBoundByTime(const [], 1234), 0);
  });

  test('first index strictly past ms', () {
    final items = _items();
    expect(upperBoundByTime(items, -1), 0);
    expect(upperBoundByTime(items, 0), 1);
    expect(upperBoundByTime(items, 999), 1);
    expect(upperBoundByTime(items, 1000), 2);
    expect(upperBoundByTime(items, 2499), 2);
    // Both items at 2500 are skipped: the bound is strictly greater.
    expect(upperBoundByTime(items, 2500), 4);
    expect(upperBoundByTime(items, 4999), 4);
    expect(upperBoundByTime(items, 5000), 5);
    expect(upperBoundByTime(items, 60000), 5);
  });
}
