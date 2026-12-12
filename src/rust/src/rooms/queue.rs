//! The shared queue: the window the host publishes and the edits the host
//! applies to its own player.

use super::*;

/// How much of the queue travels to the room. The host keeps the whole thing
/// locally; this is only the shared view, kept small enough that a frame fits
/// well under the server's inbound cap even with long Cyrillic titles.
pub(super) const QUEUE_BEHIND: usize = 5;
pub(super) const QUEUE_AHEAD: usize = 20;

/// The room's shared queue as the host sees it right now. Capped like the
/// server so the published frame and the stored one cannot drift.
/// Titles are clipped here too: the room row is one ellipsised line, and the
/// server rejects oversized frames. The caps are in UTF-8 bytes, not chars:
/// a 64-char CJK title is 192 bytes and pushed a 26-row window over the
/// server's 16 KiB inbound cap.
pub(super) const QUEUE_TEXT_BYTES: usize = 64;
/// The server clips ids to this length; clipping differently here would let a
/// listener's edit name an id the host cannot match.
pub(super) const QUEUE_ID_BYTES: usize = 32;
/// Same for a cover URL: the server stores at most this many bytes, so clipping
/// differently here would make the stored queue differ from the published one
/// and the host would republish on every tick.
pub(super) const QUEUE_COVER_BYTES: usize = 160;

/// Cuts at `max` bytes without splitting a character, after dropping the
/// characters the server strips. Clipping the same way on both sides is what
/// makes the host's frame equal the server's stored copy.
pub(super) fn take_bytes(text: &str, max: usize) -> String {
    let filtered: String = text
        .chars()
        .filter(|c| {
            !c.is_control()
                && !matches!(
                    c,
                    '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'
                )
        })
        .collect();
    let mut end = filtered.len().min(max);
    while !filtered.is_char_boundary(end) {
        end -= 1;
    }
    filtered[..end].to_string()
}

pub(super) fn clip(text: &str) -> String {
    take_bytes(text, QUEUE_TEXT_BYTES)
}

pub(super) fn clip_id(text: &str) -> String {
    take_bytes(text, QUEUE_ID_BYTES)
}

/// The shared queue as it goes on the wire: a window around the current track.
/// The host's own queue is local and unlimited, so this only bounds the frame
/// — a 100-track playlist would otherwise be an 18 KB message per change, and
/// the server caps inbound frames.
pub(super) fn queue_state(
    signals: &crate::audio::signals::AudioSignals,
    open_edit: bool,
) -> proto::QueueState {
    let index = signals.queue_index.get();
    signals.queue.with(|queue| {
        let start = index.saturating_sub(QUEUE_BEHIND);
        let end = (index + QUEUE_AHEAD + 1).min(queue.len());
        proto::QueueState {
            items: queue
                .iter()
                .skip(start)
                .take(end - start)
                .map(|track| proto::QueueItem {
                    // Clipped exactly like the server clips it, otherwise the
                    // stored queue and the published one differ on every tick
                    // and the host republishes forever.
                    track_id: clip_id(&track.id),
                    title: clip(track.title.as_deref().unwrap_or_default()),
                    artists: clip(
                        &track
                            .artists
                            .iter()
                            .filter_map(|artist| artist.name.clone())
                            .collect::<Vec<_>>()
                            .join(", "),
                    ),
                    duration_ms: track.duration.map_or(0, |d| d.as_millis() as u32),
                    // Resolved from the host's own metadata, so a listener
                    // shows the real art even when the track is unavailable in
                    // its own account.
                    // A cover over the cap is dropped, not clipped: a cut-off
                    // URL is guaranteed to 404 and would show an error icon.
                    cover: crate::api::models::cover_ref(
                        track,
                        crate::api::models::COVER_SIZE_MEDIUM,
                    )
                    .filter(|url| url.len() <= QUEUE_COVER_BYTES)
                    .unwrap_or_default(),
                })
                .collect(),
            index: (index - start) as u32,
            start: start as u32,
            total: queue.len() as u32,
            open_edit,
        }
    })
}

/// Hands the published window to the local player.
///
/// A listener used to load exactly one track, which cost every player feature
/// that looks at the queue: gapless, crossfade, the cover carousel and the
/// "N more" counter. The window is already on the wire, so the queue is real
/// here and those features work the same as outside a room.
pub(super) async fn publish_window_to_player(ctx: &AppContext, queue: &proto::QueueState) {
    let tracks = room_tracks(queue);
    if tracks.is_empty() {
        return;
    }
    let _ = ctx
        .audio
        .tx
        .send(AudioMessage::RoomQueue(tracks, queue.index as usize))
        .await;
}

/// The room window as playable tracks. A queue row carries only what a row
/// needs, which is also the minimum a player accepts: ids, title, artists,
/// duration and cover.
pub(super) fn room_tracks(queue: &proto::QueueState) -> im::Vector<crate::api::models::Track> {
    queue.items.iter().filter_map(track_from_item).collect()
}

pub(super) fn track_from_item(item: &proto::QueueItem) -> Option<crate::api::models::Track> {
    // Deserialising keeps this in step with the model: a field rename breaks
    // here (as a missing track) instead of silently playing a blank row.
    serde_json::from_value(serde_json::json!({
        "id": item.track_id,
        "realId": item.track_id,
        "title": item.title,
        "artists": [{ "name": item.artists }],
        "durationMs": item.duration_ms,
        "coverUri": item.cover,
    }))
    .ok()
}

/// Applies an approved edit to the host's own player. The host stays the only
/// writer of its queue; everyone else learns about it from the next publish.
/// Returns false when the edit could not be applied, so the requester is told
/// the truth instead of "applied" on a queue that did not change.
pub(super) async fn apply_queue_op(ctx: &AppContext, op: &proto::QueueOp) -> bool {
    let signals = &ctx.audio.signals;
    match op {
        proto::QueueOp::Add { item } => {
            match ctx.core.api.fetch_tracks(vec![item.track_id.clone()]).await {
                Ok(tracks) if !tracks.is_empty() => {
                    let track = tracks
                        .into_iter()
                        .next()
                        .expect("non-empty checked in the guard above");
                    ctx.audio
                        .tx
                        .send(AudioMessage::QueueTrack(track))
                        .await
                        .is_ok()
                }
                _ => false,
            }
        }
        proto::QueueOp::Remove { track_id } => {
            // Ids travel clipped (see `clip_id`), so match on the same form
            // instead of the host's full id.
            let index = signals.queue.with(|queue| {
                queue
                    .iter()
                    .position(|track| &clip_id(&track.id) == track_id)
            });
            match index {
                Some(index) => ctx
                    .audio
                    .tx
                    .send(AudioMessage::RemoveFromQueue(index))
                    .await
                    .is_ok(),
                None => false,
            }
        }
        proto::QueueOp::Move { track_id, to } => {
            let from = signals.queue.with(|queue| {
                queue
                    .iter()
                    .position(|track| &clip_id(&track.id) == track_id)
            });
            match from {
                Some(from) => {
                    let len = signals.queue_length.get();
                    let to = (*to as usize).min(len.saturating_sub(1));
                    ctx.audio
                        .tx
                        .send(AudioMessage::ReorderQueue(from, to))
                        .await
                        .is_ok()
                }
                None => false,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::signals::AudioSignals;

    #[test]
    fn the_published_queue_is_a_window_around_the_current_track() {
        let signals = AudioSignals::new();
        let queue = (0..100)
            .map(|i| crate::util::track::test_track(&i.to_string()))
            .collect::<im::Vector<_>>();
        signals.set_queue(queue, 50);

        let state = queue_state(&signals, false);
        // 5 back, the current one, 20 ahead.
        assert_eq!(state.items.len(), 26);
        assert_eq!(state.start, 45);
        assert_eq!(state.index, 5);
        assert_eq!(state.total, 100);
        assert_eq!(state.items[0].track_id, "45");
        assert_eq!(state.items[25].track_id, "70");

        // Near the start the window cannot reach back, so the offset is 0.
        signals.set_queue(
            (0..100)
                .map(|i| crate::util::track::test_track(&i.to_string()))
                .collect(),
            2,
        );
        let state = queue_state(&signals, false);
        assert_eq!(state.start, 0);
        assert_eq!(state.index, 2);
        assert_eq!(state.items.len(), 23);

        // Near the end it cannot reach forward.
        signals.set_queue(
            (0..100)
                .map(|i| crate::util::track::test_track(&i.to_string()))
                .collect(),
            99,
        );
        let state = queue_state(&signals, false);
        assert_eq!(state.start, 94);
        assert_eq!(state.index, 5);
        assert_eq!(state.items.len(), 6);
        assert_eq!(state.total, 100);

        // Absolute positions must be recoverable, which is what a move carries.
        assert_eq!(state.start as usize + state.index as usize, 99);
    }

    #[test]
    fn the_published_queue_frame_stays_under_the_server_inbound_cap() {
        // The host is the side that *sends* this frame, so this is where the
        // 16 KiB inbound limit has to hold. Worst case: every field at its
        // byte cap, text JSON escapes to two bytes per char, and a full cover.
        let escaped = "\"".repeat(200);
        let track: crate::api::models::Track = serde_json::from_value(serde_json::json!({
            "id": escaped,
            "realId": escaped,
            "title": escaped,
            "artists": [{ "name": escaped }],
            "durationMs": 214_000,
            // A cover exactly at the cap: the largest one the wire can carry.
            "coverUri": format!(
                "avatars.yandex.net/{}",
                "x".repeat(160 - "https://avatars.yandex.net/".len())
            ),
        }))
        .expect("track");
        let signals = AudioSignals::new();
        signals.set_queue((0..26).map(|_| track.clone()).collect::<im::Vector<_>>(), 0);

        let queue = queue_state(&signals, false);
        // The row really is full: nothing was dropped, so the frame is the worst.
        assert_eq!(queue.items[0].title.len(), 64);
        assert_eq!(queue.items[0].track_id.len(), 32);
        assert_eq!(queue.items[0].cover.len(), 160);
        let frame = serde_json::to_string(&proto::ClientMsg::Queue { queue }).expect("json");
        assert!(
            frame.len() < 16 * 1024,
            "queue frame is {} B, over the 16 KiB inbound cap",
            frame.len()
        );
    }

    #[test]
    fn a_queue_row_becomes_a_playable_track() {
        // The window is the listener's real queue, so every row has to survive
        // the trip into the player model: a dropped field would silently give
        // the listener a blank row it cannot play.
        let track = track_from_item(&proto::QueueItem {
            track_id: "42:7".into(),
            title: "Песня".into(),
            artists: "Исполнитель".into(),
            duration_ms: 213_000,
            cover: "https://avatars.yandex.net/get-music-content/1/a/600x600".into(),
        })
        .expect("a queue row parses into a track");

        assert_eq!(track.id, "42:7");
        assert_eq!(track.title.as_deref(), Some("Песня"));
        assert_eq!(track.duration, Some(Duration::from_millis(213_000)));
        assert!(
            track
                .artists
                .iter()
                .any(|artist| artist.name.as_deref() == Some("Исполнитель"))
        );
        // The cover survives so the carousel has art after a native advance.
        assert_eq!(
            crate::api::models::cover_ref(&track, crate::api::models::COVER_SIZE_MEDIUM).as_deref(),
            Some("https://avatars.yandex.net/get-music-content/1/a/600x600")
        );
    }
}
