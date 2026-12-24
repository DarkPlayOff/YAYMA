part of 'audio_settings.dart';

class _EqualizerView extends StatefulWidget {
  const _EqualizerView();

  @override
  State<_EqualizerView> createState() => _EqualizerViewState();
}

class _EqualizerViewState extends State<_EqualizerView> {
  // Height reserved above each slider for the gain value, and below for the
  // frequency label. Kept in sync across the ruler, grid and bands so they
  // stay aligned regardless of screen size.
  static const double _gainBlockHeight = 24;
  static const double _freqBlockHeight = 22;

  // equalizerSignal has no error state (refreshEqualizer leaves it null on
  // failure), so a completed fetch that still yields null is the failure.
  bool _failed = false;

  @override
  void initState() {
    super.initState();
    if (equalizerSignal.peek() == null) unawaited(_refresh());
  }

  Future<void> _refresh() async {
    if (mounted && _failed) setState(() => _failed = false);
    await refreshEqualizer();
    if (!mounted) return;
    setState(() => _failed = equalizerSignal.peek() == null);
  }

  @override
  Widget build(BuildContext context) {
    return SignalBuilder(
      builder: (context) {
        final cs = Theme.of(context).colorScheme;
        final eq = equalizerSignal.value;
        if (eq == null) {
          if (_failed) {
            return CommonErrorWidget(
              error: Exception('equalizer unavailable'),
              onRetry: () => unawaited(_refresh()),
            );
          }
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
