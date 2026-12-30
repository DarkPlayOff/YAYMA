//! Startup/bootstrap entry points and app metadata.

use crate::app::initialize_infrastructure;

/// FRB startup hook: installs the panic hook and default user utils before
/// Dart calls [`init_app_infrastructure`] with the real data directory.
#[flutter_rust_bridge::frb(init)]
pub fn init_app() {
    // Before any reqwest/tungstenite client is built anywhere in the app.
    crate::util::tls::ensure_crypto_provider();
    initialize_infrastructure(None);
}

/// Initializes persistent infrastructure in the app data directory and
/// optionally records the compile-time room server override
/// (`--dart-define=YAYMA_ROOM_SERVER`).
pub fn init_app_infrastructure(base_path: Option<String>, room_server_default: Option<String>) {
    initialize_infrastructure(base_path);
    if let Some(url) = room_server_default {
        crate::rooms::configure_default_server(url);
    }
}

/// Running app version (version part of `pubspec.yaml`, without build number).
pub fn get_app_version() -> String {
    crate::version::app_version().to_string()
}
