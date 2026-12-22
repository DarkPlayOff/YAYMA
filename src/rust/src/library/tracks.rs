//! Track metadata persistence and DTO assembly shared by library, playlist
//! and details endpoints.

use crate::app::AppContext;
use crate::model::{COVER_SIZE_MEDIUM, SimpleTrackDto, TrackArtistDto, cover_ref};
use crate::storage::db::TrackMetadata;
use crate::util::track::CleanId;
use foldhash::HashMapExt;
use futures::StreamExt;

/// Single `Track` -> DB-metadata conversion shared by the fetch-top-up path
/// and the server-payload seeding path, so both store identical rows.
pub(crate) fn yandex_track_to_metadata(mut t: yandex_music::model::track::Track) -> TrackMetadata {
    let artists: Vec<TrackArtistDto> = std::mem::take(&mut t.artists)
        .into_iter()
        .map(TrackArtistDto::from_yandex_owned)
        .collect();
    let album = t.albums.first_mut().and_then(|a| a.title.take());
    let album_id = t
        .albums
        .first_mut()
        .and_then(|a| a.id)
        .map(|id| id.to_string());
    let cover_url = cover_ref(&t, COVER_SIZE_MEDIUM);
    let duration_ms = t.duration.map(|d| d.as_millis() as u64).unwrap_or(0);

    TrackMetadata {
        id: t.id,
        title: t.title.take().unwrap_or_default(),
        version: t.version.take(),
        artists,
        album,
        album_id,
        cover_url,
        duration_ms,
    }
}

async fn fetch_and_save_missing_metadata(
    ctx: &AppContext,
    missing_ids: Vec<String>,
    metadata_map: &mut foldhash::HashMap<String, TrackMetadata>,
) {
    if missing_ids.is_empty() {
        return;
    }

    // Huge libraries can miss thousands of metadata rows (cold DB after
    // reinstall): fetch 50-chunks concurrently instead of one round-trip
    // at a time. DB writes stay sequential under a single lock hold.
    let api = ctx.core.api.clone();
    let chunks: Vec<Vec<String>> = missing_ids.chunks(50).map(|c| c.to_vec()).collect();
    let fetched: Vec<Vec<yandex_music::model::track::Track>> =
        futures::stream::iter(chunks.into_iter().map(|chunk| {
            let api = api.clone();
            async move { api.fetch_tracks(chunk).await.ok().unwrap_or_default() }
        }))
        .buffer_unordered(4)
        .collect()
        .await;

    // One transaction and one lock hold for the whole batch: a cold library
    // can miss thousands of rows here.
    let metadata: Vec<TrackMetadata> = fetched
        .into_iter()
        .flatten()
        .map(yandex_track_to_metadata)
        .collect();
    if !metadata.is_empty() {
        let mut db = ctx.core.db.lock().await;
        if let Err(e) = db.upsert_track_metadata(&metadata).await {
            tracing::error!(
                tracks = metadata.len(),
                error = ?e,
                "upsert_track_metadata_failed"
            );
        }
    }
    for m in metadata {
        let id = m.id.clone();
        metadata_map.insert(id, m);
    }
}

fn metadata_to_dto(m: TrackMetadata, is_liked: bool, is_disliked: bool) -> SimpleTrackDto {
    let mut dto = SimpleTrackDto {
        id: m.id,
        title: m.title,
        version: m.version,
        artists: m.artists,
        album: m.album,
        album_id: m.album_id.as_deref().and_then(|id| id.parse().ok()),
        cover_url: m.cover_url,
        duration_ms: m.duration_ms as u32,
        is_liked,
        is_disliked,
        is_spoofed: false,
    };
    crate::spoof::apply_track_dto(&mut dto);
    dto
}

/// Shared lowercase-contains matcher (title/artists/album) used by both the
/// liked stream and playlist details, so search/filter behaves identically
/// in both paths. `query_lower` must already be lowercased (and non-empty).
pub fn track_dto_matches_query(dto: &SimpleTrackDto, query_lower: &str) -> bool {
    dto.title.to_lowercase().contains(query_lower)
        || dto
            .artists
            .iter()
            .any(|a| a.name.to_lowercase().contains(query_lower))
        || dto
            .album
            .as_ref()
            .is_some_and(|a| a.to_lowercase().contains(query_lower))
}

/// Unified track-DTO source: DB metadata first, missing ids topped up via
/// `fetch_tracks` in 50-chunks (saved back to DB), liked/disliked flags from
/// the current `LikedCache` snapshot. Output order == input `track_ids`
/// order (duplicates preserved); ids with no metadata anywhere are skipped.
pub async fn build_track_dtos(ctx: &AppContext, track_ids: Vec<String>) -> Vec<SimpleTrackDto> {
    if track_ids.is_empty() {
        return Vec::new();
    }

    // Normalize to base ids: LikedCache/DB/metadata are all keyed by base
    // id, while callers may pass composite "id:album" ids (see `PlaylistTracks::track_ids`).
    let base_ids: Vec<String> = track_ids
        .iter()
        .map(|id| id.to_base_id().to_string())
        .collect();

    // 1. Fetch available metadata from DB
    let mut metadata_map = foldhash::HashMap::new();
    if let Ok(metadata) = ctx.core.db.lock().await.get_track_metadata(&base_ids).await {
        for m in metadata {
            metadata_map.insert(m.id.clone(), m);
        }
    }

    // 2. Fetch missing metadata if any (deduped so repeated ids fetch once)
    let mut seen_missing = foldhash::HashSet::default();
    let missing_ids: Vec<String> = base_ids
        .iter()
        .filter(|id| match metadata_map.get(*id) {
            None => true,
            Some(m) => m.artists.is_empty() || m.artists.iter().any(|a| a.id.is_empty()),
        })
        .filter(|id| seen_missing.insert((*id).clone()))
        .cloned()
        .collect();

    fetch_and_save_missing_metadata(ctx, missing_ids, &mut metadata_map).await;

    // 3. Build DTOs in the caller's order (`base_ids` are already normalized,
    // so the snapshot lookup is a plain `contains`).
    let (liked_set, disliked_set) = ctx.audio.state.read().await.liked.snapshot();
    dtos_from_metadata(base_ids, &metadata_map, &liked_set, &disliked_set)
}

fn dtos_from_metadata(
    base_ids: Vec<String>,
    metadata_map: &foldhash::HashMap<String, TrackMetadata>,
    liked_set: &foldhash::HashSet<String>,
    disliked_set: &foldhash::HashSet<String>,
) -> Vec<SimpleTrackDto> {
    base_ids
        .into_iter()
        .filter_map(|id| {
            metadata_map.get(&id).cloned().map(|m| {
                let is_liked = liked_set.contains(&id);
                let is_disliked = disliked_set.contains(&id);
                metadata_to_dto(m, is_liked, is_disliked)
            })
        })
        .collect()
}

/// Unified builder for paths that already hold a fresh server `Track` payload
/// (e.g. playlist details): seeds the metadata DB from it so [`build_track_dtos`]
/// serves fresh rows without an extra `fetch_tracks` round-trip, then
/// delegates. Output order == input order.
pub async fn build_track_dtos_from_server_tracks(
    ctx: &AppContext,
    tracks: Vec<yandex_music::model::track::Track>,
) -> Vec<SimpleTrackDto> {
    if tracks.is_empty() {
        return Vec::new();
    }
    let ids: Vec<String> = tracks.iter().map(|t| t.id.clone()).collect();
    let metadata: Vec<TrackMetadata> = tracks.into_iter().map(yandex_track_to_metadata).collect();
    if !metadata.is_empty() {
        let mut db = ctx.core.db.lock().await;
        if let Err(e) = db.upsert_track_metadata(&metadata).await {
            tracing::error!(
                tracks = metadata.len(),
                error = ?e,
                "upsert_track_metadata_failed"
            );
        }
    }
    build_track_dtos(ctx, ids).await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn metadata(id: &str, title: &str) -> TrackMetadata {
        TrackMetadata {
            id: id.to_string(),
            title: title.to_string(),
            version: None,
            artists: Vec::new(),
            album: None,
            album_id: None,
            cover_url: None,
            duration_ms: 0,
        }
    }

    #[test]
    fn dtos_from_metadata_preserves_duplicate_ids_in_order() {
        let mut map = foldhash::HashMap::default();
        map.insert("a".to_string(), metadata("a", "A"));
        map.insert("b".to_string(), metadata("b", "B"));
        let mut liked = foldhash::HashSet::default();
        liked.insert("a".to_string());

        let ids = vec!["b".to_string(), "a".to_string(), "b".to_string()];
        let dtos = dtos_from_metadata(ids, &map, &liked, &foldhash::HashSet::default());

        let got: Vec<(&str, bool)> = dtos.iter().map(|d| (d.id.as_str(), d.is_liked)).collect();
        assert_eq!(got, vec![("b", false), ("a", true), ("b", false)]);
    }
}
