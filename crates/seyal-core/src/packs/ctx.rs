//! What a pack's hook receives instead of the whole runtime. Today a thin wrapper with the
//! capabilities pack code already uses; the methods are the contract, so a later change can
//! narrow what is behind them (docs/design/crate-architecture.md 3.3) without touching a pack.
//!
//! `as_runtime` and `as_runtime_arc` are the escape hatches for code that still needs the raw
//! runtime. Each file that calls one is listed as debt in `tests/architecture.rs`; the list may
//! only shrink, and a new file under `packs/` may not call either.

use std::{path::Path, sync::Arc};

use super::PackState;
use crate::runtime::Runtime;

/// The runtime as seen by a pack hook that only observes (events, session end).
pub(crate) struct PackCtx<'a> {
    rt: &'a Runtime,
}

impl<'a> PackCtx<'a> {
    pub(crate) fn new(rt: &'a Runtime) -> Self {
        PackCtx { rt }
    }

    /// Whether pack `id` is on, off or unknown.
    pub(crate) fn pack_state(&self, id: &str) -> PackState {
        self.rt.pack_state(id)
    }

    /// The state directory, `None` when the runtime keeps nothing on disk.
    pub(crate) fn state_dir(&self) -> Option<&Path> {
        self.rt.st.dir.as_deref()
    }

    /// The live session `id`. Takes the `sessions` lock for the lookup.
    pub(crate) fn session(&self, id: &str) -> Option<Arc<crate::session::Session>> {
        self.rt.get(id).ok()
    }

    /// Escape hatch: the raw runtime. Counted debt (see the module docs).
    pub(crate) fn as_runtime(&self) -> &Runtime {
        self.rt
    }
}

/// The runtime as seen by a pack hook that runs work (boot, an action, a tick). Derefs to
/// [`PackCtx`].
pub(crate) struct PackRunCtx<'a> {
    base: PackCtx<'a>,
    arc: &'a Arc<Runtime>,
}

impl<'a> PackRunCtx<'a> {
    pub(crate) fn new(arc: &'a Arc<Runtime>) -> Self {
        PackRunCtx {
            base: PackCtx::new(arc),
            arc,
        }
    }

    /// Takes a lifecycle admission: `Err` once the runtime is shutting down.
    pub(crate) fn admit(
        &self,
    ) -> Result<crate::runtime::lifecycle::Admission, crate::proto::ErrorBody> {
        self.arc.life.admit()
    }

    /// Escape hatch: the shared runtime. Counted debt (see the module docs).
    pub(crate) fn as_runtime_arc(&self) -> &Arc<Runtime> {
        self.arc
    }
}

impl<'a> std::ops::Deref for PackRunCtx<'a> {
    type Target = PackCtx<'a>;
    fn deref(&self) -> &PackCtx<'a> {
        &self.base
    }
}
