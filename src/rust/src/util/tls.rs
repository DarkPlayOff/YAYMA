//! Scoped TLS trust for Yandex hosts under RU whitelist restrictions.
//!
//! - `CN=Russian Trusted Root CA` (Ministry of Digital Development,
//!   SHA256 `D2:6D:…:CF:31`, valid through 2032-02-27).
//!   Cross-check with https://www.gosuslugi.ru/crt.
//!
//! This root is attached to clients that routinely talk to Yandex hosts
//! (API, streaming CDN, cover art via `HttpCache`). Third-party clients
//! (lyrics providers, GitHub update checks) keep the default verifier, so
//! a state-controlled CA is not in a position to MITM non-Yandex traffic
//! under current callers. `HttpCache::get_file` enforces the split itself:
//! it routes by `is_yandex_host` (strict suffix match, https only), sending
//! everything else through the plain client, and both clients block
//! redirects to non-https or non-public destinations.

use yandex_music::{DEFAULT_CLIENT_ID, YandexMusicClient};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;

/// User agent for clients that talk to Yandex hosts (API, CDN, cover art).
/// One constant so the advertised app version cannot drift between clients.
pub const USER_AGENT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/122.0.0.0 Safari/537.36 YandexMusic/5.110.1";

const RUSSIAN_TRUSTED_ROOT_CA: &[u8] =
    include_bytes!("../../../assets/certs/russian-trusted-root-ca.pem");
/// Mozilla bundle for the Android fallback below (PEM, 112 roots, fetched
/// 2026-12-31 from https://curl.se/ca/cacert.pem — refresh periodically).
/// `reqwest` cannot merge extra roots into the Android platform verifier,
/// so there we pin the whole trust store instead of merging.
#[cfg(target_os = "android")]
const MOZILLA_BUNDLE: &[u8] = include_bytes!("../../../assets/certs/mozilla-cacert.pem");

/// Installs ring as the process-wide rustls crypto provider. reqwest is
/// built with `rustls-no-provider`, so someone must install one before the
/// first client is built; called from the FRB init hook and from
/// [`builder`] (which tests exercise without the init hook).
// ring's provider is deprecated only for lacking post-quantum key exchange,
// which none of our TLS endpoints require.
#[allow(deprecated)]
pub fn ensure_crypto_provider() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        let _ = rustls::crypto::CryptoProvider::install_default(
            rustls::crypto::ring::default_provider(),
        );
    });
}

/// Base builder for every client talking to Yandex hosts, with the bundled
/// whitelist roots attached. Desktop merges them into the platform verifier
/// (system + Mozilla roots keep working); Android falls back to a pinned
/// Mozilla + extras bundle.
pub fn builder() -> reqwest::ClientBuilder {
    ensure_crypto_provider();
    let extra = extra_roots();
    if extra.is_empty() {
        return reqwest::Client::builder();
    }
    #[cfg(target_os = "android")]
    {
        android_pinned_bundle(reqwest::Client::builder(), extra)
    }
    #[cfg(not(target_os = "android"))]
    {
        reqwest::Client::builder().tls_certs_merge(extra)
    }
}

/// Ready `YandexMusicClient` on the same scoped trust. `custom_client`
/// overrides the defaults `ClientBuilder` sets, so headers are replicated here.
pub fn yandex_music_client(token: String) -> Result<YandexMusicClient> {
    let mut headers = reqwest::header::HeaderMap::with_capacity(2);
    headers.insert(
        reqwest::header::AUTHORIZATION,
        reqwest::header::HeaderValue::from_str(&format!("OAuth {token}"))?,
    );
    headers.insert(
        "X-Yandex-Music-Client",
        reqwest::header::HeaderValue::from_str(DEFAULT_CLIENT_ID)?,
    );
    let http_client = builder().default_headers(headers).build()?;
    Ok(YandexMusicClient::builder(token)
        .custom_client(http_client)
        .build()?)
}

/// Parse the bundled whitelist root. Failure is logged and skipped so a
/// stale/corrupt PEM can never break client construction outright.
fn extra_roots() -> Vec<reqwest::Certificate> {
    match reqwest::Certificate::from_pem(RUSSIAN_TRUSTED_ROOT_CA) {
        Ok(cert) => vec![cert],
        Err(error) => {
            tracing::warn!(%error, "skipping bundled TLS root");
            Vec::new()
        }
    }
}

/// Android-only: platform-verifier extra-root merge is unsupported by
/// `reqwest`, so build a `tls_certs_only` bundle (Mozilla + extras) instead.
#[cfg(target_os = "android")]
fn android_pinned_bundle(
    builder: reqwest::ClientBuilder,
    extra: Vec<reqwest::Certificate>,
) -> reqwest::ClientBuilder {
    let mut all = match reqwest::Certificate::from_pem_bundle(MOZILLA_BUNDLE) {
        Ok(bundle) => bundle,
        Err(error) => {
            tracing::warn!(%error, "mozilla bundle unreadable, extras only");
            Vec::new()
        }
    };
    all.extend(extra);
    if all.is_empty() {
        builder
    } else {
        builder.tls_certs_only(all)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bundled_root_parses() {
        assert_eq!(extra_roots().len(), 1);
    }

    #[test]
    fn yandex_clients_build() {
        assert!(builder().build().is_ok());
        assert!(yandex_music_client("test-token".to_string()).is_ok());
    }
}
