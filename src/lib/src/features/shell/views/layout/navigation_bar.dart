import 'dart:async';
import 'dart:io';

import 'package:flutter/physics.dart';
import 'package:material_ui/material_ui.dart';
import 'package:signals_flutter/signals_flutter.dart';
import 'package:yayma/src/app/init.dart';
import 'package:yayma/src/app/session.dart';
import 'package:yayma/src/features/auth/views/yandex_id_view.dart';
import 'package:yayma/src/features/core/providers/navigation_provider.dart';
import 'package:yayma/src/features/core/theme/app_tokens.dart';
import 'package:yayma/src/features/core/views/widgets/responsive.dart';
import 'package:yayma/src/features/core/views/widgets/rust_cached_image.dart';
import 'package:yayma/src/features/core/views/widgets/ui_components.dart';
import 'package:yayma/src/features/playback/providers/playback_provider.dart';
import 'package:yayma/src/features/playback/providers/wave_provider.dart';
import 'package:yayma/src/features/playback/views/wave_view.dart';
import 'package:yayma/src/rust_models.dart';

part 'navigation_bar_icons.dart';

class FloatingNavBar extends StatefulWidget {
  const FloatingNavBar({super.key});
  @override
  State<FloatingNavBar> createState() => _FloatingNavBarState();
}

class _FloatingNavBarState extends State<FloatingNavBar>
    with SingleTickerProviderStateMixin {
  final LayerLink _layerLink = LayerLink();
  OverlayEntry? _overlayEntry;
  Timer? _showWaveTimer;
  bool _isHovered = false;
  bool _isNavbarHovered = false;
  bool _isAccountMenuOpen = false;

  void _showWaveSettings() {
    if (_overlayEntry != null) return;
    _overlayEntry = OverlayEntry(
      builder: (context) => _WaveOverlay(
        layerLink: _layerLink,
        onHover: ({required isHovered}) {
          setState(() {
            _isHovered = isHovered;
          });
          if (!isHovered) _hideWaveSettings();
        },
        onSelected: () {
          setState(() {
            _isHovered = false;
          });
          _hideWaveSettings(immediate: true);
        },
      ),
    );
    Overlay.of(context).insert(_overlayEntry!);
  }

  void _hideWaveSettings({bool immediate = false}) {
    if (immediate) {
      _overlayEntry?.remove();
      _overlayEntry = null;
      return;
    }
    unawaited(
      Future.delayed(const Duration(milliseconds: 150), () {
        if (!_isHovered && mounted) {
          _overlayEntry?.remove();
          _overlayEntry = null;
          if (!_isNavbarHovered) setState(() {});
        }
      }),
    );
  }

  @override
  Widget build(BuildContext context) {
    return SignalBuilder(
      builder: (context) {
        final colorScheme = Theme.of(context).colorScheme;
        final currentState = currentNavStateSignal.value;
        final currentSection = currentState.section;
        final isHome = currentSection == AppSection.home;
        final isAutoHideEnabled =
            !Platform.isAndroid && autoHideNavbarSignal.value;
        final isDesktop =
            Platform.isWindows || Platform.isLinux || Platform.isMacOS;
        final barColor = playerBarColorSignal.value;

        final isVisible =
            !isHome ||
            !isAutoHideEnabled ||
            _isNavbarHovered ||
            _isHovered ||
            _isAccountMenuOpen;
        final isNarrow = context.isNarrow;
        // Edge-to-edge: app draws behind the Android system navigation bar,
        // so lift the floating navbar above the 3-button/gesture bar.
        // viewPadding stays stable when the keyboard opens.
        final systemBottom = MediaQuery.viewPaddingOf(context).bottom;

        // The revealed label shares the bar with the icon slots (56 each) and
        // the bar hugs its content, so cap the label or the row overflows on a
        // small phone: 48 bar margins + 24 bar padding + 16 label gap.
        final slots = 3 + (isDesktop ? 1 : 0);
        final labelMaxWidth = isNarrow
            ? MediaQuery.sizeOf(context).width - 48 - 24 - slots * 56 - 16
            : 0.0;

        final children = [
          if (isDesktop)
            MouseRegion(
              onEnter: (_) {
                setState(() {
                  _isHovered = true;
                });
                _showWaveTimer?.cancel();
                _showWaveTimer = Timer(
                  const Duration(milliseconds: 200),
                  _showWaveSettings,
                );
              },
              onExit: (_) {
                _showWaveTimer?.cancel();
                _showWaveTimer = null;
                setState(() {
                  _isHovered = false;
                });
                _hideWaveSettings();
              },
              child: SignalBuilder(
                builder: (context) {
                  final isWaveActive = currentWaveSeedsSignal().isNotEmpty;
                  final isPlaying = isPlayingSignal();

                  return IconButton(
                    onPressed: () {
                      if (isWaveActive) {
                        unawaited(PlaybackController.togglePlay());
                      } else {
                        unawaited(WaveController.startMyWave());
                      }
                    },
                    style: IconButton.styleFrom(
                      backgroundColor: Theme.of(
                        context,
                      ).colorScheme.primary.withValues(alpha: 0.1),
                      hoverColor: Theme.of(
                        context,
                      ).colorScheme.primary.withValues(alpha: 0.2),
                    ),
                    icon: Icon(
                      isWaveActive && isPlaying
                          ? Icons.pause_rounded
                          : Icons.play_arrow_rounded,
                      size: 32,
                      color: Theme.of(context).colorScheme.primary,
                    ),
                  );
                },
              ),
            ),
          if (isDesktop) const SizedBox(height: 12),
          if (!Platform.isAndroid)
            _NavIcon(
              icon: Icons.home_rounded,
              label: 'Главная',
              maxLabelWidth: labelMaxWidth,
              isSelected: currentSection == AppSection.home,
              onTap: () => setSection(AppSection.home),
              isNarrow: isNarrow,
            ),
          _NavIcon(
            icon: Icons.search_rounded,
            label: 'Поиск',
            maxLabelWidth: labelMaxWidth,
            isSelected: currentSection == AppSection.search,
            onTap: () => setSection(AppSection.search),
            isNarrow: isNarrow,
          ),
          _NavIcon(
            icon: Icons.library_music_rounded,
            label: 'Библиотека',
            maxLabelWidth: labelMaxWidth,
            isSelected:
                currentSection == AppSection.liked ||
                currentSection == AppSection.playlists,
            onTap: () => setSection(AppSection.liked),
            isNarrow: isNarrow,
          ),
          if (isDesktop) const SizedBox(height: 12),
          _AccountButton(
            onOpened: () => setState(() => _isAccountMenuOpen = true),
            onClosed: () => setState(() => _isAccountMenuOpen = false),
          ),
        ];

        return MouseRegion(
          opaque: false,
          onEnter: (_) => setState(() => _isNavbarHovered = true),
          onExit: (_) => setState(() => _isNavbarHovered = false),
          child: Padding(
            padding: isNarrow
                ? EdgeInsets.only(
                    bottom: 12 + systemBottom,
                    left: 24,
                    right: 24,
                  )
                : const EdgeInsets.only(
                    left: 16,
                    right: 48,
                    top: 48,
                    bottom: 48,
                  ),
            child: AnimatedSlide(
              offset: isVisible
                  ? Offset.zero
                  : (isNarrow ? const Offset(0, 1.5) : const Offset(-1.5, 0)),
              duration: const Duration(milliseconds: 300),
              curve: Curves.easeOutCubic,
              child: AnimatedOpacity(
                opacity: isVisible ? 1.0 : 0.0,
                duration: const Duration(milliseconds: 200),
                child: CompositedTransformTarget(
                  link: _layerLink,
                  child: Container(
                    width: isNarrow ? null : 64,
                    height: isNarrow ? 56 : null,
                    padding: EdgeInsets.symmetric(
                      vertical: isNarrow ? 0 : 12,
                      horizontal: isNarrow ? 12 : 0,
                    ),
                    decoration: BoxDecoration(
                      color: barColor,
                      borderRadius: BorderRadius.circular(AppRadius.xxxl),
                      border: Border.all(
                        color: colorScheme.onSurface.withValues(alpha: 0.1),
                      ),
                    ),
                    child: isNarrow
                        ? Row(
                            mainAxisSize: MainAxisSize.min,
                            mainAxisAlignment: MainAxisAlignment.spaceEvenly,
                            children: children,
                          )
                        : Column(
                            mainAxisSize: MainAxisSize.min,
                            children: children,
                          ),
                  ),
                ),
              ),
            ),
          ),
        );
      },
    );
  }

  @override
  void dispose() {
    _showWaveTimer?.cancel();
    _showWaveTimer = null;
    _overlayEntry?.remove();
    _overlayEntry = null;
    super.dispose();
  }
}

class _WaveOverlay extends StatefulWidget {
  final LayerLink layerLink;
  final void Function({required bool isHovered}) onHover;
  final VoidCallback onSelected;
  const _WaveOverlay({
    required this.layerLink,
    required this.onHover,
    required this.onSelected,
  });
  @override
  State<_WaveOverlay> createState() => _WaveOverlayState();
}

class _WaveOverlayState extends State<_WaveOverlay>
    with SingleTickerProviderStateMixin {
  late AnimationController _anim;
  @override
  void initState() {
    super.initState();
    _anim = AnimationController(
      vsync: this,
      duration: const Duration(milliseconds: 250),
    );
    _anim.forward();
  }

  @override
  void dispose() {
    _anim.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final screenWidth = MediaQuery.sizeOf(context).width;
    final isNarrow = context.isNarrow;

    return Positioned(
      width: isNarrow ? screenWidth - 48 : 480,
      child: CompositedTransformFollower(
        link: widget.layerLink,
        showWhenUnlinked: false,
        targetAnchor: isNarrow ? Alignment.topCenter : Alignment.centerRight,
        followerAnchor: isNarrow
            ? Alignment.bottomCenter
            : Alignment.centerLeft,
        offset: isNarrow ? const Offset(0, -24) : const Offset(32, 0),
        child: MouseRegion(
          onEnter: (_) => widget.onHover(isHovered: true),
          onExit: (_) => widget.onHover(isHovered: false),
          child: ScaleTransition(
            scale: CurvedAnimation(parent: _anim, curve: Curves.easeOutBack),
            child: FadeTransition(
              opacity: _anim,
              child: Card(
                elevation: 24,
                color: const Color(0xFF1A1A1E),
                shape: RoundedRectangleBorder(
                  borderRadius: BorderRadius.circular(AppRadius.xxl),
                  side: BorderSide(
                    color: Theme.of(
                      context,
                    ).colorScheme.onSurface.withValues(alpha: 0.1),
                  ),
                ),
                child: WaveSettingsPanel(onSelected: widget.onSelected),
              ),
            ),
          ),
        ),
      ),
    );
  }
}
