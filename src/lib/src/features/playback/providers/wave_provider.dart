import 'package:signals_flutter/signals_flutter.dart';
import 'package:yayma/src/features/core/providers/navigation_provider.dart';
import 'package:yayma/src/features/core/services/rust_bridge.dart';
import 'package:yayma/src/rust_models.dart';

final FutureSignal<List<StationCategoryDto>> waveStationsSignal =
    futureSignal<List<StationCategoryDto>>(
      () async =>
          (await runRustFetch<List<StationCategoryDto>>(
            (ctx) => ctx.fetchWaveStations(),
          )) ??
          [],
    );

class WaveController {
  static Future<void> playStation(String seed) async {
    if (await runRustAction((ctx) => ctx.startWaveStation(seed: seed))) {
      setSection(AppSection.home);
    }
  }

  /// Toggle is fully owned by Rust (`toggle_wave_station`): the UI only
  /// passes the opaque station seed back.
  static Future<void> toggleStation(String seed) async {
    await runRustAction((ctx) => ctx.toggleWaveStation(seed: seed));
  }

  /// "My wave": keeps current seeds, falling back to the built-in default
  /// when empty. Fully owned by Rust ([startMyWave]).
  static Future<void> startMyWave() async {
    if (await runRustAction((ctx) => ctx.startMyWave())) {
      setSection(AppSection.home);
    }
  }

  /// Reset to the default wave with a single Rust call.
  /// No manual seed manipulation in Dart.
  static Future<void> resetStations() async {
    await runRustAction((ctx) => ctx.resetWave());
  }

  static Future<void> refresh() async {
    await waveStationsSignal.refresh();
  }
}
