import 'dart:async';

import 'package:file_picker/file_picker.dart';
import 'package:m3e_core/m3e_core.dart';
import 'package:material_ui/material_ui.dart';
import 'package:yayma/src/app/app_platform.dart';
import 'package:yayma/src/features/core/providers/notification_provider.dart';
import 'package:yayma/src/features/core/services/app_error.dart';
import 'package:yayma/src/features/core/services/rust_bridge.dart';
import 'package:yayma/src/features/core/views/widgets/ui_components.dart';
import 'package:yayma/src/rust_models.dart';

/// Manual FckCensor spoof editor for one entity (track by default).
///
/// Empty fields mean "keep the current value": the remote automatic layer
/// still applies underneath, and manual values win field-by-field. Use
/// "Сбросить свою подмену" to drop the manual layer entirely.
class TrackSpoofDialog extends StatefulWidget {
  final String trackId;
  final String title;
  final List<TrackArtistDto> artists;

  /// Android presentation: a bottom sheet instead of the desktop dialog
  /// panel (the app-wide overlay split, as in `showQueuePanel`).
  final bool bottomSheet;

  const TrackSpoofDialog({
    required this.trackId,
    required this.title,
    required this.artists,
    this.bottomSheet = false,
    super.key,
  });

  static Future<void> show(
    BuildContext context, {
    required String trackId,
    required String title,
    required List<TrackArtistDto> artists,
  }) {
    if (AppPlatform.isMobile) {
      return showAppBottomSheet<void>(
        context: context,
        showDragHandle: true,
        builder: (_) => TrackSpoofDialog(
          trackId: trackId,
          title: title,
          artists: artists,
          bottomSheet: true,
        ),
      );
    }
    return showDialog<void>(
      context: context,
      builder: (context) =>
          TrackSpoofDialog(trackId: trackId, title: title, artists: artists),
    );
  }

  @override
  State<TrackSpoofDialog> createState() => _TrackSpoofDialogState();
}

class _TrackSpoofDialogState extends State<TrackSpoofDialog> {
  final _titleController = TextEditingController();
  final _artistsController = TextEditingController();
  final _coverController = TextEditingController();
  final _audioUrlController = TextEditingController();

  EntitySpoofDto? _spoof;
  String? _pickedAudioPath;
  bool _clearAudioFile = false;
  bool _autoDisabled = false;
  bool _loading = true;
  bool _saving = false;

  @override
  void initState() {
    super.initState();
    unawaited(_load());
  }

  @override
  void dispose() {
    _titleController.dispose();
    _artistsController.dispose();
    _coverController.dispose();
    _audioUrlController.dispose();
    super.dispose();
  }

  Future<void> _load() async {
    try {
      final spoof = await runRustFetch<EntitySpoofDto>(
        (ctx) => ctx.entitySpoof(kind: SpoofKind.track, id: widget.trackId),
      );
      if (!mounted) return;
      if (spoof == null) {
        setState(() => _loading = false);
        return;
      }
      setState(() {
        _spoof = spoof;
        _titleController.text = spoof.title ?? '';
        final names = (spoof.artists ?? widget.artists)
            .map((a) => a.name)
            .join(', ');
        _artistsController.text = names;
        _coverController.text = spoof.coverUrl ?? '';
        _audioUrlController.text = spoof.audioUrl ?? '';
        _autoDisabled = spoof.autoDisabled;
        _loading = false;
      });
    } on Object catch (e) {
      if (!mounted) return;
      setState(() => _loading = false);
      showAppError(humanizeError(e));
    }
  }

  Future<void> _pickAudioFile() async {
    final files = await FilePicker.pickFiles(type: FileType.audio);
    final path = files.isEmpty ? null : files.first.path;
    if (path == null || !mounted) return;
    setState(() {
      _pickedAudioPath = path;
      _clearAudioFile = false;
    });
  }

  List<TrackArtistDto>? _parseArtists(String text) {
    final trimmed = text.trim();
    if (trimmed.isEmpty) return null;
    final byName = {for (final a in widget.artists) a.name: a.id};
    return [
      for (final part in trimmed.split(','))
        if (part.trim().isNotEmpty)
          TrackArtistDto(id: byName[part.trim()] ?? '', name: part.trim()),
    ];
  }

  Future<void> _save() async {
    final spoof = _spoof;
    if (spoof == null || _saving) return;
    setState(() => _saving = true);
    try {
      final audioFilePath = _pickedAudioPath ?? (_clearAudioFile ? '' : null);
      final saved = await runRustAction(
        (ctx) => ctx.setEntitySpoof(
          spoof: EntitySpoofDto(
            kind: SpoofKind.track,
            id: widget.trackId,
            title: _titleController.text.trim().isEmpty
                ? null
                : _titleController.text.trim(),
            artists: _parseArtists(_artistsController.text),
            coverUrl: _coverController.text.trim().isEmpty
                ? null
                : _coverController.text.trim(),
            audioUrl: _audioUrlController.text.trim().isEmpty
                ? null
                : _audioUrlController.text.trim(),
            audioPath: spoof.audioPath,
            hasLocal: spoof.hasLocal,
            hasAuto: spoof.hasAuto,
            autoDisabled: _autoDisabled,
          ),
          audioFilePath: audioFilePath,
        ),
      );
      if (!saved) return;
      if (_autoDisabled != spoof.autoDisabled) {
        final ok = await runRustAction(
          (ctx) => ctx.setSpoofAutoDisabled(
            kind: SpoofKind.track,
            id: widget.trackId,
            disabled: _autoDisabled,
          ),
        );
        // runRustAction already showed the error; keep the dialog open so
        // the user does not believe the opt-out was saved too.
        if (!ok) return;
      }
      if (!mounted) return;
      showAppSuccess(
        'Подмена сохранена. Уже играющий трек подменится при следующем запуске.',
      );
      Navigator.pop(context);
    } finally {
      if (mounted) setState(() => _saving = false);
    }
  }

  Future<void> _reset() async {
    final ok = await runRustAction(
      (ctx) => ctx.clearEntitySpoof(kind: SpoofKind.track, id: widget.trackId),
    );
    if (!mounted || !ok) return;
    showAppSuccess('Своя подмена сброшена');
    Navigator.pop(context);
  }

  Widget _field(
    BuildContext context, {
    required TextEditingController controller,
    required String label,
    String? hint,
  }) {
    final cs = Theme.of(context).colorScheme;
    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        Text(
          label,
          style: TextStyle(
            color: cs.onSurfaceVariant,
            fontSize: 13,
            fontWeight: FontWeight.w600,
          ),
        ),
        const SizedBox(height: 6),
        TextField(
          controller: controller,
          style: TextStyle(color: cs.onSurface),
          decoration: InputDecoration(
            hintText: hint,
            hintStyle: TextStyle(color: cs.onSurface.withValues(alpha: 0.24)),
            filled: true,
            fillColor: cs.onSurface.withValues(alpha: 0.05),
            border: OutlineInputBorder(
              borderRadius: BorderRadius.circular(12),
              borderSide: BorderSide.none,
            ),
            contentPadding: const EdgeInsets.symmetric(
              horizontal: 14,
              vertical: 12,
            ),
          ),
        ),
      ],
    );
  }

  @override
  Widget build(BuildContext context) {
    final cs = Theme.of(context).colorScheme;
    final spoof = _spoof;
    final storedFile = spoof?.audioPath;
    String baseName(String path) => path.split(RegExp(r'[/\\]')).last;
    final audioFileLabel = _pickedAudioPath != null
        ? baseName(_pickedAudioPath!)
        : (_clearAudioFile || storedFile == null
              ? 'Файл не выбран'
              : '${baseName(storedFile)} (своя подмена)');

    final content = _loading
        ? const SizedBox(
            height: 120,
            child: Center(child: CircularProgressIndicator()),
          )
        : SingleChildScrollView(
            child: Column(
              mainAxisSize: MainAxisSize.min,
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: [
                if (spoof != null)
                  Padding(
                    padding: const EdgeInsets.only(bottom: 12),
                    child: Text(
                      [
                        if (spoof.hasAuto) 'Есть автоматическая подмена',
                        if (spoof.hasLocal) 'Есть своя подмена',
                        if (!spoof.hasAuto && !spoof.hasLocal)
                          'Подмены пока нет — пустые поля ничего не меняют',
                      ].join(' · '),
                      style: TextStyle(
                        color: cs.onSurfaceVariant,
                        fontSize: 13,
                      ),
                    ),
                  ),
                _field(
                  context,
                  controller: _titleController,
                  label: 'Название',
                  hint: widget.title,
                ),
                const SizedBox(height: 14),
                _field(
                  context,
                  controller: _artistsController,
                  label: 'Исполнители (через запятую)',
                ),
                const SizedBox(height: 14),
                _field(
                  context,
                  controller: _coverController,
                  label: 'Обложка (URL)',
                  hint: 'https://…/%%',
                ),
                const SizedBox(height: 14),
                _field(
                  context,
                  controller: _audioUrlController,
                  label: 'Аудио (URL)',
                  hint: 'Прямая ссылка на mp3/flac',
                ),
                const SizedBox(height: 14),
                Text(
                  'Аудио (файл на устройстве)',
                  style: TextStyle(
                    color: cs.onSurfaceVariant,
                    fontSize: 13,
                    fontWeight: FontWeight.w600,
                  ),
                ),
                const SizedBox(height: 6),
                Row(
                  children: [
                    M3EOutlinedButton.icon(
                      onPressed: _pickAudioFile,
                      icon: const Icon(Icons.folder_open_rounded, size: 18),
                      label: const Text('Выбрать файл'),
                    ),
                    const SizedBox(width: 10),
                    Expanded(
                      child: Text(
                        audioFileLabel,
                        maxLines: 1,
                        overflow: TextOverflow.ellipsis,
                        style: TextStyle(
                          color: cs.onSurfaceVariant,
                          fontSize: 13,
                        ),
                      ),
                    ),
                    if (storedFile != null && _pickedAudioPath == null)
                      IconButton(
                        onPressed: () => setState(() => _clearAudioFile = true),
                        icon: const Icon(
                          Icons.delete_outline_rounded,
                          semanticLabel: 'Удалить свой файл аудио',
                        ),
                      ),
                  ],
                ),
                const SizedBox(height: 10),
                SwitchListTile(
                  contentPadding: EdgeInsets.zero,
                  title: const Text('Отключить автоматическую подмену'),
                  subtitle: Text(
                    'Не применять подмену из remote-списка к этому треку',
                    style: TextStyle(color: cs.onSurfaceVariant, fontSize: 12),
                  ),
                  value: _autoDisabled,
                  onChanged: (value) => setState(() => _autoDisabled = value),
                ),
              ],
            ),
          );

    final actions = [
      if (spoof?.hasLocal ?? false)
        M3ETextButton(
          onPressed: _saving ? null : () => unawaited(_reset()),
          child: const Text(
            'Сбросить свою подмену',
            style: TextStyle(color: dangerColor),
          ),
        ),
      AppDialog.cancelButton(context),
      M3EFilledButton(
        onPressed: (_loading || _saving) ? null : () => unawaited(_save()),
        child: const Text('Сохранить'),
      ),
    ];

    if (!widget.bottomSheet) {
      return AppDialog(
        title: 'Подменить трек',
        contentWidth: 440,
        content: content,
        actions: actions,
      );
    }

    return SafeArea(
      top: false,
      child: Padding(
        // Bottom inset grows by the keyboard height in sheet mode, so the
        // text fields above stay visible instead of hiding behind it.
        padding: EdgeInsets.fromLTRB(
          16,
          4,
          16,
          8 + MediaQuery.viewInsetsOf(context).bottom,
        ),
        child: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            Padding(
              padding: const EdgeInsets.only(top: 4, bottom: 12),
              child: Text(
                'Подменить трек',
                style: Theme.of(
                  context,
                ).textTheme.titleLarge?.copyWith(fontWeight: FontWeight.w700),
              ),
            ),
            Flexible(child: content),
            const SizedBox(height: 8),
            Row(mainAxisAlignment: MainAxisAlignment.end, children: actions),
          ],
        ),
      ),
    );
  }
}
