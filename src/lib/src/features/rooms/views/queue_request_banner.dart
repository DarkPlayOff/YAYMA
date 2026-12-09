import 'dart:async';

import 'package:material_ui/material_ui.dart';
import 'package:signals_flutter/signals_flutter.dart';
import 'package:yayma/src/features/rooms/providers/room_provider.dart';
import 'package:yayma/src/rust/api/rooms.dart';

/// Pending room-queue edits, shown to the host at the top of the app so they
/// can be answered without opening the queue. Stays until answered: the server
/// keeps a request until `queueresolve`, and a missed one stalls its sender.
class RoomQueueRequestBanner extends StatelessWidget {
  const RoomQueueRequestBanner({super.key});

  @override
  Widget build(BuildContext context) {
    return SignalBuilder(
      builder: (context) {
        final requests = roomQueueRequestsSignal();
        // Only the host answers edits; a listener sees nothing here.
        if (requests.isEmpty || !roomCanControlSignal()) {
          return const SizedBox.shrink();
        }
        return Center(
          child: Padding(
            // Sitting in the layout now, not floating over a page: a little
            // vertical padding is what keeps it off the page header below.
            padding: const EdgeInsets.fromLTRB(16, 8, 16, 8),
            child: _Banner(request: requests.first, extra: requests.length - 1),
          ),
        );
      },
    );
  }
}

class _Banner extends StatelessWidget {
  const _Banner({required this.request, required this.extra});

  final RoomQueueRequestDto request;
  final int extra;

  String _describe(List<RoomQueueItemDto> items) {
    String titleOf(String id) =>
        items.where((item) => item.trackId == id).firstOrNull?.title ?? id;

    return switch (request.op) {
      RoomQueueOpDto_Add(field0: final item) => 'добавить «${item.title}»',
      RoomQueueOpDto_Remove(field0: final id) => 'убрать «${titleOf(id)}»',
      RoomQueueOpDto_Move(field0: final id, field1: final to) =>
        'переместить «${titleOf(id)}» на ${to + 1}',
    };
  }

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final cs = theme.colorScheme;
    final items = roomQueueSignal()?.items ?? const <RoomQueueItemDto>[];

    return ConstrainedBox(
      constraints: const BoxConstraints(maxWidth: 560),
      child: Material(
        color: Colors.transparent,
        child: Container(
          padding: const EdgeInsets.fromLTRB(14, 12, 10, 12),
          decoration: BoxDecoration(
            color: cs.surfaceContainerHigh,
            borderRadius: BorderRadius.circular(16),
            border: Border.all(color: cs.primary.withValues(alpha: 0.35)),
            boxShadow: const [
              BoxShadow(
                color: Colors.black38,
                blurRadius: 24,
                offset: Offset(0, 10),
              ),
            ],
          ),
          child: Row(
            children: [
              Container(
                width: 36,
                height: 36,
                decoration: BoxDecoration(
                  color: cs.primary.withValues(alpha: 0.16),
                  shape: BoxShape.circle,
                ),
                child: Icon(
                  Icons.queue_music_rounded,
                  size: 20,
                  color: cs.primary,
                ),
              ),
              const SizedBox(width: 12),
              Expanded(
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  mainAxisSize: MainAxisSize.min,
                  children: [
                    Row(
                      children: [
                        Flexible(
                          child: Text(
                            request.name,
                            maxLines: 1,
                            overflow: TextOverflow.ellipsis,
                            style: theme.textTheme.labelLarge?.copyWith(
                              color: cs.onSurface,
                              fontWeight: FontWeight.w700,
                            ),
                          ),
                        ),
                        if (extra > 0) ...[
                          const SizedBox(width: 8),
                          Container(
                            padding: const EdgeInsets.symmetric(
                              horizontal: 6,
                              vertical: 1,
                            ),
                            decoration: BoxDecoration(
                              color: cs.primary.withValues(alpha: 0.2),
                              borderRadius: BorderRadius.circular(6),
                            ),
                            child: Text(
                              '+$extra',
                              style: theme.textTheme.labelSmall?.copyWith(
                                color: cs.primary,
                                fontWeight: FontWeight.w700,
                              ),
                            ),
                          ),
                        ],
                      ],
                    ),
                    const SizedBox(height: 2),
                    Text(
                      'Просит ${_describe(items)}',
                      maxLines: 1,
                      overflow: TextOverflow.ellipsis,
                      style: theme.textTheme.bodySmall?.copyWith(
                        color: cs.onSurfaceVariant,
                      ),
                    ),
                  ],
                ),
              ),
              const SizedBox(width: 8),
              TextButton(
                onPressed: () =>
                    unawaited(resolveRoomQueueRequest(request.id, false)),
                child: const Text('Отклонить'),
              ),
              const SizedBox(width: 4),
              FilledButton(
                onPressed: () =>
                    unawaited(resolveRoomQueueRequest(request.id, true)),
                child: const Text('Применить'),
              ),
            ],
          ),
        ),
      ),
    );
  }
}
