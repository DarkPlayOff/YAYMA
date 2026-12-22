use yandex_music::model::playlist::Playlist;
use yandex_music::model::track::Track;

/// Cover preset used by list rows and cards.
pub(crate) const COVER_SIZE_MEDIUM: &str = "600x600";

/// Builds a sized cover URL from a Yandex URI template (`%%` marks the size),
/// adding the scheme when it is missing.
pub(crate) fn format_cover_ref(uri: &str, size: &str) -> String {
    let prefix = if uri.starts_with("//") {
        "https:"
    } else if uri.starts_with("http") {
        ""
    } else {
        "https://"
    };
    let mut out = String::with_capacity(prefix.len() + uri.len() + size.len());
    out.push_str(prefix);
    match uri.find("%%") {
        Some(pos) => {
            out.push_str(&uri[..pos]);
            out.push_str(size);
            out.push_str(&uri[pos + 2..]);
        }
        None => out.push_str(uri),
    }
    out
}

/// Owned convenience wrapper for callers that already hold an optional URI.
pub(crate) fn format_cover(uri: Option<String>, size: &str) -> Option<String> {
    uri.as_deref().map(|s| format_cover_ref(s, size))
}

pub(crate) fn any_cover(t: &Track) -> Option<&str> {
    t.og_image
        .as_deref()
        .or(t.cover_uri.as_deref())
        .or_else(|| {
            t.albums
                .first()
                .and_then(|a| a.og_image.as_deref().or(a.cover_uri.as_deref()))
        })
}

/// The cover a track would show at `size`, without cloning the source URI.
pub(crate) fn cover_ref(t: &Track, size: &str) -> Option<String> {
    any_cover(t).map(|u| format_cover_ref(u, size))
}

/// `cover.uri` is empty for playlists using an auto-generated "mosaic" cover
/// (no custom art set), so fall back to `og_image`, which Yandex always
/// populates with a rendered cover.
pub(crate) fn playlist_cover_url(playlist: &mut Playlist) -> Option<String> {
    playlist.cover.uri.take().or_else(|| {
        let og_image = std::mem::take(&mut playlist.og_image);
        (!og_image.is_empty()).then_some(og_image)
    })
}

#[cfg(test)]
mod tests {
    use super::format_cover_ref;

    #[test]
    fn replaces_size_template_and_adds_scheme() {
        assert_eq!(
            format_cover_ref("//avatars.yandex.net/a/%%/x", "600x600"),
            "https://avatars.yandex.net/a/600x600/x"
        );
        assert_eq!(
            format_cover_ref("avatars.yandex.net/a/%%", "200x200"),
            "https://avatars.yandex.net/a/200x200"
        );
        assert_eq!(
            format_cover_ref("https://avatars.yandex.net/a/%%", "orig"),
            "https://avatars.yandex.net/a/orig"
        );
        assert_eq!(
            format_cover_ref("https://cdn/plain.jpg", "600x600"),
            "https://cdn/plain.jpg"
        );
    }
}
