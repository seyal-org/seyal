//! Persistence domain: layout file, recovery, history, handoff, connection records and the live handoff.

pub mod conn;
pub mod handoff;
pub(crate) mod lifecycle;
pub mod live;
pub mod persist;
pub mod restore;
#[cfg(test)]
mod writer_tests;
