//! Seyal's agent browser engine: starts a Chromium-family browser and drives it over the
//! DevTools protocol on a pipe (no TCP port). An agent reads the page as compact accessibility
//! text with stable refs, acts on refs with real input events, and is told what happened
//! (console, page errors, failed requests, dialogs, navigations, messages from the page, an
//! element a person picked). Design: `docs/design/agent-browser.md`.
//!
//! The crate decides nothing about who may use a browser: the embedding runtime owns callers,
//! scopes and settings, and passes what it decided in [`Spec`].

/// The protocol reader, public only so the fuzz target (`crates/seyal-core/tests/fuzz_browser.rs`)
/// can drive the real reader; not part of the engine's interface.
#[doc(hidden)]
pub mod cdp;
pub mod discover;
mod feed;
mod keys;
pub mod launch;
mod page;
pub mod snapshot;
mod util;

pub use page::{Browser, Emit, Res, Spec};
