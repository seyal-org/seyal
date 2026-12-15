//! The wire contract now lives in the `seyal-protocol` crate; this module re-exports it so the
//! service keeps one import path. Clients depend on `seyal-protocol` directly, not on this module.

pub use seyal_protocol::{
    ErrorBody, Event, Frame, FrameError, MAX_FRAME, MAX_FRAME_BYTES, Request, Response, VERSION,
    read_frame, read_frame_typed, write_frame, write_frame_max,
};
