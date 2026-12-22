//! Log level for messages forwarded from Dart into Rust tracing.

use serde::{Deserialize, Serialize};

/// Severity of a Dart-side log line forwarded to the Rust file logger.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DartLogLevel {
    /// Verbose development diagnostics.
    Debug,
    /// Normal informational messages.
    Info,
    /// Non-fatal problems.
    Warn,
    /// Errors.
    Error,
}
