import 'package:flutter_test/flutter_test.dart';
import 'package:yayma/src/features/playback/views/queue_panel.dart';
import 'package:yayma/src/rust/api/rooms.dart';

RoomQueueItemDto _item(String id) =>
    RoomQueueItemDto(trackId: id, title: id, artists: '', durationMs: 1000);

void main() {
  // The host published rows 95..115 of a 300-track queue, with the current
  // row at window offset 5.
  final queue = RoomQueueDto(
    items: [for (var i = 0; i < 21; i++) _item('${95 + i}')],
    index: 5,
    start: 95,
    total: 300,
    openEdit: false,
  );

  test('a listener window starts right after the current track', () {
    // The current row is drawn above the list, so it must not repeat in it.
    final upcoming = roomUpcoming(queue);
    expect(upcoming.first.trackId, '101');
    expect(upcoming, hasLength(15));

    // First visible row, the second one, and the "ещё N" footer count. An
    // offset that forgets `start` lands a move 95 rows too early.
    expect(roomFirstUpcoming(queue), 101);
    expect(roomFirstUpcoming(queue) + 1, 102);
    expect(queue.total - roomFirstUpcoming(queue) - upcoming.length, 184);
  });
}
