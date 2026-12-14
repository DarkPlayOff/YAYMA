import 'package:signals_flutter/signals_flutter.dart';
import 'package:yayma/src/features/core/services/rust_bridge.dart';
import 'package:yayma/src/rust/api/content.dart';

/// Download state shared by playback events, track tiles and the library tab.
final FlutterSignal<Set<String>> downloadedTracksSignal = signal<Set<String>>(
  {},
);
final FlutterSignal<Set<String>> downloadingTracksSignal = signal<Set<String>>(
  {},
);

Future<void> refreshDownloadedTracks() async {
  final ids = await runRustFetch((ctx) => getDownloadedTrackIds(ctx: ctx));
  if (ids != null) {
    downloadedTracksSignal.value = ids.toSet();
  }
}
