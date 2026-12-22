//! Application-wide event stream subscription.

use crate::app::AppContext;
use crate::frb_generated::StreamSink;
use crate::model::AppEvent;

impl AppContext {
    /// Subscribes to the application event stream (playback state/progress,
    /// vibe ticks, account updates, notifications, downloads). Replaces any
    /// previous subscription.
    pub fn app_event_stream(&self, sink: StreamSink<AppEvent>) {
        let _ = self.system.event_sink.set(sink);
    }
}
