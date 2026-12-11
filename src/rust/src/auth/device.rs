//! Yandex OAuth device flow (`oauth.yandex.ru`).
//!
//! The Dart login dialog only renders state; HTTP and JSON handling lives in
//! the `yandex-music` crate, this module only maps its types to the FRB DTOs.

use crate::api::auth::{DeviceCodeDto, DeviceTokenDto};
use crate::api::models::AppError;
use yandex_music::api::oauth::device::{self, DeviceToken};

const CLIENT_ID: &str = "23cabbbdc6cd418abb4b39c32c41195d";
const CLIENT_SECRET: &str = "53bc75238f0c4d08a118e51fe9203300";

pub async fn request_device_code() -> Result<DeviceCodeDto, AppError> {
    let code = device::request_device_code(CLIENT_ID).await?;
    let interval = code.interval_secs();
    Ok(DeviceCodeDto {
        user_code: code.user_code,
        device_code: code.device_code,
        verification_url: code.verification_url,
        interval,
    })
}

pub async fn poll_token(device_code: &str) -> Result<DeviceTokenDto, AppError> {
    let token = device::poll_device_token(CLIENT_ID, CLIENT_SECRET, device_code).await?;
    Ok(map_token(token))
}

/// Pending polls carry neither a token nor an error; a rejection keeps the
/// provider's message, falling back to the error code.
fn map_token(token: DeviceToken) -> DeviceTokenDto {
    let error = token.error.map(|error| {
        token
            .error_description
            .unwrap_or_else(|| format!("Авторизация отклонена ({error})."))
    });
    DeviceTokenDto {
        access_token: token.access_token,
        error,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejected_token_uses_description() {
        let dto = map_token(DeviceToken {
            access_token: None,
            error: Some("invalid_grant".to_string()),
            error_description: Some("Code expired".to_string()),
        });
        assert_eq!(dto.error.as_deref(), Some("Code expired"));
    }

    #[test]
    fn pending_token_has_no_error() {
        assert_eq!(map_token(DeviceToken::default()).error, None);
    }
}
