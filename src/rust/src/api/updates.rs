//! Update check bridge function.

use crate::error::AppError;
use crate::model::AppUpdateInfoDto;

/// Checks the latest GitHub release. Returns the release info (with
/// `has_update` computed against the running version) or a typed error.
pub async fn check_for_updates() -> Result<AppUpdateInfoDto, AppError> {
    crate::updates::check_for_updates().await
}
