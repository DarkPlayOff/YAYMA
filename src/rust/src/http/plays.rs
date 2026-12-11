use super::*;
use yandex_music::api::history::send_plays::SendPlaysOptions;

impl ApiService {
    /// `POST /plays` — the reports behind the server-side playback history.
    /// Field set and identity mirror the desktop client (`changeReason` +
    /// `pause` carry the event kind, `clientNow` is ISO-8601).
    ///
    /// Whether a report is stored depends on the payload — see
    /// [`crate::audio::plays::PlayContext`].
    pub async fn send_plays(&self, plays: Vec<serde_json::Value>) -> Result<()> {
        let body = self
            .client
            .send_plays(&SendPlaysOptions::new(plays))
            .await?;
        // A 200 with an error envelope is the silent "not recorded" case; log it.
        if body["result"] != "ok" {
            let preview: String = body.to_string().chars().take(300).collect();
            tracing::warn!(body = preview, "plays_response_unexpected");
        }
        Ok(())
    }
}
