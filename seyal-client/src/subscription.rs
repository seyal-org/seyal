//! An event subscription that survives dropped connections.
//!
//! It owns a [`Cursor`] (the acknowledged position) and a connection that is opened lazily and
//! negotiated on every (re)connect. When the connection drops, the next poll reconnects and
//! resumes from the acknowledged position, so events are neither lost nor repeated; if the service
//! cannot replay (restart, eviction) the batch says `gap` and the caller resnapshots. A
//! reconnect to a service whose version negotiation fails is refused and never polls.

use std::{
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use seyal_protocol::{Cursor, Event, Hello};

use crate::{Calls, Client, ClientError};

/// What one poll delivered.
#[derive(Debug, Default)]
pub struct Batch {
    pub events: Vec<Event>,
    /// State the caller holds may be stale: resnapshot (`layout.get`, `session.list`) first.
    pub gap: bool,
    /// This poll had to open a new connection.
    pub reconnected: bool,
}

pub struct EventSubscription {
    socket: PathBuf,
    hello: Hello,
    cursor: Cursor,
    conn: Option<Client>,
    /// How much longer than the poll's own wait a reply may take before the link is called dead.
    margin: Duration,
    /// Retry delay after failures: doubles from `min` to `max`, so `loop { sub.poll(t) }` against
    /// a down service waits instead of spinning.
    backoff: (Duration, Duration),
    failures: u32,
    not_before: Option<Instant>,
}

impl EventSubscription {
    /// A subscription to the service at `socket` for a client speaking majors `min..=max`.
    pub fn new(socket: &Path, min: u32, max: u32) -> EventSubscription {
        Self::resume(socket, min, max, Cursor::default())
    }

    /// Continues from a saved cursor (the cursor serializes).
    pub fn resume(socket: &Path, min: u32, max: u32, cursor: Cursor) -> EventSubscription {
        EventSubscription {
            socket: socket.to_path_buf(),
            hello: Hello::new(min, max),
            cursor,
            conn: None,
            margin: Duration::from_secs(10),
            backoff: (Duration::from_millis(100), Duration::from_secs(5)),
            failures: 0,
            not_before: None,
        }
    }

    /// Sets the reply margin and the retry backoff (`min`, `max`).
    pub fn with_timing(mut self, margin: Duration, min: Duration, max: Duration) -> Self {
        // A zero timeout is an error for the socket, so keep at least a millisecond.
        self.margin = margin.max(Duration::from_millis(1));
        self.backoff = (min, max.max(min));
        self
    }

    fn failed(&mut self) {
        self.conn = None;
        let (min, max) = self.backoff;
        let delay = min.saturating_mul(1u32 << self.failures.min(16)).min(max);
        self.failures = self.failures.saturating_add(1);
        self.not_before = Some(Instant::now() + delay);
    }

    /// The acknowledged position.
    pub fn cursor(&self) -> &Cursor {
        &self.cursor
    }

    /// Drops the connection (the next poll reconnects and resumes).
    pub fn disconnect(&mut self) {
        self.conn = None;
    }

    /// Waits up to `timeout_ms` for events after the acknowledged position. After a failure it
    /// may first wait out the current retry backoff before reconnecting. A link failure drops
    /// the connection and returns the error; the cursor is unchanged, so calling again resumes.
    pub fn poll(&mut self, timeout_ms: u64) -> Result<Batch, ClientError> {
        let reconnected = self.conn.is_none();
        if reconnected {
            // After a failure, wait out the backoff before trying again.
            if let Some(t) = self.not_before.take() {
                std::thread::sleep(t.saturating_duration_since(Instant::now()));
            }
            let opened = Client::connect(&self.socket).and_then(|mut c| {
                // A service that does not agree on a version is never polled.
                c.set_reply_timeout(Some(self.margin))?;
                c.hello(&self.hello)?;
                Ok(c)
            });
            match opened {
                Ok(c) => self.conn = Some(c),
                Err(e) => {
                    self.failed();
                    return Err(e);
                }
            }
        }
        let Some(conn) = self.conn.as_mut() else {
            return Err(ClientError::Link("no connection".into()));
        };
        // A silent service cannot block the caller past its own wait plus the margin.
        conn.set_reply_timeout(Some(Duration::from_millis(timeout_ms) + self.margin))?;
        let polled = conn.events_poll(&self.cursor, timeout_ms, None);
        let poll = match polled {
            Ok(p) => p,
            Err(e) => {
                if e.is_link() {
                    self.failed();
                }
                return Err(e);
            }
        };
        let applied = self.cursor.apply_poll(&poll)?;
        self.failures = 0;
        Ok(Batch {
            events: applied.fresh,
            gap: applied.gap,
            reconnected,
        })
    }
}
