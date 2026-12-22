//! Authentication and account payloads.

use serde::{Deserialize, Serialize};

fn default_interval() -> u32 {
    5
}

/// Device-flow authorization code shown to the user.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceCodeDto {
    /// Short code the user enters on the verification page.
    pub user_code: String,
    /// Opaque device code passed back while polling for the token.
    pub device_code: String,
    /// URL of the verification page.
    pub verification_url: String,
    /// Poll interval in seconds; defaults to 5 when the provider omits it.
    #[serde(default = "default_interval")]
    pub interval: u32,
}

/// Result of one device-flow token poll.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceTokenDto {
    /// OAuth access token once the user confirmed on the provider page.
    pub access_token: Option<String>,
    /// Provider rejection message; `None` while the user has not confirmed
    /// yet.
    pub error: Option<String>,
}

impl UserAccountDto {
    pub(crate) fn from_yandex(
        status: yandex_music::model::account::status::AccountStatus,
        avatar_url: Option<String>,
    ) -> Self {
        Self {
            uid: status.account.uid.unwrap_or(0) as i64,
            login: status.account.login.unwrap_or_default(),
            full_name: status.account.full_name,
            display_name: status.account.display_name,
            has_plus: status.plus.has_plus,
            avatar_url,
        }
    }
}

/// Signed-in Yandex account profile.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UserAccountDto {
    /// Yandex account uid.
    pub uid: i64,
    /// Login name.
    pub login: String,
    /// Full name from the account profile.
    pub full_name: Option<String>,
    /// Display name from the account profile.
    pub display_name: Option<String>,
    /// Whether the account has an active Yandex Plus subscription.
    pub has_plus: bool,
    /// Avatar URL when the profile carries one.
    pub avatar_url: Option<String>,
}
