//! Protocol objects to the DTOs the UI renders.

use super::*;

impl From<&proto::Snapshot> for RoomSnapshotDto {
    fn from(snapshot: &proto::Snapshot) -> Self {
        Self {
            track: (!snapshot.track_id.is_empty()).then(|| RoomTrackDto {
                id: snapshot.track_id.clone(),
                title: snapshot.title.clone(),
                artists: snapshot.artists.clone(),
                duration_ms: snapshot.duration_ms,
            }),
            playing: snapshot.playing,
            position_ms: snapshot.position_ms.min(u32::MAX as u64) as u32,
            updated_at: snapshot.updated_at,
        }
    }
}

impl From<&proto::Member> for RoomMemberDto {
    fn from(member: &proto::Member) -> Self {
        Self {
            id: member.id.to_string(),
            name: member.name.clone(),
            is_host: member.is_host,
            avatar_url: member.avatar_id.as_deref().map(avatar_url),
        }
    }
}

/// Yandex serves every account avatar from this one host, so the room only
/// carries the id and each client rebuilds the URL locally.
fn avatar_url(avatar_id: &str) -> String {
    format!("https://avatars.mds.yandex.net/get-yapic/{avatar_id}/islands-200")
}

/// Pulls the id out of the account avatar URL. A real id has two segments
/// (`12345/avatar-PLACEHOLDER-1`), so the whole path before the size
/// suffix is the id. Anything unexpected yields `None`, so a malformed URL
/// simply means "no avatar" rather than a half-parsed one.
pub(super) fn avatar_id_from_url(url: &str) -> Option<&str> {
    let rest = url.strip_prefix("https://avatars.mds.yandex.net/get-yapic/")?;
    let id = rest.strip_suffix("/islands-200")?;
    let valid = !id.is_empty()
        && id.len() <= 96
        && id.split('/').all(|segment| {
            !segment.is_empty()
                && segment.len() <= 64
                && segment
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        });
    valid.then_some(id)
}

impl From<&proto::QueueItem> for RoomQueueItemDto {
    fn from(item: &proto::QueueItem) -> Self {
        Self {
            track_id: item.track_id.clone(),
            title: item.title.clone(),
            artists: item.artists.clone(),
            duration_ms: item.duration_ms,
            // The server strips a cover it does not trust; that must land as
            // placeholder art rather than an empty string the UI tries to load.
            cover_url: (!item.cover.is_empty()).then(|| item.cover.clone()),
        }
    }
}

impl From<&proto::QueueState> for RoomQueueDto {
    fn from(queue: &proto::QueueState) -> Self {
        Self {
            items: queue.items.iter().map(Into::into).collect(),
            index: queue.index,
            start: queue.start,
            total: queue.total,
            open_edit: queue.open_edit,
        }
    }
}

impl From<&proto::QueueOp> for RoomQueueOpDto {
    fn from(op: &proto::QueueOp) -> Self {
        match op {
            proto::QueueOp::Add { item } => RoomQueueOpDto::Add { item: item.into() },
            proto::QueueOp::Remove { track_id } => RoomQueueOpDto::Remove {
                track_id: track_id.clone(),
            },
            proto::QueueOp::Move { track_id, to } => RoomQueueOpDto::Move {
                track_id: track_id.clone(),
                to: *to,
            },
        }
    }
}

impl From<proto::Latency> for RoomLatencyDto {
    fn from(entry: proto::Latency) -> Self {
        Self {
            id: entry.id.to_string(),
            ping_ms: entry.ms,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn avatar_urls_round_trip_through_the_id() {
        let url = avatar_url("4f0f2a1b-9c3d");
        assert_eq!(
            url,
            "https://avatars.mds.yandex.net/get-yapic/4f0f2a1b-9c3d/islands-200"
        );
        assert_eq!(avatar_id_from_url(&url), Some("4f0f2a1b-9c3d"));

        // Real accounts use a two-segment id; truncating it at the first slash
        // produces a URL Yandex rejects, so the room showed no avatar.
        let id = "12345/avatar-PLACEHOLDER-1";
        let url = avatar_url(id);
        assert_eq!(
            url,
            "https://avatars.mds.yandex.net/get-yapic/12345/avatar-PLACEHOLDER-1/islands-200"
        );
        assert_eq!(avatar_id_from_url(&url), Some(id));

        // Other hosts and shapes are refused instead of half-parsed.
        assert_eq!(avatar_id_from_url("https://evil.example/a.png"), None);
        assert_eq!(
            avatar_id_from_url("https://avatars.mds.yandex.net/get-yapic/"),
            None
        );
        assert_eq!(
            avatar_id_from_url("https://avatars.mds.yandex.net/get-yapic/12345/x"),
            None
        );
        assert_eq!(
            avatar_id_from_url("https://avatars.mds.yandex.net/get-yapic/../x/islands-200"),
            None
        );
        assert_eq!(
            avatar_id_from_url("https://avatars.yandex.net/a/600x600/x"),
            None
        );
    }

    #[test]
    fn a_queue_row_carries_its_cover_and_an_empty_one_stays_placeholder() {
        // The cover travels in the frame, so a listener draws the host's art
        // even for a track its own account cannot resolve — no lookup, no
        // delay, no placeholder flash.
        let state = proto::QueueState {
            items: vec![
                proto::QueueItem {
                    track_id: "1:42".into(),
                    cover: "https://avatars.yandex.net/get-music-content/1/a/600x600".into(),
                    ..proto::QueueItem::default()
                },
                proto::QueueItem {
                    track_id: "2".into(),
                    ..proto::QueueItem::default()
                },
            ],
            index: 0,
            start: 0,
            total: 2,
            open_edit: false,
        };
        let queue = RoomQueueDto::from(&state);

        assert_eq!(
            queue.items[0].cover_url.as_deref(),
            Some("https://avatars.yandex.net/get-music-content/1/a/600x600")
        );
        // The server strips a cover it does not trust; that must land as
        // placeholder art rather than an empty string the UI tries to load.
        assert_eq!(queue.items[1].cover_url, None);
    }

    #[test]
    fn an_empty_track_is_not_exposed_as_a_track() {
        let mut snapshot = proto::Snapshot {
            track_id: String::new(),
            title: String::new(),
            artists: String::new(),
            duration_ms: 0,
            playing: false,
            position_ms: 0,
            updated_at: 123,
            fade_ms: 0,
            repeat_single: false,
        };
        assert!(RoomSnapshotDto::from(&snapshot).track.is_none());

        snapshot.track_id = "7".into();
        assert!(RoomSnapshotDto::from(&snapshot).track.is_some());
    }
}
