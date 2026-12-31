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
    time::{Duration, Instant},
};

use serde_json::{Value, json};

/// Largest message accepted from the browser (full-page screenshots are the big ones). Past it
/// the connection ends and the owner kills the browser; the parse of a message this large runs in
/// the daemon, so the cap is no larger than the biggest screenshot needs.
pub const MAX_MESSAGE: usize = 32 << 20;

/// Deepest JSON nesting we accept from a browser message. A real reply nests only a few levels; a
/// page can make a `Runtime.evaluate` result nest far deeper. Kept below serde_json's own default
/// recursion limit of 128, so a merely-deep message is caught here as a bounded-depth error on the
/// one call it answers, rather than tripping the parser and being read as a malformed frame — which
/// would close the whole connection (BRW). 127 is one below serde's limit of 128: a reply nested
/// 1..=127 deep still parses; a depth of exactly 128 is conservatively rejected here too, which
/// guarantees nothing that reaches serde can trip its recursion limit.
pub const MAX_DEPTH: usize = 127;

/// Called on the reader thread for each event: `(method, session id, params)`. It must not wait
/// for a response (the reader is what delivers it); `Cdp::send` is fine.
pub type EventHandler = Box<dyn Fn(&str, Option<&str>, &Value) + Send>;

/// How often a waiting call asks whether it is still worth waiting.
const ABORT_CHECK: Duration = Duration::from_millis(50);

/// Why a protocol call failed.
#[derive(Debug, Clone)]
pub enum CdpError {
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
    pub fn code(&self) -> &'static str {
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

pub struct Cdp {
    writer: Mutex<File>,
    pending: Mutex<HashMap<u64, mpsc::SyncSender<Reply>>>,
    next: AtomicU64,
    closed: AtomicBool,
}

impl Cdp {
    /// Starts the reader on `read` and returns the connection that writes to `write`.
    pub fn start(read: File, write: File, on_event: EventHandler) -> std::io::Result<Arc<Cdp>> {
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

    pub fn is_closed(&self) -> bool {
        self.closed.load(Ordering::SeqCst)
    }

    pub(crate) fn close(&self, reason: &str) {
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
    pub fn send(&self, session: Option<&str>, method: &str, params: Value) {
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        let _ = self.write(id, session, method, params);
    }

    /// Sends and waits up to `timeout` for the result.
    pub fn call(
        &self,
        session: Option<&str>,
        method: &str,
        params: Value,
        timeout: Duration,
    ) -> Result<Value, CdpError> {
        self.call_unless(session, method, params, timeout, None)
    }

    /// [`Cdp::call`] that also gives up as soon as `abort` says why waiting is pointless.
    pub(crate) fn call_unless(
        &self,
        session: Option<&str>,
        method: &str,
        params: Value,
        timeout: Duration,
        abort: Option<&dyn Fn() -> Option<CdpError>>,
    ) -> Result<Value, CdpError> {
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = mpsc::sync_channel(1);
        self.pending.locked().insert(id, tx);
        if let Err(e) = self.write(id, session, method, params) {
            self.pending.locked().remove(&id);
            return Err(e);
        }
        let end = Instant::now() + timeout;
        loop {
            let left = end.saturating_duration_since(Instant::now());
            // With nothing to watch, one wait is enough.
            let slice = abort.map_or(left, |_| left.min(ABORT_CHECK));
            match rx.recv_timeout(slice) {
                Ok(reply) => return reply,
                Err(mpsc::RecvTimeoutError::Timeout) if slice < left => {
                    if let Some(why) = abort.and_then(|abort| abort()) {
                        self.pending.locked().remove(&id);
                        return Err(why);
                    }
                }
                Err(_) => {
                    self.pending.locked().remove(&id);
                    return Err(CdpError::Timeout {
                        method: method.to_string(),
                        ms: timeout.as_millis(),
                    });
                }
            }
        }
    }
}

/// The largest `{`/`[` nesting depth of a JSON byte slice, counting brackets outside strings only.
/// Iterative, so measuring it cannot itself overflow the stack. Public so the protocol fuzz oracle
/// can decide, exactly as the reader does, whether a message is handled by depth or by the parser.
pub fn json_depth(bytes: &[u8]) -> usize {
    let (mut depth, mut max) = (0usize, 0usize);
    let (mut in_str, mut esc) = (false, false);
    for &b in bytes {
        if in_str {
            if esc {
                esc = false;
            } else if b == b'\\' {
                esc = true;
            } else if b == b'"' {
                in_str = false;
            }
            continue;
        }
        match b {
            b'"' => in_str = true,
            b'{' | b'[' => {
                depth += 1;
                max = max.max(depth);
            }
            b'}' | b']' => depth = depth.saturating_sub(1),
            _ => {}
        }
    }
    max
}

/// The top-level integer `id` of a CDP message, read without descending into any nested value, so
/// a deeply nested `result` cannot stop us replying to the call it answers. `None` when there is
/// no top-level `id` (for instance an event). Public so the protocol fuzz oracle can mirror the
/// reader's choice of which call a too-deep message answers.
pub fn top_level_id(bytes: &[u8]) -> Option<u64> {
    let n = bytes.len();
    let mut i = 0;
    while i < n && bytes[i] != b'{' {
        i += 1;
    }
    if i >= n {
        return None;
    }
    i += 1;
    let mut depth = 1usize; // inside the top-level object
    let mut expect_key = true; // at depth 1, the next string is a key
    let mut last_key_is_id = false;
    let (mut in_str, mut esc) = (false, false);
    let mut str_start = 0usize;
    while i < n {
        let b = bytes[i];
        if in_str {
            if esc {
                esc = false;
            } else if b == b'\\' {
                esc = true;
            } else if b == b'"' {
                in_str = false;
                if depth == 1 && expect_key {
                    last_key_is_id = &bytes[str_start..i] == b"id";
                }
            }
            i += 1;
            continue;
        }
        match b {
            b'"' => {
                in_str = true;
                str_start = i + 1;
            }
            b'{' | b'[' => depth += 1,
            b'}' | b']' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return None;
                }
            }
            b':' if depth == 1 => {
                if last_key_is_id {
                    i += 1;
                    while i < n && matches!(bytes[i], b' ' | b'\t' | b'\n' | b'\r') {
                        i += 1;
                    }
                    let start = i;
                    while i < n && bytes[i].is_ascii_digit() {
                        i += 1;
                    }
                    return std::str::from_utf8(bytes.get(start..i)?).ok()?.parse().ok();
                }
                expect_key = false;
            }
            b',' if depth == 1 => expect_key = true,
            _ => {}
        }
        i += 1;
    }
    None
}

/// Reads NUL-separated JSON messages until EOF, an error, an oversized or malformed message, or
/// `each` returns false. Returns why it stopped. A message whose nesting is beyond `MAX_DEPTH` is
/// not a framing error: the one call it answers is failed (via a synthetic protocol error) and the
/// connection stays open; one that carries no top-level id is dropped.
pub fn read_loop(mut read: impl Read, mut each: impl FnMut(Value) -> bool) -> String {
    let mut buf: Vec<u8> = Vec::new();
    let mut chunk = vec![0u8; 64 << 10];
    let mut scanned = 0;
    loop {
        while let Some(end) = buf[scanned..]
            .iter()
            .position(|b| *b == 0)
            .map(|i| i + scanned)
        {
            let msg = if json_depth(&buf[..end]) > MAX_DEPTH {
                match top_level_id(&buf[..end]) {
                    Some(id) => json!({"id": id, "error": {"message":
                        format!("result nested deeper than {MAX_DEPTH} levels")}}),
                    None => {
                        // Nothing to answer (e.g. a deeply nested event): drop it, keep the link.
                        buf.drain(..=end);
                        scanned = 0;
                        continue;
                    }
                }
            } else {
                match serde_json::from_slice::<Value>(&buf[..end]) {
                    Ok(v) => v,
                    Err(e) => return format!("malformed message: {e}"),
                }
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
    fn a_modestly_nested_result_is_delivered_normally() {
        // A reply within the depth cap parses and delivers, and the connection stays open.
        let deep = format!("{}{}", "[".repeat(50), "]".repeat(50));
        let input = format!("{{\"id\":1,\"result\":{deep}}}\0");
        let mut seen = vec![];
        let why = read_loop(input.as_bytes(), |v| {
            seen.push(v);
            true
        });
        assert_eq!(why, "browser exited", "the connection must stay open");
        assert_eq!(seen.len(), 1);
        assert_eq!(seen[0]["id"], 1);
        assert!(seen[0].get("error").is_none());
    }

    #[test]
    fn a_result_nested_past_the_cap_fails_only_its_own_call() {
        // BRW finding 6: a result nested past the cap (128-300 levels would otherwise trip the
        // parser and be read as a malformed frame, closing everything) fails the single call it
        // answers — a synthetic protocol error carrying its id — and the next message still lands.
        let deep = format!(
            "{}{}",
            "[".repeat(MAX_DEPTH + 180),
            "]".repeat(MAX_DEPTH + 180)
        );
        let input = format!("{{\"id\":7,\"result\":{deep}}}\0{{\"id\":8,\"result\":{{}}}}\0");
        let mut seen = vec![];
        let why = read_loop(input.as_bytes(), |v| {
            seen.push(v);
            true
        });
        assert_eq!(why, "browser exited");
        assert_eq!(seen.len(), 2, "both messages delivered; no teardown");
        assert_eq!(seen[0]["id"], 7);
        assert!(
            seen[0]["error"]["message"]
                .as_str()
                .unwrap_or_default()
                .contains("nested")
        );
        assert_eq!(seen[1]["id"], 8);
        assert!(seen[1].get("error").is_none());
    }

    #[test]
    fn top_level_id_is_found_whatever_the_key_order() {
        assert_eq!(top_level_id(br#"{"id":42,"result":{"a":[1,2]}}"#), Some(42));
        // Even when a nested value comes first and `id` is last.
        assert_eq!(
            top_level_id(br#"{"result":{"id":999,"x":[[[]]]},"id":5}"#),
            Some(5)
        );
        assert_eq!(top_level_id(br#"{"method":"X.y","params":{}}"#), None);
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
