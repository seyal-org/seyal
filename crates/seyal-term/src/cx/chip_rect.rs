//! Where a pane header's host chip is, worked out from the same words the header is drawn with.

use super::{App, Overlay, UiRect, contains};
use crate::app::{chrome, display_cwd, panels, tabstrip};

impl App {
    /// The title and folder `pane`'s header shows: its own title or its folder's name, and the
    /// folder's path when that says more than the title.
    pub(in crate::app) fn header_words(
        &self,
        pane: &str,
        screen_cwd: Option<&str>,
    ) -> (String, Option<String>) {
        let model = self.last_layout["model"]["panes"]
            .as_array()
            .and_then(|panes| panes.iter().find(|p| p["id"] == pane));
        let cwd = self
            .panels
            .pane_metadata(pane)
            .and_then(|row| row.cwd.as_deref())
            .or(screen_cwd)
            .or_else(|| model.and_then(|pane| pane["cwd"].as_str()));
        let directory = cwd
            .filter(|_| self.appearance.show_cwd)
            .map(tabstrip::cwd_name);
        // A typed name wins; else the short task title of the agent running here; else the folder.
        let task = self
            .panels
            .pane_metadata(pane)
            .and_then(|row| row.agent_title.as_deref())
            .map(str::trim)
            .filter(|title| !title.is_empty());
        // What the agent works on beats the name Core gave the pane at launch; a name somebody
        // typed (Core says so by sending no task flag) beats both.
        let works_on = self
            .panels
            .pane_metadata(pane)
            .filter(|row| row.agent_title_task)
            .and(task);
        let title = works_on
            .or_else(|| model.and_then(|pane| pane["title_override"].as_str()))
            .or(task)
            .or(directory.as_deref())
            .unwrap_or("Terminal")
            .to_owned();
        let cwd = cwd.map(display_cwd).filter(|path| *path != title);
        (title, cwd)
    }

    /// The whole title of the pane under the pointer when its header cuts it: shown on hover.
    pub(in crate::app) fn cut_title_tooltip(&self) -> Option<(UiRect, String)> {
        if self.overlay != Overlay::None || self.cx_open() {
            return None;
        }
        let (view, _, point) = self.pane_at(self.logical_pointer())?;
        // Only the header can show it: look at the rest of the pane no further.
        let header = self.geometry().view(view).header;
        if !contains(header, point) {
            return None;
        }
        let (screen, _) = self.rt.screen(&view.session)?;
        let metadata = self.panels.pane_metadata(&view.pane);
        let (title, cwd) = self.header_words(&view.pane, screen.cwd.as_deref());
        let location = self.header_location(metadata);
        let status = metadata.and_then(panels::PaneRow::header_status);
        let rect = chrome::cut_title_rect(
            self,
            view,
            header,
            &chrome::HeaderText {
                title: &title,
                cwd: cwd.as_deref(),
                process: metadata.and_then(|row| row.process.as_deref()),
                tile: metadata.and_then(|row| row.tile.as_deref()),
                status: status.as_ref().map(|(status, _)| *status),
                status_words: status.as_ref().map(|(_, words)| words.as_str()),
                location: location.as_ref(),
                likely_remote: metadata.is_some_and(|row| {
                    row.identity.likely_remote() && row.identity.typed.is_none()
                }),
            },
        )?;
        contains(rect, point).then_some((rect, title))
    }

    /// The host chip of `pane`'s header, in the pane's coordinates. `None` when the pane is not
    /// shown or its header has no chip.
    #[allow(dead_code, reason = "a press on the chip is tested against it")]
    pub(in crate::app) fn pane_location_rect(&self, pane: &str) -> Option<UiRect> {
        let view = self.views.iter().find(|view| view.pane == pane)?;
        let (screen, _) = self.rt.screen(&view.session)?;
        let metadata = self.panels.pane_metadata(pane);
        let (title, cwd) = self.header_words(pane, screen.cwd.as_deref());
        let location = self.header_location(metadata);
        let status = metadata.and_then(panels::PaneRow::header_status);
        chrome::location_rect(
            self,
            view,
            self.geometry().view(view).header,
            &chrome::HeaderText {
                title: &title,
                cwd: cwd.as_deref(),
                process: metadata.and_then(|row| row.process.as_deref()),
                tile: metadata.and_then(|row| row.tile.as_deref()),
                status: status.as_ref().map(|(status, _)| *status),
                status_words: status.as_ref().map(|(_, words)| words.as_str()),
                location: location.as_ref(),
                likely_remote: metadata.is_some_and(|row| {
                    row.identity.likely_remote() && row.identity.typed.is_none()
                }),
            },
        )
    }
}
