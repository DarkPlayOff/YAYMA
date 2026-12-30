import 'package:flutter_test/flutter_test.dart';
import 'package:yayma/src/features/core/providers/visual_effects_provider.dart';
import 'package:yayma/src/features/search/providers/search_provider.dart';

void main() {
  test('setVibeRenderScale clamps to min/max vibe render scale', () {
    setVibeRenderScale(0.01);
    expect(vibeRenderScaleSignal.value, minVibeRenderScale);
    setVibeRenderScale(0.99);
    expect(vibeRenderScaleSignal.value, maxVibeRenderScale);
    setVibeRenderScale(0.5);
    expect(vibeRenderScaleSignal.value, 0.5);
  });

  test('setVibeWaveScale clamps to min/max vibe wave scale', () {
    setVibeWaveScale(0.1);
    expect(vibeWaveScaleSignal.value, minVibeWaveScale);
    setVibeWaveScale(3);
    expect(vibeWaveScaleSignal.value, maxVibeWaveScale);
    setVibeWaveScale(1);
    expect(vibeWaveScaleSignal.value, 1);
  });

  test('searchDebounceDelay is 300ms', () {
    expect(searchDebounceDelay, const Duration(milliseconds: 300));
  });
}
