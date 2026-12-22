//! Application error type and classification helpers shared by the domain
//! layers. The enum is the single error contract crossing the bridge: Dart
//! matches it by variant instead of parsing message strings.

use crate::http::HttpStatusError;

/// Every failure surfaced to Dart through `Result<T, AppError>`.
///
/// Variants are stable; the display strings are English so Dart can map them
/// (or match the variant directly) without depending on provider wording.
#[derive(Debug, Clone, thiserror::Error)]
pub enum AppError {
    /// The upstream music API rejected the request for a non-auth reason.
    #[error("API error: {0}")]
    ApiError(String),
    /// Local SQLite/settings storage failed.
    #[error("Database error: {0}")]
    DbError(String),
    /// The token is missing, expired, or the auth host answered 401.
    #[error("Invalid token or session expired")]
    Unauthorized,
    /// The supplied token itself is malformed/unknown.
    #[error("Invalid token")]
    InvalidToken,
    /// Transport failure: no connection, DNS, timeout.
    #[error("Network error: please check your connection")]
    NetworkError,
    /// The requested entity does not exist on the server.
    #[error("Resource not found: {0}")]
    NotFound(String),
    /// The server throttled the request (HTTP 429).
    #[error("Rate limited: too many requests")]
    RateLimited,
    /// User input failed validation. The message is user-facing Russian.
    #[error("{0}")]
    InvalidInput(String),
    /// Local filesystem operation failed.
    #[error("IO error: {0}")]
    IoError(String),
    /// Anything that could not be classified more precisely.
    #[error("Unknown error: {0}")]
    Unknown(String),
}

impl AppError {
    /// Convenience constructor for a user-facing validation error.
    pub(crate) fn invalid_input(message: impl Into<String>) -> Self {
        Self::InvalidInput(message.into())
    }
}

/// Only the music API host answers 401 for a bad token. A 401 from a CDN or
/// avatar host means the URL is stale, not that the session died — treating it
/// as an auth failure logged users out mid-track.
const AUTH_HOST: &str = "api.music.yandex.net";

/// True when [host] is (or cannot be determined to be anything but) the auth
/// host; an unknown host keeps the previous, conservative behaviour.
fn is_auth_host_str(host: Option<&str>) -> bool {
    host.is_none_or(|h| h == AUTH_HOST)
}

/// True when [url] is (or cannot be determined to be anything but) the auth
/// host; an unknown URL keeps the previous, conservative behaviour.
fn is_auth_host(url: Option<&reqwest::Url>) -> bool {
    is_auth_host_str(url.and_then(|u| u.host_str()))
}

fn classify_reqwest(err: &reqwest::Error) -> AppError {
    if let Some(status) = err.status() {
        return classify_http_status(status.as_u16(), is_auth_host(err.url()), || err.to_string());
    }
    if err.is_timeout() || err.is_connect() {
        AppError::NetworkError
    } else {
        AppError::ApiError(err.to_string())
    }
}

fn classify_http_status(
    status: u16,
    auth_host: bool,
    message: impl FnOnce() -> String,
) -> AppError {
    match status {
        401 if auth_host => AppError::Unauthorized,
        404 => AppError::NotFound(message()),
        429 => AppError::RateLimited,
        _ => AppError::ApiError(message()),
    }
}

impl From<yandex_music::error::ClientError> for AppError {
    fn from(err: yandex_music::error::ClientError) -> Self {
        match err {
            yandex_music::error::ClientError::RequestError { error } => {
                if let Some(status) = error.status() {
                    classify_http_status(status.as_u16(), is_auth_host(error.url()), || {
                        error.to_string()
                    })
                } else if error.is_timeout() || error.is_connect() {
                    AppError::NetworkError
                } else {
                    AppError::ApiError(error.to_string())
                }
            }
            yandex_music::error::ClientError::YandexMusicError { error } => {
                AppError::ApiError(error.message.unwrap_or(error.name))
            }
            yandex_music::error::ClientError::JsonParseError { error } => {
                AppError::Unknown(format!("Deserialization error: {error}"))
            }
            _ => AppError::Unknown(err.to_string()),
        }
    }
}

impl From<rusqlite::Error> for AppError {
    fn from(err: rusqlite::Error) -> Self {
        AppError::DbError(err.to_string())
    }
}

impl From<reqwest::Error> for AppError {
    fn from(err: reqwest::Error) -> Self {
        classify_reqwest(&err)
    }
}

impl From<std::io::Error> for AppError {
    fn from(err: std::io::Error) -> Self {
        AppError::IoError(err.to_string())
    }
}

impl From<Box<dyn std::error::Error + Send + Sync>> for AppError {
    fn from(err: Box<dyn std::error::Error + Send + Sync>) -> Self {
        // `send_with_retry` boxes an [HttpStatusError] that still knows its
        // host: apply the same host rule as the typed branches instead of
        // string matching, so a stale CDN link's 401 is not mistaken for a
        // dead session.
        if let Some(e) = err.downcast_ref::<HttpStatusError>() {
            return classify_http_status(e.status, is_auth_host_str(e.host.as_deref()), || {
                e.to_string()
            });
        }
        let err = match err.downcast::<yandex_music::error::ClientError>() {
            Ok(e) => return AppError::from(*e),
            Err(err) => err,
        };
        if let Some(e) = err.downcast_ref::<reqwest::Error>() {
            return classify_reqwest(e);
        }
        AppError::ApiError(err.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn boxed(status: u16, host: &str) -> Box<dyn std::error::Error + Send + Sync> {
        Box::new(HttpStatusError {
            status,
            host: Some(host.to_string()),
        })
    }

    #[test]
    fn boxed_401_from_auth_host_is_unauthorized() {
        assert!(matches!(
            AppError::from(boxed(401, "api.music.yandex.net")),
            AppError::Unauthorized
        ));
    }

    #[test]
    fn boxed_401_from_cdn_host_is_not_unauthorized() {
        // A stale signed download link answers 401 without the session dying.
        assert!(!matches!(
            AppError::from(boxed(401, "strm.yandex.net")),
            AppError::Unauthorized
        ));
    }

    #[test]
    fn boxed_status_maps_to_typed_variants() {
        assert!(matches!(
            AppError::from(boxed(404, "strm.yandex.net")),
            AppError::NotFound(_)
        ));
        assert!(matches!(
            AppError::from(boxed(429, "api.music.yandex.net")),
            AppError::RateLimited
        ));
    }
}
