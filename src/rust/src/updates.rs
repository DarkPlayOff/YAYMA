//! GitHub release update check.

use crate::error::AppError;
use crate::model::AppUpdateInfoDto;

fn is_newer_version(current: &str, latest: &str) -> bool {
    let clean = |v: &str| -> String {
        let mut cleaned = v.trim().to_lowercase();
        if cleaned.starts_with('v') {
            cleaned.remove(0);
        }
        if let Some(pos) = cleaned.find('+') {
            cleaned.truncate(pos);
        }
        cleaned
    };

    let cur_clean = clean(current);
    let lat_clean = clean(latest);

    let cur_parts: Vec<i32> = cur_clean
        .split('.')
        .map(|s| s.parse().unwrap_or(0))
        .collect();
    let lat_parts: Vec<i32> = lat_clean
        .split('.')
        .map(|s| s.parse().unwrap_or(0))
        .collect();

    let max_len = std::cmp::max(cur_parts.len(), lat_parts.len());
    for i in 0..max_len {
        let cur_val = *cur_parts.get(i).unwrap_or(&0);
        let lat_val = *lat_parts.get(i).unwrap_or(&0);
        if lat_val > cur_val {
            return true;
        }
        if lat_val < cur_val {
            return false;
        }
    }
    false
}

/// Fetches the latest GitHub release and compares its tag with the running
/// app version.
pub async fn check_for_updates() -> Result<AppUpdateInfoDto, AppError> {
    let client = reqwest::Client::builder()
        .user_agent("yayma-app")
        .redirect(crate::http::public_redirect_policy())
        .build()?;

    let response = client
        .get("https://api.github.com/repos/DarkPlayOff/YAYMA/releases/latest")
        .header("Accept", "application/vnd.github.v3+json")
        .send()
        .await?;

    if !response.status().is_success() {
        tracing::warn!(status = %response.status(), "update_check_request_rejected");
        return Err(AppError::ApiError(format!(
            "Update check rejected with HTTP {}",
            response.status()
        )));
    }

    #[derive(serde::Deserialize)]
    struct GithubRelease {
        tag_name: String,
        body: Option<String>,
        html_url: String,
    }

    let release: GithubRelease = response.json().await?;
    let current_version = crate::version::app_version().to_string();
    let has_update = is_newer_version(&current_version, &release.tag_name);

    if has_update {
        tracing::info!(version = %release.tag_name, "update_available");
    }

    Ok(AppUpdateInfoDto {
        latest_version: release.tag_name,
        changelog: release.body.unwrap_or_default(),
        url: release.html_url,
        has_update,
    })
}

#[cfg(test)]
mod tests {
    use super::is_newer_version;

    #[test]
    fn compares_dotted_versions_with_prefix_and_build_metadata() {
        assert!(is_newer_version("2.8.0+1", "v2.9.0"));
        assert!(!is_newer_version("2.9.0", "2.8.9"));
        assert!(!is_newer_version("2.8.0+1", "2.8.0"));
        assert!(is_newer_version("2.8", "2.8.1"));
    }
}
