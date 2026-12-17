import 'package:flutter_test/flutter_test.dart';
import 'package:yayma/src/features/shell/views/layout/background.dart';

void main() {
  test('blurred cover decode size caps the long edge and keeps aspect', () {
    final square = blurredCoverDecodeSize(1000, 1000);
    expect(square.width, 96);
    expect(square.height, 96);

    final wide = blurredCoverDecodeSize(1000, 500);
    expect(wide.width, 96);
    expect(wide.height, 48);

    final tall = blurredCoverDecodeSize(400, 2000);
    expect(tall.width, 19);
    expect(tall.height, 96);

    final tiny = blurredCoverDecodeSize(30, 20);
    expect(tiny.width, 30);
    expect(tiny.height, 20);
  });
}
