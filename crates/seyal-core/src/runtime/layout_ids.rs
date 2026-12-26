//! Pane, tab and workspace ids are reserved in blocks under a durable mark (F11, #525), as
//! session ids are: the mark is on disk before any id under it is handed out, so a crash or a
//! failed save never lets a restart issue an id twice (a token limited to p5 must not reach a
//! later, different p5). When the mark cannot be written, the action needing a new id is refused.

use std::sync::{Arc, Mutex};

use super::{LAYOUT_ID_MARK, Runtime};
use crate::layout::LayoutError;
use crate::sync::LockExt;

/// Layout ids reserved by one write of the mark (a synced write once per block; a full disk
/// stops creation only when the block is used up).
pub(super) const LAYOUT_ID_BLOCK: u64 = 64;

/// Serialises writes of the layout id mark (a reservation and a layout save may both write it,
/// and the file must never go down). Taken under the model lock, so it takes no ranked lock.
#[derive(Default)]
pub(crate) struct MarkWriter {
    /// Set while the state directory belongs to a successor: its mark is not ours to write.
    handed_off: bool,
    /// Test seam: faults for the mark write (none in production).
    inject: Option<Arc<dyn crate::private::Inject + Send + Sync>>,
}

/// Why the mark was not written.
pub(super) enum MarkError {
    HandedOff,
    Io(std::io::Error),
}

impl Runtime {
    /// Writes the layout id mark durably, if `to` is above the one on disk.
    pub(super) fn write_layout_mark(&self, to: u64) -> Result<(), MarkError> {
        let Some(d) = &self.st.dir else { return Ok(()) };
        // A mark that could not be read is the user's to repair and is never replaced: it would
        // lift the block at the next start, and ids under the lost value could be issued again.
        // Nothing needs covering meanwhile: no id is issued while it stands (`reserve_layout_ids`),
        // and the ids a save holds came from the layout file itself.
        if self.layout_ids_blocked.is_some() {
            return Ok(());
        }
        let w = self.mark_w.locked();
        if w.handed_off {
            return Err(MarkError::HandedOff);
        }
        if to <= self.layout_mark.load(std::sync::atomic::Ordering::SeqCst) {
            return Ok(());
        }
        let healthy = crate::private::Healthy;
        let inject: &dyn crate::private::Inject = match &w.inject {
            Some(i) => i.as_ref(),
            None => &healthy,
        };
        crate::private::write_injected(
            &d.join(LAYOUT_ID_MARK),
            to.to_string().as_bytes(),
            true,
            inject,
        )
        .map_err(MarkError::Io)?;
        self.layout_mark
            .store(to, std::sync::atomic::Ordering::SeqCst);
        Ok(())
    }

    /// The model's hook for more ids: records a mark a block above `need` (the highest id number
    /// the action needs). Refused while the mark on disk is unreadable, after a handoff, or when
    /// the write fails (a sync or directory sync failure counts: the ids stay unissued).
    fn reserve_layout_ids(&self, need: u64) -> Result<u64, LayoutError> {
        let refused = |why: String| LayoutError::Unavailable(why);
        if let Some(why) = &self.layout_ids_blocked {
            return Err(refused(format!(
                "{why}; repair it in the state directory with a number at least as high as any pane, tab or workspace id you have seen, then restart (removing it can let recently issued ids be issued again)"
            )));
        }
        let to = need.checked_add(LAYOUT_ID_BLOCK - 1).ok_or_else(|| {
            refused("the id space is used up; start with a fresh state directory".into())
        })?;
        self.write_layout_mark(to).map_err(|e| {
            refused(match e {
                MarkError::HandedOff => {
                    "this daemon has handed its state to a successor; retry against the new one"
                        .into()
                }
                MarkError::Io(e) => {
                    format!("cannot record the layout id: {e} (free disk space if it is full)")
                }
            })
        })?;
        Ok(to)
    }

    /// From here the model issues layout ids only under a durable mark (with a state directory).
    pub(super) fn limit_layout_ids(self: &Arc<Self>) {
        if self.st.dir.is_none() {
            return;
        }
        let weak = Arc::downgrade(self);
        self.model.locked().limit_ids(Arc::new(move |need| {
            weak.upgrade()
                .ok_or_else(|| LayoutError::Unavailable("the service is stopping".into()))?
                .reserve_layout_ids(need)
        }));
    }

    /// The successor owns the mark from here (`false` again when the handoff did not happen).
    pub(super) fn set_layout_mark_handed_off(&self, handed_off: bool) {
        self.mark_w.locked().handed_off = handed_off;
    }

    pub(super) fn layout_mark_handed_off(&self) -> bool {
        self.mark_w.locked().handed_off
    }

    /// Test seam: faults for the next layout id mark writes.
    #[cfg(test)]
    pub(crate) fn set_layout_mark_inject(
        &self,
        inject: Option<Arc<dyn crate::private::Inject + Send + Sync>>,
    ) {
        self.mark_w.locked().inject = inject;
    }
}

/// The writer's lock, as a runtime field.
pub(super) fn mark_writer() -> Mutex<MarkWriter> {
    Mutex::new(MarkWriter::default())
}
