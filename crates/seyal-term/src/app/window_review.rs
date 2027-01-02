//! The review as a window tab: one tab for each project (its checkout). It shows the changes of
//! that checkout with the comments and the send, as the wide review view always did; what it
//! holds when another tab comes to the front (the file, the place, the comment being written) is
//! kept with the tab and comes back with it. The comments are kept by Core and the text being
//! written by the window, so closing the tab loses none.

use super::window_tabs::WindowTabKind;
use super::{App, panels};

/// What a review had on screen when another tab came to the front.
#[derive(Debug, Default)]
pub(super) struct Saved {
    /// The place in the diff, the cursor and the comment the keys act on.
    view: Option<panels::review_view::ViewState>,
    /// The file, whether it was open, and where its diff was scrolled to.
    file: Option<(String, bool, usize)>,
    show_since: Option<bool>,
}

/// The name of a project: the last folder of its checkout.
pub(super) fn project_name(repo: &str) -> String {
    let name = repo.trim_end_matches('/').rsplit('/').next().unwrap_or("");
    if name.is_empty() {
        "Project".to_owned()
    } else {
        name.to_owned()
    }
}

/// What the list says under "Review": the project and its number of files.
fn detail(repo: &str, files: usize) -> String {
    let project = project_name(repo);
    match files {
        0 => format!("{project}, no changes"),
        1 => format!("{project}, 1 file"),
        n => format!("{project}, {n} files"),
    }
}

impl App {
    /// The checkout of the review in front, if one is.
    pub(super) fn review_front_repo(&self) -> Option<&str> {
        match self.window_tabs.front() {
            Some(WindowTabKind::Review(repo)) => Some(repo),
            _ => None,
        }
    }

    /// A review is the tab in front.
    pub(super) fn review_front(&self) -> bool {
        self.review_front_repo().is_some()
    }

    /// The checkout the review and the changes follow: the review in front, else the focused
    /// pane's.
    pub(super) fn review_subject(&self) -> Option<String> {
        self.review_front_repo()
            .map(str::to_owned)
            .or_else(|| self.panels.focused_row().and_then(|row| row.repo.clone()))
    }

    /// Opens the review of the focused pane's project, or goes to the one there is.
    pub(super) fn open_review_tab(&mut self) {
        let repo = self
            .panels
            .focused_row()
            .and_then(|row| row.repo.clone())
            .unwrap_or_default();
        self.show_window_tab(WindowTabKind::Review(repo));
    }

    /// A window tab left the front: a review keeps what it had on screen.
    pub(super) fn window_tab_left(&mut self, left: Option<String>) {
        let Some(id) = left else {
            return;
        };
        if self.window_tabs.front_id() == Some(id.as_str()) {
            return;
        }
        // The box being written keeps its text for its place; the sheet closes.
        self.release_review_keys();
        let Some(WindowTabKind::Review(repo)) = WindowTabKind::from_id(&id) else {
            return;
        };
        if self.panels.review.repo != repo {
            return;
        }
        let view = std::mem::take(&mut self.panels.review.view);
        let file = self.panels.selected_file().map(|f| {
            (
                f.path.clone(),
                self.panels.file_open,
                self.panels.diff_first,
            )
        });
        let show_since = self.panels.review.show_since;
        if let Some(tab) = self.window_tabs.get_mut(&id) {
            tab.saved = Some(Saved {
                view: Some(view),
                file,
                show_since: Some(show_since),
            });
        }
    }

    /// A review came to the front: the changes of its project are read, and what it had on
    /// screen comes back with them.
    pub(super) fn window_tab_entered(&mut self, new: bool, moved_in: bool) {
        if !new && moved_in && self.connections_front() {
            // Back from another tab: what it lists is read again, as reopening did.
            self.cx_returned();
        }
        let Some(repo) = self.review_front_repo().map(str::to_owned) else {
            return;
        };
        // The view shows the checkout: a retained run's or an agent's changes are closed first.
        self.close_agent_changes();
        self.panels.review.mode = panels::ReviewMode::Normal;
        if self.panels.review.repo == repo {
            self.review_apply_saved(&repo);
            let view = &mut self.panels.review.view;
            view.orphan = None;
            view.hover = None;
            view.armed = None;
        }
        if !repo.is_empty() {
            self.panels.changes_at = Some(std::time::Instant::now());
            self.request_changes(repo);
        }
        self.announce("Review view".to_owned());
    }

    /// Puts back the view of the front review when its checkout is the one in the review state.
    pub(super) fn review_apply_saved(&mut self, repo: &str) {
        let id = WindowTabKind::Review(repo.to_owned()).id();
        if self.review_front_repo() != Some(repo) || self.panels.review.repo != repo {
            return;
        }
        let Some(saved) = self.window_tabs.get_mut(&id).and_then(|t| t.saved.as_mut()) else {
            return;
        };
        if let Some(view) = saved.view.take() {
            self.panels.review.view = view;
        }
        if let Some(since) = saved.show_since.take() {
            self.panels.review.show_since = since && self.panels.since_known();
        }
    }

    /// The changes of the front review arrived: its file is shown again, and the number of
    /// files is what its list says.
    pub(super) fn review_tab_changes(&mut self, repo: &str) {
        if self.review_front_repo() != Some(repo) {
            return;
        }
        let id = WindowTabKind::Review(repo.to_owned()).id();
        let files = self.panels.changes.files.len();
        let spot = self
            .window_tabs
            .get_mut(&id)
            .and_then(|tab| tab.saved.as_mut())
            .and_then(|saved| saved.file.take());
        if let Some((path, open, first)) = spot
            && let Some(at) = self
                .panels
                .changes
                .files
                .iter()
                .position(|f| f.path == path)
        {
            self.panels.selected = at;
            self.panels.file_open = open;
            self.panels.diff_first = first;
        }
        self.review_tab_detail(repo, files);
    }

    /// Says under the tab's name how many files the project has changed.
    pub(super) fn review_tab_detail(&mut self, repo: &str, files: usize) {
        let id = WindowTabKind::Review(repo.to_owned()).id();
        let text = detail(repo, files);
        if let Some(tab) = self.window_tabs.get_mut(&id)
            && tab.detail != text
        {
            tab.detail = text;
            self.refresh_navigator();
            self.force_dirty = true;
        }
    }

    /// Text written for a review and not sent: the comment box, the boxes kept for their
    /// places and the note of the send sheet. Closing the tab keeps it; leaving the window does
    /// not.
    pub(super) fn review_text_at_risk(&self) -> bool {
        let review = &self.panels.review;
        // A comment opened for editing and left as it was has nothing typed in it.
        let typed = |c: &panels::review_composer::Composer| {
            let text = c.editor.text();
            match &c.place {
                panels::review_composer::Place::Edit { id, .. } => review
                    .comments
                    .iter()
                    .find(|comment| comment.id == *id)
                    .is_none_or(|comment| comment.text != text),
                panels::review_composer::Place::New { .. } => !text.is_empty(),
            }
        };
        review.composer.iter().chain(self.composer_drafts.iter()).any(typed)
            || review
                .sheet
                .as_ref()
                .is_some_and(|sheet| !sheet.message.text().is_empty())
            // A note kept after a send was cancelled or failed.
            || self.send_messages.iter().any(|(_, note)| !note.is_empty())
    }

    /// The review tab was closed: what was written stays with its place.
    pub(super) fn review_tab_closed(&mut self) {
        self.release_review_keys();
        self.panels.review.view = Default::default();
        self.refresh_panels();
    }

    /// The front review's text for a reader: used by the hover card.
    pub(super) fn review_tab_about(&self, id: &str) -> Option<String> {
        self.window_tabs
            .get(id)
            .map(|tab| tab.detail.clone())
            .filter(|text| !text.is_empty())
    }
}
