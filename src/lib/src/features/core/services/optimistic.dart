import 'package:signals_flutter/signals_flutter.dart';

/// Sets [signal] to [value] optimistically, then runs [action].
/// If [action] returns false or throws, the previous value is restored
/// (a throw is rethrown); otherwise returns the action's result.
Future<bool> optimisticSignal<T>(
  FlutterSignal<T> signal,
  T value,
  Future<bool> Function() action,
) async {
  final previous = signal.peek();
  signal.value = value;
  try {
    final ok = await action();
    if (!ok) signal.value = previous;
    return ok;
  } on Object {
    signal.value = previous;
    rethrow;
  }
}
