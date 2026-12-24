import 'package:flutter_test/flutter_test.dart';
import 'package:yayma/src/features/rooms/providers/room_provider.dart';
import 'package:yayma/src/rust_models.dart';

RoomQueueRequestDto _request(int id, [String name = 'n']) =>
    RoomQueueRequestDto(
      id: BigInt.from(id),
      fromId: BigInt.one,
      name: name,
      op: RoomQueueOpDto.add(
        item: RoomQueueItemDto(
          trackId: 't$id',
          title: 't',
          artists: '',
          durationMs: 1000,
        ),
      ),
    );

void main() {
  test('appends a new request without mutating the pending list', () {
    final pending = [_request(1), _request(2)];
    final result = upsertRoomQueueRequest(pending, _request(3));
    expect(result.map((r) => r.id), [
      BigInt.from(1),
      BigInt.from(2),
      BigInt.from(3),
    ]);
    expect(pending, hasLength(2));
  });

  test('replay of the same id replaces it instead of duplicating', () {
    final replay = _request(1, 'replayed');
    final result = upsertRoomQueueRequest([_request(1), _request(2)], replay);
    expect(result, [_request(2), replay]);
  });
}
