//! Terminal engine boundary: `api` is the contract, `vt` the only module naming the VT library.
/// The screen, cell and key types are part of the wire contract (`seyal_protocol::screen`).
pub use seyal_protocol::screen as api;
#[cfg(feature = "runtime")]
pub mod clickmove;
#[cfg(feature = "runtime")]
mod keymodes;
#[cfg(feature = "runtime")]
mod marks;
#[cfg(feature = "runtime")]
pub(crate) use marks::ShellPhase;
#[cfg(feature = "runtime")]
pub mod vt;
