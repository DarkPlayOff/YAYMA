part of 'settings_view.dart';

extension _SettingsSections on _SettingsViewState {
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
      if (!AppPlatform.isMobile) ...[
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
        SignalBuilder(
          builder: (context) {
            if (vibeStyleSignal.value != VibeStyle.wave) {
              return const SizedBox.shrink();
            }
            final scale = vibeWaveScaleSignal.value;
            return _SettingItem(
              title: 'Размер шейдера',
              subtitle: 'Чем больше, тем крупнее пятна света',
              icon: Icons.zoom_in_rounded,
              onTap: () {},
              trailing: SizedBox(
                width: isNarrow ? 120 : 200,
                child: M3ESlider(
                  value: scale,
                  min: minVibeWaveScale,
                  max: maxVibeWaveScale,
                  divisions: 6,
                  label: '${(scale * 100).round()}%',
                  onChanged: vibeVisibleSignal.value
                      ? (value) {
                          vibeWaveScaleSignal.value = value;
                        }
                      : null,
                  onChangeEnd: (value) => unawaited(_saveVibeWaveScale(value)),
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
          final server = override.isNotEmpty
              ? override
              : roomServerDefaultSignal.value;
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
    await runRustAction((ctx) => ctx.setCrossfade(enabled: enabled));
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
      (ctx) => ctx.setSpoofEnabled(enabled: enabled),
    );
    if (!ok) fckEnabledSignal.value = !enabled;
    unawaited(_fckInfoSignal.refresh());
  }

  Future<void> _saveFckLiteMode(bool enabled) async {
    fckLiteModeSignal.value = enabled;
    final ok = await runRustAction(
      (ctx) => ctx.setSpoofLiteMode(enabled: enabled),
    );
    if (!ok) fckLiteModeSignal.value = !enabled;
  }

  Future<void> _refreshFckList() async {
    final ok = await runRustAction((ctx) => ctx.refreshSpoofRemoteList());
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
    await runRustAction((ctx) => ctx.setAiContentReduction(enabled: enabled));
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
