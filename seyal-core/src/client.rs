//! The client lives in the `seyal-client` crate; re-exported so the service keeps one path.

pub use seyal_client::{Calls, Client, ClientError, EventSubscription, Info};
