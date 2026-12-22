use serde::Deserialize;

use crate::lyrics::CLIENT;
use crate::lyrics::ParsedLine;
use crate::lyrics::ttml;

const BASE_URL: &str = "https://lyrics-api.boidu.dev";

#[derive(Debug, Deserialize)]
struct TtmlResponse {
    ttml: String,
}

async fn fetch_ttml(
    artist: &str,
    title: &str,
    duration: i32,
    album: Option<&str>,
) -> Result<Option<String>, ()> {
    let mut req = CLIENT
        .get(format!("{BASE_URL}/getLyrics"))
        .query(&[("s", title), ("a", artist)]);
    if duration > 0 {
        req = req.query(&[("d", duration.to_string())]);
    }
    if let Some(album) = album
        && !album.trim().is_empty()
    {
        req = req.query(&[("al", album)]);
    }

    let resp = req.send().await.map_err(|_| ())?;
    // 404 is the provider's normal "no lyrics for this track", not a failure.
    if matches!(resp.status(), reqwest::StatusCode::NOT_FOUND) {
        return Ok(None);
    }
    if !resp.status().is_success() {
        return Err(());
    }
    resp.json::<TtmlResponse>()
        .await
        .map(|r| Some(r.ttml))
        .map_err(|_| ())
}

pub async fn get_lyrics(
    title: &str,
    artist: &str,
    duration: i32,
    album: Option<&str>,
) -> Result<Option<Vec<ParsedLine>>, ()> {
    let Some(raw_ttml) = fetch_ttml(artist, title, duration, album).await? else {
        return Ok(None);
    };
    let parsed = ttml::parse_ttml(&raw_ttml);
    Ok((!parsed.is_empty()).then_some(parsed))
}
