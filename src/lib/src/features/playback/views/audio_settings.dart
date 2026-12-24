import 'dart:async';

import 'package:m3e_core/m3e_core.dart';
import 'package:material_ui/material_ui.dart';
import 'package:signals_flutter/signals_flutter.dart';
import 'package:yayma/src/features/core/views/widgets/common_ui.dart';
import 'package:yayma/src/features/core/views/widgets/smooth_scroll.dart';
import 'package:yayma/src/features/playback/providers/playback_provider.dart';
import 'package:yayma/src/rust_models.dart';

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

class _EqualizerView extends StatelessWidget {
  const _EqualizerView();

  // Height reserved above each slider for the gain value, and below for the
  // frequency label. Kept in sync across the ruler, grid and bands so they
  // stay aligned regardless of screen size.
  static const double _gainBlockHeight = 24;
  static const double _freqBlockHeight = 22;

  @override
  Widget build(BuildContext context) {
    return SignalBuilder(
      builder: (context) {
        final cs = Theme.of(context).colorScheme;
        final eq = equalizerSignal.value;
        if (eq == null) {
          return const Center(child: M3ELoadingIndicator());
        }

        final accent = accentColorSignal.value;
        final enabled = eq.enabled;

        return Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            _buildHeader(context, accent, enabled),
            Expanded(
              child: AnimatedOpacity(
                opacity: enabled ? 1 : 0.45,
                duration: const Duration(milliseconds: 200),
                child: Container(
                  padding: const EdgeInsets.fromLTRB(10, 18, 12, 8),
                  decoration: BoxDecoration(
                    color: cs.onSurface.withValues(alpha: 0.03),
                    borderRadius: BorderRadius.circular(18),
                    border: Border.all(
                      color: cs.onSurface.withValues(alpha: 0.05),
                    ),
                  ),
                  child: Row(
                    crossAxisAlignment: CrossAxisAlignment.stretch,
                    children: [
                      _buildGainRuler(context),
                      const SizedBox(width: 8),
                      Expanded(
                        child: LayoutBuilder(
                          builder: (context, constraints) {
                            const minBandWidth = 38.0;
                            final bandCount = eq.bands.length;
                            final needsScroll =
                                constraints.maxWidth < minBandWidth * bandCount;

                            final bandsRow = Row(
                              children: eq.bands.map((band) {
                                final child = _buildBand(
                                  context,
                                  band,
                                  accent,
                                  enabled,
                                );
                                return needsScroll
                                    ? SizedBox(
                                        width: minBandWidth,
                                        child: child,
                                      )
                                    : Expanded(child: child);
                              }).toList(),
                            );

                            final content = Stack(
                              children: [
                                Positioned.fill(
                                  child: _buildGrid(context, accent),
                                ),
                                bandsRow,
                              ],
                            );

                            if (!needsScroll) return content;

                            return SingleChildScrollView(
                              scrollDirection: Axis.horizontal,
                              child: SizedBox(
                                width: minBandWidth * bandCount,
                                height: constraints.maxHeight,
                                child: content,
                              ),
                            );
                          },
                        ),
                      ),
                    ],
                  ),
                ),
              ),
            ),
          ],
        );
      },
    );
  }

  Widget _buildHeader(BuildContext context, Color accent, bool enabled) {
    final cs = Theme.of(context).colorScheme;
    return Container(
      margin: const EdgeInsets.symmetric(vertical: 16),
      padding: const EdgeInsets.fromLTRB(16, 8, 10, 8),
      decoration: BoxDecoration(
        color: cs.onSurface.withValues(alpha: 0.04),
        borderRadius: BorderRadius.circular(14),
        border: Border.all(color: cs.onSurface.withValues(alpha: 0.06)),
      ),
      child: Row(
        children: [
          Icon(
            Icons.graphic_eq_rounded,
            size: 22,
            color: enabled ? accent : cs.onSurface.withValues(alpha: 0.3),
          ),
          const SizedBox(width: 14),
          Expanded(
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Text(
                  'Эквалайзер',
                  style: TextStyle(
                    color: cs.onSurface,
                    fontWeight: FontWeight.w600,
                    fontSize: 15,
                  ),
                ),
                const SizedBox(height: 2),
                Text(
                  enabled ? 'Активен' : 'Выключен',
                  style: TextStyle(
                    color: enabled
                        ? accent
                        : cs.onSurface.withValues(alpha: 0.38),
                    fontSize: 11,
                  ),
                ),
              ],
            ),
          ),
          Switch(
            value: enabled,
            onChanged: (val) =>
                unawaited(PlaybackController.setEqualizerEnabled(enabled: val)),
            activeThumbColor: accent,
          ),
        ],
      ),
    );
  }

  Widget _buildGainRuler(BuildContext context) {
    final cs = Theme.of(context).colorScheme;
    const labels = ['+12', '+6', '0', '-6', '-12'];
    return SizedBox(
      width: 30,
      child: Column(
        children: [
          const SizedBox(height: _gainBlockHeight),
          Expanded(
            child: Column(
              mainAxisAlignment: MainAxisAlignment.spaceBetween,
              crossAxisAlignment: CrossAxisAlignment.end,
              children: labels
                  .map(
                    (t) => Text(
                      t,
                      style: TextStyle(
                        fontSize: 9,
                        color: cs.onSurface.withValues(alpha: 0.3),
                        fontFeatures: const [FontFeature.tabularFigures()],
                      ),
                    ),
                  )
                  .toList(),
            ),
          ),
          const SizedBox(height: _freqBlockHeight),
        ],
      ),
    );
  }

  Widget _buildGrid(BuildContext context, Color accent) {
    final cs = Theme.of(context).colorScheme;
    return Column(
      children: [
        const SizedBox(height: _gainBlockHeight),
        Expanded(
          child: Column(
            mainAxisAlignment: MainAxisAlignment.spaceBetween,
            children: List.generate(5, (i) {
              final isZero = i == 2;
              return Container(
                height: 1,
                color: isZero
                    ? accent.withValues(alpha: 0.28)
                    : cs.onSurface.withValues(alpha: 0.05),
              );
            }),
          ),
        ),
        const SizedBox(height: _freqBlockHeight),
      ],
    );
  }

  Widget _buildBand(
    BuildContext context,
    BandDto band,
    Color accent,
    bool enabled,
  ) {
    final cs = Theme.of(context).colorScheme;
    final gain = band.gainDb.clamp(-12.0, 12.0);

    return Column(
      children: [
        SizedBox(
          height: _gainBlockHeight,
          child: _EqGainLabel(
            key: ValueKey(band.index),
            gain: gain,
            accent: accent,
            enabled: enabled,
            onChanged: (val) =>
                unawaited(PlaybackController.setEqualizerBand(band.index, val)),
          ),
        ),
        Expanded(
          child: M3ESlider(
            orientation: Axis.vertical,
            value: gain,
            min: -12,
            max: 12,
            enabled: enabled,
            decoration: M3ESliderDecoration(
              colors: M3ESliderColors(
                thumbColor: enabled
                    ? accent
                    : cs.onSurface.withValues(alpha: 0.38),
                disabledThumbColor: cs.onSurface.withValues(alpha: 0.38),
                activeTrackColor: accent.withValues(alpha: enabled ? 0.7 : 0.3),
                inactiveTrackColor: Theme.of(
                  context,
                ).colorScheme.onSurface.withValues(alpha: 0.12),
                disabledActiveTrackColor: accent.withValues(alpha: 0.3),
                disabledInactiveTrackColor: Theme.of(
                  context,
                ).colorScheme.onSurface.withValues(alpha: 0.12),
                activeTickColor: accent.withValues(alpha: 0.7),
                inactiveTickColor: Theme.of(
                  context,
                ).colorScheme.onSurface.withValues(alpha: 0.12),
                disabledActiveTickColor: cs.onSurface.withValues(alpha: 0.38),
                disabledInactiveTickColor: Theme.of(
                  context,
                ).colorScheme.onSurface.withValues(alpha: 0.12),
              ),
              trackHeight: 4,
              thumbWidth: 8,
              thumbHeight: 14,
            ),
            onChanged: enabled
                ? (val) => unawaited(
                    PlaybackController.setEqualizerBand(band.index, val),
                  )
                : null,
          ),
        ),
        SizedBox(
          height: _freqBlockHeight,
          child: FittedBox(
            fit: BoxFit.scaleDown,
            child: Text(
              _formatFreq(band.frequency),
              style: TextStyle(
                fontSize: 10,
                color: cs.onSurface.withValues(alpha: 0.54),
                fontWeight: FontWeight.w500,
              ),
            ),
          ),
        ),
      ],
    );
  }

  String _formatFreq(double freq) {
    if (freq >= 1000) {
      return '${(freq / 1000).toStringAsFixed(freq % 1000 == 0 ? 0 : 1)}к';
    }
    return '${freq.toInt()}';
  }
}

class _EqGainLabel extends StatefulWidget {
  final double gain;
  final Color accent;
  final bool enabled;
  final ValueChanged<double> onChanged;

  const _EqGainLabel({
    super.key,
    required this.gain,
    required this.accent,
    required this.enabled,
    required this.onChanged,
  });

  @override
  State<_EqGainLabel> createState() => _EqGainLabelState();
}

class _EqGainLabelState extends State<_EqGainLabel> {
  bool _editing = false;
  final _controller = TextEditingController();
  final _focusNode = FocusNode();

  @override
  void initState() {
    super.initState();
    _focusNode.addListener(_onFocusLost);
  }

  @override
  void dispose() {
    _focusNode.removeListener(_onFocusLost);
    _focusNode.dispose();
    _controller.dispose();
    super.dispose();
  }

  void _onFocusLost() {
    if (!_focusNode.hasFocus) _commit();
  }

  void _startEditing() {
    if (!widget.enabled || _editing) return;
    _controller.text = widget.gain.toStringAsFixed(1);
    _controller.selection = TextSelection(
      baseOffset: 0,
      extentOffset: _controller.text.length,
    );
    setState(() => _editing = true);
    WidgetsBinding.instance.addPostFrameCallback(
      (_) => _focusNode.requestFocus(),
    );
  }

  void _commit() {
    if (!_editing) return;
    var text = _controller.text.trim();
    if (text.endsWith('дБ')) {
      text = text.substring(0, text.length - 2).trim();
    }
    final parsed = double.tryParse(text.replaceAll(',', '.'));
    setState(() => _editing = false);
    _focusNode.unfocus();
    if (parsed != null && parsed.isFinite) {
      widget.onChanged(parsed.clamp(-12, 12));
    }
  }

  @override
  Widget build(BuildContext context) {
    final accent = widget.accent;
    final cs = Theme.of(context).colorScheme;
    final gain = widget.gain.clamp(-12.0, 12.0);
    final isNeutral = gain.abs() < 0.05;

    if (_editing) {
      return Padding(
        padding: const EdgeInsets.symmetric(horizontal: 2),
        child: Container(
          alignment: Alignment.center,
          padding: const EdgeInsets.symmetric(horizontal: 4, vertical: 2),
          decoration: BoxDecoration(
            color: cs.onSurface.withValues(alpha: 0.08),
            borderRadius: BorderRadius.circular(6),
            border: Border.all(color: accent.withValues(alpha: 0.4)),
          ),
          child: TextField(
            controller: _controller,
            focusNode: _focusNode,
            keyboardType: const TextInputType.numberWithOptions(
              decimal: true,
              signed: true,
            ),
            textInputAction: TextInputAction.done,
            textAlign: TextAlign.center,
            style: TextStyle(
              fontSize: 10,
              color: accent,
              fontWeight: FontWeight.w600,
              fontFeatures: const [FontFeature.tabularFigures()],
            ),
            decoration: const InputDecoration(
              isDense: true,
              border: InputBorder.none,
              contentPadding: EdgeInsets.zero,
            ),
            onSubmitted: (_) => _commit(),
          ),
        ),
      );
    }

    return GestureDetector(
      behavior: HitTestBehavior.opaque,
      onTap: _startEditing,
      child: FittedBox(
        fit: BoxFit.scaleDown,
        child: Container(
          padding: const EdgeInsets.symmetric(horizontal: 6, vertical: 2),
          decoration: BoxDecoration(
            color: isNeutral
                ? cs.onSurface.withValues(alpha: 0.05)
                : accent.withValues(alpha: 0.18),
            borderRadius: BorderRadius.circular(6),
          ),
          child: Text(
            '${gain > 0 ? '+' : ''}${gain.toStringAsFixed(1)}',
            style: TextStyle(
              fontSize: 9,
              color: isNeutral
                  ? cs.onSurfaceVariant.withValues(alpha: 0.7)
                  : accent,
              fontWeight: FontWeight.w600,
              fontFeatures: const [FontFeature.tabularFigures()],
            ),
          ),
        ),
      ),
    );
  }
}

class _EffectsView extends StatelessWidget {
  const _EffectsView();

  // Matches the effect ids registered in src/rust/src/audio/fx/init.rs.
  static const _icons = <String, IconData>{
    'chorus': Icons.waves_rounded, // layered, wavering pitch
    'lowpass': Icons.arrow_downward_rounded, // lets lows through
    'highpass': Icons.arrow_upward_rounded, // lets highs through
    'bandpass': Icons.swap_horiz_rounded, // passes a band, cuts both sides
    'notch': Icons.remove_rounded, // cuts a thin band out
    'dc_block': Icons.horizontal_rule_rounded, // flattens the DC offset
    'reverb': Icons.blur_on_rounded, // diffuse, spatial reflections
    'delay': Icons.repeat_rounded, // repeating echoes
    'compressor': Icons.compress_rounded, // squeezes dynamic range
    'overdrive': Icons.bolt_rounded, // driven/distorted signal
  };

  IconData _iconFor(String id) => _icons[id] ?? Icons.tune_rounded;

  @override
  Widget build(BuildContext context) {
    final body = SignalBuilder(
      builder: (context) {
        final effects = audioEffectsSignal.value;
        if (effects.isEmpty) {
          return const Center(child: M3ELoadingIndicator());
        }

        final accent = accentColorSignal.value;

        return ListView.separated(
          itemCount: effects.length,
          padding: const EdgeInsets.symmetric(vertical: 16),
          separatorBuilder: (context, index) => const SizedBox(height: 10),
          itemBuilder: (context, index) {
            final effect = effects[index];
            return _EffectCard(
              effect: effect,
              accent: accent,
              icon: _iconFor(effect.id),
            );
          },
        );
      },
    );
    return SmoothScroll(child: body);
  }
}

class _EffectCard extends StatefulWidget {
  final AudioEffectDto effect;
  final Color accent;
  final IconData icon;

  const _EffectCard({
    required this.effect,
    required this.accent,
    required this.icon,
  });

  @override
  State<_EffectCard> createState() => _EffectCardState();
}

class _EffectCardState extends State<_EffectCard> {
  bool _expanded = false;

  @override
  Widget build(BuildContext context) {
    final cs = Theme.of(context).colorScheme;
    final effect = widget.effect;
    final accent = widget.accent;
    final enabled = effect.enabled;

    return AnimatedContainer(
      duration: const Duration(milliseconds: 180),
      curve: Curves.easeOut,
      decoration: BoxDecoration(
        color: cs.onSurface.withValues(alpha: _expanded ? 0.05 : 0.03),
        borderRadius: BorderRadius.circular(14),
        border: Border.all(
          color: enabled
              ? accent.withValues(alpha: 0.25)
              : cs.onSurface.withValues(alpha: 0.06),
        ),
      ),
      child: Column(
        children: [
          InkWell(
            borderRadius: BorderRadius.circular(14),
            onTap: () => setState(() => _expanded = !_expanded),
            child: Padding(
              padding: const EdgeInsets.fromLTRB(12, 10, 8, 10),
              child: Row(
                children: [
                  Container(
                    width: 34,
                    height: 34,
                    decoration: BoxDecoration(
                      color: enabled
                          ? accent.withValues(alpha: 0.16)
                          : cs.onSurface.withValues(alpha: 0.05),
                      borderRadius: BorderRadius.circular(10),
                    ),
                    child: Icon(
                      widget.icon,
                      size: 18,
                      color: enabled
                          ? accent
                          : cs.onSurface.withValues(alpha: 0.3),
                    ),
                  ),
                  const SizedBox(width: 12),
                  Expanded(
                    child: Column(
                      crossAxisAlignment: CrossAxisAlignment.start,
                      children: [
                        Text(
                          effect.name,
                          style: TextStyle(
                            color: cs.onSurface,
                            fontWeight: FontWeight.w600,
                            fontSize: 13,
                          ),
                        ),
                        const SizedBox(height: 2),
                        Text(
                          enabled ? 'Включён' : 'Выключен',
                          style: TextStyle(
                            color: enabled
                                ? accent
                                : cs.onSurface.withValues(alpha: 0.38),
                            fontSize: 11,
                          ),
                        ),
                      ],
                    ),
                  ),
                  Switch(
                    value: enabled,
                    onChanged: (val) => unawaited(
                      PlaybackController.setEffectEnabled(
                        effect.id,
                        enabled: val,
                      ),
                    ),
                    activeThumbColor: accent,
                  ),
                  AnimatedRotation(
                    duration: const Duration(milliseconds: 180),
                    turns: _expanded ? 0.5 : 0,
                    child: Icon(
                      Icons.expand_more_rounded,
                      color: cs.onSurface.withValues(alpha: 0.38),
                    ),
                  ),
                ],
              ),
            ),
          ),
          AnimatedCrossFade(
            duration: const Duration(milliseconds: 180),
            crossFadeState: _expanded
                ? CrossFadeState.showFirst
                : CrossFadeState.showSecond,
            firstChild: Padding(
              padding: const EdgeInsets.fromLTRB(14, 0, 14, 14),
              child: Column(
                children: [
                  Divider(
                    height: 1,
                    color: cs.onSurface.withValues(alpha: 0.1),
                  ),
                  const SizedBox(height: 10),
                  ...effect.params.map(
                    (param) => _EffectParamRow(
                      param: param,
                      accent: accent,
                      enabled: enabled,
                      onChanged: (val) => unawaited(
                        PlaybackController.setEffectParam(
                          effect.id,
                          param.index,
                          val,
                        ),
                      ),
                    ),
                  ),
                  Align(
                    alignment: Alignment.centerRight,
                    child: M3ETextButton.icon(
                      onPressed: () =>
                          unawaited(PlaybackController.resetEffect(effect.id)),
                      icon: const Icon(Icons.refresh_rounded, size: 14),
                      label: const Text(
                        'Сбросить параметры',
                        style: TextStyle(fontSize: 11),
                      ),
                      decoration: M3EButtonDecoration.styleFrom(
                        foregroundColor: cs.error.withValues(alpha: 0.7),
                        padding: const EdgeInsets.symmetric(horizontal: 12),
                      ),
                    ),
                  ),
                ],
              ),
            ),
            secondChild: const SizedBox(width: double.infinity),
          ),
        ],
      ),
    );
  }
}

class _EffectParamRow extends StatefulWidget {
  final EffectParamDto param;
  final Color accent;
  final bool enabled;
  final ValueChanged<double> onChanged;

  const _EffectParamRow({
    required this.param,
    required this.accent,
    required this.enabled,
    required this.onChanged,
  });

  @override
  State<_EffectParamRow> createState() => _EffectParamRowState();
}

class _EffectParamRowState extends State<_EffectParamRow> {
  bool _editing = false;
  final _controller = TextEditingController();
  final _focusNode = FocusNode();

  @override
  void initState() {
    super.initState();
    _focusNode.addListener(_onFocusLost);
  }

  @override
  void dispose() {
    _focusNode.removeListener(_onFocusLost);
    _focusNode.dispose();
    _controller.dispose();
    super.dispose();
  }

  void _onFocusLost() {
    if (!_focusNode.hasFocus) _commit();
  }

  void _startEditing() {
    if (!widget.enabled || _editing) return;
    _controller.text = widget.param.value.toStringAsFixed(1);
    _controller.selection = TextSelection(
      baseOffset: 0,
      extentOffset: _controller.text.length,
    );
    setState(() => _editing = true);
    WidgetsBinding.instance.addPostFrameCallback(
      (_) => _focusNode.requestFocus(),
    );
  }

  void _commit() {
    if (!_editing) return;
    var text = _controller.text.trim();
    final unit = widget.param.unit;
    if (unit.isNotEmpty && text.endsWith(unit)) {
      text = text.substring(0, text.length - unit.length).trim();
    }
    final parsed = double.tryParse(text.replaceAll(',', '.'));
    setState(() => _editing = false);
    _focusNode.unfocus();
    if (parsed != null && parsed.isFinite) {
      widget.onChanged(parsed.clamp(widget.param.min, widget.param.max));
    }
  }

  @override
  Widget build(BuildContext context) {
    final param = widget.param;
    final accent = widget.accent;
    final enabled = widget.enabled;
    final onChanged = widget.onChanged;
    final cs = Theme.of(context).colorScheme;
    final isDefault = (param.value - param.defaultValue).abs() < 0.001;
    // No divisions on purpose: M3ESlider paints one tick per division per
    // frame (notch Center would be 9980), tanking FPS. Continuous is fine —
    // Rust clamps without step-snapping and the label shows 0.1 precision.

    return Padding(
      padding: const EdgeInsets.symmetric(vertical: 3),
      child: Row(
        children: [
          SizedBox(
            width: 88,
            child: Text(
              param.name,
              style: TextStyle(
                fontSize: 12,
                color: Theme.of(context).colorScheme.onSurfaceVariant,
              ),
              overflow: TextOverflow.ellipsis,
            ),
          ),
          Expanded(
            child: M3ESlider(
              value: param.value.clamp(param.min, param.max),
              min: param.min,
              max: param.max,
              enabled: enabled,
              decoration: M3ESliderDecoration(
                colors: M3ESliderColors(
                  thumbColor: enabled
                      ? accent
                      : cs.onSurface.withValues(alpha: 0.38),
                  disabledThumbColor: cs.onSurface.withValues(alpha: 0.38),
                  activeTrackColor: accent.withValues(
                    alpha: enabled ? 0.7 : 0.3,
                  ),
                  inactiveTrackColor: Theme.of(
                    context,
                  ).colorScheme.onSurface.withValues(alpha: 0.12),
                  disabledActiveTrackColor: accent.withValues(alpha: 0.3),
                  disabledInactiveTrackColor: Theme.of(
                    context,
                  ).colorScheme.onSurface.withValues(alpha: 0.12),
                  activeTickColor: accent.withValues(alpha: 0.7),
                  inactiveTickColor: Theme.of(
                    context,
                  ).colorScheme.onSurface.withValues(alpha: 0.12),
                  disabledActiveTickColor: cs.onSurface.withValues(alpha: 0.38),
                  disabledInactiveTickColor: Theme.of(
                    context,
                  ).colorScheme.onSurface.withValues(alpha: 0.12),
                ),
                trackHeight: 4,
                thumbWidth: 8,
                thumbHeight: 16,
              ),
              onChanged: enabled ? onChanged : null,
            ),
          ),
          AnimatedSize(
            duration: const Duration(milliseconds: 180),
            curve: Curves.easeOut,
            alignment: Alignment.centerRight,
            child: SizedBox(
              width: _editing ? 88 : 56,
              child: _editing
                  ? Container(
                      alignment: Alignment.center,
                      padding: const EdgeInsets.symmetric(
                        horizontal: 6,
                        vertical: 2,
                      ),
                      decoration: BoxDecoration(
                        color: cs.onSurface.withValues(alpha: 0.08),
                        borderRadius: BorderRadius.circular(6),
                        border: Border.all(
                          color: accent.withValues(alpha: 0.4),
                        ),
                      ),
                      child: TextField(
                        controller: _controller,
                        focusNode: _focusNode,
                        keyboardType: const TextInputType.numberWithOptions(
                          decimal: true,
                          signed: true,
                        ),
                        textInputAction: TextInputAction.done,
                        textAlign: TextAlign.center,
                        style: TextStyle(
                          fontSize: 11,
                          color: accent,
                          fontWeight: FontWeight.w600,
                          fontFeatures: const [FontFeature.tabularFigures()],
                        ),
                        decoration: const InputDecoration(
                          isDense: true,
                          border: InputBorder.none,
                          contentPadding: EdgeInsets.zero,
                        ),
                        onSubmitted: (_) => _commit(),
                      ),
                    )
                  : GestureDetector(
                      behavior: HitTestBehavior.opaque,
                      onTap: _startEditing,
                      child: Container(
                        alignment: Alignment.center,
                        padding: const EdgeInsets.symmetric(
                          horizontal: 6,
                          vertical: 2,
                        ),
                        decoration: BoxDecoration(
                          color: isDefault
                              ? cs.onSurface.withValues(alpha: 0.05)
                              : accent.withValues(alpha: 0.16),
                          borderRadius: BorderRadius.circular(6),
                        ),
                        child: Text(
                          '${param.value.toStringAsFixed(1)}${param.unit}',
                          style: TextStyle(
                            fontSize: 10,
                            color: isDefault
                                ? cs.onSurface.withValues(alpha: 0.38)
                                : accent,
                            fontWeight: FontWeight.w600,
                            fontFeatures: const [FontFeature.tabularFigures()],
                          ),
                          textAlign: TextAlign.center,
                          overflow: TextOverflow.ellipsis,
                        ),
                      ),
                    ),
            ),
          ),
        ],
      ),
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
