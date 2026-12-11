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

use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use futures::{SinkExt, StreamExt};
use parking_lot::Mutex as StdMutex;
use tokio::sync::{mpsc, oneshot, watch};
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream, connect_async};

use crate::api::rooms::{
    RoomEvent, RoomLatencyDto, RoomMemberDto, RoomQueueDto, RoomQueueItemDto, RoomQueueOpDto,
    RoomQueueRequestDto, RoomSnapshotDto, RoomTrackDto,
};
use crate::api::simple::AppEvent;
use crate::app::AppContext;
use crate::audio::commands::AudioMessage;
