import 'package:signals_flutter/signals_flutter.dart';

enum AppNotificationLevel { error, warning, success }

class AppNotification {
  final String message;
  final AppNotificationLevel level;
  final DateTime timestamp;

  AppNotification({
    required this.message,
    this.level = AppNotificationLevel.error,
  }) : timestamp = DateTime.now();

  bool get isError => level == AppNotificationLevel.error;
}

final FlutterSignal<AppNotification?> appNotificationSignal =
    signal<AppNotification?>(null);

void showAppError(String message) {
  appNotificationSignal.value = AppNotification(message: message);
}

void showAppWarning(String message) {
  appNotificationSignal.value = AppNotification(
    message: message,
    level: AppNotificationLevel.warning,
  );
}

void showAppSuccess(String message) {
  appNotificationSignal.value = AppNotification(
    message: message,
    level: AppNotificationLevel.success,
  );
}
