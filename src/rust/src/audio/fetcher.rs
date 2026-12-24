use crate::http::ApiService;
use crate::util::reactive::Signal;
use chrono::Utc;
use im::Vector;
use parking_lot::Mutex;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::Notify;
use tokio::sync::mpsc::{
    UnboundedReceiver, UnboundedSender, error::TryRecvError, unbounded_channel,
};
use tokio::task::JoinHandle;
use tracing::error;
use yandex_music::model::rotor::feedback::{StationFeedback, StationFeedbackEvent};
use yandex_music::model::rotor::session::Session;
use yandex_music::model::track::Track;

pub const FETCH_BATCH_SIZE: usize = 50;
pub const WAVE_VISIBLE_TRACKS: usize = 3;

/// A wave session is usable for feedback (`rotor/session/{id}/feedback`) and
/// for paging (`rotor/session/{id}/tracks`) only while the server keeps
/// returning a non-empty `radio_session_id`. Some `/tracks` responses come
/// back with it missing/null — adopting such a response verbatim poisons the
/// stored session: every later `trackStarted` goes to the
/// `user:onyourwave` fallback URL with a foreign `batch_id` (HTTP 400), and
/// every later page request fails with `MissingWaveSession`.
pub fn is_usable_wave_session(session: &Session) -> bool {
    session
        .radio_session_id
        .as_deref()
        .is_some_and(|id| !id.is_empty())
}

/// Single map-insertion point for per-track `batchId` attribution.
/// All wave serving paths (`remember_wave_batch`, session creation,
/// background extension) funnel here so the key/value shape can't drift.
fn insert_batch_ids_into(
    map: &Mutex<HashMap<String, String>>,
    batch_id: &str,
    ids: impl IntoIterator<Item = String>,
) {
    let mut guard = map.lock();
    for id in ids {
        guard.insert(id, batch_id.to_string());
    }
}

/// Shared repair for stored wave sessions: keep the stable
/// `radio_session_id` and the last known `wave` descriptor when a
/// response comes back without them. Logging stays at the call sites
/// (different contexts log different fields); only the assignment is shared.
fn preserve_session_identity(session: &mut Session, prev: Option<&Session>) {
    if session
        .radio_session_id
        .as_deref()
        .is_none_or(|id| id.is_empty())
    {
        session.radio_session_id = prev.and_then(|s| s.radio_session_id.clone());
    }
    if session.wave.is_none()
        && let Some(prev_wave) = prev.and_then(|s| s.wave.clone())
    {
        session.wave = Some(prev_wave);
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FetchError {
    AlreadyFetching,
    MissingWaveSession,
    PendingIdsNotEmpty,
}

// Big variants travel one at a time across a channel and are consumed
// immediately, so boxing them would only add an allocation.
#[expect(
    clippy::large_enum_variant,
    reason = "results cross a channel one at a time; boxing adds per-request allocation"
)]
pub enum FetchTaskResult {
    Playlist {
        ids: Vec<String>,
        result: Result<Vec<Track>, String>,
    },
    Wave {
        result: Result<(Vec<Track>, Session), String>,
        /// Finish/skip events piggybacked on the failed page request.
        /// The caller must prepend them to its pending queue (mirrors the
        /// original client's `storeFeedbacksForSending` on failure) so they
        /// are retried with the next page instead of being lost.
        failed_feedbacks: Vec<WaveTrackEvent>,
    },
    /// The task ended without delivering a page (panic / abort). Treated as
    /// an empty result so the queue can request again.
    Aborted,
}

#[derive(Debug, Clone)]
pub enum WaveTrackOutcome {
    Finished,
    Skipped,
}

#[derive(Debug, Clone)]
pub struct WaveTrackEvent {
    pub track_id: String,
    /// `batchId` of the page response that delivered this track.
    /// The original client stores a per-track batch id with every vibe
    /// entity and sends it back with that track's feedback; using the
    /// current session's batch for all tracks breaks feedback attribution
    /// once more than one page has been served.
    pub batch_id: Option<String>,
    pub total_played: Duration,
    pub track_length: Option<Duration>,
    pub outcome: WaveTrackOutcome,
}

pub struct FetchState {
    /// Handle kept only for abort on reset; the result travels through
    /// `result_rx`. Reading the result from a channel (instead of polling
    /// `is_finished()`) removes the race where the completion signal fires
    /// before the `JoinHandle` reports finished and the page is dropped.
    pub task: Option<JoinHandle<()>>,
    result_tx: UnboundedSender<FetchTaskResult>,
    result_rx: UnboundedReceiver<FetchTaskResult>,
    pub pending_track_ids: Vec<String>,
    pub wave_session: Arc<Mutex<Option<Session>>>,
    /// `track.id -> batchId` for every served wave track. The stored wave
    /// session is intentionally stable (see `set_wave_session`): page
    /// responses only extend this map via `remember_wave_batch`.
    wave_batch_ids: Arc<Mutex<HashMap<String, String>>>,
    /// Signalled when a batch task finishes, so the audio actor can consume
    /// the result right away instead of waiting for the next track change.
    fetch_finished: Arc<Notify>,
}

impl Default for FetchState {
    fn default() -> Self {
        Self::new()
    }
}

impl FetchState {
    pub fn new() -> Self {
        let (result_tx, result_rx) = unbounded_channel();
        Self {
            task: None,
            result_tx,
            result_rx,
            pending_track_ids: Vec::new(),
            wave_session: Arc::new(Mutex::new(None)),
            wave_batch_ids: Arc::new(Mutex::new(HashMap::new())),
            fetch_finished: Arc::new(Notify::new()),
        }
    }

    /// Handle for the actor to await batch completion without polling.
    pub fn fetch_finished(&self) -> Arc<Notify> {
        self.fetch_finished.clone()
    }

    pub fn reset(&mut self) {
        if let Some(task) = self.task.take() {
            task.abort();
        }
        // `abort()` only takes effect at the next `.await`. A task already
        // past its network call can still `send` its result, so replace the
        // channel pair: the stale sender writes into the discarded channel
        // instead of leaking the old page into the next context.
        let (result_tx, result_rx) = unbounded_channel();
        self.result_tx = result_tx;
        self.result_rx = result_rx;
        self.pending_track_ids.clear();
        *self.wave_session.lock() = None;
        self.wave_batch_ids.lock().clear();
    }

    pub fn set_pending_ids(&mut self, ids: Vec<String>) -> Result<(), FetchError> {
        if !self.pending_track_ids.is_empty() {
            return Err(FetchError::PendingIdsNotEmpty);
        }
        self.pending_track_ids = ids;
        Ok(())
    }

    pub fn is_fetching(&self) -> bool {
        self.task.is_some()
    }

    /// Takes a page that the task already delivered, without waiting.
    /// `None` while the task is still running.
    pub fn try_take_page(&mut self) -> Option<(Vec<Track>, Option<Session>, Vec<WaveTrackEvent>)> {
        let result = self.try_take_result()?;
        self.handle_result(result)
    }

    fn try_take_result(&mut self) -> Option<FetchTaskResult> {
        match self.result_rx.try_recv() {
            Ok(result) => {
                self.task = None;
                Some(result)
            }
            Err(TryRecvError::Empty) => {
                // Ended without sending (panic): drop the handle so the queue
                // is not stuck "fetching" forever.
                if self.task.as_ref().is_some_and(|t| t.is_finished()) {
                    self.task = None;
                    return Some(FetchTaskResult::Aborted);
                }
                None
            }
            // `FetchState` owns `result_tx`, so the channel cannot disconnect.
            Err(TryRecvError::Disconnected) => unreachable!("FetchState holds result_tx"),
        }
    }

    /// Store the session created by `rotor/session/new` (or an explicit
    /// recreate). This is the ONLY path that may replace the stored session:
    /// the original client keeps the created session stable for the whole
    /// wave context and only appends page responses as track lists.
    /// Page (`rotor/session/{id}/tracks`) responses must go through
    /// `remember_wave_batch` instead — adopting them verbatim is what made
    /// the wave randomly reset (rotating `batch_id`, occasionally missing or
    /// `terminated` session state).
    pub fn set_wave_session(&self, mut session: Session) {
        let mut guard = self.wave_session.lock();
        // The radio session id is stable for the lifetime of a session while
        // batch_id rotates on every /tracks call. Never let a response that
        // is missing it wipe the last good one (see is_usable_wave_session).
        if session
            .radio_session_id
            .as_deref()
            .is_none_or(|id| id.is_empty())
        {
            error!(
                batch_id = %session.batch_id,
                terminated = session.terminated,
                sequence_len = session.sequence.len(),
                "wave_session_missing_radio_id_keep_previous"
            );
        }
        if session.terminated {
            error!(
                batch_id = %session.batch_id,
                sequence_len = session.sequence.len(),
                "wave_session_terminated"
            );
        }
        preserve_session_identity(&mut session, guard.as_ref());
        // The replaced session is dead: its per-track batch ids must not
        // survive, or feedback built after a recreate carries a foreign
        // batchId that 400s the new session's page/feedback requests.
        self.wave_batch_ids.lock().clear();
        self.remember_wave_batch_locked(&session.batch_id, &session.sequence);
        *guard = Some(session);
    }

    /// Record which `batchId` delivered each track of a `/tracks` page
    /// response. Deliberately does NOT touch the stored session.
    pub fn remember_wave_batch(&self, batch_id: &str, tracks: &[Track]) {
        insert_batch_ids_into(
            &self.wave_batch_ids,
            batch_id,
            tracks.iter().map(|t| t.id.clone()),
        );
    }

    fn remember_wave_batch_locked(
        &self,
        batch_id: &str,
        sequence: &[yandex_music::model::rotor::session::SequenceItem],
    ) {
        insert_batch_ids_into(
            &self.wave_batch_ids,
            batch_id,
            sequence.iter().map(|item| item.track.id.clone()),
        );
    }

    /// Per-track `batchId` for feedback attribution (`track.id` key).
    /// Falls back to the stored session's batch when the track was served
    /// before this map existed.
    pub fn wave_batch_for(&self, track_id: &str) -> Option<String> {
        if let Some(batch) = self.wave_batch_ids.lock().get(track_id).cloned() {
            return Some(batch);
        }
        self.wave_session
            .lock()
            .as_ref()
            .map(|s| s.batch_id.clone())
    }

    pub fn wave_batch_ids_arc(&self) -> Arc<Mutex<HashMap<String, String>>> {
        self.wave_batch_ids.clone()
    }

    pub fn wave_session_clone(&self) -> Option<Session> {
        self.wave_session.lock().clone()
    }

    /// Runs `f` with the stored wave session under the lock. Callers that only
    /// read a few fields must not clone it: it carries a whole page of tracks.
    pub fn with_wave_session<R>(&self, f: impl FnOnce(&Session) -> R) -> Option<R> {
        self.wave_session.lock().as_ref().map(f)
    }

    pub fn wave_session_terminated(&self) -> bool {
        self.wave_session
            .lock()
            .as_ref()
            .is_some_and(|s| s.terminated)
    }

    pub fn wave_session_arc(&self) -> Arc<Mutex<Option<Session>>> {
        self.wave_session.clone()
    }

    pub fn trigger_playlist_batch(&mut self, api: Arc<ApiService>) -> Result<(), FetchError> {
        if self.is_fetching() {
            return Err(FetchError::AlreadyFetching);
        }
        let count = FETCH_BATCH_SIZE.min(self.pending_track_ids.len());
        let ids: Vec<String> = self.pending_track_ids.drain(0..count).collect();
        let finished = self.fetch_finished.clone();
        let result_tx = self.result_tx.clone();

        self.task = Some(tokio::spawn(async move {
            let mut last_error = None;
            for attempt in 0..3 {
                let result =
                    tokio::time::timeout(Duration::from_secs(10), api.fetch_tracks(ids.clone()))
                        .await;
                match result {
                    Ok(Ok(tracks)) => {
                        // FckCensor: a track with replacement audio stays in
                        // the queue even when the catalog marks it
                        // unavailable (deleted/censored originals restored
                        // by spoofed album volumes). Metadata-only spoofs do
                        // not count: the catalog would refuse the stream and
                        // playback would stop instead of skipping.
                        let valid: Vec<Track> = tracks
                            .into_iter()
                            .filter(|t| {
                                t.available.unwrap_or(false)
                                    || crate::spoof::has_audio_replacement(&t.id)
                            })
                            .collect();
                        // Send first, notify second: the actor may read the
                        // channel the instant it is woken.
                        let _ = result_tx.send(FetchTaskResult::Playlist {
                            ids,
                            result: Ok(valid),
                        });
                        finished.notify_one();
                        return;
                    }
                    Ok(Err(e)) => last_error = Some(e.to_string()),
                    Err(_) => last_error = Some("request timed out".to_string()),
                }
                if attempt < 2 {
                    tokio::time::sleep(Duration::from_millis(250 * (1 << attempt))).await;
                }
            }
            error!(error = ?last_error, "track_fetch_failed");
            let _ = result_tx.send(FetchTaskResult::Playlist {
                ids,
                result: Err(last_error.unwrap_or_else(|| "track fetch failed".into())),
            });
            finished.notify_one();
        }));
        Ok(())
    }

    pub fn trigger_wave_batch(
        &mut self,
        api: Arc<ApiService>,
        wave_seeds: Vec<String>,
        pending_feedback: Vec<WaveTrackEvent>,
    ) -> Result<(), FetchError> {
        if self.is_fetching() {
            return Err(FetchError::AlreadyFetching);
        }
        // Snapshot only what the spawned task needs: the session carries a
        // whole page of tracks.
        let Some((session_id, default_batch, source_id)) = self
            .with_wave_session(|s| {
                Some((
                    s.radio_session_id.clone().filter(|id| !id.is_empty())?,
                    s.batch_id.clone(),
                    s.source_id().to_string(),
                ))
            })
            .flatten()
        else {
            return Err(FetchError::MissingWaveSession);
        };

        let finished = self.fetch_finished.clone();
        let result_tx = self.result_tx.clone();
        self.task = Some(tokio::spawn(async move {
            // Kept aside so a failed page request can hand its finish/skip
            // events back for retry instead of dropping them.
            let retry_events = pending_feedback.clone();
            let feedbacks: Vec<StationFeedback> = pending_feedback
                .into_iter()
                .map(|e| {
                    let batch_id = e.batch_id.clone().or(Some(default_batch.clone()));
                    StationFeedback {
                        batch_id,
                        event: StationFeedbackEvent {
                            track_id: Some(e.track_id),
                            item_type: Some(
                                match e.outcome {
                                    WaveTrackOutcome::Finished => "trackFinished",
                                    WaveTrackOutcome::Skipped => "skip",
                                }
                                .to_string(),
                            ),
                            timestamp: Utc::now(),
                            from: None,
                            total_played: Some(e.total_played),
                            track_length: e.track_length,
                        },
                        from: Some(source_id.clone()),
                    }
                })
                .collect();

            let result = match api
                .get_session_tracks(session_id, wave_seeds, feedbacks)
                .await
            {
                Ok(response) => {
                    let new_tracks: Vec<Track> = response
                        .sequence
                        .iter()
                        .map(|item| item.track.clone())
                        .collect();
                    FetchTaskResult::Wave {
                        result: Ok((new_tracks, response)),
                        failed_feedbacks: Vec::new(),
                    }
                }
                Err(e) => {
                    error!(error = %e, "wave_fetch_failed");
                    FetchTaskResult::Wave {
                        result: Err(e.to_string()),
                        failed_feedbacks: retry_events,
                    }
                }
            };
            let _ = result_tx.send(result);
            finished.notify_one();
        }));
        Ok(())
    }

    /// Bounded wait for the in-flight fetch so the audio actor never blocks
    /// on a ~30s network fetch. On timeout the task keeps running and its
    /// result is picked up later via poll_fetch().
    pub async fn await_task_timeout(
        &mut self,
        timeout: Duration,
    ) -> Option<(Vec<Track>, Option<Session>, Vec<WaveTrackEvent>)> {
        self.task.as_ref()?;
        let result = match tokio::time::timeout(timeout, self.result_rx.recv()).await {
            Ok(Some(result)) => result,
            // `FetchState` owns `result_tx`, so the channel cannot disconnect.
            Ok(None) => unreachable!("FetchState holds result_tx"),
            Err(_) => return None,
        };
        self.task = None;
        self.handle_result(result)
    }

    /// Applies a delivered page: updates failure bookkeeping and converts it
    /// into `(tracks, wave session, failed feedbacks)` for the caller.
    fn handle_result(
        &mut self,
        result: FetchTaskResult,
    ) -> Option<(Vec<Track>, Option<Session>, Vec<WaveTrackEvent>)> {
        match result {
            FetchTaskResult::Playlist { ids, result } => match result {
                Ok(tracks) => Some((tracks, None, Vec::new())),
                Err(error) => {
                    error!(error = %error, "track_fetch_failed");
                    // Always requeue: ids are dropped only by reset()/load.
                    // A retry happens on the next advance, not in a hot loop.
                    self.pending_track_ids.splice(0..0, ids);
                    Some((vec![], None, Vec::new()))
                }
            },
            FetchTaskResult::Wave {
                result,
                failed_feedbacks,
            } => Some(
                result.map_or((vec![], None, failed_feedbacks), |(tracks, session)| {
                    (tracks, Some(session), Vec::new())
                }),
            ),
            FetchTaskResult::Aborted => Some((vec![], None, Vec::new())),
        }
    }
}

pub struct WaveExtensionHandles {
    pub queue: Signal<Vector<Track>>,
    pub queue_length: Signal<usize>,
    pub queue_revision: Signal<u32>,
    pub wave_session: Arc<Mutex<Option<Session>>>,
    pub wave_batch_ids: Arc<Mutex<HashMap<String, String>>>,
    pub playback_context: Arc<Mutex<crate::audio::queue::PlaybackContext>>,
    /// Mirror of the context projection for the bridge (kept in sync with
    /// `playback_context` here because this task replaces it off-actor).
    pub playback_context_dto: Signal<Option<crate::model::playback::PlaybackContextDto>>,
    pub generation: u64,
    pub generation_ref: Arc<std::sync::atomic::AtomicU64>,
}

impl WaveExtensionHandles {
    /// Apply only if no load()/clear() happened since the task was spawned.
    pub fn apply(self, additional: Vector<Track>, mut session: Session) {
        if self
            .generation_ref
            .load(std::sync::atomic::Ordering::Relaxed)
            != self.generation
        {
            return;
        }
        {
            let guard = self.wave_session.lock();
            // Same poisoning guard as set_wave_session: a create_session
            // response without radio_session_id must not wipe a good one.
            if session
                .radio_session_id
                .as_deref()
                .is_none_or(|id| id.is_empty())
            {
                error!(
                    batch_id = %session.batch_id,
                    terminated = session.terminated,
                    "wave_session_missing_radio_id_keep_previous"
                );
            }
            preserve_session_identity(&mut session, guard.as_ref());
        }
        *self.wave_session.lock() = Some(session.clone());
        insert_batch_ids_into(
            &self.wave_batch_ids,
            &session.batch_id,
            additional.iter().map(|track| track.id.clone()),
        );
        *self.playback_context.lock() = crate::audio::queue::PlaybackContext::Wave(session.clone());
        self.playback_context_dto.set(Some(
            crate::audio::queue::PlaybackContext::Wave(session).to_dto(),
        ));

        let visible: Vector<Track> = additional
            .iter()
            .take(WAVE_VISIBLE_TRACKS)
            .cloned()
            .collect();

        self.queue.update(|q| q.extend(visible));
        self.queue_length
            .set(self.queue.with(|q: &Vector<Track>| q.len()));
        self.queue_revision
            .update(|revision| *revision = revision.wrapping_add(1));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn delivered_page_is_taken_exactly_once() {
        let mut state = FetchState::new();
        state.task = Some(tokio::spawn(async {}));
        state
            .result_tx
            .send(FetchTaskResult::Playlist {
                ids: Vec::new(),
                result: Ok(Vec::new()),
            })
            .unwrap();

        assert!(state.try_take_page().is_some());
        assert!(!state.is_fetching());
        assert!(state.try_take_page().is_none());
    }

    #[tokio::test]
    async fn task_that_dies_without_a_page_reports_aborted() {
        let mut state = FetchState::new();
        state.task = Some(tokio::spawn(async {}));
        state.task.as_mut().unwrap().await.unwrap();

        let page = state.try_take_page().expect("aborted page is reported");
        assert!(page.0.is_empty());
        assert!(!state.is_fetching());
    }

    #[test]
    fn a_playlist_batch_survives_repeated_fetch_failures() {
        // Regression: ids were requeued once and dropped on the second
        // failure, silently cutting a hole into the middle of the queue.
        let mut state = FetchState::new();
        let ids = vec!["a".to_string(), "b".to_string()];

        state.handle_result(FetchTaskResult::Playlist {
            ids: ids.clone(),
            result: Err("network down".to_string()),
        });
        assert_eq!(state.pending_track_ids, ids);

        // The next fetch drains the ids before retrying (fetcher.rs:325);
        // simulate that take, then fail again.
        state.pending_track_ids.clear();
        state.handle_result(FetchTaskResult::Playlist {
            ids,
            result: Err("network still down".to_string()),
        });
        assert_eq!(state.pending_track_ids, vec!["a", "b"]);
    }

    #[test]
    fn set_pending_ids_rejects_replacement() {
        let mut state = FetchState::new();
        state.set_pending_ids(vec!["first".into()]).unwrap();

        assert_eq!(
            state.set_pending_ids(vec!["replacement".into()]),
            Err(FetchError::PendingIdsNotEmpty)
        );
        assert_eq!(state.pending_track_ids, vec!["first"]);
    }

    #[tokio::test]
    async fn reset_discards_late_result_from_aborted_task() {
        let mut state = FetchState::new();
        state.task = Some(tokio::spawn(async {}));
        let stale_tx = state.result_tx.clone();

        state.reset();
        // The aborted task may still send after reset (abort stops at the
        // next await); that result must not reach the new context.
        let _ = stale_tx.send(FetchTaskResult::Playlist {
            ids: Vec::new(),
            result: Ok(Vec::new()),
        });

        assert!(state.try_take_page().is_none());
    }

    #[test]
    fn reset_clears_pending_and_session() {
        let mut state = FetchState::new();
        state.set_pending_ids(vec!["a".into()]).unwrap();
        state.reset();
        assert!(state.pending_track_ids.is_empty());
        assert!(!state.is_fetching());
        assert!(state.wave_session_clone().is_none());
    }

    #[test]
    fn wave_session_fields_are_read_under_the_lock() {
        let state = FetchState::new();
        assert!(!state.wave_session_terminated());
        assert!(state.with_wave_session(|s| s.batch_id.clone()).is_none());

        state.set_wave_session(test_session("b1", Some("sess-1")));
        assert!(!state.wave_session_terminated());
        assert_eq!(
            state.with_wave_session(|s| s.batch_id.clone()).as_deref(),
            Some("b1")
        );

        let mut dead = test_session("b2", Some("sess-1"));
        dead.terminated = true;
        state.set_wave_session(dead);
        assert!(state.wave_session_terminated());
    }

    fn test_session(batch_id: &str, radio_session_id: Option<&str>) -> Session {
        serde_json::from_value(serde_json::json!({
            "batchId": batch_id,
            "pumpkin": false,
            "radioSessionId": radio_session_id,
            "sequence": [],
            "terminated": false,
        }))
        .expect("test session JSON must deserialize")
    }

    #[test]
    fn set_wave_session_keeps_radio_id_when_response_misses_it() {
        let state = FetchState::new();
        state.set_wave_session(test_session("b1", Some("sess-1")));

        // A /tracks response with a null radioSessionId must not wipe the
        // last good one: batch rotates, but the session id is stable.
        state.set_wave_session(test_session("b2", None));

        let stored = state.wave_session_clone().expect("session stored");
        assert_eq!(stored.radio_session_id.as_deref(), Some("sess-1"));
        assert_eq!(stored.batch_id, "b2");
        assert!(is_usable_wave_session(&stored));
    }

    #[test]
    fn wave_page_does_not_replace_stored_session() {
        use crate::util::track::test_track;

        let state = FetchState::new();
        state.set_wave_session(test_session("b1", Some("sess-1")));

        // A page response only extends the per-track batch map; the stored
        // (created) session keeps its batch and radio id.
        let page_tracks = vec![test_track("t1"), test_track("t2")];
        state.remember_wave_batch("b2", &page_tracks);

        let stored = state.wave_session_clone().expect("session stored");
        assert_eq!(stored.batch_id, "b1");
        assert_eq!(stored.radio_session_id.as_deref(), Some("sess-1"));
        assert_eq!(state.wave_batch_for("t1").as_deref(), Some("b2"));
        assert_eq!(state.wave_batch_for("t2").as_deref(), Some("b2"));
        // Unknown tracks fall back to the stored session batch.
        assert_eq!(state.wave_batch_for("t9").as_deref(), Some("b1"));
    }

    #[test]
    fn reset_clears_batch_map() {
        use crate::util::track::test_track;

        let state = FetchState::new();
        state.set_wave_session(test_session("b1", Some("sess-1")));
        state.remember_wave_batch("b2", &[test_track("t1")]);
        assert_eq!(state.wave_batch_for("t1").as_deref(), Some("b2"));

        let mut state = state;
        state.reset();
        assert!(state.wave_batch_for("t1").is_none());
    }

    #[test]
    fn set_wave_session_replaces_stale_batch_attribution() {
        use crate::util::track::test_track;

        let state = FetchState::new();
        state.set_wave_session(test_session("b1", Some("sess-1")));
        state.remember_wave_batch("b1-page", &[test_track("t1")]);
        assert_eq!(state.wave_batch_for("t1").as_deref(), Some("b1-page"));

        // A recreated session must not inherit the dead session's batches:
        // stale tracks fall back to the LIVE session's batch instead of
        // poisoning feedback/page requests with a foreign batchId.
        state.set_wave_session(test_session("b2", Some("sess-2")));
        assert_eq!(state.wave_batch_for("t1").as_deref(), Some("b2"));
    }
}
