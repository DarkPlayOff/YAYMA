use crate::audio::signals::AudioSignals;
use discord_rich_presence::{DiscordIpc, DiscordIpcClient, activity};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tokio::sync::watch;

const CLIENT_ID: &str = "1269826362399522849";
const RECONNECT_INTERVAL: Duration = Duration::from_secs(15);
/// Position deviation from `last + elapsed` that means seek/stall, not progress.
const SEEK_JUMP_THRESHOLD_MS: u64 = 2_000;

pub struct DiscordManager;

impl DiscordManager {
    pub fn spawn(signals: AudioSignals, shutdown: watch::Receiver<bool>) {
        tokio::task::spawn_blocking(move || {
            let mut client: Option<DiscordIpcClient> = None;
            let mut last_track_id: Option<String> = None;
            let mut last_playing = false;
            let mut last_position_ms: u64 = 0;
            let mut last_tick = Instant::now();
            let mut last_rpc_enabled = false;
            let mut last_connect_attempt = Instant::now() - RECONNECT_INTERVAL;

            loop {
                std::thread::sleep(Duration::from_millis(250));

                // Release the socket on logout so the presence doesn't outlive the session.
                if *shutdown.borrow() {
                    if let Some(mut c) = client.take() {
                        let _ = c.clear_activity();
                        let _ = c.close();
                    }
                    break;
                }

                let rpc_enabled = signals.discord_rpc.get();

                if !rpc_enabled {
                    if let Some(mut c) = client.take() {
                        let _ = c.clear_activity();
                        let _ = c.close();
                    }
                    last_track_id = None;
                    last_playing = false;
                    last_position_ms = 0;
                    last_tick = Instant::now();
                    last_rpc_enabled = false;
                    continue;
                }

                if rpc_enabled && !last_rpc_enabled {
                    last_connect_attempt = Instant::now() - RECONNECT_INTERVAL;
                }
                last_rpc_enabled = rpc_enabled;

                let track_id = signals.current_track_id.get();
                let is_playing = signals.is_playing.get();
                let position_ms = signals.position_ms.get();
                // Snapshot before the blocking connect below, so a mid-connect
                // track change can't mix fields. Empty -> "Unknown" (Discord rejects empty).
                let title = signals
                    .title
                    .get()
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| "Unknown".into());
                let artists = signals
                    .artists
                    .get()
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| "Unknown".into());
                let duration_ms = signals.duration_ms.get();
                let current = signals.current_track.get();
                let cover_url = current
                    .as_ref()
                    .and_then(|t| {
                        t.cover_uri
                            .clone()
                            .map(|uri| format!("https://{}", uri.replace("%%", "400x400")))
                    })
                    .unwrap_or_else(|| {
                        "https://avatars.yandex.net/get-music-content/default/m/400x400".into()
                    });
                let album_name = current
                    .as_ref()
                    .and_then(|t| t.albums.first())
                    .and_then(|a| a.title.clone())
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| "Yandex Music".into());

                let track_changed = track_id != last_track_id;
                let playing_changed = is_playing != last_playing;
                // Seek changes neither track nor playing state; without this Discord keeps pre-seek timestamps.
                let seeked = is_playing
                    && last_playing
                    && !track_changed
                    && last_track_id.is_some()
                    && is_unexpected_jump(last_position_ms, last_tick.elapsed(), position_ms);
                if track_changed || playing_changed || seeked {
                    if let Some(id) = track_id.as_ref() {
                        if client.is_none()
                            && Instant::now().duration_since(last_connect_attempt)
                                >= RECONNECT_INTERVAL
                        {
                            last_connect_attempt = Instant::now();
                            let mut c = DiscordIpcClient::new(CLIENT_ID);
                            // Debug: closed Discord is the normal case here.
                            match c.connect() {
                                Ok(()) => client = Some(c),
                                Err(e) => {
                                    tracing::debug!(error = ?e, "discord_rpc_connect_failed")
                                }
                            }
                        }

                        if let Some(c) = client.as_mut() {
                            let data = PresenceData {
                                title: &title,
                                artists: &artists,
                                cover_url: &cover_url,
                                album: &album_name,
                                is_playing,
                                position_ms,
                                duration_ms,
                            };

                            // Only mark sent on Ok, otherwise a failed send is never retried.
                            match update_presence(c, data) {
                                Ok(()) => {
                                    last_track_id = Some(id.clone());
                                    last_playing = is_playing;
                                }
                                Err(e) => {
                                    tracing::error!(error = ?e, "discord_rpc_error");
                                    let _ = c.close();
                                    client = None;
                                    last_track_id = None;
                                    last_playing = false;
                                }
                            }
                        }
                    } else {
                        // Failed clear = dead socket; drop client so reconnect can happen.
                        if let Some(mut c) = client.take() {
                            if c.clear_activity().is_err() {
                                let _ = c.close();
                            } else {
                                client = Some(c);
                            }
                        }
                        last_track_id = None;
                        last_playing = false;
                    }
                }

                // Advance seek baseline only with a live presence, else a seek during an outage is lost.
                if client.is_some() {
                    last_position_ms = position_ms;
                    last_tick = Instant::now();
                }
            }
        });
    }
}

struct PresenceData<'a> {
    title: &'a str,
    artists: &'a str,
    cover_url: &'a str,
    album: &'a str,
    is_playing: bool,
    position_ms: u64,
    duration_ms: u64,
}

fn update_presence(
    client: &mut DiscordIpcClient,
    data: PresenceData,
) -> Result<(), Box<dyn std::error::Error>> {
    let assets = activity::Assets::new()
        .large_image(data.cover_url)
        .large_text(data.album);

    // No pause icon/button: Discord never rendered either for this app.
    let mut payload = activity::Activity::new()
        .state(data.artists)
        .details(data.title)
        .assets(assets)
        .activity_type(activity::ActivityType::Listening);

    if data.is_playing {
        let now_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis();
        let (start, end) = timestamps(now_ms, data.position_ms, data.duration_ms);
        let mut stamps = activity::Timestamps::new().start(start);
        if let Some(end) = end {
            stamps = stamps.end(end);
        }
        payload = payload.timestamps(stamps);
    }

    client
        .set_activity(payload)
        .map_err(|e| format!("{:?}", e).into())
}

/// End rounded up, position clamped to duration: rounding each down to
/// seconds separately ends the bar early and can put `end <= now`.
fn timestamps(now_ms: u128, position_ms: u64, duration_ms: u64) -> (i64, Option<i64>) {
    let position_ms = if duration_ms > 0 {
        position_ms.min(duration_ms)
    } else {
        position_ms
    };
    let start_ms = now_ms.saturating_sub(position_ms as u128);
    let start = (start_ms / 1000) as i64;
    let end = (duration_ms > 0).then(|| ((start_ms + duration_ms as u128).div_ceil(1000)) as i64);
    (start, end)
}

/// True when position is too far from `last + elapsed` (seek or stall).
fn is_unexpected_jump(last_position_ms: u64, elapsed: Duration, position_ms: u64) -> bool {
    let expected = last_position_ms.saturating_add(elapsed.as_millis() as u64);
    expected.abs_diff(position_ms) > SEEK_JUMP_THRESHOLD_MS
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normal_progress_is_not_a_jump() {
        assert!(!is_unexpected_jump(10_000, Duration::from_secs(1), 11_000));
        assert!(!is_unexpected_jump(10_000, Duration::from_secs(1), 11_500));
        assert!(!is_unexpected_jump(10_000, Duration::from_secs(1), 10_600));
    }

    #[test]
    fn manual_seek_forward_and_back_is_a_jump() {
        assert!(is_unexpected_jump(10_000, Duration::from_secs(1), 40_000));
        assert!(is_unexpected_jump(90_000, Duration::from_secs(1), 0));
    }

    #[test]
    fn stalled_playhead_is_a_jump() {
        assert!(is_unexpected_jump(10_000, Duration::from_secs(5), 10_200));
    }

    #[test]
    fn timestamps_round_the_end_up_not_down() {
        let (start, end) = timestamps(1_700_000_000_500, 10_500, 213_500);
        assert_eq!(start, 1_699_999_990);
        assert_eq!(end, Some(1_700_000_204));
    }

    #[test]
    fn timestamps_clamp_position_past_the_end() {
        let now_ms = 1_700_000_000_500;
        let (start, end) = timestamps(now_ms, 300_000, 200_000);
        let end = end.expect("known duration must yield an end");
        assert!(end >= (now_ms / 1000) as i64);
        assert!(end > start);
    }

    #[test]
    fn timestamps_unknown_duration_has_no_end() {
        let (_, end) = timestamps(1_700_000_000_500, 10_500, 0);
        assert_eq!(end, None);
    }
}
