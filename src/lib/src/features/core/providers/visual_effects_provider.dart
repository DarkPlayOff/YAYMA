import 'package:signals_flutter/signals_flutter.dart';
import 'package:yayma/src/rust_models.dart';

// `VibeStyle` comes from the generated bridge model so Rust and Dart share
// the exact enum; re-exported for UI files that imported it from here.
export 'package:yayma/src/rust_models.dart' show VibeStyle;

const double minVibeRenderScale = 0.25;
const double maxVibeRenderScale = 0.75;
const double minVibeWaveScale = 0.5;
const double maxVibeWaveScale = 2;

final FlutterSignal<bool> vibeVisibleSignal = signal(true);
final FlutterSignal<double> vibeRenderScaleSignal = signal(0.50);
final FlutterSignal<VibeStyle> vibeStyleSignal = signal(VibeStyle.aurora);
final FlutterSignal<double> vibeWaveScaleSignal = signal(1);

/// Sets [vibeRenderScaleSignal], clamped to
/// [minVibeRenderScale]..[maxVibeRenderScale] so direct assignments and
/// persisted settings cannot push the shader scale out of range.
void setVibeRenderScale(double value) {
  vibeRenderScaleSignal.value = value.clamp(
    minVibeRenderScale,
    maxVibeRenderScale,
  );
}

/// Sets [vibeWaveScaleSignal], clamped like [setVibeRenderScale].
void setVibeWaveScale(double value) {
  vibeWaveScaleSignal.value = value.clamp(minVibeWaveScale, maxVibeWaveScale);
}

extension VibeStyleLabel on VibeStyle {
  String get label => switch (this) {
    VibeStyle.aurora => 'Сияние',
    VibeStyle.wave => 'Волна',
    VibeStyle.snow => 'Снег',
  };
}
