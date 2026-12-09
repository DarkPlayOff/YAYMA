import 'dart:async';
import 'dart:io';

import 'package:m3e_core/m3e_core.dart';
import 'package:material_ui/material_ui.dart';
import 'package:yayma/src/features/core/providers/notification_provider.dart';
import 'package:yayma/src/features/core/services/rust_bridge.dart';
import 'package:yayma/src/features/core/views/widgets/common_ui.dart';
import 'package:yayma/src/features/core/views/widgets/smooth_scroll.dart';
import 'package:yayma/src/features/rooms/providers/room_provider.dart';
import 'package:yayma/src/rust/api/simple.dart' as simple;

/// Lets the user point rooms at their own server. An empty field restores the
/// address baked in at build time, which is what a release ships with.
class RoomServerDialog extends StatefulWidget {
  const RoomServerDialog({this.asSheet = false, super.key});

  final bool asSheet;

  static void show(BuildContext context) {
    if (Platform.isAndroid) {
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
    // The Rust side rejects anything that is not ws(s)://, but saying why here
    // beats a silent no-op.
    if (url.isNotEmpty && !url.startsWith('ws://') && !url.startsWith('wss://')) {
      showAppWarning('Адрес должен начинаться с ws:// или wss://');
      return;
    }
    // A bare host connects to `/`, not to the room endpoint, and the failure
    // ("Не удалось подключиться") says nothing about the missing path.
    final parsed = url.isEmpty ? null : Uri.tryParse(url);
    if (parsed != null && (parsed.path.isEmpty || parsed.path == '/')) {
      showAppWarning('Укажите полный адрес с путём, например wss://host/ws');
      return;
    }
    setState(() => _saving = true);
    final ok = await runRustAction(
      (ctx) => simple.setRoomServer(ctx: ctx, url: url),
    );
    if (!mounted) return;
    setState(() => _saving = false);
    if (!ok) {
      showAppWarning('Не удалось сохранить адрес');
      return;
    }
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
              hintText: roomServerUrl.isEmpty
                  ? 'wss://example.com/ws'
                  : roomServerUrl,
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
