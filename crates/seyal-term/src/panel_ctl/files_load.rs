//! Listing a folder in the Files panel, and which folders that may authorize.

use super::super::panels::parse_entries;
use super::super::{App, UserEvent};
use serde_json::{Value, json};

impl App {
    pub(super) fn load_files(&mut self, dir: String) {
        self.load_files_with_root(dir, None);
    }

    pub(super) fn load_files_with_root(&mut self, dir: String, allowed: Option<String>) {
        // The focused pane's own folder widens the allowlist only when Core places it on this
        // machine and the process table vouches for it (SEC: an OSC 7 path a remote host claims
        // must never silently extend `files.roots`). `allowed` is the folder the person already
        // confirmed through "allow this folder", so it is always carried.
        let roots = self
            .panels
            .focused_row()
            .filter(|row| row.cwd_trusted_as_root())
            .into_iter()
            .flat_map(|row| [row.cwd.as_ref(), row.repo.as_ref()])
            .flatten()
            .chain(allowed.as_ref())
            .map(|path| json!(path))
            .collect();
        let files = &mut self.panels.files;
        files.dir = dir.clone();
        files.selected = 0;
        files.first = 0;
        files.entries.clear();
        files.error = None;
        files.denied = false;
        self.force_dirty = true;
        self.panels.files_requested = Some((dir, roots));
        self.start_files_load();
    }

    fn start_files_load(&mut self) {
        if self.panels.files_loading {
            return;
        }
        let Some((dir, to_add)) = self.panels.files_requested.take() else {
            return;
        };
        let request =
            move |call: &mut dyn FnMut(&str, Value) -> super::super::backend::CallResult| {
                // Preserve the focused pane's default access before listing the requested directory.
                if !to_add.is_empty() {
                    let mut roots = call("files.roots", json!({}))?["roots"]
                        .as_array()
                        .cloned()
                        .unwrap_or_default();
                    let count = roots.len();
                    for path in to_add {
                        if !roots.contains(&path) {
                            roots.push(path);
                        }
                    }
                    if roots.len() != count {
                        call("files.roots", json!({"set":roots}))?;
                    }
                }
                call("files.list", json!({"path":dir}))
            };
        self.panels.files_loading = true;
        let requested_dir = self.panels.files.dir.clone();
        if let Some(proxy) = self.proxy.clone() {
            let rt = self.rt.clone();
            std::thread::spawn(move || {
                let result = request(&mut |method, params| rt.call_background(method, params));
                let _ = proxy.send_event(UserEvent::FilesReady(requested_dir, result));
            });
        } else {
            let result = request(&mut |method, params| self.rt.call(method, params));
            self.finish_files(requested_dir, result);
        }
    }

    pub(in crate::app) fn finish_files(
        &mut self,
        dir: String,
        result: super::super::backend::CallResult,
    ) {
        self.panels.files_loading = false;
        if self.panels.files_requested.is_some() {
            self.start_files_load();
            return;
        }
        let files = &mut self.panels.files;
        if files.dir != dir {
            return;
        }
        match result {
            Ok(value) => files.entries = parse_entries(&value),
            Err(e) if e.code == "denied" => files.denied = true,
            Err(e) => files.error = Some(super::panels::plain(&e.message, 120)),
        }
        self.force_dirty = true;
    }
}
