part of 'audio_settings.dart';

class _EffectsView extends StatefulWidget {
  const _EffectsView();

  @override
  State<_EffectsView> createState() => _EffectsViewState();
}

class _EffectsViewState extends State<_EffectsView> {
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

  // audioEffectsSignal has no error state (refreshAudioEffects leaves it
  // empty on failure), so a completed fetch that still yields [] is treated
  // as failure; the registered effect list is never legitimately empty.
  bool _failed = false;

  @override
  void initState() {
    super.initState();
    if (audioEffectsSignal.peek().isEmpty) unawaited(_refresh());
  }

  Future<void> _refresh() async {
    if (mounted && _failed) setState(() => _failed = false);
    await refreshAudioEffects();
    if (!mounted) return;
    setState(() => _failed = audioEffectsSignal.peek().isEmpty);
  }

  @override
  Widget build(BuildContext context) {
    final body = SignalBuilder(
      builder: (context) {
        final effects = audioEffectsSignal.value;
        if (effects.isEmpty) {
          if (_failed) {
            return CommonErrorWidget(
              error: Exception('audio effects unavailable'),
              onRetry: () => unawaited(_refresh()),
            );
          }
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
