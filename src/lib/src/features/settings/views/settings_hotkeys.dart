part of 'settings_view.dart';

class _GlobalHotkeysSettings extends StatefulWidget {
  const _GlobalHotkeysSettings();

  @override
  State<_GlobalHotkeysSettings> createState() => _GlobalHotkeysSettingsState();
}

class _GlobalHotkeysSettingsState extends State<_GlobalHotkeysSettings> {
  @override
  void initState() {
    super.initState();
    // Pull fresh state from Rust every time settings are opened.
    unawaited(GlobalHotkeyService.refresh());
  }

  Future<void> _edit(GlobalHotkeyBinding binding) async {
    final combo = await showDialog<RecordedHotkey>(
      context: context,
      builder: (context) => _HotkeyDialog(binding: binding),
    );
    if (!mounted || combo == null) return;

    final error = await GlobalHotkeyService.updateBinding(
      binding.action,
      combo,
    );
    if (!mounted || error == null) return;
    showAppError(error);
  }

  @override
  Widget build(BuildContext context) {
    final cs = Theme.of(context).colorScheme;
    final isNarrow = context.isNarrow;

    return ValueListenableBuilder<int>(
      valueListenable: GlobalHotkeyService.changes,
      builder: (context, _, child) {
        final bindings = GlobalHotkeyService.bindings;
        return Container(
          decoration: BoxDecoration(
            color: cs.onSurface.withValues(alpha: 0.04),
            borderRadius: BorderRadius.circular(AppRadius.md),
            border: Border.all(color: cs.onSurface.withValues(alpha: 0.1)),
          ),
          child: Column(
            children: [
              _HotkeyMasterRow(
                enabled: GlobalHotkeyService.hotkeysEnabled,
                onChanged: (enabled) => unawaited(
                  GlobalHotkeyService.setAllEnabled(enabled: enabled),
                ),
              ),
              Divider(
                height: 1,
                indent: isNarrow ? 16 : 20,
                endIndent: isNarrow ? 16 : 20,
              ),
              for (var i = 0; i < bindings.length; i++) ...[
                _HotkeySettingRow(
                  binding: bindings[i],
                  hotkeysEnabled: GlobalHotkeyService.hotkeysEnabled,
                  onEnabledChanged: (enabled) => unawaited(
                    GlobalHotkeyService.setEnabled(
                      bindings[i].action,
                      enabled: enabled,
                    ),
                  ),
                  onEdit: () => unawaited(_edit(bindings[i])),
                ),
                if (i < bindings.length - 1)
                  Divider(
                    height: 1,
                    indent: isNarrow ? 16 : 20,
                    endIndent: isNarrow ? 16 : 20,
                  ),
              ],
            ],
          ),
        );
      },
    );
  }
}

class _GlobalHotkeysDialog extends StatefulWidget {
  const _GlobalHotkeysDialog();

  @override
  State<_GlobalHotkeysDialog> createState() => _GlobalHotkeysDialogState();
}

class _GlobalHotkeysDialogState extends State<_GlobalHotkeysDialog> {
  final _scrollController = SmoothScrollController(debugLabel: 'hotkeys');

  @override
  void dispose() {
    _scrollController.dispose();
    super.dispose();
  }

  Future<void> _reset() async {
    await GlobalHotkeyService.resetDefaults();
    if (mounted) showAppSuccess('Горячие клавиши сброшены по умолчанию');
  }

  @override
  Widget build(BuildContext context) {
    final screenHeight = MediaQuery.sizeOf(context).height;
    final maxContentHeight = (screenHeight * 0.82).clamp(360.0, 760.0);

    return AppDialog(
      title: 'Горячие клавиши',
      content: ConstrainedBox(
        constraints: BoxConstraints(maxWidth: 560, maxHeight: maxContentHeight),
        child: SingleChildScrollView(
          controller: _scrollController,
          child: const _GlobalHotkeysSettings(),
        ),
      ),
      actions: [
        SizedBox(
          width: double.infinity,
          child: Row(
            mainAxisAlignment: MainAxisAlignment.spaceBetween,
            children: [
              M3ETextButton.icon(
                onPressed: () => unawaited(_reset()),
                icon: const Icon(Icons.restore_rounded, size: 18),
                label: const Text('Сбросить по умолчанию'),
              ),
              M3ETextButton(
                onPressed: () => Navigator.pop(context),
                child: const Text('Закрыть'),
              ),
            ],
          ),
        ),
      ],
    );
  }
}

class _HotkeyMasterRow extends StatelessWidget {
  final bool enabled;
  final ValueChanged<bool> onChanged;

  const _HotkeyMasterRow({required this.enabled, required this.onChanged});

  @override
  Widget build(BuildContext context) {
    final cs = Theme.of(context).colorScheme;
    final isNarrow = context.isNarrow;
    return Padding(
      padding: EdgeInsets.symmetric(
        horizontal: isNarrow ? 12 : 16,
        vertical: isNarrow ? 10 : 12,
      ),
      child: Row(
        children: [
          Icon(
            enabled ? Icons.keyboard_command_key_rounded : Icons.block_rounded,
            color: enabled ? cs.primary : cs.onSurfaceVariant,
          ),
          const SizedBox(width: 12),
          Expanded(
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Text(
                  'Использовать горячие клавиши',
                  style: TextStyle(
                    color: cs.onSurface,
                    fontSize: isNarrow ? 14 : 15,
                    fontWeight: FontWeight.w700,
                  ),
                ),
                const SizedBox(height: 3),
                Text(
                  enabled
                      ? 'Все включённые сочетания активны в системе'
                      : 'Все системные сочетания временно отключены',
                  style: TextStyle(
                    color: cs.onSurfaceVariant,
                    fontSize: isNarrow ? 12 : 13,
                  ),
                ),
              ],
            ),
          ),
          Switch(value: enabled, onChanged: onChanged),
        ],
      ),
    );
  }
}

class _HotkeySettingRow extends StatelessWidget {
  final GlobalHotkeyBinding binding;
  final bool hotkeysEnabled;
  final ValueChanged<bool> onEnabledChanged;
  final VoidCallback onEdit;

  const _HotkeySettingRow({
    required this.binding,
    required this.hotkeysEnabled,
    required this.onEnabledChanged,
    required this.onEdit,
  });

  @override
  Widget build(BuildContext context) {
    final cs = Theme.of(context).colorScheme;
    final isNarrow = context.isNarrow;
    return Padding(
      padding: EdgeInsets.symmetric(
        horizontal: isNarrow ? 12 : 16,
        vertical: isNarrow ? 8 : 10,
      ),
      child: Row(
        children: [
          Expanded(
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Text(
                  binding.action.title,
                  style: TextStyle(
                    color: binding.enabled && hotkeysEnabled
                        ? cs.onSurface
                        : cs.onSurfaceVariant,
                    fontSize: isNarrow ? 14 : 15,
                    fontWeight: FontWeight.w600,
                  ),
                ),
                const SizedBox(height: 4),
                InkWell(
                  onTap: onEdit,
                  borderRadius: BorderRadius.circular(AppRadius.xs),
                  child: Container(
                    padding: const EdgeInsets.symmetric(
                      horizontal: 8,
                      vertical: 4,
                    ),
                    decoration: BoxDecoration(
                      color: binding.enabled && hotkeysEnabled
                          ? cs.primary.withValues(alpha: 0.12)
                          : cs.onSurface.withValues(alpha: 0.06),
                      borderRadius: BorderRadius.circular(AppRadius.xs),
                    ),
                    child: Text(
                      binding.formattedCombo,
                      style: TextStyle(
                        color: binding.enabled && hotkeysEnabled
                            ? cs.primary
                            : cs.onSurfaceVariant,
                        fontSize: 12,
                        fontWeight: FontWeight.w700,
                      ),
                    ),
                  ),
                ),
              ],
            ),
          ),
          IconButton(
            onPressed: onEdit,
            icon: const Icon(
              Icons.edit_rounded,
              semanticLabel: 'Изменить сочетание',
            ),
          ),
          Switch(value: binding.enabled, onChanged: onEnabledChanged),
        ],
      ),
    );
  }
}

class _HotkeyDialog extends StatefulWidget {
  final GlobalHotkeyBinding binding;

  const _HotkeyDialog({required this.binding});

  @override
  State<_HotkeyDialog> createState() => _HotkeyDialogState();
}

class _HotkeyDialogState extends State<_HotkeyDialog> {
  RecordedHotkey? _combo;

  void _save() {
    final combo = _combo;
    if (combo != null) {
      Navigator.pop(context, combo);
    }
  }

  @override
  Widget build(BuildContext context) {
    return AppDialog(
      title: widget.binding.action.title,
      content: SizedBox(
        width: 420,
        child: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            const Text('Нажмите нужное сочетание клавиш'),
            const SizedBox(height: 20),
            Center(
              child: _HotkeyRecorder(
                initial: _combo,
                onRecorded: (combo) => setState(() => _combo = combo),
              ),
            ),
          ],
        ),
      ),
      actions: [
        AppDialog.cancelButton(context),
        M3EFilledButton(
          onPressed: _combo == null ? null : _save,
          child: const Text('Сохранить'),
        ),
      ],
    );
  }
}

/// In-app hotkey capture: records the first non-modifier physical key while
/// the field is focused, showing the pending combo live. Replaces the
/// `HotKeyRecorder` widget from the removed `hotkey_manager` plugin.
class _HotkeyRecorder extends StatefulWidget {
  final RecordedHotkey? initial;
  final ValueChanged<RecordedHotkey> onRecorded;

  const _HotkeyRecorder({required this.initial, required this.onRecorded});

  @override
  State<_HotkeyRecorder> createState() => _HotkeyRecorderState();
}

class _HotkeyRecorderState extends State<_HotkeyRecorder> {
  final _focusNode = FocusNode();
  bool _focused = false;
  RecordedHotkey? _combo;

  @override
  void initState() {
    super.initState();
    _combo = widget.initial;
  }

  @override
  void dispose() {
    _focusNode.dispose();
    super.dispose();
  }

  KeyEventResult _onKeyEvent(FocusNode node, KeyEvent event) {
    if (event is! KeyDownEvent) return KeyEventResult.handled;

    final hardware = HardwareKeyboard.instance;
    final combo = RecordedHotkey(
      usbHidUsage: event.physicalKey.usbHidUsage,
      ctrl: hardware.isControlPressed,
      alt: hardware.isAltPressed,
      shift: hardware.isShiftPressed,
      meta: hardware.isMetaPressed,
    );

    if (_isModifierKey(event.logicalKey)) {
      // Show the held modifiers live, but wait for a real key to record.
      setState(() {});
      _pending = combo;
      return KeyEventResult.handled;
    }

    setState(() => _combo = combo);
    _pending = null;
    widget.onRecorded(combo);
    return KeyEventResult.handled;
  }

  RecordedHotkey? _pending;

  bool _isModifierKey(LogicalKeyboardKey key) {
    return key == LogicalKeyboardKey.controlLeft ||
        key == LogicalKeyboardKey.controlRight ||
        key == LogicalKeyboardKey.altLeft ||
        key == LogicalKeyboardKey.altRight ||
        key == LogicalKeyboardKey.shiftLeft ||
        key == LogicalKeyboardKey.shiftRight ||
        key == LogicalKeyboardKey.metaLeft ||
        key == LogicalKeyboardKey.metaRight;
  }

  @override
  Widget build(BuildContext context) {
    final cs = Theme.of(context).colorScheme;
    final shown = _pending ?? _combo;

    return Focus(
      focusNode: _focusNode,
      autofocus: true,
      onKeyEvent: _onKeyEvent,
      onFocusChange: (focused) => setState(() => _focused = focused),
      child: InkWell(
        onTap: _focusNode.requestFocus,
        borderRadius: BorderRadius.circular(AppRadius.sm),
        child: Container(
          width: 240,
          padding: const EdgeInsets.symmetric(horizontal: 16, vertical: 12),
          decoration: BoxDecoration(
            color: _focused
                ? cs.primary.withValues(alpha: 0.12)
                : cs.onSurface.withValues(alpha: 0.06),
            borderRadius: BorderRadius.circular(AppRadius.sm),
            border: Border.all(
              color: _focused
                  ? cs.primary
                  : cs.onSurface.withValues(alpha: 0.2),
            ),
          ),
          child: Text(
            shown == null
                ? 'Нажмите сочетание...'
                : [
                    if (shown.ctrl) 'Ctrl',
                    if (shown.alt) 'Alt',
                    if (shown.shift) 'Shift',
                    if (shown.meta) 'Win',
                    _keyLabel(shown.usbHidUsage),
                  ].join(' + '),
            textAlign: TextAlign.center,
            style: TextStyle(
              color: _focused ? cs.primary : cs.onSurface,
              fontWeight: FontWeight.w700,
            ),
          ),
        ),
      ),
    );
  }

  String _keyLabel(int usage) {
    // Live display during recording only; the canonical name comes back from
    // Rust once the binding is saved. Without a mapping table here the raw
    // usage is shown for yet-unmapped keys, which the save flow rejects.
    const known = <int, String>{
      0x0007002C: 'Пробел',
      0x00070050: '←',
      0x0007004F: '→',
      0x00070052: '↑',
      0x00070051: '↓',
    };
    return known[usage] ?? String.fromCharCode(usage & 0xFF).toUpperCase();
  }
}
