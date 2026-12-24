import 'dart:async';

import 'package:signals_flutter/signals_flutter.dart';
import 'package:yayma/src/app/session.dart';
import 'package:yayma/src/features/core/providers/notification_provider.dart';
import 'package:yayma/src/features/core/services/app_error.dart';
import 'package:yayma/src/features/core/services/app_logger.dart';
import 'package:yayma/src/features/core/services/optimistic.dart';
import 'package:yayma/src/rust/api/rooms.dart';
import 'package:yayma/src/rust_models.dart';

/// Runtime override from Settings. Empty means "use the Rust-side default",
/// which is baked into the app and can be overridden at build time with
/// `--dart-define=YAYMA_ROOM_SERVER=wss://.../ws`.
final FlutterSignal<String> roomServerSignal = signal('');

/// Effective default server address reported by Rust at startup.
final FlutterSignal<String> roomServerDefaultSignal = signal('');

typedef RoomSession = ({String code, RoomRole role});

final FlutterSignal<RoomSession?> roomSessionSignal = signal<RoomSession?>(
  null,
);
final FlutterSignal<List<RoomMemberDto>> roomMembersSignal = signal(const []);
final FlutterSignal<RoomSnapshotDto?> roomStateSignal = signal(null);

/// Round trip to the room server by member id, in ms. Sent as a tiny delta
/// frame, so it lives apart from the member list.
final FlutterSignal<Map<String, int>> roomPingSignal = signal(const {});

/// Signed local drift against the room, in ms. Positive = behind.
final FlutterSignal<int> roomDriftSignal = signal(0);

/// The system paused this listener (call, unplugged headphones). Room
/// following is suspended; the play button rejoins the room.
final FlutterSignal<bool> roomFollowPausedSignal = signal(false);

/// The room's shared queue, as the host last published it.
final FlutterSignal<RoomQueueDto?> roomQueueSignal = signal(null);

/// Edits waiting for the host's decision, newest last.
final FlutterSignal<List<RoomQueueRequestDto>> roomQueueRequestsSignal = signal(
  const [],
);

/// Verdict on this device's last queue edit is shown as a notification, not a
/// signal: nothing else needs the value.
final FlutterComputed<bool> roomActiveSignal = computed(
  () => roomSessionSignal.value != null,
);
final FlutterComputed<bool> roomCanControlSignal = computed(
  () => roomSessionSignal.value?.role != RoomRole.listener,
);

StreamSubscription<RoomEvent>? _roomsSub;

/// Subscribes to the Rust room stream. Called once per session.
Future<void> initRooms() async {
  await _roomsSub?.cancel();
  _roomsSub = roomEventStream().listen(
    _onRoomEvent,
    onError: (Object e, StackTrace st) {
      appLog(AppLogLevel.error, 'room stream error: $e');
      _resetRoom();
    },
  );
}

/// Leaves the room and drops its UI state. Used on logout too.
Future<void> disposeRooms() async {
  try {
    await roomLeave();
  } on Object {
    // Teardown must finish even if the bridge is already gone.
  }
  await _roomsSub?.cancel();
  _roomsSub = null;
  _resetRoom();
}

void _onRoomEvent(RoomEvent event) {
  switch (event) {
    case RoomEvent_Joined(
      :final code,
      :final role,
      :final members,
      :final state,
    ):
      // A join replaces the previous room entirely: `start_session` on the Rust
      // side stops it without emitting `Closed`, so anything left from the old
      // room (queue, requests, pings) must go now instead of showing until the
      // new host publishes.
      _resetRoom();
      roomSessionSignal.value = (code: code, role: role);
      roomMembersSignal.value = members;
      roomStateSignal.value = state;
    case RoomEvent_State(:final state):
      roomStateSignal.value = state;
    case RoomEvent_Members(:final members):
      // Drop pings of members that left.
      final ids = {for (final member in members) member.id};
      roomPingSignal.value = {
        for (final entry in roomPingSignal.value.entries)
          if (ids.contains(entry.key)) entry.key: entry.value,
      };
      roomMembersSignal.value = members;
    case RoomEvent_Latency(:final entries):
      roomPingSignal.value = {
        ...roomPingSignal.value,
        for (final entry in entries) entry.id: entry.pingMs,
      };
    case RoomEvent_Drift(:final driftMs):
      roomDriftSignal.value = driftMs;
    case RoomEvent_FollowPaused(:final paused):
      roomFollowPausedSignal.value = paused;
    case RoomEvent_Queue(:final queue):
      roomQueueSignal.value = queue;
    case RoomEvent_QueueRequest(:final request):
      roomQueueRequestsSignal.value = upsertRoomQueueRequest(
        roomQueueRequestsSignal.value,
        request,
      );
    case RoomEvent_QueueResolved(:final accepted):
      // Nothing else shows the verdict: a listener whose edit was refused (or
      // could not be applied) would just see the queue stay as it was.
      if (!accepted) showAppWarning('Изменение очереди не применилось');
    case RoomEvent_Closed(:final reason):
      _resetRoom();
      if (reason.isNotEmpty) showAppWarning(_truncateReason(reason));
  }
}

void _resetRoom() {
  roomSessionSignal.value = null;
  roomMembersSignal.value = const [];
  roomStateSignal.value = null;
  roomPingSignal.value = const {};
  roomDriftSignal.value = 0;
  roomFollowPausedSignal.value = false;
  roomQueueSignal.value = null;
  roomQueueRequestsSignal.value = const [];
}

/// Inserts [request] into [pending], replacing any entry with the same id
/// (replays after a host reconnect can deliver the same id twice).
List<RoomQueueRequestDto> upsertRoomQueueRequest(
  List<RoomQueueRequestDto> pending,
  RoomQueueRequestDto request,
) => [
  for (final p in pending)
    if (p.id != request.id) p,
  request,
];

String _truncateReason(String reason) =>
    reason.length <= 200 ? reason : '${reason.substring(0, 200)}…';

/// Host-only: listeners' queue edits apply without approval.
Future<void> setRoomOpenEdit(bool open) async {
  final queue = roomQueueSignal.value;
  if (queue == null) {
    try {
      await roomSetOpenEdit(open: open);
    } on Object catch (e) {
      showAppError(_roomError(e));
    }
    return;
  }
  // Reflect the switch at once; the host republishes within a tick. Restored
  // if the call fails, so the switch never shows a state Rust rejected.
  try {
    await optimisticSignal(
      roomQueueSignal,
      RoomQueueDto(
        items: queue.items,
        index: queue.index,
        start: queue.start,
        total: queue.total,
        openEdit: open,
      ),
      () async {
        await roomSetOpenEdit(open: open);
        return true;
      },
    );
  } on Object catch (e) {
    showAppError(_roomError(e));
  }
}

Future<void> addTrackIdToRoomQueue(String trackId) async {
  final ctx = appContextSignal.value;
  if (ctx == null) return;
  try {
    await ctx.roomQueueAddTrack(trackId: trackId);
  } on Object {
    showAppWarning('Не удалось отправить запрос в комнату');
  }
}

Future<void> removeTrackFromRoomQueue(String trackId) async {
  final ctx = appContextSignal.value;
  if (ctx == null) return;
  try {
    await ctx.roomQueueRemove(trackId: trackId);
  } on Object {
    showAppWarning('Не удалось отправить запрос в комнату');
  }
}

Future<void> moveTrackInRoomQueue(String trackId, int to) async {
  final ctx = appContextSignal.value;
  if (ctx == null) return;
  try {
    await ctx.roomQueueMove(trackId: trackId, to: to);
  } on Object {
    showAppWarning('Не удалось отправить запрос в комнату');
  }
}

Future<void> resolveRoomQueueRequest(BigInt id, bool accept) async {
  final ctx = appContextSignal.value;
  if (ctx == null) return;
  // Drop it locally first so the card disappears on tap; restored on failure.
  try {
    await optimisticSignal(
      roomQueueRequestsSignal,
      [
        for (final request in roomQueueRequestsSignal.value)
          if (request.id != id) request,
      ],
      () async {
        await ctx.roomResolveQueue(id: id, accept: accept);
        return true;
      },
    );
  } on Object catch (e) {
    showAppError(_roomError(e));
  }
}

/// Joins (empty [code] creates) a room and returns the share code.
/// Returns null when the join failed; the failure is shown already.
Future<String?> joinRoom({String code = ''}) async {
  final ctx = appContextSignal.value;
  if (ctx == null) return null;
  final account = accountSignal.value;
  final name =
      account?.displayName ?? account?.fullName ?? account?.login ?? 'Гость';
  try {
    return await ctx.roomJoin(
      code: code.trim(),
      name: name,
      avatarUrl: account?.avatarUrl,
    );
  } on Object catch (e) {
    showAppError(_roomError(e));
    return null;
  }
}

Future<void> leaveRoom() async {
  try {
    await roomLeave();
  } on Object catch (e) {
    showAppError(_roomError(e));
  }
  _resetRoom();
}

/// `AppError::Unknown` carries the exact room message (bad URL, server
/// unreachable, room not found); other variants keep the app-wide wording.
String _roomError(Object error) {
  if (error is AppError_Unknown) return error.field0;
  return humanizeError(error);
}
