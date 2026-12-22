//! Manual FckCensor spoof editing and feature toggles. The bridge methods in
//! `api::settings` only forward here.

use crate::app::AppContext;
use crate::error::AppError;
use crate::model::{EntitySpoofDto, SpoofInfoDto, SpoofKind, TrackArtistDto};
use std::path::PathBuf;

fn to_dto(
    kind: SpoofKind,
    id: &str,
    local: Option<crate::spoof::LocalEntitySpoof>,
) -> EntitySpoofDto {
    EntitySpoofDto {
        kind,
        id: id.to_string(),
        title: local.as_ref().and_then(|l| l.title.clone()),
        artists: local.as_ref().and_then(|l| {
            l.artists.as_ref().map(|artists| {
                artists
                    .iter()
                    .map(|a| TrackArtistDto {
                        id: a.id.clone(),
                        name: a.name.clone(),
                    })
                    .collect()
            })
        }),
        cover_url: local.as_ref().and_then(|l| l.cover_url.clone()),
        audio_url: local.as_ref().and_then(|l| l.audio_url.clone()),
        audio_path: local.as_ref().and_then(|l| l.audio_path.clone()),
        has_local: local.is_some(),
        has_auto: crate::spoof::has_auto(kind.as_str(), id),
        auto_disabled: crate::spoof::is_disabled(kind.as_str(), id),
    }
}

/// The manual spoof stored for an entity (local layer only), plus flags
/// describing the remote automatic layer for the same entity.
pub fn get_entity_spoof(kind: SpoofKind, id: String) -> EntitySpoofDto {
    let local = crate::spoof::local_spoof(kind.as_str(), &id);
    to_dto(kind, &id, local)
}

/// Stores a manual spoof. When `audio_file_path` names a picked file it is
/// copied into the app-owned spoof storage; an empty string removes the
/// previously stored file. Other tracks' files are untouched.
pub async fn set_entity_spoof(
    ctx: &AppContext,
    spoof: EntitySpoofDto,
    audio_file_path: Option<String>,
) -> Result<(), AppError> {
    let kind = spoof.kind;
    let id = crate::spoof::base_id(&spoof.id);
    let mut local = crate::spoof::local_spoof(kind.as_str(), &id).unwrap_or_default();

    if let Some(title) = spoof.title.clone().filter(|t| !t.trim().is_empty()) {
        local.title = Some(title.trim().to_string());
    }
    if let Some(artists) = &spoof.artists {
        local.artists = Some(
            artists
                .iter()
                .map(|a| crate::spoof::LocalArtist {
                    id: a.id.clone(),
                    name: a.name.trim().to_string(),
                })
                .filter(|a| !a.name.is_empty())
                .collect(),
        );
    }
    if let Some(cover) = spoof.cover_url.clone().filter(|c| !c.trim().is_empty()) {
        local.cover_url = Some(cover.trim().to_string());
    }
    if let Some(url) = spoof.audio_url.clone().filter(|u| !u.trim().is_empty()) {
        local.audio_url = Some(url.trim().to_string());
    }

    if let Some(path) = &audio_file_path {
        apply_audio_file(&mut local, &id, path).await?;
    }

    crate::spoof::upsert_local(kind.as_str(), &id, local);
    if !crate::spoof::persist_local(ctx).await {
        return Err(AppError::DbError(
            "failed to persist spoof settings".to_string(),
        ));
    }
    Ok(())
}

async fn apply_audio_file(
    local: &mut crate::spoof::LocalEntitySpoof,
    entity_id: &str,
    path: &str,
) -> Result<(), AppError> {
    if path.is_empty() {
        // Explicit clear of the picked file.
        if let Some(old) = local.audio_path.take() {
            let _ = tokio::fs::remove_file(old).await;
        }
        local.duration_ms = None;
        return Ok(());
    }

    let src = PathBuf::from(path);
    let data_dir = crate::app::get_data_dir()
        .ok_or_else(|| AppError::IoError("data directory unavailable".to_string()))?;
    let dir = data_dir.join("spoof_audio");
    tokio::fs::create_dir_all(&dir).await?;
    let raw_ext = src
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("mp3")
        .to_ascii_lowercase();
    let ext = crate::storage::cache::safe_filename_component(&raw_ext, "mp3");
    // Unique destination name: copying straight over the live path would
    // truncate the file the player may currently be reading (and a failed copy
    // would destroy the previous replacement).
    let safe_id = crate::storage::cache::safe_filename_component(entity_id, "invalid");
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dest = dir.join(format!("track_{safe_id}_{stamp}.{ext}"));
    if let Err(e) = tokio::fs::copy(&src, &dest).await {
        let _ = tokio::fs::remove_file(&dest).await;
        return Err(AppError::IoError(e.to_string()));
    }
    if let Some(old) = &local.audio_path {
        // Best effort: on Windows this fails while the old file is still
        // playing; the orphan is harmless and the next replace/clear will try
        // again.
        let _ = tokio::fs::remove_file(old).await;
    }
    local.audio_path = Some(dest.to_string_lossy().into_owned());
    // The replacement file's real length replaces the catalog duration
    // everywhere (lists show it; the player also adopts the decoder's total
    // once the stream starts).
    let probe_path = dest.clone();
    local.duration_ms =
        tokio::task::spawn_blocking(move || crate::spoof::probe_audio_duration_ms(&probe_path))
            .await
            .ok()
            .flatten();
    Ok(())
}

/// Removes the manual spoof (and its managed audio file, if any). The remote
/// automatic layer and the per-entity opt-out are not touched.
pub async fn clear_entity_spoof(
    ctx: &AppContext,
    kind: SpoofKind,
    id: String,
) -> Result<(), AppError> {
    if let Some(removed) = crate::spoof::remove_local(kind.as_str(), &id)
        && let Some(path) = removed.audio_path
    {
        let _ = tokio::fs::remove_file(path).await;
    }
    if !crate::spoof::persist_local(ctx).await {
        return Err(AppError::DbError(
            "failed to persist spoof settings".to_string(),
        ));
    }
    Ok(())
}

/// Opts an entity out of (or back into) the remote automatic layer. Manual
/// spoofs keep applying either way.
pub async fn set_spoof_auto_disabled(
    ctx: &AppContext,
    kind: SpoofKind,
    id: String,
    disabled: bool,
) -> Result<(), AppError> {
    crate::spoof::set_disabled(kind.as_str(), &id, disabled);
    if !crate::spoof::persist_local(ctx).await {
        return Err(AppError::DbError(
            "failed to persist spoof settings".to_string(),
        ));
    }
    Ok(())
}

/// FckCensor master toggle: automatic substitutions on/off.
pub async fn set_enabled(ctx: &AppContext, enabled: bool) -> Result<(), AppError> {
    crate::spoof::set_enabled(enabled);
    if !crate::spoof::persist_flags(ctx).await {
        return Err(AppError::DbError(
            "failed to persist spoof settings".to_string(),
        ));
    }
    Ok(())
}

/// FckCensor lite mode: only audio replacements apply; metadata patches are
/// skipped.
pub async fn set_lite(ctx: &AppContext, enabled: bool) -> Result<(), AppError> {
    crate::spoof::set_lite(enabled);
    if !crate::spoof::persist_flags(ctx).await {
        return Err(AppError::DbError(
            "failed to persist spoof settings".to_string(),
        ));
    }
    Ok(())
}

/// Counts of the cached remote substitution list.
pub fn spoof_info() -> SpoofInfoDto {
    let (tracks, albums, audios) = crate::spoof::remote_stats();
    SpoofInfoDto {
        remote_tracks: tracks as u32,
        remote_albums: albums as u32,
        remote_audios: audios as u32,
    }
}

/// Fetches the latest automatic-substitution list from FckCensorData.
pub async fn refresh_remote_list(ctx: &AppContext) -> Result<(), AppError> {
    if crate::spoof::refresh_remote_list(ctx).await {
        Ok(())
    } else {
        Err(AppError::ApiError(
            "Could not refresh the automatic substitution list".to_string(),
        ))
    }
}
