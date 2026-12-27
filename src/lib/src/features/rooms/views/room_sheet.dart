import 'dart:async';

import 'package:flutter/services.dart';
import 'package:m3e_core/m3e_core.dart';
import 'package:material_ui/material_ui.dart';
import 'package:signals_flutter/signals_flutter.dart';
import 'package:yayma/src/app/app_platform.dart';
import 'package:yayma/src/features/core/providers/notification_provider.dart';
import 'package:yayma/src/features/core/utils/track_ids.dart';
import 'package:yayma/src/features/core/views/widgets/app_cover.dart';
import 'package:yayma/src/features/core/views/widgets/rust_cached_image.dart';
import 'package:yayma/src/features/core/views/widgets/ui_components.dart';
import 'package:yayma/src/features/rooms/providers/room_provider.dart';
import 'package:yayma/src/rust_models.dart';

/// Room entry point: create/join when idle, live room card when joined.
/// Follows the app-wide overlay split (see AudioSettingsDialog): a drag sheet on
/// Android, a dialog panel on desktop.
Future<void> showRoomSheet(BuildContext context) {
  if (AppPlatform.isMobile) {
    return showAppBottomSheet(
      context: context,
      showDragHandle: true,
      builder: (_) => const _RoomSheet(bottomSheet: true),
    );
  }
  return showDialog<void>(context: context, builder: (_) => const _RoomSheet());
}

/// Cover of the playing row, taken from the shared window: the queue carries
/// the host's art, so this works even when the track is not in this device's
/// own account. Empty when the window has not arrived yet.
String? _coverOf(RoomQueueDto? queue, String trackId) {
  // A stopped room has an empty id, which would match any empty row.
  if (queue == null || trackId.isEmpty) return null;
  final base = baseTrackId(trackId);
  for (final item in queue.items) {
    if (baseTrackId(item.trackId) == base) {
      return item.coverUrl;
    }
  }
  return null;
}

class _RoomSheet extends StatelessWidget {
  final bool bottomSheet;

  const _RoomSheet({this.bottomSheet = false});

  @override
  Widget build(BuildContext context) {
    return SignalBuilder(
      builder: (context) {
        final session = roomSessionSignal();
        final content = SafeArea(
          // The bottom sheet does not move for the keyboard, so shrink the
          // scroll viewport by the keyboard height ourselves: the code
          // field then stays visible (and scrollable into view) above it.
          child: Padding(
            padding: EdgeInsets.only(
              bottom: MediaQuery.viewInsetsOf(context).bottom,
            ),
            child: SingleChildScrollView(
              padding: const EdgeInsets.fromLTRB(24, 0, 24, 24),
              child: session == null
                  ? const _JoinForm()
                  : _RoomInfo(session: session),
            ),
          ),
        );

        if (bottomSheet) return content;

        return AppDialog(
          // The sheet's drag handle gives the top inset; the dialog needs its
          // own, the rest is already in the content padding.
          contentPadding: const EdgeInsets.only(top: 20),
          content: ConstrainedBox(
            constraints: const BoxConstraints(maxWidth: 420),
            child: content,
          ),
          actions: [
            M3ETextButton(
              onPressed: () => Navigator.pop(context),
              child: const Text('Закрыть'),
            ),
          ],
        );
      },
    );
  }
}

class _JoinForm extends StatefulWidget {
  const _JoinForm();

  @override
  State<_JoinForm> createState() => _JoinFormState();
}

/// Keeps the field in the shape the server understands: upper case, no
/// separators, and the confusable letters folded (`O`→`0`, `I`/`L`→`1`). `U`
/// is dropped because Crockford leaves it out, and a stray one would shorten
/// the code and make the join fail.
class _CodeFormatter extends TextInputFormatter {
  static final _forbidden = RegExp('[^0-9A-Z]');

  @override
  TextEditingValue formatEditUpdate(
    TextEditingValue oldValue,
    TextEditingValue newValue,
  ) {
    final text = newValue.text
        .toUpperCase()
        .replaceAll('O', '0')
        .replaceAll(RegExp('[IL]'), '1')
        .replaceAll('U', '')
        .replaceAll(_forbidden, '');
    if (text == newValue.text) return newValue;
    return TextEditingValue(
      text: text,
      selection: TextSelection.collapsed(offset: text.length),
    );
  }
}

class _JoinFormState extends State<_JoinForm> {
  final _code = TextEditingController();
  bool _busy = false;

  @override
  void dispose() {
    _code.dispose();
    super.dispose();
  }

  Future<void> _submit() async {
    if (_busy) return;
    setState(() => _busy = true);
    await joinRoom(code: _code.text);
    if (mounted) setState(() => _busy = false);
  }

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final cs = theme.colorScheme;

    return Column(
      mainAxisSize: MainAxisSize.min,
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        Text('Совместное прослушивание', style: theme.textTheme.titleLarge),
        const SizedBox(height: 8),
        Text(
          'Каждый играет со своего аккаунта. Ведущий управляет треком и '
          'позицией, остальные слушают синхронно.',
          style: theme.textTheme.bodyMedium?.copyWith(
            color: cs.onSurfaceVariant,
          ),
        ),
        const SizedBox(height: 20),
        TextField(
          controller: _code,
          // Codes are base32: letters and digits, read out loud without
          // ambiguity, so no number-only keypad. `text` rather than
          // `visiblePassword` because only the former lets the keyboard start
          // in caps from `textCapitalization`; suggestions are off explicitly.
          keyboardType: TextInputType.text,
          textCapitalization: TextCapitalization.characters,
          enableSuggestions: false,
          autocorrect: false,
          maxLength: 8,
          inputFormatters: [_CodeFormatter()],
          decoration: InputDecoration(
            labelText: 'Код комнаты',
            hintText: 'Пусто — создать новую',
            counterText: '',
            filled: true,
            fillColor: cs.onSurface.withValues(alpha: 0.05),
            border: OutlineInputBorder(
              borderRadius: BorderRadius.circular(12),
              borderSide: BorderSide.none,
            ),
          ),
        ),
        const SizedBox(height: 16),
        ValueListenableBuilder<TextEditingValue>(
          valueListenable: _code,
          builder: (context, value, _) {
            final creating = value.text.trim().isEmpty;
            return SizedBox(
              width: double.infinity,
              child: FilledButton(
                onPressed: _busy ? null : _submit,
                child: _busy
                    ? const SizedBox(
                        width: 18,
                        height: 18,
                        child: CircularProgressIndicator(strokeWidth: 2),
                      )
                    : Text(creating ? 'Создать комнату' : 'Войти'),
              ),
            );
          },
        ),
      ],
    );
  }
}

class _RoomInfo extends StatelessWidget {
  const _RoomInfo({required this.session});

  final RoomSession session;

  Future<void> _copyCode(BuildContext context) async {
    await Clipboard.setData(ClipboardData(text: session.code));
    if (context.mounted) showAppSuccess('Код скопирован');
  }

  Future<void> _leave(BuildContext context) async {
    await leaveRoom();
    if (context.mounted) Navigator.of(context).pop();
  }

  @override
  Widget build(BuildContext context) {
    // Own builder: the parent one only watches the session, and a signal read
    // from a child's build is not tracked by it.
    return SignalBuilder(
      builder: (context) {
        final theme = Theme.of(context);
        final cs = theme.colorScheme;
        final members = roomMembersSignal();
        final pings = roomPingSignal();
        final state = roomStateSignal();
        final drift = roomDriftSignal();
        final isHost = session.role == RoomRole.host;
        final track = state?.track;

        return Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Row(
              children: [
                Text('Комната', style: theme.textTheme.titleLarge),
                const Spacer(),
                IconButton(
                  icon: const Icon(
                    Icons.copy_rounded,
                    size: 20,
                    semanticLabel: 'Скопировать код',
                  ),
                  onPressed: () => unawaited(_copyCode(context)),
                ),
              ],
            ),
            Text(
              // Eight symbols are hard to scan in one run; show two groups.
              session.code.length == 8
                  ? '${session.code.substring(0, 4)} ${session.code.substring(4)}'
                  : session.code,
              style: theme.textTheme.displaySmall?.copyWith(
                letterSpacing: 2,
                fontWeight: FontWeight.w600,
                color: cs.primary,
              ),
            ),
            const SizedBox(height: 4),
            Text(
              isHost
                  ? 'Вы ведущий — треком управляете вы'
                  : 'Вы слушатель — трек задаёт ведущий',
              style: theme.textTheme.bodyMedium?.copyWith(
                color: cs.onSurfaceVariant,
              ),
            ),
            if (track != null) ...[
              const SizedBox(height: 16),
              Container(
                padding: const EdgeInsets.symmetric(
                  horizontal: 16,
                  vertical: 12,
                ),
                decoration: BoxDecoration(
                  color: cs.onSurface.withValues(alpha: 0.05),
                  borderRadius: BorderRadius.circular(12),
                ),
                child: Row(
                  children: [
                    // The queue carries the host's art, so the card shows a
                    // cover even for a track this device cannot resolve. A
                    // null cover is the normal placeholder, not a gap.
                    AppCover(
                      coverUrl: _coverOf(roomQueueSignal(), track.id),
                      size: 44,
                      borderRadius: 8,
                    ),
                    const SizedBox(width: 12),
                    Expanded(
                      child: Column(
                        crossAxisAlignment: CrossAxisAlignment.start,
                        children: [
                          Text(
                            track.title,
                            maxLines: 1,
                            overflow: TextOverflow.ellipsis,
                            style: theme.textTheme.titleSmall,
                          ),
                          Text(
                            track.artists,
                            maxLines: 1,
                            overflow: TextOverflow.ellipsis,
                            style: theme.textTheme.bodySmall?.copyWith(
                              color: cs.onSurfaceVariant,
                            ),
                          ),
                        ],
                      ),
                    ),
                    Icon(
                      state?.playing == true
                          ? Icons.graphic_eq_rounded
                          : Icons.pause_rounded,
                      size: 20,
                      color: cs.primary,
                    ),
                    if (!isHost && drift.abs() >= 100)
                      Padding(
                        padding: const EdgeInsets.only(left: 8),
                        child: Text(
                          '${drift > 0 ? '+' : ''}$drift мс',
                          style: theme.textTheme.bodySmall?.copyWith(
                            color: cs.onSurfaceVariant,
                          ),
                        ),
                      ),
                  ],
                ),
              ),
            ],
            if (isHost) ...[
              const SizedBox(height: 12),
              SignalBuilder(
                builder: (context) {
                  final open = roomQueueSignal()?.openEdit ?? false;
                  return SwitchListTile(
                    contentPadding: EdgeInsets.zero,
                    value: open,
                    onChanged: (value) => unawaited(setRoomOpenEdit(value)),
                    title: const Text('Без подтверждения'),
                    subtitle: const Text(
                      'Участники меняют очередь сразу, без вашего согласия',
                    ),
                  );
                },
              ),
            ] else ...[
              // A listener that the system paused (a call, unplugged
              // headphones) or that paused itself is out of the room until it
              // presses play; nothing else says so.
              SignalBuilder(
                builder: (context) {
                  if (!roomFollowPausedSignal()) return const SizedBox.shrink();
                  return Padding(
                    padding: const EdgeInsets.only(top: 12),
                    child: Row(
                      children: [
                        Icon(
                          Icons.pause_circle_outline_rounded,
                          size: 18,
                          color: cs.onSurfaceVariant,
                        ),
                        const SizedBox(width: 8),
                        Expanded(
                          child: Text(
                            'Вы на паузе — нажмите play, чтобы вернуться в комнату',
                            style: theme.textTheme.bodySmall?.copyWith(
                              color: cs.onSurfaceVariant,
                            ),
                          ),
                        ),
                      ],
                    ),
                  );
                },
              ),
            ],
            const SizedBox(height: 20),
            Text(
              'Участники (${members.length})',
              style: theme.textTheme.titleSmall,
            ),
            const SizedBox(height: 4),
            for (final member in members)
              Padding(
                padding: const EdgeInsets.symmetric(vertical: 6),
                child: Row(
                  children: [
                    _MemberAvatar(member: member),
                    const SizedBox(width: 12),
                    Expanded(
                      child: Column(
                        crossAxisAlignment: CrossAxisAlignment.start,
                        children: [
                          Row(
                            children: [
                              Flexible(
                                child: Text(
                                  member.name,
                                  maxLines: 1,
                                  overflow: TextOverflow.ellipsis,
                                ),
                              ),
                              if (member.isHost) ...[
                                const SizedBox(width: 6),
                                Icon(
                                  Icons.star_rounded,
                                  size: 14,
                                  color: cs.primary,
                                ),
                              ],
                            ],
                          ),
                          if (pings[member.id] case final ping?)
                            Text(
                              '$ping мс',
                              style: theme.textTheme.bodySmall?.copyWith(
                                color: _pingColor(cs, ping),
                              ),
                            ),
                        ],
                      ),
                    ),
                  ],
                ),
              ),
            const SizedBox(height: 20),
            SizedBox(
              width: double.infinity,
              child: OutlinedButton(
                onPressed: () => unawaited(_leave(context)),
                child: Text(isHost ? 'Закрыть комнату' : 'Выйти из комнаты'),
              ),
            ),
          ],
        );
      },
    );
  }
}

class _MemberAvatar extends StatelessWidget {
  const _MemberAvatar({required this.member});

  final RoomMemberDto member;

  @override
  Widget build(BuildContext context) {
    final cs = Theme.of(context).colorScheme;
    final fallback = CircleAvatar(
      radius: 18,
      backgroundColor: cs.onSurface.withValues(alpha: 0.08),
      child: Icon(
        member.isHost ? Icons.star_rounded : Icons.person_rounded,
        size: 18,
        color: member.isHost ? cs.primary : cs.onSurfaceVariant,
      ),
    );
    final avatarUrl = member.avatarUrl;
    if (avatarUrl == null) return fallback;

    return ClipOval(
      child: RustCachedImage(
        imageUrl: avatarUrl,
        width: 36,
        height: 36,
        errorWidget: fallback,
      ),
    );
  }
}

/// Green/yellow/red at a glance; anything slower than 250 ms is "bad" for
/// music sync even if the transport tolerates it.
Color _pingColor(ColorScheme cs, int pingMs) {
  if (pingMs < 80) return const Color(0xFF4CAF50);
  if (pingMs < 250) return const Color(0xFFFFB300);
  return cs.error;
}
