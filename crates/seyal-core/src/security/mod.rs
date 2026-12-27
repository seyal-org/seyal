//! Security domain: secrets, isolation and resource probes, git trust, link privacy, redaction and tokens.

mod diagnostics;
pub mod gittrust;
pub(crate) mod grant_reach;
pub(crate) mod held;
pub(crate) mod privacy;
pub mod secure;
pub mod token;
mod token_aside;
