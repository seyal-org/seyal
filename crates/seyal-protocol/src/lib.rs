//! The Seyal wire contract, shared by the service (`seyal-core`) and every client.
//!
//! This crate holds what both sides must agree on and nothing else: frames and their limits,
//! the request/response/event shapes, stable error codes, version negotiation, and the event
//! sequence / resume rules. It has no transport (frames run over any `Read`/`Write`), no
//! authority (who may call what is the service's decision) and no engine: terminal screen types appear only as data (`screen`, `screen_sync`).
//!
//! Compatibility rules (see `docs/architecture.md`, "Wire contract"):
//! - The **major** version is negotiated with `core.hello`; the service selects it ([`version`]).
//! - A **minor** (additive) change only adds optional fields, methods, event kinds or features.
//!   Additive tolerance covers exactly: request/response/event envelopes, results, events, and the
//!   `core.hello` parameters (unknown fields are ignored). The params of every other request are
//!   strict: an unknown parameter is `invalid_params`. A peer that needs an added capability names
//!   it in `require` and fails cleanly when it is missing.

#![deny(clippy::unwrap_used, clippy::expect_used)]
#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used))]

pub mod error;
pub mod events;
pub mod frame;
pub mod limits;
pub mod release_policy;
pub mod screen;
pub mod screen_sync;
pub mod text;
pub mod version;

pub use error::{ErrorBody, ErrorCode};
pub use events::{Applied, Cursor, CursorError, Event, EventPoll, GapReason, Resync};
pub use frame::{
    Frame, FrameError, MAX_FRAME, MAX_FRAME_BYTES, Request, Response, Unsent, check_request,
    encode_frame, read_frame, read_frame_gated, read_frame_max, read_frame_typed, screen_request,
    write_frame, write_frame_max,
};
pub use version::{Hello, HelloReply, NegotiationError, Offer, VERSION};
