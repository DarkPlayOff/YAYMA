import 'dart:async';

import 'package:signals_flutter/signals_flutter.dart';
import 'package:yayma/src/app/session.dart';
import 'package:yayma/src/features/core/providers/notification_provider.dart';
import 'package:yayma/src/features/core/services/app_error.dart';
import 'package:yayma/src/rust/api/models.dart';
import 'package:yayma/src/rust/api/rooms.dart';

/// Fallback address for builds that do not pass `--dart-define`. A release is
/// built with the same value, so rooms work out of the box; the settings
/// override below takes precedence when set.
const _defaultRoomServer =
    'wss://778jozuzng43-production-6u18g5y5.europe-west1.suga.run/ws';

/// Room server address, fixed at build time:
/// `--dart-define=YAYMA_ROOM_SERVER=wss://.../ws`.
const roomServerUrl = String.fromEnvironment(
  'YAYMA_ROOM_SERVER',
  defaultValue: _defaultRoomServer,
);

/// Runtime override from Settings. Empty means "use [roomServerUrl]", which is
/// what a release build bakes in.
final FlutterSignal<String> roomServerSignal = signal('');

/// The address actually used to join: the override when set, else the build
/// default.
String get activeRoomServer {
  final override = roomServerSignal.value.trim();
  return override.isNotEmpty ? override : roomServerUrl;
}

typedef RoomSession = ({String code, String role});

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
  () => roomSessionSignal.value?.role != 'listener',
);

StreamSubscription<RoomEvent>? _roomsSub;

/// Subscribes to the Rust room stream. Called once per session.
Future<void> initRooms() async {
  await _roomsSub?.cancel();
  _roomsSub = roomEventStream().listen(_onRoomEvent);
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
      field0: final code,
      field1: final role,
      field2: final members,
      field3: final state,
    ):
      // A join replaces the previous room entirely: `start_session` on the Rust
      // side stops it without emitting `Closed`, so anything left from the old
      // room (queue, requests, pings) must go now instead of showing until the
      // new host publishes.
      _resetRoom();
      roomSessionSignal.value = (code: code, role: role);
      roomMembersSignal.value = members;
      roomStateSignal.value = state;
    case RoomEvent_State(field0: final state):
      roomStateSignal.value = state;
    case RoomEvent_Members(field1: final members):
      // Drop pings of members that left.
      final ids = {for (final member in members) member.id};
      roomPingSignal.value = {
        for (final entry in roomPingSignal.value.entries)
          if (ids.contains(entry.key)) entry.key: entry.value,
      };
      roomMembersSignal.value = members;
    case RoomEvent_Latency(field0: final entries):
      roomPingSignal.value = {
        ...roomPingSignal.value,
        for (final entry in entries) entry.id: entry.pingMs,
      };
    case RoomEvent_Drift(field0: final drift):
      roomDriftSignal.value = drift;
    case RoomEvent_FollowPaused(field0: final paused):
      roomFollowPausedSignal.value = paused;
    case RoomEvent_Queue(field0: final queue):
      roomQueueSignal.value = queue;
    case RoomEvent_QueueRequest(field0: final request):
      // Replayed after a host reconnect, so the same id can arrive twice.
      roomQueueRequestsSignal.value = [
        for (final pending in roomQueueRequestsSignal.value)
          if (pending.id != request.id) pending,
        request,
      ];
    case RoomEvent_QueueResolved(field0: final accepted):
      // Nothing else shows the verdict: a listener whose edit was refused (or
      // could not be applied) would just see the queue stay as it was.
      if (!accepted) showAppWarning('Изменение очереди не применилось');
    case RoomEvent_Closed(field0: final reason):
      _resetRoom();
      if (reason.isNotEmpty) showAppWarning(reason);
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

/// Host-only: listeners' queue edits apply without approval.
Future<void> setRoomOpenEdit(bool open) async {
  final queue = roomQueueSignal.value;
  // Reflect the switch at once; the host republishes within a tick.
  if (queue != null) {
    roomQueueSignal.value = RoomQueueDto(
      items: queue.items,
      index: queue.index,
      start: queue.start,
      total: queue.total,
      openEdit: open,
    );
  }
  await roomSetOpenEdit(open: open);
}

Future<void> addTrackIdToRoomQueue(String trackId) async {
  final ctx = appContextSignal.value;
  if (ctx == null) return;
  if (!await roomQueueAddTrack(ctx: ctx, trackId: trackId)) {
    showAppWarning('Не удалось отправить запрос в комнату');
  }
}

Future<void> removeTrackFromRoomQueue(String trackId) async {
  final ok = await roomQueueRemove(trackId: trackId);
  if (!ok) showAppWarning('Не удалось отправить запрос в комнату');
}

Future<void> moveTrackInRoomQueue(String trackId, int to) async {
  final ok = await roomQueueMove(trackId: trackId, to: to);
  if (!ok) showAppWarning('Не удалось отправить запрос в комнату');
}

Future<void> resolveRoomQueueRequest(BigInt id, bool accept) async {
  // Drop it locally first so the card disappears on tap.
  roomQueueRequestsSignal.value = [
    for (final request in roomQueueRequestsSignal.value)
      if (request.id != id) request,
  ];
  await roomResolveQueue(id: id, accept: accept);
}

/// Joins (empty [code] creates) a room and returns the share code.
/// Returns null when the join failed; the failure is shown already.
Future<String?> joinRoom({String code = ''}) async {
  final ctx = appContextSignal.value;
  if (ctx == null) return null;
  final server = activeRoomServer;
  if (server.isEmpty) {
    showAppError('Сервер комнат не настроен в этой сборке');
    return null;
  }
  final account = accountSignal.value;
  final name =
      account?.displayName ?? account?.fullName ?? account?.login ?? 'Гость';
  try {
    return await roomJoin(
      ctx: ctx,
      serverUrl: server,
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
