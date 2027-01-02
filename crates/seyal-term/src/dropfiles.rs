//! Files dragged onto the window: which pane they are over (highlighted while dragging) and
//! where they land. The path goes to the pane under the pointer, shell-quoted and never run; with
//! no pane under it, to the focused one.

use std::path::Path;
use std::time::{Duration, Instant};

use serde_json::json;

use super::{App, Overlay, dragpos};

/// How often the pointer is asked for while files hover (the OS sends no pointer events).
const POLL: Duration = Duration::from_millis(50);
/// A drag that never reports its end stops being followed after this long.
const STALE: Duration = Duration::from_secs(120);
/// Files of one drop arrive as separate events; they all go where the first went.
const BATCH: Duration = Duration::from_millis(500);

/// State of a file drag over the window.
#[derive(Default)]
pub(crate) struct DropState {
    /// When the drag entered and when the pointer was last read.
    hovering: Option<(Instant, Instant)>,
    /// The pane shown as the target.
    pub highlight: Option<String>,
    /// The session the last file went to, and when.
    last: Option<(String, Instant)>,
}

impl App {
    /// Reads the real pointer, which is the only source while files are dragged over.
    fn read_drag_pointer(&mut self) {
        if let Some(position) = self.window.as_deref().and_then(dragpos::pointer_in_window) {
            self.move_pointer(position);
        }
    }

    fn drop_pane_under_pointer(&self) -> Option<String> {
        self.pane_at(self.logical_pointer())
            .map(|(view, _, _)| view.pane.clone())
    }

    fn set_drop_highlight(&mut self, pane: Option<String>) {
        if self.drops.highlight != pane {
            self.drops.highlight = pane;
            self.force_dirty = true;
        }
    }

    /// Files entered the window or moved over it.
    pub(super) fn drop_hover(&mut self) {
        if self.overlay == Overlay::ChooseLayout || self.cx_drop(None) {
            return;
        }
        let now = Instant::now();
        let since = self.drops.hovering.map_or(now, |(since, _)| since);
        self.drops.hovering = Some((since, now));
        self.read_drag_pointer();
        let pane = self.drop_pane_under_pointer();
        self.set_drop_highlight(pane);
    }

    /// The drag left the window or was cancelled.
    pub(super) fn drop_hover_ended(&mut self) {
        self.drops.hovering = None;
        self.set_drop_highlight(None);
    }

    /// Follows the pointer while files hover; the time the window should wake next.
    pub(super) fn poll_drop_hover(&mut self) -> Option<Instant> {
        let (since, last) = self.drops.hovering?;
        if since.elapsed() > STALE {
            self.drop_hover_ended();
            return None;
        }
        if last.elapsed() >= POLL {
            self.drop_hover();
        }
        Some(Instant::now() + POLL)
    }

    /// The session a dropped file goes to.
    fn drop_session(&mut self) -> Option<String> {
        if let Some((session, at)) = &self.drops.last
            && at.elapsed() <= BATCH
        {
            return Some(session.clone());
        }
        self.read_drag_pointer();
        self.pane_at(self.logical_pointer())
            .map(|(view, _, _)| view.session.clone())
            .or_else(|| self.active_session().map(str::to_owned))
    }

    /// A file was dropped on the window.
    pub(super) fn dropped_file(&mut self, path: &Path) {
        self.prefix_cancel();
        if self.overlay == Overlay::ChooseLayout || self.cx_drop(Some(path)) {
            return;
        }
        self.drop_hover_ended();
        let Some(session) = self.drop_session() else {
            return;
        };
        self.drops.last = Some((session.clone(), Instant::now()));
        // A pane on a saved host asks before anything is sent; every other pane gets the path.
        if self.drop_upload(&session, path) {
            self.force_dirty = true;
            self.sync();
            return;
        }
        if let Some(path) = path.to_str() {
            self.terminal_input(
                "session.insert_path",
                json!({"session":session,"path":path}),
            );
        } else {
            self.failed(
                "Couldn\u{2019}t drop the file",
                "The path is not valid UTF-8",
            );
        }
        self.force_dirty = true;
        self.sync();
    }
}
