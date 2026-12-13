import 'dart:async';
import 'dart:io';

import 'package:file_picker/file_picker.dart';
import 'package:flutter/services.dart';
import 'package:m3e_core/m3e_core.dart';
import 'package:material_ui/material_ui.dart';
import 'package:path_provider/path_provider.dart';
import 'package:signals_flutter/signals_flutter.dart';
import 'package:url_launcher/url_launcher.dart';
import 'package:yayma/src/app/session.dart';
import 'package:yayma/src/features/core/providers/navigation_provider.dart';
import 'package:yayma/src/features/core/providers/notification_provider.dart';
import 'package:yayma/src/features/core/providers/visual_effects_provider.dart';
import 'package:yayma/src/features/core/services/app_logger.dart';
import 'package:yayma/src/features/core/services/global_hotkey_service.dart';
import 'package:yayma/src/features/core/services/rust_bridge.dart';
import 'package:yayma/src/features/core/theme/app_tokens.dart';
import 'package:yayma/src/features/core/views/widgets/common_ui.dart';
import 'package:yayma/src/features/core/views/widgets/responsive.dart';
import 'package:yayma/src/features/core/views/widgets/rust_cached_image.dart';
import 'package:yayma/src/features/core/views/widgets/smooth_scroll.dart';
import 'package:yayma/src/features/library/providers/library_provider.dart';
import 'package:yayma/src/features/playback/providers/playback_provider.dart';
import 'package:yayma/src/features/rooms/providers/room_provider.dart';
import 'package:yayma/src/features/settings/views/lyrics_providers_dialog.dart';
import 'package:yayma/src/features/settings/views/room_server_dialog.dart';
import 'package:yayma/src/rust/api/content.dart' as rust;
import 'package:yayma/src/rust/api/models.dart' show SpoofInfoDto;
import 'package:yayma/src/rust/api/simple.dart' as simple;

class SettingsView extends StatefulWidget {
  const SettingsView({super.key});

  @override
  State<SettingsView> createState() => _SettingsViewState();
}

class _SettingsViewState extends State<SettingsView> {
  late final FutureSignal<String?> _pathSignal;
  late final FutureSignal<int> _cacheSizeSignal;
  late final FutureSignal<int> _trackCacheSizeSignal;
  late final FutureSignal<String> _versionSignal;
  late final FutureSignal<bool> _discordRpcSignal;
  late final FutureSignal<bool> _customTitlebarSignal;
  late final FutureSignal<bool> _autoHideNavbarSignal;
  late final FutureSignal<bool> _closeToTraySignal;
  late final FutureSignal<bool> _updateCheckSignal;
  late final FutureSignal<SpoofInfoDto> _fckInfoSignal;
  final _scrollController = SmoothScrollController(debugLabel: 'settings');

  @override
  void dispose() {
    _scrollController.dispose();
    super.dispose();
  }

  @override
  void initState() {
    super.initState();
    _pathSignal = futureSignal(() async {
      final ctx = appContextSignal.value;
      if (ctx == null) return null;
      return await rust.getDownloadPath(ctx: ctx);
    });
    _cacheSizeSignal = futureSignal(() async {
      final ctx = appContextSignal.value;
      if (ctx == null) return 0;
      return await simple.getCacheSize(ctx: ctx);
    });
    _trackCacheSizeSignal = futureSignal(() async {
      final ctx = appContextSignal.value;
      if (ctx == null) return 0;
      return await simple.getTrackCacheSize(ctx: ctx);
    });
    _versionSignal = futureSignal(() async {
      return await simple.getAppVersion();
    });
    _discordRpcSignal = futureSignal(() async {
      final ctx = appContextSignal.value;
      if (ctx == null) return false;
      return await simple.isDiscordRpcEnabled(ctx: ctx);
    });
    _customTitlebarSignal = futureSignal(() async {
      final ctx = appContextSignal.value;
      if (ctx == null) return true;
      return await simple.isCustomTitlebarEnabled(ctx: ctx);
    });
    _autoHideNavbarSignal = futureSignal(
      () => Future.value(autoHideNavbarSignal.value),
    );
    _closeToTraySignal = futureSignal(
      () => Future.value(closeToTraySignal.value),
    );
    _updateCheckSignal = futureSignal(() async {
      final ctx = appContextSignal.value;
      if (ctx == null) return true;
      return await simple.isUpdateCheckEnabled(ctx: ctx);
    });
    _fckInfoSignal = futureSignal(() async {
      return await simple.getSpoofInfo();
    });
  }

  Future<void> _toggleDiscordRpc(bool enabled) async {
    final ok = await runRustAction(
      (ctx) => simple.setDiscordRpcEnabled(ctx: ctx, enabled: enabled),
    );
    if (ok) unawaited(_discordRpcSignal.refresh());
  }

  Future<void> _toggleCustomTitlebar(bool enabled) async {
    final ok = await runRustAction(
      (ctx) => simple.setCustomTitlebarEnabled(ctx: ctx, enabled: enabled),
    );
    if (!ok) return;
    unawaited(_customTitlebarSignal.refresh());
    showAppSuccess('Изменения вступят в силу после перезапуска приложения');
  }

  Future<void> _toggleAutoHideNavbar(bool enabled) async {
    final ok = await runRustAction(
      (ctx) => simple.setAutoHideNavbarEnabled(ctx: ctx, enabled: enabled),
    );
    if (!ok) return;
    autoHideNavbarSignal.value = enabled;
    unawaited(_autoHideNavbarSignal.refresh());
  }

  Future<void> _toggleCloseToTray(bool enabled) async {
    final ok = await runRustAction(
      (ctx) => simple.setCloseToTrayEnabled(ctx: ctx, enabled: enabled),
    );
    if (!ok) return;
    closeToTraySignal.value = enabled;
    unawaited(_closeToTraySignal.refresh());
  }

  Future<void> _toggleUpdateCheck(bool enabled) async {
    final ok = await runRustAction(
      (ctx) => simple.setUpdateCheckEnabled(ctx: ctx, enabled: enabled),
    );
    if (ok) unawaited(_updateCheckSignal.refresh());
  }

  Future<void> _toggleVibeVisibility(bool enabled) async {
    vibeVisibleSignal.value = enabled;
    await runRustAction(
      (ctx) => simple.setVibeAnimationEnabled(ctx: ctx, enabled: enabled),
    );
  }

  Future<void> _saveVibeRenderScale(double scale) async {
    final normalized = scale.clamp(minVibeRenderScale, maxVibeRenderScale);
    vibeRenderScaleSignal.value = normalized;
    await runRustAction(
      (ctx) => simple.setVibeRenderScale(ctx: ctx, scale: normalized),
    );
  }

  Future<void> _saveVibeStyle(VibeStyle style) async {
    vibeStyleSignal.value = style;
    await runRustAction(
      (ctx) => simple.setVibeStyle(ctx: ctx, style: style.name),
    );
  }

  String _vibeStyleSubtitle(VibeStyle style) => switch (style) {
    VibeStyle.aurora => 'Северное сияние: мягкие полосы света в цветах обложки',
    VibeStyle.wave => 'Волна: пульсирующие пятна света в такт музыке',
    VibeStyle.snow => 'Снег: падающие хлопья',
  };

  Future<void> _pickPath() async {
    final result = await FilePicker.getDirectoryPath();
    if (result == null) return;
    final ok = await runRustAction(
      (ctx) => rust.setDownloadPath(ctx: ctx, path: result),
    );
    if (ok) unawaited(_pathSignal.refresh());
  }

  String _formatBytes(int bytes) {
    if (bytes <= 0) return '0 Б';
    const suffixes = ['Б', 'КБ', 'МБ', 'ГБ', 'ТБ'];
    var i = 0;
    var size = bytes.toDouble();
    while (size >= 1024 && i < suffixes.length - 1) {
      size /= 1024;
      i++;
    }
    return '${size.toStringAsFixed(1)} ${suffixes[i]}';
  }

  Future<void> _clearCache() async {
    final ok = await runRustAction((ctx) => simple.clearCache(ctx: ctx));
    if (!ok) return;
    RustCachedImage.clearPathCache();
    unawaited(_cacheSizeSignal.refresh());
    showAppSuccess('Кэш успешно очищен');
  }

  Future<void> _clearTrackCache() async {
    final ok = await runRustAction((ctx) => simple.clearTrackCache(ctx: ctx));
    if (!ok) return;
    unawaited(_trackCacheSizeSignal.refresh());
    // Also notify the downloaded tracks signal
    unawaited(refreshDownloadedTracks());
    showAppSuccess('Скачанные треки успешно удалены');
  }

  Future<void> _openLogFolder() async {
    // The log file lives in the same app-support directory Dart passes to
    // initAppInfrastructure, so the folder is opened without a Rust roundtrip.
    final dir = await getApplicationSupportDirectory();
    final opened = await launchUrl(
      Uri.file(dir.path),
      mode: LaunchMode.externalApplication,
    );
    if (!opened) showAppError('Не удалось открыть папку с логами');
  }

  @override
  Widget build(BuildContext context) {
    final isNarrow = context.isNarrow;

    return Scaffold(
      backgroundColor: Colors.transparent,
      body: CustomScrollView(
        controller: _scrollController,
        slivers: [
          SliverToBoxAdapter(
            child: Padding(
              padding: EdgeInsets.fromLTRB(
                context.horizontalPadding,
                isNarrow ? 16 : 40,
                context.horizontalPadding,
                isNarrow ? 20 : 40,
              ),
              child: const CommonPageTitle(title: 'Настройки'),
            ),
          ),
          SliverToBoxAdapter(
            child: Padding(
              padding: EdgeInsets.symmetric(
                horizontal: context.horizontalPadding,
              ),
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  ..._buildDownloadsAndEffects(isNarrow),
                  const SizedBox(height: 32),
                  ..._buildPlayback(),
                  const SizedBox(height: 32),
                  ..._buildFckCensor(),
                  const SizedBox(height: 32),
                  ..._buildRoom(context),
                  if (context.isDesktop) ...[
                    const SizedBox(height: 32),
                    ..._buildDesktopAppearance(),
                    const SizedBox(height: 32),
                    ..._buildDesktopIntegrations(),
                    const SizedBox(height: 32),
                  ],
                  const _SectionTitle(title: 'Тексты песен'),
                  const SizedBox(height: 20),
                  _SettingItem(
                    title: 'Источники текста песен',
                    subtitle:
                        'Включённые источники для поиска синхронного текста, если у ',
                    icon: Icons.lyrics_rounded,
                    onTap: () => LyricsProvidersDialog.show(context),
                  ),
                  const SizedBox(height: 32),
                  ..._buildCache(),
                  const SizedBox(height: 32),
                  ..._buildAbout(),
                ],
              ),
            ),
          ),
          const SliverToBoxAdapter(child: SizedBox(height: 60)),
        ],
      ),
    );
  }

  List<Widget> _buildDownloadsAndEffects(bool isNarrow) {
    return [
      const _SectionTitle(title: 'Загрузки'),
      const SizedBox(height: 20),
      SignalBuilder(
        builder: (context) {
          final path = _pathSignal.value;
          return _SettingItem(
            title: 'Путь для сохранения треков',
            subtitle: path.value ?? 'По умолчанию (Загрузки)',
            icon: Icons.folder_open_rounded,
            onTap: () => unawaited(_pickPath()),
          );
        },
      ),
      const SizedBox(height: 32),
      const _SectionTitle(title: 'Визуальные эффекты'),
      const SizedBox(height: 20),
      // Android has no background shader, so its settings are hidden.
      if (!Platform.isAndroid) ...[
        SignalBuilder(
          builder: (context) {
            final enabled = vibeVisibleSignal.value;
            return _SettingItem(
              title: 'Показывать фон',
              subtitle: 'Динамический фон, реагирующий на музыку',
              icon: Icons.waves_rounded,
              onTap: () => unawaited(_toggleVibeVisibility(!enabled)),
              trailing: Switch(
                value: enabled,
                onChanged: (value) => unawaited(_toggleVibeVisibility(value)),
              ),
            );
          },
        ),
        SignalBuilder(
          builder: (context) {
            final style = vibeStyleSignal.value;
            final isNarrow = context.isNarrow;
            final colorScheme = Theme.of(context).colorScheme;
            return _SettingItem(
              title: 'Стиль фона',
              subtitle: _vibeStyleSubtitle(style),
              icon: Icons.auto_awesome_rounded,
              onTap: () {},
              trailing: SegmentedButton<VibeStyle>(
                segments: [
                  for (final option in VibeStyle.values)
                    ButtonSegment(
                      value: option,
                      icon: Icon(switch (option) {
                        VibeStyle.aurora => Icons.auto_awesome_rounded,
                        VibeStyle.wave => Icons.graphic_eq_rounded,
                        VibeStyle.snow => Icons.ac_unit_rounded,
                      }),
                      label: isNarrow ? null : Text(option.label),
                    ),
                ],
                selected: {style},
                showSelectedIcon: false,
                // The M3 default fills the selected segment with
                // secondaryContainer, which drifts away from the track's
                // accent; primary is what the rest of the app uses.
                style: SegmentedButton.styleFrom(
                  selectedBackgroundColor: colorScheme.primary,
                  selectedForegroundColor: colorScheme.onPrimary,
                  foregroundColor: colorScheme.onSurfaceVariant,
                  side: BorderSide(
                    color: colorScheme.outline.withValues(alpha: 0.5),
                  ),
                ),
                onSelectionChanged: vibeVisibleSignal.value
                    ? (selection) => unawaited(_saveVibeStyle(selection.first))
                    : null,
              ),
            );
          },
        ),
        const SizedBox(height: 8),
        SignalBuilder(
          builder: (context) {
            final scale = vibeRenderScaleSignal.value;
            return _SettingItem(
              title: 'Разрешение фона',
              subtitle:
                  '${(scale * 100).round()}% — выше качество, выше нагрузка',
              icon: Icons.high_quality_rounded,
              onTap: () {},
              trailing: SizedBox(
                width: isNarrow ? 120 : 200,
                child: M3ESlider(
                  value: scale,
                  min: minVibeRenderScale,
                  max: maxVibeRenderScale,
                  divisions: 10,
                  label: '${(scale * 100).round()}%',
                  onChanged: vibeVisibleSignal.value
                      ? (value) {
                          vibeRenderScaleSignal.value = value;
                        }
                      : null,
                  onChangeEnd: (value) =>
                      unawaited(_saveVibeRenderScale(value)),
                ),
              ),
            );
          },
        ),
        const SizedBox(height: 8),
      ],
    ];
  }

  List<Widget> _buildRoom(BuildContext context) {
    return [
      const _SectionTitle(title: 'Комнаты'),
      const SizedBox(height: 20),
      SignalBuilder(
        builder: (context) {
          final override = roomServerSignal.value.trim();
          final server = override.isNotEmpty ? override : roomServerUrl;
          return _SettingItem(
            title: 'Сервер комнат',
            subtitle: server.isEmpty
                ? 'Не задан'
                : (override.isNotEmpty
                      ? '$server (свой)'
                      : 'Сервер по умолчанию'),
            icon: Icons.dns_rounded,
            onTap: () => RoomServerDialog.show(context),
          );
        },
      ),
    ];
  }

  List<Widget> _buildPlayback() {
    return [
      const _SectionTitle(title: 'Воспроизведение'),
      const SizedBox(height: 20),
      SignalBuilder(
        builder: (context) {
          final enabled = crossfadeEnabledSignal.value;
          return _SettingItem(
            title: 'Кроссфейд',
            subtitle: 'Плавный переход между треками',
            icon: Icons.graphic_eq_rounded,
            onTap: () => unawaited(_saveCrossfade(!enabled)),
            trailing: Switch(
              value: enabled,
              onChanged: (value) => unawaited(_saveCrossfade(value)),
            ),
          );
        },
      ),
      SignalBuilder(
        builder: (context) {
          final enabled = aiContentReductionSignal.value;
          return _SettingItem(
            title: 'Меньше ИИ',
            subtitle: 'Меньше сгенерированных ИИ треков в рекомендациях',
            icon: Icons.auto_awesome_rounded,
            onTap: () => unawaited(_saveAiContentReduction(!enabled)),
            trailing: Switch(
              value: enabled,
              onChanged: (value) => unawaited(_saveAiContentReduction(value)),
            ),
          );
        },
      ),
    ];
  }

  Future<void> _saveCrossfade(bool enabled) async {
    crossfadeEnabledSignal.value = enabled;
    await runRustAction(
      (ctx) => simple.setCrossfade(ctx: ctx, enabled: enabled),
    );
  }

  List<Widget> _buildFckCensor() {
    return [
      const _SectionTitle(title: 'FckCensor'),
      const SizedBox(height: 20),
      SignalBuilder(
        builder: (context) {
          final enabled = fckEnabledSignal.value;
          return _SettingItem(
            title: 'Подмены без цензуры',
            subtitle:
                'Автоматическая подмена треков, альбомов и аудио по списку FckCensorData',
            icon: Icons.swap_horiz_rounded,
            onTap: () => unawaited(_saveFckEnabled(!enabled)),
            trailing: Switch(
              value: enabled,
              onChanged: (value) => unawaited(_saveFckEnabled(value)),
            ),
          );
        },
      ),
      SignalBuilder(
        builder: (context) {
          final enabled = fckLiteModeSignal.value;
          return _SettingItem(
            title: 'Упрощённый режим',
            subtitle: 'Подменивать только аудио, без названий и обложек',
            icon: Icons.headphones_rounded,
            onTap: () => unawaited(_saveFckLiteMode(!enabled)),
            trailing: Switch(
              value: enabled,
              onChanged: (value) => unawaited(_saveFckLiteMode(value)),
            ),
          );
        },
      ),
      SignalBuilder(
        builder: (context) {
          final info = _fckInfoSignal.value;
          return _SettingItem(
            title: 'Обновить список автоматических подмен',
            subtitle: info.map(
              data: (d) =>
                  'Треков: ${d.remoteTracks} · альбомов: ${d.remoteAlbums} · аудио: ${d.remoteAudios}',
              error: (e, s) => 'Не удалось загрузить информацию',
              loading: () => 'Загрузка…',
            ),
            icon: Icons.refresh_rounded,
            onTap: () => unawaited(_refreshFckList()),
          );
        },
      ),
    ];
  }

  Future<void> _saveFckEnabled(bool enabled) async {
    fckEnabledSignal.value = enabled;
    final ok = await runRustAction(
      (ctx) => simple.setFckEnabled(ctx: ctx, enabled: enabled),
    );
    if (!ok) fckEnabledSignal.value = !enabled;
    unawaited(_fckInfoSignal.refresh());
  }

  Future<void> _saveFckLiteMode(bool enabled) async {
    fckLiteModeSignal.value = enabled;
    final ok = await runRustAction(
      (ctx) => simple.setFckLiteMode(ctx: ctx, enabled: enabled),
    );
    if (!ok) fckLiteModeSignal.value = !enabled;
  }

  Future<void> _refreshFckList() async {
    final ok = await runRustAction(
      (ctx) => simple.refreshFckRemoteList(ctx: ctx),
    );
    unawaited(_fckInfoSignal.refresh());
    if (!mounted) return;
    if (ok) {
      showAppSuccess('Список автоматических подмен обновлён');
    } else {
      showAppError('Не удалось обновить список подмен');
    }
  }

  Future<void> _saveAiContentReduction(bool enabled) async {
    aiContentReductionSignal.value = enabled;
    await runRustAction(
      (ctx) => simple.setAiContentReduction(ctx: ctx, enabled: enabled),
    );
  }

  List<Widget> _buildDesktopAppearance() {
    return [
      const _SectionTitle(title: 'Горячие клавиши'),
      const SizedBox(height: 20),
      _SettingItem(
        title: 'Управление горячими клавишами',
        subtitle: 'Глобальные сочетания клавиш, работающие вне окна',
        icon: Icons.keyboard_command_key_rounded,
        onTap: () => showDialog<void>(
          context: context,
          builder: (context) => const _GlobalHotkeysDialog(),
        ),
      ),
      const SizedBox(height: 32),
      const _SectionTitle(title: 'Внешний вид'),
      const SizedBox(height: 20),
      SignalBuilder(
        builder: (context) {
          final enabled = _customTitlebarSignal.value;
          return _SettingItem(
            title: 'Собственная рамка окна',
            subtitle: 'Отключает стандартную рамку ОС',
            icon: Icons.web_asset_rounded,
            onTap: () =>
                unawaited(_toggleCustomTitlebar(!(enabled.value ?? false))),
            trailing: Switch(
              value: enabled.value ?? false,
              onChanged: (v) => unawaited(_toggleCustomTitlebar(v)),
            ),
          );
        },
      ),
      const SizedBox(height: 8),
      SignalBuilder(
        builder: (context) {
          final enabled = _autoHideNavbarSignal.value;
          return _SettingItem(
            title: 'Скрывать боковую панель',
            subtitle: 'Автоматически скрывать навигацию на главном экране',
            icon: Icons.vertical_split_rounded,
            onTap: () =>
                unawaited(_toggleAutoHideNavbar(!(enabled.value ?? false))),
            trailing: Switch(
              value: enabled.value ?? false,
              onChanged: (v) => unawaited(_toggleAutoHideNavbar(v)),
            ),
          );
        },
      ),
    ];
  }

  List<Widget> _buildDesktopIntegrations() {
    return [
      const _SectionTitle(title: 'Интеграции'),
      const SizedBox(height: 20),
      SignalBuilder(
        builder: (context) {
          final enabled = _discordRpcSignal.value;
          return _SettingItem(
            title: 'Discord Rich Presence',
            subtitle: 'Показывать текущий трек в статусе Discord',
            icon: Icons.discord_rounded,
            onTap: () => unawaited(_toggleDiscordRpc(!(enabled.value ?? true))),
            trailing: Switch(
              value: enabled.value ?? true,
              onChanged: (v) => unawaited(_toggleDiscordRpc(v)),
            ),
          );
        },
      ),
      const SizedBox(height: 32),
      const _SectionTitle(title: 'Система'),
      const SizedBox(height: 20),
      SignalBuilder(
        builder: (context) {
          final enabled = _closeToTraySignal.value;
          return _SettingItem(
            title: 'Сворачивать в трей при закрытии',
            subtitle: 'При нажатии на крестик приложение будет скрыто в трей',
            icon: Icons.window_rounded,
            onTap: () =>
                unawaited(_toggleCloseToTray(!(enabled.value ?? true))),
            trailing: Switch(
              value: enabled.value ?? true,
              onChanged: (v) => unawaited(_toggleCloseToTray(v)),
            ),
          );
        },
      ),
      const SizedBox(height: 8),
      _SettingItem(
        title: 'Открыть папку логов',
        subtitle: 'Открыть папку с файлом журнала приложения для диагностики',
        icon: Icons.folder_open_rounded,
        onTap: () => unawaited(_openLogFolder()),
      ),
    ];
  }

  List<Widget> _buildCache() {
    return [
      const _SectionTitle(title: 'Кэш'),
      const SizedBox(height: 20),
      SignalBuilder(
        builder: (context) {
          final size = _cacheSizeSignal.value;
          return _SettingItem(
            title: 'Очистить кэш изображений и данных',
            subtitle: size.map(
              data: (d) => 'Занято: ${_formatBytes(d)}',
              error: (e, s) => 'Ошибка при получении размера',
              loading: () => 'Подсчет...',
            ),
            icon: Icons.image_not_supported_rounded,
            onTap: () => unawaited(_clearCache()),
          );
        },
      ),
      const SizedBox(height: 8),
      SignalBuilder(
        builder: (context) {
          final size = _trackCacheSizeSignal.value;
          return _SettingItem(
            title: 'Удалить скачанные треки',
            subtitle: size.map(
              data: (d) => 'Занято: ${_formatBytes(d)}',
              error: (e, s) => 'Ошибка при получении размера',
              loading: () => 'Подсчет...',
            ),
            icon: Icons.music_off_rounded,
            onTap: () => unawaited(_clearTrackCache()),
          );
        },
      ),
    ];
  }

  List<Widget> _buildAbout() {
    return [
      const _SectionTitle(title: 'О приложении'),
      const SizedBox(height: 20),
      _AboutAppCard(versionSignal: _versionSignal),
      const SizedBox(height: 8),
      SignalBuilder(
        builder: (context) {
          final enabled = _updateCheckSignal.value;
          return _SettingItem(
            title: 'Проверка обновлений при запуске',
            subtitle: 'Проверять наличие новых версий на GitHub при запуске',
            icon: Icons.system_update_rounded,
            onTap: () =>
                unawaited(_toggleUpdateCheck(!(enabled.value ?? true))),
            trailing: Switch(
              value: enabled.value ?? true,
              onChanged: (v) => unawaited(_toggleUpdateCheck(v)),
            ),
          );
        },
      ),
    ];
  }
}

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

class _SectionTitle extends StatelessWidget {
  final String title;

  const _SectionTitle({required this.title});

  @override
  Widget build(BuildContext context) {
    final isNarrow = context.isNarrow;
    return Text(
      title,
      style: TextStyle(
        color: Theme.of(context).colorScheme.primary,
        fontSize: isNarrow ? 20 : 24,
        fontWeight: FontWeight.w800,
      ),
    );
  }
}

class _AboutAppCard extends StatelessWidget {
  static const String _repoUrl = 'https://github.com/DarkPlayOff/YAYMA';

  final FutureSignal<String> versionSignal;

  const _AboutAppCard({required this.versionSignal});

  Future<void> _openRepo() async {
    final uri = Uri.parse(_repoUrl);
    try {
      if (await canLaunchUrl(uri)) {
        await launchUrl(uri, mode: LaunchMode.externalApplication);
        return;
      }
    } on Object catch (e) {
      appLog(AppLogLevel.warn, 'error opening repository page: $e');
    }
    showAppError('Не удалось открыть страницу проекта');
  }

  Widget _chip(
    BuildContext context, {
    required IconData icon,
    required String label,
    required Color foreground,
    required Color background,
    required Color border,
  }) {
    return Container(
      padding: const EdgeInsets.symmetric(horizontal: 10, vertical: 5),
      decoration: BoxDecoration(
        color: background,
        borderRadius: BorderRadius.circular(AppRadius.full),
        border: Border.all(color: border),
      ),
      child: Row(
        mainAxisSize: MainAxisSize.min,
        children: [
          Icon(icon, size: 14, color: foreground),
          const SizedBox(width: 6),
          Text(
            label,
            style: TextStyle(
              color: foreground,
              fontSize: 12,
              fontWeight: FontWeight.w700,
            ),
          ),
        ],
      ),
    );
  }

  @override
  Widget build(BuildContext context) {
    final cs = Theme.of(context).colorScheme;
    final isNarrow = context.isNarrow;
    final logoSize = isNarrow ? 56.0 : 68.0;

    return SizedBox(
      width: double.infinity,
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Row(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              _buildLogo(context, logoSize),
              SizedBox(width: isNarrow ? 12 : 20),
              Expanded(child: _buildTitleBlock(context, isNarrow)),
              SizedBox(width: isNarrow ? 4 : 16),
              _buildRepoButton(isNarrow),
            ],
          ),
          const SizedBox(height: 18),
          Divider(height: 1, color: cs.onSurface.withValues(alpha: 0.08)),
          const SizedBox(height: 12),
          _buildDisclaimer(context),
        ],
      ),
    );
  }

  Widget _buildLogo(BuildContext context, double logoSize) {
    final cs = Theme.of(context).colorScheme;
    return Container(
      padding: const EdgeInsets.all(7),
      decoration: BoxDecoration(
        color: cs.surfaceContainerHighest,
        borderRadius: BorderRadius.circular(AppRadius.md),
        border: Border.all(color: cs.onSurface.withValues(alpha: 0.08)),
      ),
      child: ClipRRect(
        borderRadius: BorderRadius.circular(AppRadius.sm),
        child: Image.asset(
          'assets/icons/logo.webp',
          width: logoSize,
          height: logoSize,
          fit: BoxFit.cover,
          errorBuilder: (context, error, stackTrace) => SizedBox(
            width: logoSize,
            height: logoSize,
            child: Icon(
              Icons.graphic_eq_rounded,
              size: logoSize * 0.6,
              color: cs.primary,
            ),
          ),
        ),
      ),
    );
  }

  Widget _buildTitleBlock(BuildContext context, bool isNarrow) {
    final cs = Theme.of(context).colorScheme;
    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        Text(
          'YAYMA',
          style: TextStyle(
            color: cs.onSurface,
            fontSize: isNarrow ? 24 : 30,
            fontWeight: FontWeight.w900,
            letterSpacing: -1,
            height: 1.05,
          ),
        ),
        const SizedBox(height: 4),
        Text(
          'Yet Another Yandex Music App',
          style: TextStyle(
            color: cs.onSurfaceVariant,
            fontSize: isNarrow ? 13 : 14,
            fontWeight: FontWeight.w500,
          ),
        ),
        const SizedBox(height: 12),
        Wrap(
          spacing: 8,
          runSpacing: 8,
          crossAxisAlignment: WrapCrossAlignment.center,
          children: [
            SignalBuilder(
              builder: (context) {
                return _chip(
                  context,
                  icon: Icons.verified_rounded,
                  label: versionSignal.value.map(
                    data: (v) => 'Версия $v',
                    error: (e, s) => 'Версия неизвестна',
                    loading: () => 'Версия…',
                  ),
                  foreground: cs.primary,
                  background: cs.primary.withValues(alpha: 0.14),
                  border: cs.primary.withValues(alpha: 0.30),
                );
              },
            ),
          ],
        ),
      ],
    );
  }

  Widget _buildRepoButton(bool isNarrow) {
    if (isNarrow) {
      return IconButton.filledTonal(
        onPressed: () => unawaited(_openRepo()),
        icon: const Icon(
          Icons.code_rounded,
          size: 20,
          semanticLabel: 'Страница проекта на GitHub',
        ),
      );
    }
    return M3EOutlinedButton.icon(
      onPressed: () => unawaited(_openRepo()),
      icon: const Icon(Icons.code_rounded, size: 18),
      label: const Text('GitHub'),
    );
  }

  Widget _buildDisclaimer(BuildContext context) {
    final cs = Theme.of(context).colorScheme;
    return Row(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        Icon(Icons.info_outline_rounded, size: 16, color: cs.onSurfaceVariant),
        const SizedBox(width: 8),
        Expanded(
          child: Text(
            'YAYMA — независимый проект с открытым исходным кодом и не '
            'связан с Яндексом.',
            style: TextStyle(
              color: cs.onSurfaceVariant.withValues(alpha: 0.8),
              fontSize: 12,
              height: 1.4,
            ),
          ),
        ),
      ],
    );
  }
}

class _SettingItem extends StatelessWidget {
  final String title;
  final String subtitle;
  final IconData icon;
  final VoidCallback onTap;
  final Widget? trailing;

  const _SettingItem({
    required this.title,
    required this.subtitle,
    required this.icon,
    required this.onTap,
    this.trailing,
  });

  @override
  Widget build(BuildContext context) {
    final primaryColor = Theme.of(context).colorScheme.primary;
    final onSurfaceVariant = Theme.of(context).colorScheme.onSurfaceVariant;
    final onSurface = Theme.of(context).colorScheme.onSurface;
    final isNarrow = context.isNarrow;
    return InkWell(
      onTap: onTap,
      onHover: (_) {},
      hoverColor: onSurface.withValues(alpha: 0.06),
      borderRadius: BorderRadius.circular(AppRadius.sm),
      child: Padding(
        padding: EdgeInsets.symmetric(
          horizontal: isNarrow ? 8 : 12,
          vertical: isNarrow ? 8 : 10,
        ),
        child: Row(
          children: [
            Container(
              padding: EdgeInsets.all(isNarrow ? 8 : 10),
              decoration: BoxDecoration(
                color: primaryColor.withValues(alpha: 0.1),
                borderRadius: BorderRadius.circular(AppRadius.sm),
              ),
              child: Icon(icon, color: primaryColor, size: isNarrow ? 20 : 22),
            ),
            SizedBox(width: isNarrow ? 12 : 16),
            Expanded(
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  Text(
                    title,
                    style: TextStyle(
                      color: onSurface,
                      fontSize: isNarrow ? 15 : 16,
                      fontWeight: FontWeight.w600,
                    ),
                  ),
                  const SizedBox(height: 3),
                  Text(
                    subtitle,
                    style: TextStyle(
                      color: onSurfaceVariant,
                      fontSize: isNarrow ? 12 : 14,
                    ),
                    maxLines: 2,
                    overflow: TextOverflow.ellipsis,
                  ),
                ],
              ),
            ),
            SizedBox(width: isNarrow ? 8 : 12),
            trailing ??
                Icon(
                  Icons.chevron_right_rounded,
                  color: onSurfaceVariant,
                  size: isNarrow ? 22 : 24,
                ),
          ],
        ),
      ),
    );
  }
}
