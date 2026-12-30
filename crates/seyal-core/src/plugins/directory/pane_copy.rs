//! The private copy a `plugin.pane` program runs from, owned by the session that runs it.

use std::sync::atomic::AtomicBool;

use super::*;
use crate::platform::process::start_identity;

/// A `plugin.pane` program ready to run: its private copy, or `None` for an inline plugin that
/// runs its approved argv with no copy, and the argv to start.
pub(crate) type StagedPane = (Option<PaneCopy>, Vec<String>);

/// The file in a pane copy that names the program running from it.
pub(super) const COPY_CHILD: &str = "child";

/// The private copy a `plugin.pane` program runs from, removed when dropped. The session running
/// the program owns it, so it lasts exactly as long as that session: across a closed pane that
/// can be reopened and a move to another pane, and not at all when nothing was started. A live
/// handoff moves the ownership when it is committed (see `give_up`).
pub(crate) struct PaneCopy {
    pub(super) root: PathBuf,
    /// Another service owns it now: dropping this one leaves the files.
    given_up: AtomicBool,
}

impl PaneCopy {
    fn at(root: PathBuf) -> PaneCopy {
        PaneCopy {
            root,
            given_up: AtomicBool::new(false),
        }
    }

    /// Gives the copy to `session`, noting its program for a service that starts later.
    pub(crate) fn hand_to(self, session: &crate::session::Session) {
        if let Some(pid) = session.leader_pid().and_then(|p| u32::try_from(p).ok()) {
            let stamp = start_identity(pid).map_or(String::new(), |(a, b)| format!(" {a} {b}"));
            let _ = std::fs::write(self.root.join(COPY_CHILD), format!("{pid}{stamp}"));
        }
        session.hold(Box::new(self));
    }
}

impl crate::session::Held for PaneCopy {
    fn give_up(&self) {
        self.given_up.store(true, Ordering::SeqCst);
    }
}

impl Drop for PaneCopy {
    fn drop(&mut self) {
        if !self.given_up.load(Ordering::SeqCst) {
            let _ = std::fs::remove_dir_all(&self.root);
        }
    }
}

/// The process noted in the copy, if it is still that process (a reused id has another start).
fn running_child(root: &Path) -> Option<u32> {
    let bytes = crate::private::read_regular(&root.join(COPY_CHILD), 128)?;
    let text = std::str::from_utf8(&bytes).ok()?;
    let mut words = text.split_whitespace();
    let pid: u32 = words.next()?.parse().ok().filter(|p| *p > 1)?;
    if !crate::platform::sys::exists(i32::try_from(pid).ok()?) {
        return None;
    }
    let mut number = || words.next()?.parse::<u64>().ok();
    let noted = number().zip(number());
    match (noted, start_identity(pid)) {
        (Some(noted), Some(now)) if noted != now => None,
        _ => Some(pid),
    }
}

/// Whether a `pane-<service pid>-<n>` copy may still be in use: its service is running, or the
/// program it was made for is.
pub(super) fn copy_in_use(root: &Path, name: &str) -> bool {
    let service = name.split('-').nth(1).and_then(|p| p.parse::<i32>().ok());
    service.is_some_and(crate::platform::sys::exists) || running_child(root).is_some()
}

impl PluginHost {
    /// Called under `pane_files` by both operations that can recursively delete the run
    /// directory. A staged copy may not yet name its child, and an adopted copy may still
    /// name the old service, so use the same conservative rule as the restart sweep.
    pub(super) fn refuse_pane_copy_removal(
        &self,
        name: &str,
    ) -> Result<(), crate::proto::ErrorBody> {
        let run = match std::fs::read_dir(self.root().join(name).join("run")) {
            Ok(run) => run,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(e) => return Err(err("io", format!("cannot check plugin panes: {e}"))),
        };
        for (index, entry) in run.enumerate() {
            if index == PIN_FILES {
                return Err(err(
                    "io",
                    "cannot check plugin panes: directory scan limit reached",
                ));
            }
            let entry = entry.map_err(|e| err("io", format!("cannot check plugin panes: {e}")))?;
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if name.starts_with("pane-") && copy_in_use(&entry.path(), &name) {
                return Err(err(
                    "conflict",
                    "a plugin pane still holds this copy; end its session before deleting plugin state",
                ));
            }
        }
        Ok(())
    }

    /// Makes a verified private copy for a long-lived `plugin.pane` process and returns it with
    /// the argv remapped onto it. It lives under a `pane-*` name the stale sweep skips. Refuses (never runs the live bytes) when the plugin is not linked, its revision
    /// changed, or its files no longer match what was reviewed.
    pub(crate) fn stage_pane_copy(
        &self,
        name: &str,
        argv: &[String],
    ) -> Result<StagedPane, (&'static str, String)> {
        use std::os::unix::fs::DirBuilderExt;
        let _pane_files = self.pane_files.locked();
        let (dir, revision, content) = match self.links.locked().get(name) {
            Some(l) => (l.dir.clone(), l.revision.clone(), l.content.clone()),
            // An inline plugin has no directory to copy or pin: its pane argv is the reviewed,
            // approved program itself, so it runs directly with no private copy. A plugin that is
            // neither linked nor inline (e.g. a lost link) still never runs here.
            None if self.is_inline(name) => return Ok((None, argv.to_vec())),
            None => {
                let m = format!("plugin {name} is not linked; nothing was run");
                return Err(("integrity_failed", m));
            }
        };
        match read_manifest(&dir) {
            Ok((_, rev)) if rev == revision => {}
            _ => {
                let m = format!(
                    "plugin {name} changed since it was reviewed; unlink and link it again"
                );
                return Err(("revision_changed", m));
            }
        }
        static N: AtomicUsize = AtomicUsize::new(0);
        let run_dir = self.root().join(name).join("run");
        let root = run_dir.join(format!(
            "pane-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        let tree = root.join("tree");
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&run_dir)
            .and_then(|_| std::fs::DirBuilder::new().mode(0o700).create(&root))
            .map_err(|e| {
                (
                    "integrity_failed",
                    format!("plugin {name}: cannot copy: {e}"),
                )
            })?;
        let bad = |msg: String| {
            let _ = std::fs::remove_dir_all(&root);
            (
                "integrity_failed",
                format!("plugin {name}: {msg}; nothing was run"),
            )
        };
        match tree_digest(&dir, Some(&tree)) {
            Ok(d) if d == content => {}
            Ok(_) => return Err(bad("files differ from what was reviewed".into())),
            Err(e) => return Err(bad(e)),
        }
        let mapped = argv
            .iter()
            .map(|a| match Path::new(a).strip_prefix(&dir) {
                Ok(rest) => tree.join(rest).to_string_lossy().into_owned(),
                Err(_) => a.clone(),
            })
            .collect();
        Ok((Some(PaneCopy::at(root)), mapped))
    }

    /// The copy made for the program with process id `child`, for a session taken over from an
    /// earlier service.
    pub(crate) fn claim_pane_copy(&self, child: i32) -> Option<PaneCopy> {
        let _pane_files = self.pane_files.locked();
        std::fs::read_dir(self.root())
            .ok()?
            .flatten()
            .filter_map(|p| std::fs::read_dir(p.path().join("run")).ok())
            .flat_map(|run| run.flatten())
            .find(|c| {
                c.file_name().to_string_lossy().starts_with("pane-")
                    && running_child(&c.path()) == u32::try_from(child).ok()
            })
            .map(|c| PaneCopy::at(c.path()))
    }
}
