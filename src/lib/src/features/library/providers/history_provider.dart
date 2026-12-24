import 'package:signals_flutter/signals_flutter.dart';
import 'package:yayma/src/app/session.dart';
import 'package:yayma/src/features/core/services/rust_bridge.dart';
import 'package:yayma/src/rust_models.dart';

/// Page size for the history list, matching the liked-tracks batching.
const int historyPageSize = 50;

/// Listening history as recorded by the server (the `/plays` reports), so it
/// covers plays from every device. Loaded 50 entries at a time; the endpoint
/// has no paging, so each page re-reads its id window and fetches only its own
/// track models.
final FlutterSignal<List<SimpleTrackDto>> historyTracksSignal =
    signal<List<SimpleTrackDto>>([]);
final FlutterSignal<bool> isHistoryLoadingSignal = signal<bool>(false);
final FlutterSignal<bool> historyHasMoreSignal = signal<bool>(true);

/// Bumped by [refreshHistory] so a page load superseded by a refresh (or
/// started under a previous account) can drop its result on completion.
int _historyEpoch = 0;

/// Reloads the history from the first page. Supersedes any in-flight page
/// load: the epoch bump makes that load drop its result instead of
/// appending it to the refreshed list.
Future<void> refreshHistory() async {
  _historyEpoch++;
  historyTracksSignal.value = const [];
  historyHasMoreSignal.value = true;
  await _loadHistoryPage();
}

/// Appends the next page; no-op while a page is in flight or at the end.
Future<void> loadMoreHistory() async {
  if (isHistoryLoadingSignal.value || !historyHasMoreSignal.value) return;
  await _loadHistoryPage();
}

Future<void> _loadHistoryPage() async {
  final epoch = _historyEpoch;
  final ctx = appContextSignal.value;
  isHistoryLoadingSignal.value = true;
  try {
    final offset = historyTracksSignal.value.length;
    final page = await runRustFetch<List<SimpleTrackDto>>(
      (ctx) => ctx.getHistory(
        offset: BigInt.from(offset),
        limit: BigInt.from(historyPageSize),
      ),
    );
    // Superseded by a refresh, or the account changed while awaiting:
    // drop the page without touching the list or hasMore.
    if (epoch != _historyEpoch || !identical(appContextSignal.value, ctx)) {
      return;
    }
    if (page == null) {
      // Stop paging on failure instead of retrying on every scroll tick;
      // pull-to-refresh starts over.
      historyHasMoreSignal.value = false;
      return;
    }
    historyTracksSignal.value = [...historyTracksSignal.value, ...page];
    if (page.length < historyPageSize) historyHasMoreSignal.value = false;
  } finally {
    // Only the current epoch owns the flag: a superseded load must not
    // clear it under the refresh that replaced it. Deliberately no
    // identical-ctx check here — after a bare logout/login (no refresh)
    // this load still owns the flag and must clear it, or loading sticks.
    if (epoch == _historyEpoch) isHistoryLoadingSignal.value = false;
  }
}
