//! Liked-tracks streaming sequence: `Reset`, chunks of up to 50 `Tracks`,
//! then `Done`. The FRB adapter supplies the `emit` callback that pushes
//! events into the Dart `StreamSink`.

use crate::app::AppContext;
use crate::audio::commands::AudioMessage;
use crate::library::tracks::{build_track_dtos, track_dto_matches_query};
use crate::model::LikedTracksEvent;

pub async fn run_liked_tracks_stream<F>(ctx: &AppContext, query: Option<String>, mut emit: F)
where
    F: FnMut(LikedTracksEvent) -> bool,
{
    let mut changed_rx = ctx.audio.signals.library_changed_rx.clone();
    let query_lower = query
        .as_ref()
        .filter(|q| !q.trim().is_empty())
        .map(|q| q.to_lowercase());

    // Last sequence actually sent (unfiltered path only). `library_changed`
    // fires on any library mutation (playlists, albums, ...), so skip the
    // full DTO rebuild when the liked set itself is untouched — same idea
    // as the original client's revision-gated `collection/sync`.
    // Trade-off: metadata-only changes (e.g. a cover refresh with identical
    // ids) don't resend until the next liked-set change.
    let mut last_sent_ids: Vec<String> = Vec::new();
    let mut last_sent_disliked: foldhash::HashSet<String> = foldhash::HashSet::default();
    let mut last_sent_count: usize = 0;
    let mut first_run = true;

    // Pull-to-refresh resubscribes: without a fresh server snapshot the
    // rebuild below would just re-emit the stale LikedCache (likes added
    // in another client appear only after restart / the 300s worker sync).
    // Freshen inline; on failure sync keeps the cached snapshot, so this
    // stays offline-safe. Filtered (search) subscriptions skip the network
    // round-trip and read the snapshot.
    if query_lower.is_none() {
        crate::audio::system::AudioSystem::sync_liked_collection_with(
            ctx.core.api.clone(),
            ctx.audio.state.clone(),
            ctx.audio.signals.clone(),
            ctx.core.db.clone(),
        )
        .await;
    }

    loop {
        let (liked_ids, disliked_ids_set) = ctx.audio.state.read().await.liked.ordered_snapshot();

        // If the previous sequence had ids but sent zero DTOs (metadata was
        // missing from DB/network at the time), don't skip: a later
        // `library_changed` (e.g. playlist rename, SyncLiked completion) is
        // the only chance to resend once metadata becomes available.
        let prev_starved = !last_sent_ids.is_empty() && last_sent_count == 0;

        if !first_run
            && !prev_starved
            && query_lower.is_none()
            && liked_ids == last_sent_ids
            && disliked_ids_set == last_sent_disliked
        {
            // Unrelated library change — keep the current UI list as is.
            if changed_rx.changed().await.is_err() {
                break;
            }
            continue;
        }
        last_sent_ids = liked_ids.clone();
        last_sent_disliked = disliked_ids_set.clone();
        first_run = false;

        // ALWAYS start with Reset: the frontend keeps the visible list until
        // the first `Tracks` chunk arrives, so reloads don't flash empty.
        if !emit(LikedTracksEvent::Reset) {
            return;
        }

        let mut sent_count: usize = 0;
        if liked_ids.is_empty() {
            // If the list is truly empty, `Done { total: 0 }` is the whole
            // sequence and tells the UI to show an empty list.
            last_sent_count = 0;

            // If local is empty and not searching, might need sync
            if query_lower.is_none() {
                let _ = ctx.audio.tx.send(AudioMessage::SyncLiked).await;
            }
        } else {
            // Unified source: DB metadata + fetch_tracks(50) top-up + snapshot
            // flags, in LikedCache order. Filtered with the shared matcher.
            let all_dtos = build_track_dtos(ctx, liked_ids).await;

            // Filter and stream DTOs in chunks
            let mut dtos = Vec::with_capacity(50);

            for dto in all_dtos.into_iter().filter(|d| {
                query_lower
                    .as_ref()
                    .is_none_or(|q| track_dto_matches_query(d, q))
            }) {
                dtos.push(dto);

                if dtos.len() >= 50 {
                    sent_count += dtos.len();
                    let chunk = std::mem::replace(&mut dtos, Vec::with_capacity(50));
                    if !emit(LikedTracksEvent::Tracks { tracks: chunk }) {
                        return;
                    }
                }
            }

            if !dtos.is_empty() {
                sent_count += dtos.len();
                if !emit(LikedTracksEvent::Tracks { tracks: dtos }) {
                    return;
                }
            }
            // Unfiltered path only: remember how many DTOs were actually
            // sent so a starved (0-DTO) sequence is retried on the next
            // `library_changed` instead of being skipped forever.
            if query_lower.is_none() {
                last_sent_count = sent_count;
            }
        }

        // A search that found nothing also ends here (`total == 0`), which is
        // how the UI shows "No results".
        if !emit(LikedTracksEvent::Done {
            total: sent_count as u32,
        }) {
            return;
        }

        // Wait for signal changes
        if changed_rx.changed().await.is_err() {
            break;
        }
    }
}
