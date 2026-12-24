import 'package:signals_flutter/signals_flutter.dart';
import 'package:yayma/src/app/session.dart';
import 'package:yayma/src/features/core/services/rust_bridge.dart';

/// Download state shared by playback events, track tiles and the library tab.
final FlutterSignal<Set<String>> downloadedTracksSignal = signal<Set<String>>(
  {},
);
final FlutterSignal<Set<String>> downloadingTracksSignal = signal<Set<String>>(
  {},
);

Future<void> refreshDownloadedTracks() async {
  final ctx = appContextSignal.value;
  if (ctx == null) return;
  final ids = await runRustFetch<List<String>>(
    (ctx) => ctx.getDownloadedTrackIds(),
  );
  // A logout/login landed while awaiting: don't overwrite the new
  // account's downloaded set with this session's ids.
  if (!identical(appContextSignal.value, ctx)) return;
  if (ids != null) {
    downloadedTracksSignal.value = ids.toSet();
  }
}
