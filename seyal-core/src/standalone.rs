//! Standalone runtime mode (STATE-020): the runtime runs inside the calling process, with no
//! persistent daemon. It never binds the per-user socket, never starts a daemon and never touches
//! the daemon's state directory, so it cannot become a second default daemon. What is lost is
//! stated up front: nothing outlives the process, so there is no live detach and attach.

use std::{path::PathBuf, sync::Arc};

use crate::{runtime::Runtime, server};

pub use crate::runtime::scripting::STANDALONE_NOTICE as NOTICE;

pub struct Standalone {
    pub rt: Arc<Runtime>,
    /// A daemon already running for this user: this runtime is separate from it and leaves it alone.
    pub daemon: Option<PathBuf>,
}

impl Standalone {
    /// The notice to show the user, including the existing daemon when there is one.
    pub fn explain(&self) -> String {
        match &self.daemon {
            Some(p) => format!(
                "{NOTICE} A daemon is running at {}; this runtime is separate from it and does not use or change it.",
                p.display()
            ),
            None => NOTICE.to_string(),
        }
    }
}

/// An in-process runtime without persistence or a socket. Looking for a live daemon is read-only.
pub fn open() -> Standalone {
    let d = server::discover();
    let rt = Runtime::new();
    rt.set_standalone();
    Standalone {
        rt,
        daemon: d.live.then_some(d.socket),
    }
}
