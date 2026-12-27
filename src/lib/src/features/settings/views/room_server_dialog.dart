import 'dart:async';

import 'package:m3e_core/m3e_core.dart';
import 'package:material_ui/material_ui.dart';
import 'package:yayma/src/app/app_platform.dart';
import 'package:yayma/src/features/core/services/rust_bridge.dart';
import 'package:yayma/src/features/core/views/widgets/smooth_scroll.dart';
import 'package:yayma/src/features/core/views/widgets/ui_components.dart';
import 'package:yayma/src/features/rooms/providers/room_provider.dart';

/// Lets the user point rooms at their own server. An empty field restores the
/// address baked in at build time, which is what a release ships with.
class RoomServerDialog extends StatefulWidget {
  const RoomServerDialog({this.asSheet = false, super.key});

  final bool asSheet;

  static void show(BuildContext context) {
    if (AppPlatform.isMobile) {
      unawaited(
        showAppBottomSheet<void>(
          context: context,
          showDragHandle: true,
          builder: (context) => const RoomServerDialog(asSheet: true),
        ),
      );
      return;
    }
    showDialog<void>(
      context: context,
      builder: (context) => const RoomServerDialog(),
    );
  }

  @override
  State<RoomServerDialog> createState() => _RoomServerDialogState();
}

class _RoomServerDialogState extends State<RoomServerDialog> {
  late final TextEditingController _url = TextEditingController(
    text: roomServerSignal.value,
  );
  bool _saving = false;

  @override
  void dispose() {
    _url.dispose();
    super.dispose();
  }

  Future<void> _save() async {
    final url = _url.text.trim();
    // Validation lives in Rust (`set_room_server`) and reports a user-facing
    // `AppError::InvalidInput` through the shared error handler.
    setState(() => _saving = true);
    final ok = await runRustAction((ctx) => ctx.setRoomServer(url: url));
    if (!mounted) return;
    setState(() => _saving = false);
    if (!ok) return;
    roomServerSignal.value = url;
    Navigator.pop(context);
  }

  @override
  Widget build(BuildContext context) {
    final cs = Theme.of(context).colorScheme;
    final dialog = AppDialog(
      title: 'Сервер комнат',
      titleIcon: Icons.dns_rounded,
      titleStyle: TextStyle(
        color: cs.onSurface,
        fontWeight: FontWeight.bold,
        fontSize: 18,
      ),
      contentWidth: 500,
      content: Column(
        mainAxisSize: MainAxisSize.min,
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Text(
            'Адрес WebSocket-сервера комнат. Оставьте пустым, чтобы '
            'использовать сервер по умолчанию.',
            style: TextStyle(color: cs.onSurfaceVariant, fontSize: 13),
          ),
          const SizedBox(height: 16),
          TextField(
            controller: _url,
            autofocus: true,
            keyboardType: TextInputType.url,
            autocorrect: false,
            enableSuggestions: false,
            decoration: InputDecoration(
              hintText: roomServerDefaultSignal.value.isEmpty
                  ? 'wss://example.com/ws'
                  : roomServerDefaultSignal.value,
              border: const OutlineInputBorder(),
              isDense: true,
            ),
          ),
        ],
      ),
      actions: [
        AppDialog.closeButton(context),
        M3ETextButton(
          onPressed: _saving ? null : () => unawaited(_save()),
          child: const Text('Сохранить'),
        ),
      ],
    );
    return SmoothScroll(child: dialog);
  }
}
