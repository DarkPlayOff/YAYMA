//! Application update check payloads.

use serde::{Deserialize, Serialize};

/// Latest GitHub release information returned by `check_for_updates`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppUpdateInfoDto {
    /// Release tag name (may start with "v").
    pub latest_version: String,
    /// Release body/changelog.
    pub changelog: String,
    /// HTML page of the release.
    pub url: String,
    /// True when `latest_version` is newer than the running app version.
    pub has_update: bool,
}
