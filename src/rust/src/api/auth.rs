//! Bridge surface for authentication and account info.

use crate::app::AppContext;
use crate::error::AppError;
use crate::model::{DeviceCodeDto, DeviceTokenDto, SavedStateDto, UserAccountDto};

/// Signs out the current account: tears down the live session, deletes the
/// stored token and clears account-scoped settings.
pub async fn clear_token() -> Result<(), AppError> {
    crate::auth::flow::clear_token().await
}

/// Validates `token`, stores it and starts a live session.
pub async fn login_with_token(token: String) -> Result<AppContext, AppError> {
    crate::auth::flow::login_with_token(token).await
}

/// Auto-login with the stored token. `Ok(None)` means no token is stored;
/// `Err` means a stored token exists but the session could not start.
pub async fn try_auto_login() -> Result<Option<AppContext>, AppError> {
    crate::auth::flow::try_auto_login().await
}

/// Requests a Yandex OAuth device code for the login dialog.
pub async fn yandex_device_code() -> Result<DeviceCodeDto, AppError> {
    crate::auth::device::request_device_code().await
}

/// Polls the Yandex OAuth device token endpoint once.
pub async fn yandex_device_token(device_code: String) -> Result<DeviceTokenDto, AppError> {
    crate::auth::device::poll_token(&device_code).await
}

impl AppContext {
    /// Restores the last persisted playback position/state for the home
    /// screen's "continue listening" card.
    pub async fn restore_saved_state(&self) -> Result<Option<SavedStateDto>, AppError> {
        let mut db = self.core.db.lock().await;
        Ok(db
            .load_playback_state()
            .await?
            .map(|(id, pos, _playing)| SavedStateDto {
                track_id: id,
                position_ms: pos as u32,
            }))
    }

    /// Confirms the session is really dead before the UI logs out: a single
    /// 401 can be transient or come from a stale URL. Returns false when the
    /// token is rejected.
    pub async fn verify_auth(&self) -> bool {
        self.core.api.verify_auth().await
    }

    /// Returns the account profile immediately from cache when available and
    /// refreshes it in the background (emitting `AccountUpdated`); otherwise
    /// fetches it now.
    pub async fn get_account_info(&self) -> Result<UserAccountDto, AppError> {
        let cached: Option<UserAccountDto> = {
            let mut db = self.core.db.lock().await;
            db.load_setting("account_info").await.ok().flatten()
        };

        if let Some(account) = cached {
            let ctx = self.clone();
            tokio::spawn(async move {
                match ctx.core.api.get_account_info().await {
                    Ok(fresh) => {
                        let mut db = ctx.core.db.lock().await;
                        if let Err(e) = db.save_setting("account_info", &fresh).await {
                            tracing::error!(error = ?e, "cache_account_info_failed");
                        }
                        drop(db);
                        ctx.send_event(crate::model::AppEvent::AccountUpdated { account: fresh });
                    }
                    Err(e) => {
                        tracing::error!(error = ?e, "refresh_account_info_failed");
                    }
                }
            });
            return Ok(account);
        }

        let account = self.core.api.get_account_info().await?;
        {
            let mut db = self.core.db.lock().await;
            if let Err(e) = db.save_setting("account_info", &account).await {
                tracing::error!(error = ?e, "cache_account_info_failed");
            }
        }
        Ok(account)
    }
}
