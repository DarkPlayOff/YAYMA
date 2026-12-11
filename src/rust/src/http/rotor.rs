use super::*;
use chrono::Utc;
use std::sync::atomic::Ordering;
use yandex_music::api::rotor::{
    create_session::CreateSessionOptions, get_session_tracks::GetSessionTracksOptions,
    send_station_feedback::SendStationFeedbackOptions,
};
use yandex_music::model::rotor::{
    Rotor,
    feedback::{StationFeedback, StationFeedbackEvent},
    session::Session,
};

impl ApiService {
    pub async fn fetch_stations(&self) -> Result<Vec<Rotor>> {
        let opts = yandex_music::api::rotor::get_all_stations::GetAllStationsOptions::default();
        Ok(self.client.get_all_stations(&opts).await?)
    }

    pub async fn create_session(&self, seeds: Vec<String>) -> Result<Session> {
        let options = CreateSessionOptions::new(seeds)
            .queue(Vec::<String>::new())
            .include_tracks_in_response(true)
            .include_wave_model(true)
            .interactive(true)
            .ai_content_reduction(self.ai_reduction.load(Ordering::Relaxed));
        Ok(self.client.create_session(options).await?)
    }

    pub async fn get_session_tracks(
        &self,
        session_id: String,
        queue: Vec<String>,
        feedbacks: Vec<StationFeedback>,
    ) -> Result<Session> {
        let options = GetSessionTracksOptions::new(session_id, queue)
            .feedbacks(feedbacks)
            .ai_content_reduction(self.ai_reduction.load(Ordering::Relaxed));
        Ok(self.client.get_session_tracks(options).await?)
    }

    pub async fn send_rotor_feedback(
        &self,
        station_id: String,
        batch_id: Option<String>,
        feedback_type: &str,
        track_id: Option<String>,
        from: Option<String>,
        total_played: Option<Duration>,
    ) -> Result<()> {
        let event = StationFeedbackEvent {
            item_type: Some(feedback_type.to_string()),
            timestamp: Utc::now(),
            from: None,
            track_id,
            total_played,
            track_length: None,
        };
        let feedback = StationFeedback {
            batch_id,
            event,
            from,
        };

        let opts = SendStationFeedbackOptions::new(station_id, feedback);
        self.client.send_station_feedback(&opts).await?;

        Ok(())
    }
}
