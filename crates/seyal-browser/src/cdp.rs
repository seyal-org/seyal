//! The browser protocol over a pipe pair: NUL-separated JSON messages, the browser reading the
//! first descriptor and writing the second. One reader thread matches responses to waiting calls by
//! id and hands every other message (an event) to a handler. Bounded: a message larger than
//! `MAX_MESSAGE` or malformed input closes the connection; every call has a deadline.

use crate::util::LockExt;
use std::{
    collections::HashMap,
    fs::File,
    io::{Read, Write},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc,
    },
    time::Duration,
};

use serde_json::{Value, json};

/// Largest message accepted from the browser (full-page screenshots are the big ones). Past it
/// the connection ends and the owner kills the browser; the parse of a message this large runs in
/// the daemon, so the cap is no larger than the biggest screenshot needs.
pub(crate) const MAX_MESSAGE: usize = 32 << 20;

/// Called on the reader thread for each event: `(method, session id, params)`. It must not wait
/// for a response (the reader is what delivers it); `Cdp::send` is fine.
pub(crate) type EventHandler = Box<dyn Fn(&str, Option<&str>, &Value) + Send>;

/// Why a protocol call failed.
#[derive(Debug, Clone)]
pub(crate) enum CdpError {
    /// The connection is gone (the browser exited or sent something unreadable).
    Closed(String),
    /// No reply within the deadline.
    Timeout { method: String, ms: u128 },
    /// The browser answered with an error, or with something other than what was asked for.
    Protocol(String),
    /// Script in the page threw.
    Script(String),
    /// The page did not finish loading in time.
    NotLoaded,
}

impl CdpError {
    /// The action error code an agent sees for this failure.
    pub(crate) fn code(&self) -> &'static str {
        match self {
            CdpError::Timeout { .. } | CdpError::NotLoaded => "timeout",
            CdpError::Script(_) => "script_error",
            CdpError::Closed(_) | CdpError::Protocol(_) => "browser_failed",
        }
    }
}

impl std::fmt::Display for CdpError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            CdpError::Closed(why) => write!(f, "browser connection closed: {why}"),
            CdpError::Timeout { method, ms } => write!(f, "{method} timed out after {ms} ms"),
            CdpError::Protocol(m) | CdpError::Script(m) => f.write_str(m),
            CdpError::NotLoaded => f.write_str("page did not finish loading"),
        }
    }
}

type Reply = Result<Value, CdpError>;

pub(crate) struct Cdp {
    writer: Mutex<File>,
    pending: Mutex<HashMap<u64, mpsc::SyncSender<Reply>>>,
    next: AtomicU64,
    closed: AtomicBool,
}

impl Cdp {
    /// Starts the reader on `read` and returns the connection that writes to `write`.
    pub(crate) fn start(
        read: File,
        write: File,
        on_event: EventHandler,
    ) -> std::io::Result<Arc<Cdp>> {
        let cdp = Arc::new(Cdp {
            writer: Mutex::new(write),
            pending: Mutex::new(HashMap::new()),
            next: AtomicU64::new(1),
            closed: AtomicBool::new(false),
        });
        let weak = Arc::downgrade(&cdp);
        std::thread::Builder::new()
            .name("seyal-browser-cdp".into())
            .spawn(move || {
                let reason = read_loop(read, |msg| {
                    let Some(cdp) = weak.upgrade() else {
                        return false;
                    };
                    cdp.dispatch(msg, &on_event);
                    true
                });
                if let Some(cdp) = weak.upgrade() {
                    cdp.close(&reason);
                }
            })?;
        Ok(cdp)
    }

    pub(crate) fn is_closed(&self) -> bool {
        self.closed.load(Ordering::SeqCst)
    }

    fn close(&self, reason: &str) {
        self.closed.store(true, Ordering::SeqCst);
        for (_, tx) in self.pending.locked().drain() {
            let _ = tx.try_send(Err(CdpError::Closed(reason.to_string())));
        }
    }

    fn dispatch(&self, msg: Value, on_event: &EventHandler) {
        if let Some(id) = msg.get("id").and_then(Value::as_u64) {
            if let Some(tx) = self.pending.locked().remove(&id) {
                let reply = match msg.get("error") {
                    Some(e) => Err(CdpError::Protocol(
                        e["message"]
                            .as_str()
                            .unwrap_or("protocol error")
                            .to_string(),
                    )),
                    None => Ok(msg.get("result").cloned().unwrap_or(Value::Null)),
                };
                let _ = tx.try_send(reply);
            }
            return;
        }
        if let Some(method) = msg.get("method").and_then(Value::as_str) {
            let params = msg.get("params").cloned().unwrap_or(Value::Null);
            on_event(
                method,
                msg.get("sessionId").and_then(Value::as_str),
                &params,
            );
        }
    }

    fn write(
        &self,
        id: u64,
        session: Option<&str>,
        method: &str,
        params: Value,
    ) -> Result<(), CdpError> {
        if self.is_closed() {
            return Err(CdpError::Closed("the browser exited".into()));
        }
        let mut msg = json!({"id": id, "method": method, "params": params});
        if let Some(s) = session {
            msg["sessionId"] = json!(s);
        }
        let mut bytes = serde_json::to_vec(&msg).map_err(|e| CdpError::Protocol(e.to_string()))?;
        bytes.push(0);
        self.writer
            .locked()
            .write_all(&bytes)
            .map_err(|e| CdpError::Closed(format!("write failed: {e}")))
    }

    /// Sends without waiting for the reply (safe from the event handler).
    pub(crate) fn send(&self, session: Option<&str>, method: &str, params: Value) {
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        let _ = self.write(id, session, method, params);
    }

    /// Sends and waits up to `timeout` for the result.
    pub(crate) fn call(
        &self,
        session: Option<&str>,
        method: &str,
        params: Value,
        timeout: Duration,
    ) -> Result<Value, CdpError> {
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = mpsc::sync_channel(1);
        self.pending.locked().insert(id, tx);
        if let Err(e) = self.write(id, session, method, params) {
            self.pending.locked().remove(&id);
            return Err(e);
        }
        match rx.recv_timeout(timeout) {
            Ok(reply) => reply,
            Err(_) => {
                self.pending.locked().remove(&id);
                Err(CdpError::Timeout {
                    method: method.to_string(),
                    ms: timeout.as_millis(),
                })
            }
        }
    }
}

/// Reads NUL-separated JSON messages until EOF, an error, an oversized or malformed message, or
/// `each` returns false. Returns why it stopped.
pub(crate) fn read_loop(mut read: impl Read, mut each: impl FnMut(Value) -> bool) -> String {
    let mut buf: Vec<u8> = Vec::new();
    let mut chunk = vec![0u8; 64 << 10];
    let mut scanned = 0;
    loop {
        while let Some(end) = buf[scanned..]
            .iter()
            .position(|b| *b == 0)
            .map(|i| i + scanned)
        {
            let msg = match serde_json::from_slice::<Value>(&buf[..end]) {
                Ok(v) => v,
                Err(e) => return format!("malformed message: {e}"),
            };
            buf.drain(..=end);
            scanned = 0;
            if !each(msg) {
                return "closed".into();
            }
        }
        scanned = buf.len();
        if buf.len() > MAX_MESSAGE {
            return format!("message larger than {MAX_MESSAGE} bytes");
        }
        match read.read(&mut chunk) {
            Ok(0) => return "browser exited".into(),
            Ok(n) => buf.extend_from_slice(&chunk[..n]),
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(e) => return format!("read failed: {e}"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_messages_across_reads_and_stops_on_garbage() {
        let input = b"{\"id\":1}\0{\"method\":\"A\"}\0not json\0{\"id\":2}\0".to_vec();
        let mut seen = vec![];
        let why = read_loop(&input[..], |v| {
            seen.push(v);
            true
        });
        assert_eq!(seen.len(), 2);
        assert!(why.starts_with("malformed"), "{why}");
    }

    #[test]
    fn reports_eof() {
        let why = read_loop(&b"{\"id\":1}\0{\"id\""[..], |_| true);
        assert_eq!(why, "browser exited");
    }

    #[test]
    fn a_message_over_the_cap_ends_the_connection() {
        // BRW-07: no newline-free flood may grow the buffer without bound.
        let flood = std::io::repeat(b'x');
        let why = read_loop(flood, |_| true);
        assert!(why.starts_with("message larger than"), "{why}");
    }

    #[test]
    fn a_connection_whose_reader_stopped_is_closed_and_fails_calls() {
        // BRW-02/07: the owner learns the browser is gone (so it can free the slot and kill it).
        use std::os::fd::OwnedFd;
        let (we_read, fake_writes) = std::io::pipe().unwrap();
        let (_to_fake, we_write) = std::io::pipe().unwrap();
        let cdp = Cdp::start(
            File::from(OwnedFd::from(we_read)),
            File::from(OwnedFd::from(we_write)),
            Box::new(|_, _, _| {}),
        )
        .unwrap();
        assert!(!cdp.is_closed());
        drop(fake_writes);
        let end = std::time::Instant::now() + Duration::from_secs(5);
        while !cdp.is_closed() && std::time::Instant::now() < end {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(cdp.is_closed());
        let r = cdp.call(None, "X.y", json!({}), Duration::from_secs(1));
        assert!(matches!(r, Err(CdpError::Closed(_))), "{r:?}");
    }
}
