import 'package:flutter_test/flutter_test.dart';
import 'package:yayma/src/features/core/providers/navigation_provider.dart';

const home = NavState(AppSection.home);
const album = NavState(AppSection.album, 'a1');
const artist = NavState(AppSection.artist, 'u1');

void main() {
  test('pushOrPopTo pushes a new state', () {
    expect(pushOrPopTo([home], album), [home, album]);
  });

  test('pushOrPopTo dedupes the top state', () {
    expect(pushOrPopTo([home, album], album), [home, album]);
  });

  test('pushOrPopTo pops back to an existing mid-stack state', () {
    expect(pushOrPopTo([home, album, artist], album), [home, album]);
  });

  test('popStackTop drops the top state', () {
    expect(popStackTop([home, album]), [home]);
  });

  test('popStackTop at the root is a no-op', () {
    expect(popStackTop([home]), [home]);
  });
}
