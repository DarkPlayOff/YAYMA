//! Liked/disliked track toggles and the disliked-tracks listing.

use crate::app::AppContext;
use crate::audio::commands::AudioMessage;
use crate::error::AppError;
use crate::library::tracks::build_track_dtos;
use crate::model::SimpleTrackDto;
use crate::util::track::CleanId;

/// `app_settings` key holding the disliked track ids (JSON array).
pub const DISLIKED_TRACKS_KEY: &str = "disliked_tracks";

/// Resolves the full `"id:album"` entity id for like/unlike HTTP requests.
///
/// Cache/DB/Wave keep using the base id; only the likes HTTP API needs the
/// composite form (original `toggleTrackLike`: `albumId ? "id:albumId" : id`).
/// Album is taken from the `track_id` suffix when present, otherwise looked up
/// in the track-metadata DB.
async fn resolve_like_entity_id(ctx: &AppContext, track_id: &str) -> String {
    if track_id.contains(':') {
        return track_id.to_string();
    }
    let base_id = track_id.to_base_id().to_string();
    let album_id = ctx
        .core
        .db
        .lock()
        .await
        .get_track_metadata(std::slice::from_ref(&base_id))
        .await
        .ok()
        .and_then(|mut v| v.pop())
        .and_then(|m| m.album_id);
    crate::util::track::like_entity_id(&base_id, album_id.as_deref())
}

/// Whether the track is currently in the liked cache.
pub async fn is_track_liked(ctx: &AppContext, track_id: &str) -> bool {
    ctx.audio.state.read().await.liked.is_liked(track_id)
}

/// Whether the track is currently in the disliked cache.
pub async fn is_track_disliked(ctx: &AppContext, track_id: &str) -> bool {
    ctx.audio.state.read().await.liked.is_disliked(track_id)
}

/// Tracks marked «не нравится», newest dislike first. Fetched from the server
/// so a pull-to-refresh actually refreshes; the result also replaces the cached
/// dislike set and is persisted in the same order, so the offline list and the
/// track menu agree with the server. Offline it falls back to the persisted
/// list (then the in-memory set) and still returns `Ok`.
pub async fn get_disliked_tracks(ctx: &AppContext) -> Result<Vec<SimpleTrackDto>, AppError> {
    let ids = match ctx.core.api.fetch_disliked_ids().await {
        Ok(ids) => {
            ctx.audio
                .state
                .write()
                .await
                .liked
                .set_disliked_ids(ids.clone());
            let mut db = ctx.core.db.lock().await;
            if let Err(e) = db.save_setting(DISLIKED_TRACKS_KEY, &ids).await {
                tracing::warn!(error = ?e, "persist_disliked_tracks_failed");
            }
            ids
        }
        Err(e) => {
            tracing::warn!(error = ?e, "fetch_disliked_tracks_failed");
            // Offline: the persisted list keeps the dislike order; the
            // in-memory set has none to offer.
            let persisted: Option<Vec<String>> = {
                let mut db = ctx.core.db.lock().await;
                db.load_setting(DISLIKED_TRACKS_KEY).await.ok().flatten()
            };
            match persisted {
                Some(ids) if !ids.is_empty() => ids,
                _ => ctx
                    .audio
                    .state
                    .read()
                    .await
                    .liked
                    .snapshot()
                    .1
                    .into_iter()
                    .collect(),
            }
        }
    };
    // `build_track_dtos` keeps the input order, so the server's
    // newest-dislike-first order survives without a second sort.
    Ok(build_track_dtos(ctx, ids).await)
}

/// Toggles the like state with an optimistic UI update. On API failure the
/// optimistic state and DB row are rolled back and the typed error returned
/// so the caller can surface it.
pub async fn toggle_like(ctx: &AppContext, track_id: String) -> Result<(), AppError> {
    let is_liked = is_track_liked(ctx, &track_id).await;
    // Optimistic like clears a prior dislike locally; captured for rollback.
    let was_disliked = is_track_disliked(ctx, &track_id).await;

    // Instant local update (Optimistic UI)
    {
        {
            let mut state = ctx.audio.state.write().await;
            state.liked.set_like_status(&track_id, !is_liked);
            ctx.audio.signals.library_changed.send_replace(());
            ctx.audio.signals.changed.send_replace(());
        }

        // Update DB immediately for search and offline access.
        // DB is keyed by base id (exact `WHERE track_id = ?1`); normalize so
        // composite "id:album" callers don't leave stale rows.
        let base_id = track_id.to_base_id().to_string();
        let mut db = ctx.core.db.lock().await;
        if is_liked {
            if let Err(e) = db.remove_liked_track(&base_id).await {
                tracing::error!(track_id = %base_id, error = ?e, "remove_liked_track_db_failed");
            }
        } else if let Err(e) = db.add_liked_track(&base_id).await {
            tracing::error!(track_id = %base_id, error = ?e, "add_liked_track_db_failed");
        }
    }

    // Perform the API request before returning so the caller learns whether
    // the server accepted the change. HTTP needs the full "id:album" entity
    // id; cache/DB/Wave keep base id.
    let api_result = {
        let entity_id = resolve_like_entity_id(ctx, &track_id).await;
        if is_liked {
            ctx.core.api.remove_like_track(entity_id).await
        } else {
            ctx.core.api.add_like_track(entity_id).await
        }
    };

    if let Err(e) = api_result {
        let error = AppError::from(e);
        tracing::warn!(track_id = %track_id, error = ?error, "toggle_like_api_failed");
        // Don't overwrite a newer user action: roll back only if the
        // current status still equals the optimistic value.
        let should_rollback = ctx.audio.state.read().await.liked.is_liked(&track_id) == !is_liked;
        if should_rollback {
            {
                let mut state = ctx.audio.state.write().await;
                state.liked.set_like_status(&track_id, is_liked);
                state.liked.set_dislike_status(&track_id, was_disliked);
            }
            let base_id = track_id.to_base_id().to_string();
            let mut db = ctx.core.db.lock().await;
            if is_liked {
                // We optimistically removed -> restore
                if let Err(e) = db.add_liked_track(&base_id).await {
                    tracing::warn!(
                        track_id = %base_id,
                        error = ?e,
                        "toggle_like_rollback_db_add_failed"
                    );
                }
            } else if let Err(e) = db.remove_liked_track(&base_id).await {
                tracing::warn!(
                    track_id = %base_id,
                    error = ?e,
                    "toggle_like_rollback_db_remove_failed"
                );
            }
            ctx.audio.signals.library_changed.send_replace(());
            ctx.audio.signals.changed.send_replace(());
        }
        return Err(error);
    }

    let msg = if is_liked {
        AudioMessage::WaveUnlike(track_id.clone())
    } else {
        AudioMessage::WaveLike(track_id.clone())
    };
    let _ = ctx.audio.tx.send(msg).await;
    // Reconcile the optimistic cache with server truth (concurrent edits from
    // another client, partial failures). Cheap when in sync: the stream dedups
    // identical id sets and skips rebuild.
    let _ = ctx.audio.tx.send(AudioMessage::SyncLiked).await;

    // Vibe effect (if liking)
    if !is_liked && let Ok(mut vibe) = ctx.audio.signals.monitor.vibe.try_lock() {
        vibe.trigger_like();
    }

    Ok(())
}

/// Toggles the dislike state with an optimistic UI update and rollback on
/// API failure, mirroring [`toggle_like`].
pub async fn toggle_dislike(ctx: &AppContext, track_id: String) -> Result<(), AppError> {
    let is_disliked = is_track_disliked(ctx, &track_id).await;
    // Optimistic dislike clears a prior like locally; captured for rollback.
    let was_liked = is_track_liked(ctx, &track_id).await;

    // Instant local update
    {
        let mut state = ctx.audio.state.write().await;
        state.liked.set_dislike_status(&track_id, !is_disliked);
        ctx.audio.signals.library_changed.send_replace(());
        ctx.audio.signals.changed.send_replace(());
    }

    let api_result = {
        let entity_id = resolve_like_entity_id(ctx, &track_id).await;
        if is_disliked {
            ctx.core.api.remove_dislike_track(entity_id).await
        } else {
            ctx.core.api.add_dislike_track(entity_id).await
        }
    };

    if let Err(e) = api_result {
        let error = AppError::from(e);
        tracing::warn!(track_id = %track_id, error = ?error, "toggle_dislike_api_failed");
        let should_rollback =
            ctx.audio.state.read().await.liked.is_disliked(&track_id) == !is_disliked;
        if should_rollback {
            {
                let mut state = ctx.audio.state.write().await;
                state.liked.set_dislike_status(&track_id, is_disliked);
                state.liked.set_like_status(&track_id, was_liked);
            }
            ctx.audio.signals.library_changed.send_replace(());
            ctx.audio.signals.changed.send_replace(());
        }
        return Err(error);
    }

    let msg = if is_disliked {
        AudioMessage::WaveUndislike(track_id)
    } else {
        AudioMessage::WaveDislike(track_id)
    };
    let _ = ctx.audio.tx.send(msg).await;
    Ok(())
}
