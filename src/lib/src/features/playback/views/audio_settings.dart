import 'dart:async';

import 'package:m3e_core/m3e_core.dart';
import 'package:material_ui/material_ui.dart';
import 'package:signals_flutter/signals_flutter.dart';
import 'package:yayma/src/features/core/views/widgets/smooth_scroll.dart';
import 'package:yayma/src/features/core/views/widgets/ui_components.dart';
import 'package:yayma/src/features/playback/providers/playback_provider.dart';
import 'package:yayma/src/rust_models.dart';

part 'audio_settings_effects.dart';
part 'audio_settings_eq.dart';

class AudioSettingsDialog extends StatefulWidget {
  final bool bottomSheet;

  const AudioSettingsDialog({super.key, this.bottomSheet = false});

  @override
  State<AudioSettingsDialog> createState() => _AudioSettingsDialogState();
}

class _AudioSettingsDialogState extends State<AudioSettingsDialog> {
  int _activeTab = 0; // 0: EQ, 1: FX

  @override
  Widget build(BuildContext context) {
    return SignalBuilder(
      builder: (context) {
        final cs = Theme.of(context).colorScheme;
        final tabs = [
          const Tab(text: 'Эквалайзер'),
          const Tab(text: 'Эффекты'),
        ];

        if (widget.bottomSheet) {
          return DraggableScrollableSheet(
            initialChildSize: 0.7,
            minChildSize: 0.4,
            maxChildSize: 0.9,
            snap: true,
            expand: false,
            builder: (context, scrollController) {
              return DefaultTabController(
                length: 2,
                child: Column(
                  children: [
                    const SizedBox(height: 12),
                    Container(
                      width: 32,
                      height: 4,
                      decoration: BoxDecoration(
                        color: cs.onSurface.withValues(alpha: 0.24),
                        borderRadius: BorderRadius.circular(2),
                      ),
                    ),
                    const SizedBox(height: 12),
                    Padding(
                      padding: const EdgeInsets.symmetric(horizontal: 12),
                      child: TabBar(
                        onTap: (i) => setState(() => _activeTab = i),
                        indicator: UnderlineTabIndicator(
                          borderRadius: BorderRadius.circular(4),
                          borderSide: BorderSide(
                            width: 3,
                            color: accentColorSignal.value,
                          ),
                        ),
                        splashBorderRadius: BorderRadius.circular(12),
                        labelColor: cs.onSurface,
                        unselectedLabelColor: cs.onSurface.withValues(
                          alpha: 0.38,
                        ),
                        tabs: tabs,
                      ),
                    ),
                    const SizedBox(height: 1),
                    Divider(
                      height: 1,
                      color: cs.onSurface.withValues(alpha: 0.1),
                    ),
                    const Expanded(
                      child: Padding(
                        padding: EdgeInsets.symmetric(horizontal: 20),
                        child: TabBarView(
                          physics: NeverScrollableScrollPhysics(),
                          children: [_EqualizerView(), _EffectsView()],
                        ),
                      ),
                    ),
                    if (_activeTab == 0)
                      M3ETextButton(
                        onPressed: () =>
                            unawaited(PlaybackController.resetEqualizer()),
                        child: Text(
                          'Сбросить',
                          style: TextStyle(color: cs.error),
                        ),
                      ),
                  ],
                ),
              );
            },
          );
        }

        return DefaultTabController(
          length: 2,
          child: AppDialog(
            titlePadding: EdgeInsets.zero,
            titleWidget: Column(
              children: [
                Padding(
                  padding: const EdgeInsets.fromLTRB(24, 20, 24, 8),
                  child: Row(
                    children: [
                      Text(
                        'Настройки звука',
                        style: TextStyle(
                          color: cs.onSurface,
                          fontWeight: FontWeight.w900,
                        ),
                      ),
                    ],
                  ),
                ),
                TabBar(
                  onTap: (i) => setState(() => _activeTab = i),
                  indicator: UnderlineTabIndicator(
                    borderRadius: BorderRadius.circular(4),
                    borderSide: BorderSide(
                      width: 3,
                      color: accentColorSignal.value,
                    ),
                  ),
                  splashBorderRadius: BorderRadius.circular(12),
                  labelColor: cs.onSurface,
                  unselectedLabelColor: cs.onSurface.withValues(alpha: 0.38),
                  tabs: tabs,
                ),
              ],
            ),
            content: const SizedBox(
              width: 700,
              height: 450,
              child: TabBarView(
                physics: NeverScrollableScrollPhysics(),
                children: [_EqualizerView(), _EffectsView()],
              ),
            ),
            actions: [
              if (_activeTab == 0)
                M3ETextButton(
                  onPressed: () =>
                      unawaited(PlaybackController.resetEqualizer()),
                  child: Text('Сбросить', style: TextStyle(color: cs.error)),
                ),
              M3ETextButton(
                onPressed: () => Navigator.pop(context),
                child: const Text('Закрыть'),
              ),
            ],
          ),
        );
      },
    );
  }
}

class EqualizerDialog extends StatelessWidget {
  const EqualizerDialog({super.key});

  @override
  Widget build(BuildContext context) {
    return const AudioSettingsDialog();
  }
}
