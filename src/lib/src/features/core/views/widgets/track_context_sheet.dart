import 'dart:async';
import 'dart:io';
import 'dart:math' as math;

import 'package:flutter/foundation.dart';
import 'package:m3e_core/m3e_core.dart';
import 'package:material_ui/material_ui.dart';
import 'package:signals_flutter/signals_flutter.dart';
import 'package:yayma/src/features/core/providers/navigation_provider.dart';
import 'package:yayma/src/features/core/theme/app_theme.dart';
import 'package:yayma/src/features/core/theme/app_tokens.dart';
import 'package:yayma/src/features/core/theme/cover_palette.dart';
import 'package:yayma/src/features/core/views/widgets/app_context_menu.dart';
import 'package:yayma/src/features/core/views/widgets/app_cover.dart';
import 'package:yayma/src/features/core/views/widgets/common_ui.dart';
import 'package:yayma/src/features/core/views/widgets/track_elements.dart';
import 'package:yayma/src/rust/api/models.dart';

/// Header data of the track context menu.
class TrackContextSheetHeader {
  final String title;
  final String? version;
  final List<TrackArtistDto> artists;
  final String? coverUrl;
  final Uri? localCoverUri;

  const TrackContextSheetHeader({
    required this.title,
    required this.artists,
    this.version,
    this.coverUrl,
    this.localCoverUri,
  });
}

/// A sheet action; the same model the desktop context menu uses.
typedef TrackSheetAction = AppContextMenuItem<String>;

/// Menu with actions on a track: a bottom sheet on Android, a floating
/// dialog panel on desktop (the app-wide overlay split, as in
/// `showQueuePanel`/`showRoomSheet`).
/// At the top — cover with title and track version, below — artists, then a
/// row of [quickActions] (icon + label), at the bottom — the rest of the
/// actions. Items with [TrackSheetAction.subItems] open a nested sheet.
///
/// [quickActions] is rebuilt on signal changes, so it can render live state
/// (e.g. a filled heart for a liked track).
///
/// [subSheetRebuildOn] is only forwarded to the nested sheets: bumping it
/// redraws their contents (e.g. fresh membership checkmarks), but does not
/// rebuild this top-level sheet.
Future<void> showTrackContextSheet<T>(
  BuildContext context, {
  required TrackContextSheetHeader header,
  required List<AppContextMenuItem<T>> actions,
  required void Function(T value) onSelected,
  List<AppContextMenuItem<T>> Function()? quickActions,
  ValueListenable<int>? subSheetRebuildOn,
}) {
  Widget body({required bool floating}) => _CoverThemedSheetBody<T>(
    header: header,
    actions: actions,
    onSelected: onSelected,
    quickActions: quickActions,
    subSheetRebuildOn: subSheetRebuildOn,
    floating: floating,
  );

  if (Platform.isAndroid) {
    return showAppBottomSheet<void>(
      context: context,
      showDragHandle: true,
      builder: (_) => body(floating: false),
    );
  }

  return showDialog<void>(
    context: context,
    builder: (dialogContext) => Dialog(
      shape: AppDialog.shapeOf(dialogContext),
      backgroundColor: Colors.transparent,
      insetPadding: const EdgeInsets.symmetric(horizontal: 40, vertical: 40),
      child: ConstrainedBox(
        constraints: BoxConstraints(
          maxWidth: 480,
          maxHeight: MediaQuery.sizeOf(dialogContext).height * 0.85,
        ),
        child: body(floating: true),
      ),
    ),
  );
}

/// Sheet body recoloured from the context track's own cover. The header
/// blobs already tint from that cover; the rest of the sheet used the
/// ambient (playing-track) theme, which read as a patchwork when the two
/// tracks differed. Loads the cheap tint-derived scheme and rebuilds
/// under it; until it lands the sheet keeps the ambient theme.
class _CoverThemedSheetBody<T> extends StatefulWidget {
  final TrackContextSheetHeader header;
  final List<AppContextMenuItem<T>> actions;
  final void Function(T value) onSelected;
  final List<AppContextMenuItem<T>> Function()? quickActions;
  final ValueListenable<int>? subSheetRebuildOn;

  /// Desktop dialog mode: the panel paints its own themed surface on all
  /// corners (the dialog itself is transparent), instead of relying on
  /// the sheet container's background.
  final bool floating;

  const _CoverThemedSheetBody({
    required this.header,
    required this.actions,
    required this.onSelected,
    this.quickActions,
    this.subSheetRebuildOn,
    this.floating = false,
  });

  @override
  State<_CoverThemedSheetBody<T>> createState() =>
      _CoverThemedSheetBodyState<T>();
}

class _CoverThemedSheetBodyState<T> extends State<_CoverThemedSheetBody<T>> {
  List<Color>? _tint;
  bool _requested = false;

  @override
  void didChangeDependencies() {
    super.didChangeDependencies();
    if (_requested) return;
    _requested = true;
    unawaited(_load());
  }

  Future<void> _load() async {
    // The same tint _SheetHeader blooms from — loaded once here and handed
    // down, instead of the header fetching it separately.
    final pixels = (96 * MediaQuery.devicePixelRatioOf(context)).round();
    final tint = await coverTint(
      coverUrl: widget.header.coverUrl,
      localUri: widget.header.localCoverUri,
      pixels: pixels,
    );
    if (!mounted) return;
    setState(() => _tint = tint);
  }

  @override
  Widget build(BuildContext context) {
    final ambient = Theme.of(context);
    final tint = _tint;
    // Same derivation as the playing track's scheme (cover_palette), but
    // seeded from the cheap tint instead of waiting for the quantizer.
    final coverScheme = (tint == null || tint.isEmpty)
        ? null
        : appColorScheme(M3EColorScheme.dark(seedColor: tint.first));
    final theme = coverScheme == null ? ambient : buildAppTheme(coverScheme);
    final scheme = theme.colorScheme;

    final content = SafeArea(
      top: false,
      child: SingleChildScrollView(
        padding: const EdgeInsets.only(bottom: 8),
        child: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            _SheetHeader(widget.header, tint: tint),
            if (widget.quickActions != null)
              SignalBuilder(
                builder: (context) {
                  final quick = widget.quickActions!();
                  if (quick.isEmpty) return const SizedBox.shrink();
                  return Padding(
                    padding: const EdgeInsets.fromLTRB(8, 0, 8, 12),
                    child: Row(
                      crossAxisAlignment: CrossAxisAlignment.start,
                      children: [
                        for (final action in quick)
                          Expanded(
                            child: _QuickActionButton(
                              action,
                              widget.onSelected,
                              subSheetRebuildOn: widget.subSheetRebuildOn,
                            ),
                          ),
                      ],
                    ),
                  );
                },
              ),
            Divider(
              height: 1,
              indent: 12,
              endIndent: 12,
              color: scheme.onSurface.withValues(alpha: 0.08),
            ),
            const SizedBox(height: 4),
            ...widget.actions.map(
              (action) => _SheetActionTile(
                action,
                widget.onSelected,
                subSheetRebuildOn: widget.subSheetRebuildOn,
              ),
            ),
          ],
        ),
      ),
    );

    if (widget.floating) {
      // Desktop dialog: paint the themed surface on all corners; the
      // transparent dialog shape clips it. The padding keeps the content
      // off the panel edges, like the sheet's own side insets.
      return Theme(
        data: theme,
        child: ClipRRect(
          borderRadius: BorderRadius.circular(AppRadius.xxl),
          child: ColoredBox(
            color: surfaceOverlay(scheme.surfaceContainerHighest),
            child: Padding(padding: const EdgeInsets.all(10), child: content),
          ),
        ),
      );
    }

    if (coverScheme == null) return content;

    // The sheet container outside keeps the ambient background, so paint
    // the recoloured surface behind the content ourselves (clipped to the
    // sheet's top corners).
    return Theme(
      data: theme,
      child: ClipRRect(
        borderRadius: const BorderRadius.vertical(top: Radius.circular(28)),
        child: ColoredBox(
          color: surfaceOverlay(scheme.surfaceContainerHighest),
          child: content,
        ),
      ),
    );
  }
}

/// Nested menu (sheet) — list of options with an optional title (Android).
/// [actionsBuilder] is called on every build: when [rebuildOn] changes
/// the list of items is rebuilt (fresh data, e.g. checkmarks).
///
/// With no [title] it renders as a plain action list, which is what
/// [AppContextMenu] uses on Android instead of a desktop popup.
Future<void> showTrackSubActionSheet<T>(
  BuildContext context, {
  required List<AppContextMenuItem<T>> Function() actionsBuilder,
  required void Function(T value) onSelected,
  String? title,
  ValueListenable<int>? rebuildOn,
}) {
  Widget buildContent(BuildContext sheetContext) {
    final scheme = Theme.of(sheetContext).colorScheme;

    final header = title == null
        ? const SizedBox(height: 8)
        : Padding(
            padding: const EdgeInsets.fromLTRB(24, 8, 24, 12),
            child: Text(
              title,
              style: TextStyle(
                color: scheme.onSurfaceVariant,
                fontSize: 13,
                fontWeight: FontWeight.w600,
              ),
            ),
          );

    final content = SafeArea(
      top: false,
      child: SingleChildScrollView(
        padding: const EdgeInsets.only(bottom: 8),
        child: ValueListenableBuilder<int>(
          valueListenable: rebuildOn ?? _dummyRebuildVersions,
          builder: (sheetContext, _, _) {
            return Column(
              mainAxisSize: MainAxisSize.min,
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: [
                header,
                // The item closes the sheet itself (Navigator.pop in
                // _SheetActionTile), so a second pop is NOT needed here —
                // otherwise the router stack breaks.
                ...actionsBuilder().map(
                  (action) => _SheetActionTile(
                    action,
                    onSelected,
                    subSheetRebuildOn: rebuildOn,
                  ),
                ),
              ],
            );
          },
        ),
      ),
    );
    return content;
  }

  if (Platform.isAndroid) {
    return showAppBottomSheet<void>(
      context: context,
      showDragHandle: true,
      builder: buildContent,
    );
  }

  return showDialog<void>(
    context: context,
    builder: (dialogContext) => Dialog(
      shape: AppDialog.shapeOf(dialogContext),
      backgroundColor: Colors.transparent,
      insetPadding: const EdgeInsets.symmetric(horizontal: 40, vertical: 40),
      child: ConstrainedBox(
        constraints: BoxConstraints(
          maxWidth: 400,
          maxHeight: MediaQuery.sizeOf(dialogContext).height * 0.85,
        ),
        child: ClipRRect(
          borderRadius: BorderRadius.circular(AppRadius.xxl),
          child: ColoredBox(
            color: surfaceOverlay(
              Theme.of(dialogContext).colorScheme.surfaceContainerHighest,
            ),
            child: buildContent(dialogContext),
          ),
        ),
      ),
    ),
  );
}

/// Plain action sheet, no header. Used by [AppContextMenu] on Android in
/// place of the desktop popup menu.
Future<void> showAppActionSheet<T>(
  BuildContext context, {
  required List<AppContextMenuItem<T>> actions,
  required void Function(T value) onSelected,
}) {
  return showTrackSubActionSheet<T>(
    context,
    actionsBuilder: () => actions,
    onSelected: onSelected,
  );
}

/// Header of the sheet: the cover's own colours bloom behind it as slow,
/// drifting blobs (picked from the artwork, so every track gets its own hue),
/// while the cover and the text fade in.
class _SheetHeader extends StatefulWidget {
  final TrackContextSheetHeader header;

  /// Tint already loaded by the sheet body; when set, the header does not
  /// fetch its own.
  final List<Color>? tint;

  const _SheetHeader(this.header, {this.tint});

  @override
  State<_SheetHeader> createState() => _SheetHeaderState();
}

class _SheetHeaderState extends State<_SheetHeader>
    with SingleTickerProviderStateMixin {
  late final AnimationController _entrance;
  late final Animation<double> _fade;
  late final Animation<double> _coverScale;

  @override
  void initState() {
    super.initState();
    _entrance = AnimationController(
      vsync: this,
      duration: const Duration(milliseconds: 620),
    );
    _fade = CurvedAnimation(
      parent: _entrance,
      curve: const Interval(0.1, 1, curve: Curves.easeOut),
    );
    _coverScale = Tween<double>(begin: 0.9, end: 1).animate(_fade);
    // Desktop opens the menu as a floating panel: no entrance animation
    // for the cover and title there.
    if (Platform.isAndroid) {
      _entrance.forward();
    } else {
      _entrance.value = 1.0;
    }
  }

  List<Color> _tint = const [];
  bool _tintRequested = false;

  @override
  void didChangeDependencies() {
    super.didChangeDependencies();
    // Needs MediaQuery for the same pixel preset the cover itself uses.
    if (!_tintRequested) {
      _tintRequested = true;
      unawaited(_loadTint());
    }
  }

  Future<void> _loadTint() async {
    if (widget.tint != null) return;
    final header = widget.header;
    final tint = await coverTint(
      coverUrl: header.coverUrl,
      localUri: header.localCoverUri,
      pixels: (96 * MediaQuery.devicePixelRatioOf(context)).round(),
    );
    if (mounted && tint.isNotEmpty) setState(() => _tint = tint);
  }

  @override
  void dispose() {
    _entrance.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final scheme = Theme.of(context).colorScheme;
    final header = widget.header;
    final tint = widget.tint ?? _tint;

    return ClipRect(
      child: Stack(
        children: [
          if (tint.isNotEmpty)
            Positioned.fill(
              child: IgnorePointer(
                child: TweenAnimationBuilder<double>(
                  tween: Tween(begin: 0, end: 1),
                  duration: const Duration(milliseconds: 800),
                  curve: Curves.easeOut,
                  builder: (context, value, child) =>
                      Opacity(opacity: value, child: child),
                  child: _BreathingTint(colors: tint),
                ),
              ),
            ),
          Padding(
            padding: const EdgeInsets.fromLTRB(20, 8, 20, 16),
            // Transition widgets drive this instead of an `AnimatedBuilder`
            // rebuilding the header: the cover and the text stay mounted
            // while the entrance plays.
            child: FadeTransition(
              opacity: _fade,
              child: Row(
                children: [
                  ScaleTransition(
                    scale: _coverScale,
                    alignment: Alignment.centerLeft,
                    child: AppCover(
                      coverUrl: header.coverUrl,
                      localUri: header.localCoverUri,
                      size: 96,
                    ),
                  ),
                  const SizedBox(width: 16),
                  Expanded(
                    child: AnimatedBuilder(
                      animation: _fade,
                      child: Column(
                        crossAxisAlignment: CrossAxisAlignment.start,
                        mainAxisSize: MainAxisSize.min,
                        children: [
                          Text.rich(
                            trackTitleSpan(
                              context,
                              title: header.title,
                              version: header.version,
                              style: TextStyle(
                                color: scheme.onSurface,
                                fontSize: 17,
                                fontWeight: FontWeight.w700,
                              ),
                            ),
                            maxLines: 2,
                            overflow: TextOverflow.ellipsis,
                          ),
                          const SizedBox(height: 4),
                          ArtistNamesWidget(
                            artists: header.artists,
                            // Close the sheet first, otherwise it stays
                            // on top of the opened artist page.
                            onArtistTap: (artistId) {
                              Navigator.of(context).pop();
                              navigateTo(AppSection.artist, artistId);
                            },
                          ),
                        ],
                      ),
                      builder: (context, child) => Transform.translate(
                        offset: Offset(0, 10 * (1 - _fade.value)),
                        child: child,
                      ),
                    ),
                  ),
                ],
              ),
            ),
          ),
        ],
      ),
    );
  }
}

/// Soft radial blobs in the cover's colours drifting against each other.
/// Gradient-only, no image blur, so it repaints cheaply.
class _BreathingTint extends StatefulWidget {
  final List<Color> colors;

  const _BreathingTint({required this.colors});

  @override
  State<_BreathingTint> createState() => _BreathingTintState();
}

class _BreathingTintState extends State<_BreathingTint>
    with SingleTickerProviderStateMixin {
  late final AnimationController _controller = AnimationController(
    vsync: this,
    duration: const Duration(seconds: 16),
  )..repeat(reverse: true);

  /// Built once: the gradients are static, only their positions change.
  late final List<Widget> _blobs = [
    for (final color in widget.colors)
      SizedBox(
        width: 210,
        height: 210,
        child: DecoratedBox(
          decoration: BoxDecoration(
            shape: BoxShape.circle,
            gradient: RadialGradient(
              colors: [
                color.withValues(alpha: 0.5),
                color.withValues(alpha: 0),
              ],
            ),
          ),
        ),
      ),
  ];

  @override
  void dispose() {
    _controller.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final scheme = theme.colorScheme;
    final sheetColor =
        theme.bottomSheetTheme.modalBackgroundColor ??
        theme.bottomSheetTheme.backgroundColor ??
        scheme.surfaceContainerLow;

    return RepaintBoundary(
      child: Stack(
        children: [
          Positioned.fill(
            child: ClipRect(
              child: AnimatedBuilder(
                animation: _controller,
                builder: (context, _) {
                  final t = _controller.value * math.pi * 2;
                  return Stack(
                    children: [
                      for (var i = 0; i < _blobs.length; i++)
                        Align(
                          alignment: Alignment(
                            math.sin(t + i * 2.1) * 0.8,
                            -1 + math.cos(t * 0.7 + i * 1.9) * 0.5,
                          ),
                          child: _blobs[i],
                        ),
                    ],
                  );
                },
              ),
            ),
          ),
          // Fades the tint into the sheet instead of a ShaderMask
          // (no saveLayer per frame); same result on a solid background.
          Positioned.fill(
            child: IgnorePointer(
              child: DecoratedBox(
                decoration: BoxDecoration(
                  gradient: LinearGradient(
                    begin: Alignment.topCenter,
                    end: Alignment.bottomCenter,
                    colors: [
                      sheetColor.withValues(alpha: 0),
                      sheetColor.withValues(alpha: 0),
                      sheetColor,
                    ],
                    stops: const [0, 0.45, 1],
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

final ValueListenable<int> _dummyRebuildVersions = ValueNotifier(0);

/// Runs a sheet action: opens its nested sheet, or closes the current one and
/// reports the value (unless the action opts to stay open).
void _runAction<T>(
  BuildContext context,
  AppContextMenuItem<T> action,
  void Function(T value) onSelected,
  ValueListenable<int>? subSheetRebuildOn,
) {
  if (action.subItems != null) {
    unawaited(_openSubSheet(context, action, onSelected, subSheetRebuildOn));
    return;
  }
  final value = action.value;
  // Display-only rows (e.g. the stream info line) have no value.
  if (value == null) return;
  if (!action.keepOpen) Navigator.of(context).pop();
  onSelected(value);
}

Future<void> _openSubSheet<T>(
  BuildContext context,
  AppContextMenuItem<T> action,
  void Function(T value) onSelected,
  ValueListenable<int>? subSheetRebuildOn,
) async {
  action.onSubSheetOpen?.call();
  // Close the current sheet first, then show the follow-up one.
  final navigator = Navigator.of(context)..pop();
  await showTrackSubActionSheet<T>(
    navigator.context,
    title: action.subSheetTitle ?? action.label,
    // The builder is passed "as is": showTrackSubActionSheet calls it
    // on every rebuild (rebuildOn), otherwise the checkmarks won't update.
    actionsBuilder: action.subItems ?? (() => <AppContextMenuItem<T>>[]),
    rebuildOn: subSheetRebuildOn,
    onSelected: onSelected,
  );
}

/// Icon + label quick action in the row under the sheet header.
class _QuickActionButton<T> extends StatelessWidget {
  final AppContextMenuItem<T> action;
  final void Function(T value) onSelected;

  /// Forwarded to the nested sheet, which rebuilds on every increment.
  final ValueListenable<int>? subSheetRebuildOn;

  const _QuickActionButton(
    this.action,
    this.onSelected, {
    this.subSheetRebuildOn,
  });

  @override
  Widget build(BuildContext context) {
    final scheme = Theme.of(context).colorScheme;
    return Column(
      mainAxisSize: MainAxisSize.min,
      children: [
        IconButton.filledTonal(
          onPressed: () =>
              _runAction(context, action, onSelected, subSheetRebuildOn),
          icon: Icon(
            action.icon,
            size: 22,
            color: action.isSelected ? scheme.primary : action.color,
            semanticLabel: action.label,
          ),
        ),
        const SizedBox(height: 4),
        Text(
          action.label,
          maxLines: 2,
          textAlign: TextAlign.center,
          overflow: TextOverflow.ellipsis,
          style: TextStyle(fontSize: 11, color: scheme.onSurfaceVariant),
        ),
      ],
    );
  }
}

class _SheetActionTile<T> extends StatelessWidget {
  final AppContextMenuItem<T> action;
  final void Function(T value) onSelected;

  /// Forwarded to the nested sheet, which rebuilds on every increment.
  final ValueListenable<int>? subSheetRebuildOn;

  const _SheetActionTile(
    this.action,
    this.onSelected, {
    this.subSheetRebuildOn,
  });

  @override
  Widget build(BuildContext context) {
    final scheme = Theme.of(context).colorScheme;

    if (action.isSeparator) {
      return Padding(
        padding: const EdgeInsets.fromLTRB(12, 4, 12, 4),
        child: Divider(
          height: 1,
          color: scheme.onSurface.withValues(alpha: 0.08),
        ),
      );
    }

    return Padding(
      padding: const EdgeInsets.symmetric(horizontal: 8),
      child: Material(
        color: Colors.transparent,
        borderRadius: BorderRadius.circular(AppRadius.sm),
        child: ListTile(
          shape: RoundedRectangleBorder(
            borderRadius: BorderRadius.circular(AppRadius.sm),
          ),
          leading: action.leading != null
              ? SizedBox(
                  width: 48,
                  height: 48,
                  child: Center(child: action.leading),
                )
              : Icon(
                  action.icon,
                  size: 22,
                  color: action.color ?? scheme.onSurfaceVariant,
                ),
          title: Text(
            action.label,
            style: TextStyle(
              color: action.color ?? scheme.onSurface,
              fontSize: 18,
            ),
          ),
          trailing: action.isSelected
              ? Icon(Icons.check_rounded, size: 22, color: scheme.primary)
              : action.subItems != null
              ? Icon(
                  Icons.chevron_right_rounded,
                  size: 22,
                  color: scheme.onSurfaceVariant,
                )
              : null,
          onTap: () =>
              _runAction(context, action, onSelected, subSheetRebuildOn),
        ),
      ),
    );
  }
}
