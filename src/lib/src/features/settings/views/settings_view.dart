import 'dart:async';

import 'package:file_picker/file_picker.dart';
import 'package:flutter/services.dart';
import 'package:m3e_core/m3e_core.dart';
import 'package:material_ui/material_ui.dart';
import 'package:path_provider/path_provider.dart';
import 'package:signals_flutter/signals_flutter.dart';
import 'package:url_launcher/url_launcher.dart';
import 'package:yayma/src/app/app_platform.dart';
import 'package:yayma/src/app/session.dart';
import 'package:yayma/src/features/core/providers/navigation_provider.dart';
import 'package:yayma/src/features/core/providers/notification_provider.dart';
import 'package:yayma/src/features/core/providers/visual_effects_provider.dart';
import 'package:yayma/src/features/core/services/app_logger.dart';
import 'package:yayma/src/features/core/services/global_hotkey_service.dart';
import 'package:yayma/src/features/core/services/rust_bridge.dart';
import 'package:yayma/src/features/core/theme/app_tokens.dart';
import 'package:yayma/src/features/core/views/widgets/responsive.dart';
import 'package:yayma/src/features/core/views/widgets/rust_cached_image.dart';
import 'package:yayma/src/features/core/views/widgets/smooth_scroll.dart';
import 'package:yayma/src/features/core/views/widgets/ui_components.dart';
import 'package:yayma/src/features/library/providers/library_provider.dart';
import 'package:yayma/src/features/playback/providers/playback_provider.dart';
import 'package:yayma/src/features/rooms/providers/room_provider.dart';
import 'package:yayma/src/features/settings/views/lyrics_providers_dialog.dart';
import 'package:yayma/src/features/settings/views/room_server_dialog.dart';
import 'package:yayma/src/rust/api/bootstrap.dart';
import 'package:yayma/src/rust/api/settings.dart';
import 'package:yayma/src/rust_models.dart' show SpoofInfoDto;

part 'settings_hotkeys.dart';
part 'settings_sections.dart';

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
      return await ctx.getDownloadPath();
    });
    _cacheSizeSignal = futureSignal(() async {
      final ctx = appContextSignal.value;
      if (ctx == null) return 0;
      return await ctx.getCacheSize();
    });
    _trackCacheSizeSignal = futureSignal(() async {
      final ctx = appContextSignal.value;
      if (ctx == null) return 0;
      return await ctx.getTrackCacheSize();
    });
    _versionSignal = futureSignal(() async {
      return await getAppVersion();
    });
    _discordRpcSignal = futureSignal(() async {
      final ctx = appContextSignal.value;
      if (ctx == null) return false;
      return ctx.discordRpcEnabled;
    });
    _customTitlebarSignal = futureSignal(() async {
      final ctx = appContextSignal.value;
      if (ctx == null) return true;
      return await ctx.customTitlebarEnabled();
    });
    _autoHideNavbarSignal = futureSignal(
      () => Future.syncValue(autoHideNavbarSignal.value),
    );
    _closeToTraySignal = futureSignal(
      () => Future.syncValue(closeToTraySignal.value),
    );
    _updateCheckSignal = futureSignal(() async {
      final ctx = appContextSignal.value;
      if (ctx == null) return true;
      return await ctx.updateCheckEnabled();
    });
    _fckInfoSignal = futureSignal(() async {
      return await spoofInfo();
    });
  }

  Future<void> _toggleDiscordRpc(bool enabled) async {
    final ok = await runRustAction(
      (ctx) => ctx.setDiscordRpcEnabled(enabled: enabled),
    );
    if (ok) unawaited(_discordRpcSignal.refresh());
  }

  Future<void> _toggleCustomTitlebar(bool enabled) async {
    final ok = await runRustAction(
      (ctx) => ctx.setCustomTitlebarEnabled(enabled: enabled),
    );
    if (!ok) return;
    unawaited(_customTitlebarSignal.refresh());
    showAppSuccess('Изменения вступят в силу после перезапуска приложения');
  }

  Future<void> _toggleAutoHideNavbar(bool enabled) async {
    final ok = await runRustAction(
      (ctx) => ctx.setAutoHideNavbarEnabled(enabled: enabled),
    );
    if (!ok) return;
    autoHideNavbarSignal.value = enabled;
    unawaited(_autoHideNavbarSignal.refresh());
  }

  Future<void> _toggleCloseToTray(bool enabled) async {
    final ok = await runRustAction(
      (ctx) => ctx.setCloseToTrayEnabled(enabled: enabled),
    );
    if (!ok) return;
    closeToTraySignal.value = enabled;
    unawaited(_closeToTraySignal.refresh());
  }

  Future<void> _toggleUpdateCheck(bool enabled) async {
    final ok = await runRustAction(
      (ctx) => ctx.setUpdateCheckEnabled(enabled: enabled),
    );
    if (ok) unawaited(_updateCheckSignal.refresh());
  }

  Future<void> _toggleVibeVisibility(bool enabled) async {
    vibeVisibleSignal.value = enabled;
    await runRustAction((ctx) => ctx.setVibeAnimationEnabled(enabled: enabled));
  }

  Future<void> _saveVibeRenderScale(double scale) async {
    final normalized = scale.clamp(minVibeRenderScale, maxVibeRenderScale);
    vibeRenderScaleSignal.value = normalized;
    await runRustAction((ctx) => ctx.setVibeRenderScale(scale: normalized));
  }

  Future<void> _saveVibeWaveScale(double scale) async {
    final normalized = scale.clamp(minVibeWaveScale, maxVibeWaveScale);
    vibeWaveScaleSignal.value = normalized;
    await runRustAction((ctx) => ctx.setVibeWaveScale(scale: normalized));
  }

  Future<void> _saveVibeStyle(VibeStyle style) async {
    vibeStyleSignal.value = style;
    await runRustAction((ctx) => ctx.setVibeStyle(style: style));
  }

  String _vibeStyleSubtitle(VibeStyle style) => switch (style) {
    VibeStyle.aurora => 'Северное сияние: мягкие полосы света в цветах обложки',
    VibeStyle.wave => 'Волна: пульсирующие пятна света в такт музыке',
    VibeStyle.snow => 'Снег: падающие хлопья',
  };

  Future<void> _pickPath() async {
    final uri = await FilePicker.pickDirectory();
    if (uri == null) return;
    // Rust stores a plain filesystem path; Android's content:// tree URI
    // can't be used as one, so reject it instead of saving a broken path.
    if (uri.scheme != 'file') {
      showAppError('На Android выбор папки пока не поддерживается');
      return;
    }
    final result = uri.toFilePath();
    final ok = await runRustAction((ctx) => ctx.setDownloadPath(path: result));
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
    final ok = await runRustAction((ctx) => ctx.clearCache());
    if (!ok) return;
    RustCachedImage.clearPathCache();
    unawaited(_cacheSizeSignal.refresh());
    showAppSuccess('Кэш успешно очищен');
  }

  Future<void> _clearTrackCache() async {
    final ok = await runRustAction((ctx) => ctx.clearTrackCache());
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
}
