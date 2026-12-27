import 'dart:async';
import 'dart:convert';
import 'dart:io';
import 'dart:ui';

import 'package:path_provider/path_provider.dart';
import 'package:screen_retriever/screen_retriever.dart';
import 'package:window_manager/window_manager.dart';
import 'package:yayma/src/app/app_platform.dart';

/// Persists desktop window position, size and maximized state across restarts.
/// Restore is validated against the currently connected displays: if the
/// saved position is no longer visible (monitor unplugged, layout changed)
/// only the size is kept and the window is centered. On Wayland the
/// compositor owns window positioning, so only size/maximized are restored.
class WindowPlacement {
  WindowPlacement._();

  static const String _fileName = 'window_geometry.json';
  static const Size defaultSize = Size(1280, 720);

  /// The desktop shell never shows the touch layout, so this stays above
  /// `compactBreakpoint`. Enforced by test/window_min_size_test.dart.
  static const Size minimumSize = Size(800, 600);

  /// How much of the window must land on a visible display area to keep
  /// the saved position instead of falling back to centering.
  static const double _minVisibleWidth = 100;
  static const double _minVisibleHeight = 50;

  static final _Tracker _tracker = _Tracker();

  /// Saved geometry in one file read: bounds validated against the minimum
  /// window size, plus the maximized flag.
  static Future<({Rect? bounds, bool maximized})> loadState() async {
    final data = await _read();
    return (bounds: parseBounds(data), maximized: data?['maximized'] == true);
  }

  /// Parses and validates the saved-geometry map; pure and public so the
  /// file trust boundary stays testable without touching the disk. No upper
  /// size cap: a window spanning two 4K monitors is wider than 7680 logical
  /// px, and absurd sizes are clamped by the OS on restore anyway.
  static Rect? parseBounds(Map<String, dynamic>? data) {
    if (data == null) return null;
    final width = _toDouble(data['width']);
    final height = _toDouble(data['height']);
    if (width == null || height == null) return null;
    if (width < minimumSize.width || height < minimumSize.height) return null;
    final x = _toDouble(data['x']);
    final y = _toDouble(data['y']);
    if (x == null || y == null) return null;
    return Rect.fromLTWH(x, y, width, height);
  }

  /// Whether the saved position is actually visible on a connected display.
  static Future<bool> isPositionVisible(Rect bounds) async {
    try {
      for (final display in DisplayManager.instance.getAll()) {
        // The work area is the display minus panels and docks: the part of
        // the screen a window can actually be seen in.
        final intersection = display.workArea.toRect().intersect(bounds);
        if (intersection.width >= _minVisibleWidth &&
            intersection.height >= _minVisibleHeight) {
          return true;
        }
      }
      return false;
    } on Object {
      // If displays can't be enumerated, trust the saved position rather
      // than forcing a center that might itself be wrong.
      return true;
    }
  }

  /// True on Wayland, where the compositor ignores absolute positioning.
  static bool get isWayland =>
      AppPlatform.isLinux &&
      Platform.environment.containsKey('WAYLAND_DISPLAY');

  /// Start auto-saving on move/resize/maximize. Call once after the window
  /// is shown; safe to call multiple times.
  static void track() {
    _tracker.attach();
  }

  /// Persist the current geometry immediately (e.g. before hide/quit).
  static Future<void> saveNow() => _tracker.saveNow();

  static Future<Map<String, dynamic>?> _read() async {
    try {
      final file = await _file();
      if (!file.existsSync()) {
        await _migrateLegacy();
        if (!file.existsSync()) return null;
      }
      final raw = await file.readAsString();
      final decoded = jsonDecode(raw);
      if (decoded is Map<String, dynamic>) return decoded;
      return null;
    } on Object {
      return null;
    }
  }

  static Future<void> _write(Map<String, dynamic> data) async {
    try {
      final file = await _file();
      await file.parent.create(recursive: true);
      // Write atomically so a crash mid-save can't leave half a JSON file.
      final tmp = File('${file.path}.tmp');
      await tmp.writeAsString(jsonEncode(data));
      await tmp.rename(file.path);
    } on Object {
      // Geometry persistence is best-effort; never break shutdown over it.
    }
  }

  static Future<File> _file() async {
    final dir = await getApplicationSupportDirectory();
    return File('${dir.path}${Platform.pathSeparator}$_fileName');
  }

  /// One-time move from the previous Documents-based location.
  static Future<void> _migrateLegacy() async {
    try {
      final docs = await getApplicationDocumentsDirectory();
      final legacy = File('${docs.path}${Platform.pathSeparator}$_fileName');
      if (!legacy.existsSync()) return;
      final target = await _file();
      if (target.existsSync()) {
        await legacy.delete();
        return;
      }
      await target.parent.create(recursive: true);
      await legacy.rename(target.path);
    } on Object {
      // Migration is best-effort only.
    }
  }

  static double? _toDouble(Object? value) {
    if (value is num) {
      final d = value.toDouble();
      return d.isFinite ? d : null;
    }
    return null;
  }

  static Future<void> persistBounds(
    Rect bounds, {
    required bool maximized,
  }) async {
    await _write({
      'x': bounds.left,
      'y': bounds.top,
      'width': bounds.width,
      'height': bounds.height,
      'maximized': maximized,
    });
  }
}

class _Tracker {
  bool _attached = false;
  Timer? _debounce;
  Rect? _lastNormalBounds;

  Window? get _window => WindowManager.instance.getCurrent();

  void attach() {
    if (_attached) return;
    final window = _window;
    if (window == null) return;
    _attached = true;
    window.addListener(_onWindowEvent);
    // Capture the initial (restored or default) bounds as the normal state.
    unawaited(_captureInitial(window));
  }

  Future<void> _captureInitial(Window window) async {
    try {
      if (!window.isMaximized) {
        _lastNormalBounds = window.bounds.toRect();
      }
    } on Object {
      // Ignore; first move/resize will populate it.
    }
  }

  void _scheduleSave() {
    _debounce?.cancel();
    _debounce = Timer(const Duration(milliseconds: 500), () {
      unawaited(saveNow());
    });
  }

  Future<void> saveNow() async {
    // Drop any pending debounced save: this is the save.
    _debounce?.cancel();
    _debounce = null;
    final window = _window;
    if (window == null) return;
    try {
      if (window.isMinimized || window.isFullScreen) {
        // Transient states must not overwrite the good geometry.
        return;
      }
      if (window.isMaximized) {
        // Bounds while maximized return the maximized rect, so keep the last
        // normal bounds and only flip the maximized flag.
        // shortcut: bounds moved less than 500ms before maximize keep the
        // older position; switch to the OS-tracked restore position once
        // nativeapi exposes one (per-event capture would regress snapping).
        final normal = _lastNormalBounds;
        if (normal != null) {
          await WindowPlacement.persistBounds(normal, maximized: true);
        } else {
          final data = await WindowPlacement._read();
          if (data != null) {
            data['maximized'] = true;
            await WindowPlacement._write(data);
          }
        }
        return;
      }
      final bounds = window.bounds.toRect();
      if (bounds.width < WindowPlacement.minimumSize.width ||
          bounds.height < WindowPlacement.minimumSize.height) {
        return;
      }
      _lastNormalBounds = bounds;
      await WindowPlacement.persistBounds(bounds, maximized: false);
    } on Object {
      // Best-effort only.
    }
  }

  void _onWindowEvent(WindowEvent event) {
    switch (event) {
      case WindowMovedEvent():
      case WindowResizedEvent():
        _scheduleSave();
      case WindowMaximizedEvent():
      case WindowRestoredEvent():
      case WindowCloseRequestedEvent():
        unawaited(saveNow());
      default:
        break;
    }
  }
}
