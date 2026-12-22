import 'package:yayma/src/rust/api/logging.dart';
import 'package:yayma/src/rust_models.dart';

/// Local mirror of the Rust `DartLogLevel` values.
enum AppLogLevel { debug, info, warn, error }

/// Forwards a Dart-side message into the Rust tracing pipeline so it lands
/// in the same rotated file log. Fire-and-forget and never throws: logging
/// must not become a failure source of its own.
void appLog(AppLogLevel level, String message) {
  // Single line so entries stay greppable in the file log.
  final line = message.replaceAll('\r', ' ').replaceAll('\n', ' ');
  try {
    // There is no init flag for RustLib; a call before init() throws and is
    // swallowed below like any other logging failure.
    logFromDart(
      level: switch (level) {
        AppLogLevel.debug => DartLogLevel.debug,
        AppLogLevel.info => DartLogLevel.info,
        AppLogLevel.warn => DartLogLevel.warn,
        AppLogLevel.error => DartLogLevel.error,
      },
      message: line,
    ).ignore();
  } on Object catch (_) {}
}
