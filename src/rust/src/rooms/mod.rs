//! Room session: one WebSocket task per app, joined as host or listener.
//!
//! The host publishes its playhead every change; listeners follow it by
//! applying the snapshot to the local audio actor and correcting drift. All
//! timing math lives here so the UI only renders `RoomEvent`s.

pub mod proto;

mod convert;
mod follower;
mod host;
mod queue;
mod session;
mod socket;

pub use session::{
    join, leave, queue_op, resolve_queue, set_event_sink, set_follow_paused, set_open_edit,
};

use convert::*;
use follower::*;
use host::*;
use queue::*;
use session::*;
use socket::*;

use crate::error::AppError;
use std::time::{Duration, Instant};

static DEFAULT_SERVER_OVERRIDE: StdMutex<Option<String>> = StdMutex::new(None);

/// Records the compile-time room server override supplied by the Dart build
/// (`--dart-define=YAYMA_ROOM_SERVER`). Empty values are ignored so the
/// Rust-side default stays in effect.
pub fn configure_default_server(url: String) {
    let url = url.trim().to_string();
    if url.is_empty() {
        return;
    }
    *DEFAULT_SERVER_OVERRIDE.lock() = Some(url);
}

/// The default room server address used when the user has no override.
pub fn default_room_server() -> String {
    DEFAULT_SERVER_OVERRIDE
        .lock()
        .clone()
        .unwrap_or_else(|| crate::model::settings::DEFAULT_ROOM_SERVER.to_string())
}

/// Resolves the effective room server: the persisted user override when set,
/// otherwise the build default.
pub async fn resolve_room_server(ctx: &AppContext) -> String {
    let stored: Option<String> = {
        let mut db = ctx.core.db.lock().await;
        db.load_setting("room_server").await.ok().flatten()
    };
    stored
        .map(|url| url.trim().to_string())
        .filter(|url| !url.is_empty())
        .unwrap_or_else(default_room_server)
}

use futures::{SinkExt, StreamExt};
use parking_lot::Mutex as StdMutex;
use tokio::sync::{mpsc, oneshot, watch};
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream, connect_async};

use crate::app::AppContext;
use crate::audio::commands::AudioMessage;
use crate::model::AppEvent;
use crate::model::{
    RoomEvent, RoomLatencyDto, RoomMemberDto, RoomQueueDto, RoomQueueItemDto, RoomQueueOpDto,
    RoomQueueRequestDto, RoomRole, RoomSnapshotDto, RoomTrackDto,
};
