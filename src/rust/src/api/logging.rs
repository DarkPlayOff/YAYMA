//! Forwards Dart-side log lines into the Rust tracing pipeline.

use crate::model::DartLogLevel;

/// Logs a message coming from Dart so it lands in the same rotated file log
/// as Rust entries.
pub fn log_from_dart(level: DartLogLevel, message: String) {
    match level {
        DartLogLevel::Debug => tracing::debug!(source = "dart", "{message}"),
        DartLogLevel::Info => tracing::info!(source = "dart", "{message}"),
        DartLogLevel::Warn => tracing::warn!(source = "dart", "{message}"),
        DartLogLevel::Error => tracing::error!(source = "dart", "{message}"),
    }
}
