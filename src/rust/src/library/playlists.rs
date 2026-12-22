//! Playlist CRUD, likes for albums/artists, and UGC uploads.

use crate::app::AppContext;
use crate::error::AppError;
use crate::model::{SimpleAlbumDto, SimpleArtistDto, SimplePlaylistDto};

/// Max playlist title length, mirrors the original desktop client model
/// (933-*.js `changeTitle` rejects `t.length < 1 || t.length > c`, `c` ~= 200).
const PLAYLIST_TITLE_MAX_LEN: usize = 200;

/// Shared title validation for create/rename: trimmed title must be 1..=200
/// chars. The message is user-facing.
fn valid_playlist_title(title: &str) -> Result<String, AppError> {
    let t = title.trim();
    if t.is_empty() {
        return Err(AppError::invalid_input(
            "Название плейлиста не может быть пустым",
        ));
    }
    if t.chars().count() > PLAYLIST_TITLE_MAX_LEN {
        return Err(AppError::invalid_input(format!(
            "Название плейлиста не должно превышать {PLAYLIST_TITLE_MAX_LEN} символов"
        )));
    }
    Ok(t.to_string())
}

fn notify_library_changed(ctx: &AppContext) {
    ctx.audio.signals.library_changed.send_replace(());
    ctx.audio.signals.changed.send_replace(());
}

/// Uploads a local audio file into the user's uploads (Likes by default).
pub async fn upload_user_track(
    ctx: &AppContext,
    file_path: String,
    playlist_kind: Option<u32>,
) -> Result<(), AppError> {
    let api = &ctx.core.api;

    let file_name = std::path::Path::new(&file_path)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("track.mp3");

    // Default upload target is the Likes collection.
    let kind = playlist_kind.unwrap_or(crate::model::playlists::LIKES_PLAYLIST_KIND);

    // 1. Get upload info (target URL)
    let upload_url = api
        .fetch_ugc_upload_info(kind, file_name)
        .await
        .map_err(|_| {
            // reqwest embeds the request URL in the error text, and this URL
            // carries the account uid — keep it out of the log.
            tracing::error!(kind, "fetch_upload_info_failed");
            AppError::ApiError("Could not request an upload URL".to_string())
        })?;

    // 2. Upload file
    let track_id = api
        .upload_ugc_track(&upload_url, &file_path)
        .await
        .map_err(AppError::from)?;

    // 3. If uploading to a specific playlist (not Likes), add it explicitly
    // since upload via loader might not bind the track automatically.
    if let Some(k) = playlist_kind
        && let Err(e) = api.add_track_to_playlist(k, track_id, String::new()).await
    {
        tracing::warn!(kind = k, error = ?e, "upload_playlist_bind_failed");
    }

    Ok(())
}

/// All playlists of the account.
pub async fn get_playlists(ctx: &AppContext) -> Result<Vec<SimplePlaylistDto>, AppError> {
    let playlists = ctx.core.api.fetch_all_playlists().await?;
    Ok(playlists
        .into_iter()
        .map(SimplePlaylistDto::from_yandex)
        .collect())
}

/// Kinds out of [kinds] that already contain [track_id].
pub async fn get_playlists_containing_track(
    ctx: &AppContext,
    kinds: Vec<u32>,
    track_id: &str,
) -> Result<Vec<u32>, AppError> {
    ctx.core
        .api
        .fetch_playlists_containing_track(&kinds, track_id)
        .await
        .map_err(AppError::from)
}

/// Albums the user liked.
pub async fn get_liked_albums(ctx: &AppContext) -> Result<Vec<SimpleAlbumDto>, AppError> {
    let albums = ctx.core.api.fetch_liked_albums().await?;
    Ok(albums
        .into_iter()
        .map(SimpleAlbumDto::from_yandex)
        .collect())
}

/// Artists the user liked.
pub async fn get_liked_artists(ctx: &AppContext) -> Result<Vec<SimpleArtistDto>, AppError> {
    let artists = ctx.core.api.fetch_liked_artists().await?;
    Ok(artists
        .into_iter()
        .map(SimpleArtistDto::from_yandex)
        .collect())
}

/// Likes an album optimistically and rolls back on API failure.
pub async fn add_liked_album(ctx: &AppContext, album_id: u32) -> Result<(), AppError> {
    ctx.audio
        .state
        .write()
        .await
        .liked
        .set_album_like_status(album_id, true);
    notify_library_changed(ctx);

    if let Err(e) = ctx.core.api.add_like_album(album_id).await {
        let error = AppError::from(e);
        tracing::warn!(album_id, error = ?error, "add_liked_album_api_failed");
        if ctx.audio.state.read().await.liked.is_album_liked(album_id) {
            ctx.audio
                .state
                .write()
                .await
                .liked
                .set_album_like_status(album_id, false);
            notify_library_changed(ctx);
        }
        return Err(error);
    }
    Ok(())
}

/// Removes an album like optimistically and rolls back on API failure.
pub async fn remove_liked_album(ctx: &AppContext, album_id: u32) -> Result<(), AppError> {
    ctx.audio
        .state
        .write()
        .await
        .liked
        .set_album_like_status(album_id, false);
    notify_library_changed(ctx);

    if let Err(e) = ctx.core.api.remove_like_album(album_id).await {
        let error = AppError::from(e);
        tracing::warn!(album_id, error = ?error, "remove_liked_album_api_failed");
        if !ctx.audio.state.read().await.liked.is_album_liked(album_id) {
            ctx.audio
                .state
                .write()
                .await
                .liked
                .set_album_like_status(album_id, true);
            notify_library_changed(ctx);
        }
        return Err(error);
    }
    Ok(())
}

/// Likes an artist optimistically and rolls back on API failure.
pub async fn add_liked_artist(ctx: &AppContext, artist_id: String) -> Result<(), AppError> {
    ctx.audio
        .state
        .write()
        .await
        .liked
        .set_artist_like_status(&artist_id, true);
    notify_library_changed(ctx);

    if let Err(e) = ctx.core.api.add_like_artist(artist_id.clone()).await {
        let error = AppError::from(e);
        tracing::warn!(artist_id = %artist_id, error = ?error, "add_liked_artist_api_failed");
        if ctx
            .audio
            .state
            .read()
            .await
            .liked
            .is_artist_liked(&artist_id)
        {
            ctx.audio
                .state
                .write()
                .await
                .liked
                .set_artist_like_status(&artist_id, false);
            notify_library_changed(ctx);
        }
        return Err(error);
    }
    Ok(())
}

/// Removes an artist like optimistically and rolls back on API failure.
pub async fn remove_liked_artist(ctx: &AppContext, artist_id: String) -> Result<(), AppError> {
    ctx.audio
        .state
        .write()
        .await
        .liked
        .set_artist_like_status(&artist_id, false);
    notify_library_changed(ctx);

    if let Err(e) = ctx.core.api.remove_like_artist(artist_id.clone()).await {
        let error = AppError::from(e);
        tracing::warn!(artist_id = %artist_id, error = ?error, "remove_liked_artist_api_failed");
        if !ctx
            .audio
            .state
            .read()
            .await
            .liked
            .is_artist_liked(&artist_id)
        {
            ctx.audio
                .state
                .write()
                .await
                .liked
                .set_artist_like_status(&artist_id, true);
            notify_library_changed(ctx);
        }
        return Err(error);
    }
    Ok(())
}

pub async fn add_track_to_playlist(
    ctx: &AppContext,
    kind: u32,
    track_id: String,
    album_id: Option<u32>,
) -> Result<(), AppError> {
    ctx.core
        .api
        .add_track_to_playlist(
            kind,
            track_id,
            album_id.map(|id| id.to_string()).unwrap_or_default(),
        )
        .await?;
    notify_library_changed(ctx);
    Ok(())
}

pub async fn remove_track_from_playlist(
    ctx: &AppContext,
    kind: u32,
    track_id: String,
    album_id: Option<u32>,
) -> Result<(), AppError> {
    ctx.core
        .api
        .remove_track_from_playlist(
            kind,
            track_id.clone(),
            album_id.map(|id| id.to_string()).unwrap_or_default(),
        )
        .await?;
    notify_library_changed(ctx);
    Ok(())
}

pub async fn create_playlist(
    ctx: &AppContext,
    title: String,
    is_public: bool,
) -> Result<(), AppError> {
    let title = valid_playlist_title(&title)?;
    ctx.core.api.create_playlist(title, is_public).await?;
    notify_library_changed(ctx);
    Ok(())
}

/// Deletes a playlist by kind.
///
/// NOTE: the original `deletePlaylist` refused when `!canUserChange` and
/// unpinned the playlist. We track no ownership/pin flags here, and system
/// kinds (e.g. `LIKED_TRACKS_PLAYLIST_KIND`, `LIKES_PLAYLIST_KIND`) are deletable
/// only server-side — so nothing is blocked client-side; an API error is
/// returned to the caller.
pub async fn delete_playlist(ctx: &AppContext, kind: u32) -> Result<(), AppError> {
    ctx.core.api.delete_playlist(kind).await?;
    notify_library_changed(ctx);
    Ok(())
}

pub async fn rename_playlist(
    ctx: &AppContext,
    kind: u32,
    new_title: String,
) -> Result<(), AppError> {
    let title = valid_playlist_title(&new_title)?;
    // Original `e.title === t` fast path: no request when the title is unchanged.
    // We hold no local playlist titles, so compare against a lightweight fetch;
    // on fetch failure fall through to the rename request rather than lie.
    match ctx.core.api.fetch_playlist_bare(kind).await {
        Ok(pl) if pl.title == title => return Ok(()),
        Err(e) => tracing::debug!(kind = %kind, error = ?e, "rename_playlist_prefetch_failed"),
        _ => {}
    }
    ctx.core.api.rename_playlist(kind, title).await?;
    notify_library_changed(ctx);
    Ok(())
}

pub async fn set_playlist_visibility(
    ctx: &AppContext,
    kind: u32,
    is_public: bool,
) -> Result<(), AppError> {
    ctx.core
        .api
        .change_playlist_visibility(kind, is_public)
        .await?;
    notify_library_changed(ctx);
    Ok(())
}

pub async fn move_track_in_playlist(
    ctx: &AppContext,
    kind: u32,
    from_index: u32,
    to_index: u32,
    track_id: String,
    album_id: Option<u32>,
) -> Result<(), AppError> {
    ctx.core
        .api
        .move_track_in_playlist(
            kind,
            from_index as usize,
            to_index as usize,
            track_id,
            album_id.map(|id| id.to_string()).unwrap_or_default(),
        )
        .await?;
    notify_library_changed(ctx);
    Ok(())
}
