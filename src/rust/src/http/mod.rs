use crate::model::AudioQuality;
use parking_lot::RwLock;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;

use reqwest::header::{AUTHORIZATION, HeaderMap, HeaderValue};
use yandex_music::client::retry::{retry_on, retryable_status};
use yandex_music::{DEFAULT_CLIENT_ID, YandexMusicClient};

mod auth;
mod history;
mod library;
mod likes;
mod playlists;
mod plays;
mod rotor;
mod streaming;
mod uploads;

// `get-file-info`/`get-file-info/batch` sit directly on the playback critical path (called from
// StreamManager::create_stream_session before any audio can start), and the 15s buffering
// watchdog in AudioController silently pauses playback if that path stalls. Without its own
// timeout this request could otherwise hang far longer than 15s, so it errors out well before
// the watchdog would kick in, giving a real `Event::Error` instead of an unexplained pause.
const FILE_INFO_REQUEST_TIMEOUT: Duration = Duration::from_secs(10);

/// Redirect policy for requests to untrusted hosts (spoof audio/covers,
/// third-party downloads). Every hop must stay HTTPS and resolve to a
/// literal public address, so a public URL cannot bounce into localhost/LAN.
pub(crate) fn public_redirect_policy() -> reqwest::redirect::Policy {
    reqwest::redirect::Policy::custom(|attempt| {
        if attempt.previous().len() >= 10 {
            return attempt.error("too many redirects");
        }
        if crate::util::hosts::is_public_url(attempt.url().as_str()) {
            attempt.follow()
        } else {
            attempt.error("blocked redirect to non-https or non-public destination")
        }
    })
}

/// A finished HTTP response whose body was never read, boxed as the error of
/// [`send_with_retry`]. Carries the host so the `AppError` conversion can tell
/// a real auth-API 401 from a stale signed CDN link.
#[derive(Debug, thiserror::Error)]
#[error("HTTP {status}")]
pub struct HttpStatusError {
    pub status: u16,
    pub host: Option<String>,
}

impl From<&reqwest::Response> for HttpStatusError {
    fn from(response: &reqwest::Response) -> Self {
        HttpStatusError {
            status: response.status().as_u16(),
            host: response.url().host_str().map(str::to_string),
        }
    }
}

/// Execute a raw request with the crate's bounded retry policy. Transient
/// statuses and requests that never got an answer are repeated; other
/// statuses are returned at once. The reqwest client timeout provides
/// cancellation of the in-flight operation.
pub async fn send_with_retry<F>(mut make_request: F) -> Result<reqwest::Response>
where
    F: FnMut() -> reqwest::RequestBuilder,
{
    retry_on(
        || {
            let request = make_request().send();
            async {
                match request.await {
                    Ok(response) if response.status().is_success() => Ok(response),
                    Ok(response) => Err(Box::new(HttpStatusError::from(&response))
                        as Box<dyn std::error::Error + Send + Sync>),
                    Err(error) => Err(Box::new(error) as Box<dyn std::error::Error + Send + Sync>),
                }
            }
        },
        |error| match error.downcast_ref::<HttpStatusError>() {
            Some(error) => retryable_status(error.status),
            None => true,
        },
    )
    .await
}

pub struct ApiService {
    pub client: Arc<YandexMusicClient>,
    /// Separate client for `get-file-info`/`get-file-info/batch`: the crate's
    /// bundled sign key is only valid for its own default client identity
    /// (`DEFAULT_CLIENT_ID`), which doesn't match the desktop identity `client`
    /// above uses for everything else — signing with one and identifying as
    /// the other gets the request rejected with 403.
    file_info_client: Arc<YandexMusicClient>,
    pub http_client: reqwest::Client,
    /// Plain client for URLs that are not Yandex-owned (FckCensor list,
    /// third-party replacement audio): system trust roots, no auth headers.
    pub third_party_client: reqwest::Client,
    /// Header-less client for signed audio-stream URLs, shared with the
    /// stream manager so startup builds one bare client, not two.
    pub bare_http_client: reqwest::Client,
    user_id: u64,
    pub quality: RwLock<AudioQuality>,
    /// "Меньше ИИ": ask the rotor for fewer AI-generated tracks. The official
    /// clients express this as the `X-Yandex-Music-AI-Content-Rate` header on
    /// session requests, not as a body field.
    ai_reduction: AtomicBool,
}

#[derive(Debug)]
pub enum LikedTracksSync {
    /// Server confirmed our stored revision (section has no `values`):
    /// nothing to apply, keep the cached snapshot unchanged.
    Unchanged,
    Changed {
        revision: u64,
        /// Base track ids (strings in the API payload, e.g. `"156189026"`).
        liked_track_ids: Vec<String>,
        disliked_track_ids: Vec<String>,
    },
}

#[derive(Clone, Debug)]
pub struct TrackStreamInfo {
    pub url: String,
    pub mirror_urls: Vec<String>,
    pub codec: String,
    pub bitrate_kbps: u32,
}

impl ApiService {
    pub async fn new(token: String, user_id: Option<u64>) -> Result<Self> {
        let quality = RwLock::new(AudioQuality::default());

        let mut headers = HeaderMap::new();
        headers.insert(
            AUTHORIZATION,
            HeaderValue::from_str(&format!("OAuth {}", token))?,
        );
        headers.insert(
            "X-Yandex-Music-Client",
            HeaderValue::from_str("YandexMusicDesktopAppWindows/5.110.1")?,
        );
        headers.insert("Accept-Language", HeaderValue::from_str("ru")?);
        headers.insert("Accept", HeaderValue::from_str("*/*")?);
        // Deliberately NOT setting X-Yandex-Music-Without-Invocation-Info here:
        // it strips `invocationInfo`/`exec-duration-millis` from every
        // response, which breaks the crate's strict typed deserialization
        // for account/playlists/etc.
        headers.insert(
            "Origin",
            HeaderValue::from_str("music-application://desktop")?,
        );

        let http_client = crate::util::tls::builder()
            .user_agent(crate::util::tls::USER_AGENT)
            .default_headers(headers.clone())
            .brotli(true)
            // This client also carries full-track downloads and uploads, so a
            // total deadline would kill any body that needs more than 10 s to
            // transfer. Per-read stall detection keeps a stuck request from
            // blocking playback indefinitely without capping body size/time.
            .connect_timeout(FILE_INFO_REQUEST_TIMEOUT)
            .read_timeout(FILE_INFO_REQUEST_TIMEOUT)
            .build()?;

        let third_party_client = reqwest::Client::builder()
            .user_agent(crate::util::tls::USER_AGENT)
            .connect_timeout(FILE_INFO_REQUEST_TIMEOUT)
            .read_timeout(FILE_INFO_REQUEST_TIMEOUT)
            .brotli(true)
            .redirect(public_redirect_policy())
            .build()?;

        let bare_http_client = crate::util::tls::builder()
            .pool_max_idle_per_host(4)
            .pool_idle_timeout(Duration::from_secs(60))
            .connect_timeout(Duration::from_secs(10))
            .read_timeout(Duration::from_secs(10))
            .redirect(public_redirect_policy())
            .build()
            .unwrap_or_else(|e| {
                tracing::error!(error = %e, "bare_http_client_build_failed_using_default");
                reqwest::Client::new()
            });

        let client = Arc::new(YandexMusicClient::from_client(http_client.clone()));

        let mut file_info_headers = HeaderMap::with_capacity(2);
        file_info_headers.insert(
            AUTHORIZATION,
            HeaderValue::from_str(&format!("OAuth {}", token))?,
        );
        file_info_headers.insert(
            "X-Yandex-Music-Client",
            HeaderValue::from_str(DEFAULT_CLIENT_ID)?,
        );
        let file_info_http_client = crate::util::tls::builder()
            .default_headers(file_info_headers)
            .timeout(FILE_INFO_REQUEST_TIMEOUT)
            .build()?;
        let file_info_client = Arc::new(
            YandexMusicClient::builder(token)
                .custom_client(file_info_http_client)
                .build()?,
        );

        let user_id = if let Some(uid) = user_id {
            uid
        } else {
            client
                .get_account_status()
                .await?
                .account
                .uid
                .ok_or_else(|| {
                    Box::<dyn std::error::Error + Send + Sync>::from("No user id found")
                })?
        };

        Ok(Self {
            client,
            file_info_client,
            http_client,
            third_party_client,
            bare_http_client,
            user_id,
            quality,
            ai_reduction: AtomicBool::new(false),
        })
    }

    /// Picks the client that may talk to `url`: the Yandex client only for
    /// Yandex hosts, the plain one otherwise.
    pub fn client_for_url(&self, url: &str) -> &reqwest::Client {
        if crate::util::hosts::is_yandex_host(url) {
            &self.http_client
        } else {
            &self.third_party_client
        }
    }

    pub fn set_quality(&self, quality: AudioQuality) {
        *self.quality.write() = quality;
    }

    pub fn get_quality(&self) -> AudioQuality {
        *self.quality.read()
    }

    async fn fetch_first<T, Fut, E>(&self, fut: Fut) -> Result<T>
    where
        Fut: std::future::Future<Output = std::result::Result<Vec<T>, E>>,
        E: Into<Box<dyn std::error::Error + Send + Sync>>,
    {
        fut.await
            .map_err(|e| e.into())?
            .into_iter()
            .next()
            .ok_or_else(|| "Not found".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    #[tokio::test]
    async fn redirect_policy_rejects_private_https_hop() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind");
        let addr = listener.local_addr().expect("addr");
        let server = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.expect("accept");
            let mut buf = [0u8; 1024];
            let _ = socket.read(&mut buf).await;
            let response = "HTTP/1.1 302 Found\r\nLocation: https://192.168.1.10/secret\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
            let _ = socket.write_all(response.as_bytes()).await;
        });

        let client = reqwest::Client::builder()
            .redirect(public_redirect_policy())
            .build()
            .expect("client");
        let result = tokio::time::timeout(
            Duration::from_secs(5),
            client.get(format!("http://{addr}/start")).send(),
        )
        .await
        .expect("redirect should not hang");
        let err = result.expect_err("private redirect must be rejected");
        assert!(
            err.is_redirect() || err.to_string().contains("redirect"),
            "unexpected error: {err}"
        );
        server.await.expect("server task");
    }
}
