//! Frames: a u32 big-endian length, then that many bytes of JSON. Transport-agnostic: the same
//! frames run over a Unix socket now and an authenticated network channel later (ADR-0002).

use std::io::{self, Read, Write};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{error::ErrorBody, events::Event};

use crate::limits::MAX_JSON_DEPTH;
pub use crate::limits::{MAX_FRAME, MAX_FRAME_BYTES};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Request {
    pub id: u64,
    pub method: String,
    #[serde(default)]
    pub params: Value,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Frame {
    Request(Request),
    Response(Response),
    Event(Event),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Response {
    pub id: u64,
    pub ok: bool,
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pub result: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<ErrorBody>,
}

impl Response {
    pub fn success(id: u64, result: Value) -> Response {
        Response {
            id,
            ok: true,
            result,
            error: None,
        }
    }

    pub fn failure(id: u64, error: ErrorBody) -> Response {
        Response {
            id,
            ok: false,
            result: Value::Null,
            error: Some(error),
        }
    }

    /// The outcome, or why this response is not a valid one: `ok` with an error body, or a failure
    /// without one, is rejected instead of guessed at.
    pub fn into_result(self) -> Result<Result<Value, ErrorBody>, FrameError> {
        match (self.ok, self.error) {
            (true, None) => Ok(Ok(self.result)),
            (false, Some(e)) => Ok(Err(e)),
            (true, Some(_)) => Err(FrameError::Malformed(
                "response is ok but carries an error".into(),
            )),
            (false, None) => Err(FrameError::Malformed(
                "response failed without an error body".into(),
            )),
        }
    }
}

/// Why a frame could not be read or written.
#[derive(Debug)]
pub enum FrameError {
    /// The length header exceeds [`MAX_FRAME_BYTES`] (nothing is allocated for it).
    TooLarge {
        len: usize,
        max: usize,
    },
    /// The stream ended inside a frame.
    Truncated,
    /// The receiver's byte or request budget is used up; the frame was not read.
    Busy,
    /// The body is not a valid request, response or event.
    Malformed(String),
    Io(io::Error),
}

impl std::fmt::Display for FrameError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            FrameError::TooLarge { len, max } => write!(f, "frame too large ({len} > {max} bytes)"),
            FrameError::Truncated => f.write_str("frame truncated"),
            FrameError::Busy => f.write_str("receiver is out of buffer budget"),
            FrameError::Malformed(m) => write!(f, "malformed frame: {m}"),
            FrameError::Io(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for FrameError {}

impl FrameError {
    /// The wire code a peer is told when it sends this (`None`: the link itself failed).
    pub fn code(&self) -> Option<crate::ErrorCode> {
        match self {
            FrameError::TooLarge { .. } => Some(crate::ErrorCode::TooLarge),
            FrameError::Busy => Some(crate::ErrorCode::Busy),
            FrameError::Truncated | FrameError::Malformed(_) => {
                Some(crate::ErrorCode::InvalidParams)
            }
            FrameError::Io(_) => None,
        }
    }
}

impl From<FrameError> for io::Error {
    fn from(e: FrameError) -> io::Error {
        match e {
            // Boxed, so a caller can still tell it apart ([`FrameError::is_too_large`]).
            FrameError::TooLarge { .. } => io::Error::new(io::ErrorKind::InvalidData, e),
            FrameError::Truncated => {
                io::Error::new(io::ErrorKind::UnexpectedEof, "frame truncated")
            }
            FrameError::Busy => io::Error::other(e.to_string()),
            FrameError::Malformed(_) => io::Error::new(io::ErrorKind::InvalidData, e.to_string()),
            FrameError::Io(e) => e,
        }
    }
}

impl FrameError {
    /// What a receiver answers when it cannot read a frame (id 0, then it closes): this error's
    /// code (`invalid_params` when the link itself failed) and `bad frame: ...`.
    pub fn refusal(&self) -> ErrorBody {
        let code = self
            .code()
            .map_or_else(|| "invalid_params".to_string(), |c| c.as_str().to_string());
        ErrorBody::new(code, format!("bad frame: {self}"))
    }

    /// True when `e` (from [`write_frame`]) is a refusal to send an oversized frame; nothing was
    /// written, so the stream is still usable.
    pub fn is_too_large(e: &io::Error) -> bool {
        e.get_ref()
            .and_then(|i| i.downcast_ref::<FrameError>())
            .is_some_and(|f| matches!(f, FrameError::TooLarge { .. }))
    }
}

pub fn write_frame(w: &mut impl Write, frame: &impl Serialize) -> io::Result<()> {
    write_frame_max(w, frame, MAX_FRAME_BYTES)
}

/// Serializes into memory but stops as soon as the body would pass `max`: an oversized value is
/// never fully serialized.
struct Capped {
    buf: Vec<u8>,
    max: usize,
    over: Option<usize>,
}

impl Write for Capped {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        let would = self.buf.len() + data.len();
        if would > self.max {
            self.over = Some(would);
            return Err(io::Error::other("frame over its limit"));
        }
        self.buf.extend_from_slice(data);
        Ok(data.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// The wire bytes (length header and body) of `frame`. Serialization stops as soon as the body
/// would pass `max` (or the contract ceiling), so an oversized value is never fully serialized.
pub fn encode_frame(frame: &impl Serialize, max: usize) -> io::Result<Vec<u8>> {
    let max = max.min(MAX_FRAME_BYTES);
    let mut out = Capped {
        buf: vec![0; 4],
        max: max + 4,
        over: None,
    };
    if let Err(e) = serde_json::to_writer(&mut out, frame) {
        return Err(match out.over {
            Some(len) => FrameError::TooLarge { len: len - 4, max }.into(),
            None => io::Error::other(e),
        });
    }
    let n = (out.buf.len() - 4) as u32;
    out.buf[..4].copy_from_slice(&n.to_be_bytes());
    Ok(out.buf)
}

/// [`write_frame`] with a lower body limit (a service may cap replies below the contract's).
/// Nothing is written, and nothing beyond `max` is allocated, when the body is over the limit.
pub fn write_frame_max(w: &mut impl Write, frame: &impl Serialize, max: usize) -> io::Result<()> {
    w.write_all(&encode_frame(frame, max)?)?;
    w.flush()
}

/// Reads one frame under the contract ceiling. `Ok(None)` is a clean end of stream before a
/// frame began.
pub fn read_frame_typed(r: &mut impl Read) -> Result<Option<Frame>, FrameError> {
    read_frame_max(r, MAX_FRAME_BYTES)
}

/// [`read_frame_typed`] under a lower body limit (a receiver that knows the frame's class). A
/// header over `max` is refused before any body is read, so the stream is then out of step and
/// must be closed.
pub fn read_frame_max(r: &mut impl Read, max: usize) -> Result<Option<Frame>, FrameError> {
    read_frame_gated(r, max, |_| Ok(()))
}

/// [`read_frame_max`] that asks `admit` (with the declared body length, already within `max`)
/// before reading the body: a receiver reserves buffer budget there, or refuses with
/// [`FrameError::Busy`]. Nothing is allocated for a refused frame.
pub fn read_frame_gated(
    r: &mut impl Read,
    max: usize,
    admit: impl FnOnce(usize) -> Result<(), FrameError>,
) -> Result<Option<Frame>, FrameError> {
    let max = max.min(MAX_FRAME_BYTES);
    let mut len = [0u8; 4];
    let mut have = 0;
    while have < len.len() {
        match r.read(&mut len[have..]) {
            // No bytes at all is a clean close; a partial header is a truncated frame.
            Ok(0) if have == 0 => return Ok(None),
            Ok(0) => return Err(FrameError::Truncated),
            Ok(k) => have += k,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(FrameError::Io(e)),
        }
    }
    let n = u32::from_be_bytes(len) as usize;
    if n > max {
        return Err(FrameError::TooLarge { len: n, max });
    }
    admit(n)?;
    // Grow with the bytes that really arrive: a header alone never reserves `n` bytes.
    let mut body = Vec::with_capacity(n.min(64 * 1024));
    let got = r
        .by_ref()
        .take(n as u64)
        .read_to_end(&mut body)
        .map_err(FrameError::Io)?;
    if got < n {
        return Err(FrameError::Truncated);
    }
    if crate::limits::json_too_deep(&body, MAX_JSON_DEPTH) {
        return Err(FrameError::Malformed(format!(
            "nesting deeper than {MAX_JSON_DEPTH}"
        )));
    }
    serde_json::from_slice(&body)
        .map(Some)
        .map_err(|e| FrameError::Malformed(e.to_string()))
}

/// The receiver's checks on a request's bytes, applied before the bytes exist: the size of the
/// frame body under [`CONTROL_FRAME_BYTES`](crate::limits::CONTROL_FRAME_BYTES) (only a capped
/// prefix is ever serialized, so the `len` of a refusal is where it crossed the limit, not the
/// whole size) and nesting within [`MAX_JSON_DEPTH`] (the byte scan the reader runs). The request
/// is measured with the id at `u32::MAX`, the widest a connection's ids take in practice: a
/// request this accepts fits the wire whatever id carries it. A peer that numbers from 1 may send
/// up to 9 bytes more and still be read.
pub fn check_request(method: &str, params: &Value) -> Result<(), FrameError> {
    #[derive(Serialize)]
    struct Borrowed<'a> {
        id: u64,
        method: &'a str,
        params: &'a Value,
    }
    let req = Borrowed {
        id: u64::from(u32::MAX),
        method,
        params,
    };
    let wire = encode_frame(&req, crate::limits::CONTROL_FRAME_BYTES).map_err(|e| {
        match e.into_inner().map(|i| i.downcast::<FrameError>()) {
            Some(Ok(f)) => *f,
            Some(Err(other)) => FrameError::Malformed(other.to_string()),
            None => FrameError::Malformed("request could not be serialized".into()),
        }
    })?;
    if crate::limits::json_too_deep(&wire[4..], MAX_JSON_DEPTH) {
        return Err(FrameError::Malformed(format!(
            "nesting deeper than {MAX_JSON_DEPTH}"
        )));
    }
    Ok(())
}

/// Why a request is not sent (see [`screen_request`]).
#[derive(Debug)]
pub enum Unsent {
    /// Over the control frame: the sender refuses it as a frame error ([`FrameError::TooLarge`]).
    TooLarge(FrameError),
    /// Answered as the service would answer it, with this error.
    Refused(ErrorBody),
}

/// Every check a request passes before it is sent, in one order, so each boundary refuses the
/// same request the same way: one user-input message over
/// [`INPUT_MESSAGE_BYTES`](crate::limits::INPUT_MESSAGE_BYTES) is `too_large` (with the
/// `bulk.transfer` hint), then [`check_request`]: a frame over the control limit is
/// [`Unsent::TooLarge`], nesting too deep is the reader's refusal ([`FrameError::refusal`]).
/// The socket client and the in-process adapter both call this.
pub fn screen_request(method: &str, params: &Value) -> Result<(), Unsent> {
    if let Some(n) = crate::limits::input_too_large(method, params) {
        return Err(Unsent::Refused(crate::limits::input_refusal(method, n)));
    }
    match check_request(method, params) {
        Ok(()) => Ok(()),
        Err(e @ FrameError::TooLarge { .. }) => Err(Unsent::TooLarge(e)),
        Err(e) => Err(Unsent::Refused(e.refusal())),
    }
}

/// [`read_frame_typed`] with `io::Error` for callers that only need the transport view.
pub fn read_frame(r: &mut impl Read) -> io::Result<Option<Frame>> {
    read_frame_typed(r).map_err(Into::into)
}
