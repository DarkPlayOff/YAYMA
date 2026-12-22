//! App version read once at compile time from `pubspec.yaml`.

/// Running app version (version part of `pubspec.yaml`, without build number).
pub fn app_version() -> &'static str {
    env!("PUBSPEC_VERSION")
}
