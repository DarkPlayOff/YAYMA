//! Host checks for URLs that come from outside the app's own API calls —
//! FckCensor list entries, manual spoof URLs, room queue covers.
//!
//! The app's Yandex clients carry the OAuth token and trust the RU whitelist
//! root, so only Yandex-owned hosts may go through them. Anything else is
//! fetched by a plain client with the system trust store and no credentials.

use std::net::IpAddr;

fn host_of(url: &str) -> Option<String> {
    let parsed = reqwest::Url::parse(url).ok()?;
    if parsed.scheme() != "https" {
        return None;
    }
    parsed
        .host_str()
        .map(|host| host.trim_end_matches('.').to_ascii_lowercase())
}

fn domain_is(host: &str, domain: &str) -> bool {
    host == domain || host.ends_with(&format!(".{domain}"))
}

/// Yandex-owned hosts whose TLS may use the bundled whitelist root and the
/// authenticated API client.
pub fn is_yandex_host(url: &str) -> bool {
    let Some(host) = host_of(url) else {
        return false;
    };
    ["yandex.net", "yandex.ru", "yandex.com", "yandexcloud.net"]
        .iter()
        .any(|domain| domain_is(&host, domain))
}

/// The exact cover hosts a remote list patch may point at. Kept in sync with
/// the room server's `COVER_HOSTS`: every other host is dropped, because a
/// poisoned list would otherwise make each device fetch from its server.
pub fn is_yandex_cover_host(url: &str) -> bool {
    let Some(host) = host_of(url) else {
        return false;
    };
    matches!(
        host.as_str(),
        "avatars.yandex.net" | "avatars.mds.yandex.net" | "music-avatars.music.yandex.net"
    )
}

/// Rejects loopback, private and link-local IP literals. HTTPS URLs from a
/// third-party list must not probe the user's LAN.
pub fn is_public_url(url: &str) -> bool {
    let Ok(parsed) = reqwest::Url::parse(url) else {
        return false;
    };
    if parsed.scheme() != "https" {
        return false;
    }
    match parsed
        .host_str()
        .and_then(|h| h.trim_matches(['[', ']']).parse::<IpAddr>().ok())
    {
        Some(IpAddr::V4(ip)) => {
            !ip.is_loopback()
                && !ip.is_private()
                && !ip.is_link_local()
                && !ip.is_unspecified()
                && !ip.is_multicast()
        }
        Some(IpAddr::V6(ip)) => {
            let first = ip.segments()[0];
            let unique_local = first & 0xfe00 == 0xfc00;
            let link_local = first & 0xffc0 == 0xfe80;
            !ip.is_loopback()
                && !ip.is_unspecified()
                && !ip.is_multicast()
                && !unique_local
                && !link_local
                && !ip.to_ipv4_mapped().is_some_and(|v4| {
                    v4.is_loopback() || v4.is_private() || v4.is_link_local() || v4.is_unspecified()
                })
        }
        None => parsed.host_str().is_some_and(|h| {
            let h = h.trim_end_matches('.').to_ascii_lowercase();
            // A public host name is dotted and not a local suffix: bare
            // names ("nas"), "foo.localhost" and mDNS/LAN suffixes resolve
            // inside the user's network even though they are not IP literals.
            h.contains('.')
                && !h.ends_with(".localhost")
                && !h.ends_with(".local")
                && !h.ends_with(".internal")
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn yandex_hosts_are_recognised_by_suffix() {
        assert!(is_yandex_host("https://api.music.yandex.net/x"));
        assert!(is_yandex_host("https://strm.yandex.net/x"));
        assert!(is_yandex_host("https://avatars.mds.yandex.net/x"));
        assert!(!is_yandex_host("https://yandex.net.evil.example/x"));
        assert!(!is_yandex_host("https://evil.example/https://yandex.net"));
        assert!(!is_yandex_host("http://strm.yandex.net/x"));
    }

    #[test]
    fn only_yandex_avatar_hosts_pass_as_remote_covers() {
        assert!(is_yandex_cover_host("https://avatars.yandex.net/x"));
        assert!(is_yandex_cover_host("https://avatars.mds.yandex.net/x"));
        assert!(is_yandex_cover_host(
            "https://music-avatars.music.yandex.net/x"
        ));
        assert!(!is_yandex_cover_host(
            "https://avatars.yandex.net.evil.example/x"
        ));
        assert!(!is_yandex_cover_host(
            "https://avatars.yandex.net@evil.example/x"
        ));
        assert!(!is_yandex_cover_host("https://strm.yandex.net/x"));
        assert!(!is_yandex_cover_host("http://avatars.yandex.net/x"));
    }

    #[test]
    fn private_and_lan_hosts_are_not_public() {
        assert!(is_public_url("https://cdn.example.net/a.mp3"));
        assert!(!is_public_url("https://127.0.0.1/a.mp3"));
        assert!(!is_public_url("https://192.168.1.10/a.mp3"));
        assert!(!is_public_url("https://[::1]/a.mp3"));
        assert!(!is_public_url("https://localhost/a.mp3"));
        assert!(!is_public_url("https://foo.localhost/a.mp3"));
        assert!(!is_public_url("https://nas.local/a.mp3"));
        assert!(!is_public_url("https://router/a.mp3"));
        assert!(!is_public_url("https://host.internal/a.mp3"));
        assert!(!is_public_url("http://cdn.example.net/a.mp3"));
    }
}
