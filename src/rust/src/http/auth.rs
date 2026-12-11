use super::*;
use std::sync::atomic::Ordering;

impl ApiService {
    /// Enables/disables "Меньше ИИ" for subsequently created rotor sessions.
    pub fn set_ai_reduction(&self, enabled: bool) {
        self.ai_reduction.store(enabled, Ordering::Relaxed);
    }

    /// Mirrors the "Меньше ИИ" preference to the account, like the official
    /// clients do, so other clients see the same value. The rotor header below
    /// is what actually changes the recommendations.
    pub async fn set_ai_reduction_remote(&self, enabled: bool) -> Result<()> {
        self.client
            .set_ai_content_reduction(
                &yandex_music::api::account::ai_content_reduction::SetAiContentReductionOptions::new(
                    enabled,
                ),
            )
            .await?;
        Ok(())
    }

    /// Reads "Меньше ИИ" from the account settings, where the official
    /// clients keep it.
    pub async fn get_ai_reduction_remote(&self) -> Result<bool> {
        Ok(self.client.get_ai_content_reduction().await?)
    }

    pub fn current_user_id(&self) -> u64 {
        self.user_id
    }

    /// One cheap account-status probe used to confirm a reported 401 before
    /// the UI logs out. Returns `false` only when the probe *also* got a 401
    /// from the auth host; network or server errors mean "cannot confirm"
    /// and keep the session, like the official desktop client's
    /// "confirmed-401" check.
    pub async fn verify_auth(&self) -> bool {
        self.client
            .get_account_status()
            .await
            .map(|_| true)
            .unwrap_or_else(|e| {
                !matches!(
                    crate::api::models::AppError::from(e),
                    crate::api::models::AppError::Unauthorized
                )
            })
    }

    pub async fn get_account_info(&self) -> Result<crate::api::models::UserAccountDto> {
        let status = self.client.get_account_status().await?;
        let avatar_url = self
            .client
            .get_account_about()
            .await
            .ok()
            .and_then(|about| about.avatar_url("islands-200"));

        Ok(crate::api::models::UserAccountDto::from_yandex(
            status, avatar_url,
        ))
    }
}
