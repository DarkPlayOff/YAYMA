//! Login/logout flow: OAuth token login, cached auto-login, logout teardown.

use crate::app::{AppContext, initialize_app};
use crate::auth::TokenProvider;
use crate::error::AppError;
use crate::http::ApiService;

/// Explicit logout teardown: stops the live audio/session stack, deletes the
/// stored token and clears account-scoped persisted settings.
pub async fn clear_token() -> Result<(), AppError> {
    tracing::info!("user_logout");
    // Explicit teardown: `Drop` never fires for the audio stack (desktop
    // statics hold context clones forever), so without this a logout would
    // leak a whole second stack on re-login and the sync worker would keep
    // calling the server with the dead account's token.
    if let Some(ctx) = crate::app::init::take_context() {
        ctx.shutdown().await;
    }
    TokenProvider::delete()
        .await
        .map_err(|e| AppError::DbError(e.to_string()))?;
    // Drop the persisted liked-tracks revision so the next account starts
    // with a full snapshot instead of someone else's revision.
    if let Ok(database) = crate::app::get_database().await {
        let mut db = database.lock().await;
        if let Err(e) = db.delete_setting("liked_tracks_revision").await {
            tracing::error!(error = ?e, "delete_liked_revision_failed");
        }
        if let Err(e) = db.delete_setting(crate::library::DISLIKED_TRACKS_KEY).await {
            tracing::error!(error = ?e, "delete_disliked_tracks_failed");
        }
    }
    Ok(())
}

/// Validates a token, stores it and boots a live application session.
pub async fn login_with_token(token: String) -> Result<AppContext, AppError> {
    let user_id = TokenProvider::validate(token.clone())
        .await
        .map_err(|_| AppError::InvalidToken)?;

    if let Err(e) = TokenProvider::store(&token, user_id).await {
        tracing::error!(error = ?e, "store_auth_token_failed");
    }

    let api = ApiService::new(token, Some(user_id))
        .await
        .map_err(AppError::from)?;

    tracing::info!("user_login");

    initialize_app(api).await.map_err(AppError::from)
}

/// Auto-login with the stored token. `Ok(None)` means no token is stored;
/// `Err` means a stored token exists but the session could not start.
pub async fn try_auto_login() -> Result<Option<AppContext>, AppError> {
    let Some((token, user_id)) = TokenProvider::resolve().await else {
        return Ok(None);
    };

    // Fast path: bypass token validation on auto-login to speed up startup.
    if let Ok(api) = ApiService::new(token.clone(), Some(user_id)).await
        && let Ok(ctx) = initialize_app(api).await
    {
        tracing::info!("user_login");
        // The fast path never validated the token: probe in the background so
        // a dead token surfaces as one deliberate expiry event instead of a
        // 401 from every later fetch. The Dart handler re-confirms it before
        // logging out.
        let probe = ctx.clone();
        tokio::spawn(async move {
            if !probe.core.api.verify_auth().await {
                tracing::info!("auto_login_token_invalid");
                probe.send_event(crate::model::AppEvent::Error {
                    error: AppError::Unauthorized,
                });
            }
        });
        return Ok(Some(ctx));
    }

    // Fallback if the fast path fails for any reason.
    Ok(Some(login_with_token(token).await?))
}
