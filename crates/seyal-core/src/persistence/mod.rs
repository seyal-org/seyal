//! Persistence domain: layout file, recovery, history, handoff, connection records and the live handoff.

pub(crate) mod auto_restore;
pub mod conn;
pub mod handoff;
pub(crate) mod lifecycle;
pub mod live;
#[cfg(test)]
mod more_handoff_tests;
pub mod persist;
pub mod restore;
#[cfg(test)]
mod writer_tests;
