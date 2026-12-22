//! Lyrics lookup orchestration: provider races, fallback chain and
//! persisted enable/disable settings. The `api::content` module only forwards
//! bridge methods here.

use crate::app::AppContext;
use crate::error::AppError;
use crate::lyrics::{
    LyricsQuery, ParsedLine, ProviderId, fetch_from_provider, has_word_sync, lrc, timeline,
    to_lines_dto,
};
use crate::model::{LyricsProviderSettingDto, LyricsResultDto};
use futures::StreamExt;
use futures::stream::FuturesUnordered;
use std::collections::HashMap;
use std::time::Duration;

const ENABLED_KEY: &str = "lyrics_provider_enabled";

/// Hard ceiling on a single provider's lookup, so one slow/hanging source
/// can't stall the whole fallback chain (and the "Текст отсутствует" (no lyrics) empty
/// state in the UI) indefinitely.
const PROVIDER_TIMEOUT: Duration = Duration::from_secs(10);

/// Providers that can return word-level (karaoke) timing, derived from
/// `ProviderId::supports_word_sync` so adding a provider only ever needs to
/// update that one place.
fn word_sync_batch() -> Vec<ProviderId> {
    ProviderId::ALL
        .into_iter()
        .filter(ProviderId::supports_word_sync)
        .collect()
}

async fn resolve_enabled(ctx: &AppContext) -> HashMap<String, bool> {
    ctx.core
        .db
        .lock()
        .await
        .load_setting::<HashMap<String, bool>>(ENABLED_KEY)
        .await
        .ok()
        .flatten()
        .unwrap_or_default()
}

fn is_enabled(enabled: &HashMap<String, bool>, provider: ProviderId) -> bool {
    // Yandex Music is the primary source and can't be turned off — if every
    // alternative source is disabled (or fails), it's the guaranteed
    // fallback for lyrics.
    if provider == ProviderId::Yandex {
        return true;
    }
    enabled.get(provider.key()).copied().unwrap_or(true)
}

fn warn_provider_timeout(ctx: &AppContext, provider: ProviderId) {
    ctx.send_event(crate::model::AppEvent::Notification {
        title: "Текст песни".to_string(),
        message: format!(
            "Источник «{}» не ответил вовремя, пробуем следующий",
            provider.display_name()
        ),
    });
}

/// Outcome of one provider lookup: lines when found, or `failed` when the
/// provider could not be reached/understood (as opposed to "no lyrics").
#[derive(Default)]
struct ProviderFetch {
    lines: Option<Vec<ParsedLine>>,
    failed: bool,
}

async fn fetch_provider(
    ctx: &AppContext,
    provider: ProviderId,
    track_id: &str,
    query: Option<&LyricsQuery>,
) -> ProviderFetch {
    if provider == ProviderId::Yandex {
        let raw = ctx
            .core
            .api
            .fetch_lyrics(
                track_id.to_string(),
                yandex_music::model::info::lyrics::LyricsFormat::LRC,
            )
            .await;
        // `Ok(None)` is a track without lyrics; an error is a failed request,
        // and the next provider gets its turn either way.
        let raw = match raw {
            Ok(Some(raw)) => raw,
            Ok(None) => return ProviderFetch::default(),
            Err(error) => {
                tracing::debug!(track_id, %error, "yandex_lyrics_failed");
                return ProviderFetch {
                    lines: None,
                    failed: true,
                };
            }
        };
        let lines = lrc::parse(&raw);
        return ProviderFetch {
            lines: (!lines.is_empty()).then_some(lines),
            failed: false,
        };
    }
    let Some(query) = query else {
        return ProviderFetch::default();
    };
    match fetch_from_provider(provider, query).await {
        Ok(lines) => ProviderFetch {
            lines,
            failed: false,
        },
        Err(_) => ProviderFetch {
            lines: None,
            failed: true,
        },
    }
}

async fn fetch_provider_timed(
    ctx: &AppContext,
    provider: ProviderId,
    track_id: &str,
    query: Option<&LyricsQuery>,
) -> (Option<(ProviderId, Vec<ParsedLine>)>, bool) {
    match tokio::time::timeout(
        PROVIDER_TIMEOUT,
        fetch_provider(ctx, provider, track_id, query),
    )
    .await
    {
        Ok(outcome) => (outcome.lines.map(|lines| (provider, lines)), outcome.failed),
        Err(_) => {
            warn_provider_timeout(ctx, provider);
            (None, true)
        }
    }
}

/// Result of racing a provider batch: `word_sync` is set as soon as a
/// word-synced result lands (the winner); `first_any` is the earliest
/// response regardless of sync quality, kept as a fallback so a caller that
/// rejects the word-sync miss doesn't need to re-query the same providers.
struct BatchResult {
    word_sync: Option<(ProviderId, Vec<ParsedLine>)>,
    first_any: Option<(ProviderId, Vec<ParsedLine>)>,
    failed: bool,
}

/// Races every provider in `batch` concurrently, returning as soon as the
/// first word-synced result lands (the rest are dropped/cancelled at that
/// point). If the whole batch drains with no word-synced result, the
/// earliest response of any kind is still returned via `first_any`.
async fn race_batch(
    ctx: &AppContext,
    track_id: &str,
    query: Option<&LyricsQuery>,
    batch: &[ProviderId],
) -> BatchResult {
    let mut pending: FuturesUnordered<_> = batch
        .iter()
        .map(|&provider| fetch_provider_timed(ctx, provider, track_id, query))
        .collect();

    let mut first_any: Option<(ProviderId, Vec<ParsedLine>)> = None;
    let mut failed = false;

    while let Some((result, provider_failed)) = pending.next().await {
        failed |= provider_failed;
        let Some((provider, lines)) = result else {
            continue;
        };
        if has_word_sync(&lines) {
            // Winner: the rest of `pending` is dropped here, cancelling
            // whatever's still in flight instead of waiting on it.
            return BatchResult {
                word_sync: Some((provider, lines)),
                first_any,
                failed,
            };
        }
        if first_any.is_none() {
            first_any = Some((provider, lines));
        }
    }

    BatchResult {
        word_sync: None,
        first_any,
        failed,
    }
}

async fn build_query(ctx: &AppContext, track_id: &str) -> (Option<LyricsQuery>, bool) {
    let fetch = ctx.core.api.fetch_tracks(vec![track_id.to_string()]);
    let tracks = match tokio::time::timeout(PROVIDER_TIMEOUT, fetch).await {
        Err(_) => {
            tracing::debug!(track_id, "lyrics_track_metadata_timeout");
            return (None, true);
        }
        Ok(Err(error)) => {
            tracing::debug!(track_id, %error, "lyrics_track_metadata_failed");
            return (None, true);
        }
        Ok(Ok(tracks)) => tracks,
    };
    let Some(track) = tracks.into_iter().next() else {
        return (None, false);
    };

    (
        Some(LyricsQuery {
            title: track.title.clone().unwrap_or_default(),
            artist: track
                .artists
                .iter()
                .filter_map(|a| a.name.clone())
                .collect::<Vec<_>>()
                .join(", "),
            duration: track.duration.map(|d| d.as_secs() as i32).unwrap_or(-1),
            album: track.albums.first().and_then(|a| a.title.clone()),
        }),
        false,
    )
}

/// Fetches lyrics for a track: races the word-sync-capable providers first
/// (currently BetterLyrics, LrcMux and LrcLib — first one to
/// actually return word timing wins, no waiting on the others). If none of
/// them has word sync, tries Yandex directly as the guaranteed primary
/// source; only if Yandex also has nothing does it fall back to whichever
/// line-sync response arrived first from that same group. Providers the user
/// disabled in settings are skipped entirely.
///
/// `Ok(None)` means every provider answered "no lyrics" (or the track is
/// instrumental). A transient transport/provider failure returns a typed
/// `Err`, so Dart can retry after its TTL instead of caching "no lyrics"
/// forever.
pub async fn fetch_lyrics(
    ctx: &AppContext,
    track_id: String,
) -> Result<Option<LyricsResultDto>, AppError> {
    let (query, query_failed) = build_query(ctx, &track_id).await;
    // `duration` is whole seconds, -1 when the API did not report it.
    let track_duration_ms = query
        .as_ref()
        .map(|q| q.duration)
        .filter(|duration| *duration >= 0)
        .map(|duration| i64::from(duration) * 1000);
    let enabled = resolve_enabled(ctx).await;

    let word_sync: Vec<ProviderId> = word_sync_batch()
        .into_iter()
        .filter(|&p| is_enabled(&enabled, p))
        .collect();

    let batch_result = race_batch(ctx, &track_id, query.as_ref(), &word_sync).await;
    if let Some((provider, lines)) = batch_result.word_sync {
        return Ok(Some(to_result(provider, lines, track_duration_ms)));
    }

    let (yandex_result, yandex_failed) =
        fetch_provider_timed(ctx, ProviderId::Yandex, &track_id, query.as_ref()).await;
    if let Some((provider, lines)) = yandex_result {
        return Ok(Some(to_result(provider, lines, track_duration_ms)));
    }

    if let Some((provider, lines)) = batch_result.first_any {
        return Ok(Some(to_result(provider, lines, track_duration_ms)));
    }

    if query_failed || batch_result.failed || yandex_failed {
        tracing::debug!(track_id = %track_id, "lyrics_lookup_failed");
        return Err(AppError::NetworkError);
    }
    Ok(None)
}

fn to_result(
    provider: ProviderId,
    lines: Vec<ParsedLine>,
    track_duration_ms: Option<i64>,
) -> LyricsResultDto {
    LyricsResultDto {
        timeline: timeline::build_timeline(to_lines_dto(lines), track_duration_ms),
        provider_name: provider.display_name().to_string(),
    }
}

pub async fn get_lyrics_provider_settings(ctx: &AppContext) -> Vec<LyricsProviderSettingDto> {
    let enabled = resolve_enabled(ctx).await;

    ProviderId::ALL
        .into_iter()
        // Yandex is always on and not user-toggleable, so it's not listed.
        .filter(|&p| p != ProviderId::Yandex)
        .map(|p| LyricsProviderSettingDto {
            id: p,
            name: p.display_name().to_string(),
            enabled: is_enabled(&enabled, p),
        })
        .collect()
}

pub async fn set_lyrics_provider_enabled(
    ctx: &AppContext,
    provider: ProviderId,
    enabled_flag: bool,
) -> Result<(), AppError> {
    if provider == ProviderId::Yandex && !enabled_flag {
        return Err(AppError::invalid_input(
            "Источник «Яндекс Музыка» нельзя отключить",
        ));
    }
    let mut enabled = resolve_enabled(ctx).await;
    enabled.insert(provider.key().to_string(), enabled_flag);
    ctx.core
        .db
        .lock()
        .await
        .save_setting(ENABLED_KEY, &enabled)
        .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn yandex_is_always_enabled_regardless_of_settings() {
        let mut settings = HashMap::new();
        settings.insert(ProviderId::Yandex.key().to_string(), false);
        assert!(is_enabled(&settings, ProviderId::Yandex));
    }

    #[test]
    fn other_providers_default_enabled_when_unset() {
        let settings = HashMap::new();
        assert!(is_enabled(&settings, ProviderId::LrcLib));
    }

    #[test]
    fn other_providers_respect_explicit_disable() {
        let mut settings = HashMap::new();
        settings.insert(ProviderId::LrcLib.key().to_string(), false);
        assert!(!is_enabled(&settings, ProviderId::LrcLib));
    }

    #[test]
    fn word_sync_batch_only_contains_word_sync_capable_providers() {
        for provider in word_sync_batch() {
            assert!(provider.supports_word_sync());
        }
    }

    #[test]
    fn word_sync_batch_plus_yandex_cover_every_provider_exactly_once() {
        let mut seen: Vec<ProviderId> = word_sync_batch();
        seen.push(ProviderId::Yandex);

        let seen_set: HashSet<ProviderId> = seen.iter().copied().collect();
        assert_eq!(
            seen.len(),
            seen_set.len(),
            "no provider should appear twice"
        );
        assert_eq!(seen_set, ProviderId::ALL.into_iter().collect());
    }
}
