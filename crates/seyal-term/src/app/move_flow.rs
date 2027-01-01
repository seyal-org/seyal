//! Moving a pane or a tab: the one place the window asks Core for a move (`layout.move`), the
//! picker that lists the destinations, and the notice that offers Undo. Drops, menus and the
//! picker all end in [`App::move_layout`].

use super::move_pick::{self, MovePick, Source};
use super::*;

/// A palette row that opens the picker for the tab the window shows.
pub(super) const TAB_ROW: &str = "Move Tab\u{2026}";
/// The local action of that row (never sent to Core).
pub(super) const TAB_ROW_ACTION: &str = "move.pick_tab";

impl App {
    /// The layout as the picker words it, read from what the window already holds.
    fn move_layout_view(&self) -> move_pick::Layout {
        let model = &self.last_layout["model"];
        let workspaces = model["workspaces"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|w| Some((w["id"].as_str()?.to_owned(), w["name"].as_str()?.to_owned())))
            .collect();
        let tabs = tab_jump::tabs(self, true)
            .into_iter()
            .map(|entry| {
                let mut leaves = Vec::new();
                if let Some(tab) = model["workspaces"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .flat_map(|w| w["tabs"].as_array().into_iter().flatten())
                    .find(|tab| tab["id"] == entry.id.as_str())
                {
                    tabstrip::collect(&tab["root"], &mut leaves);
                }
                move_pick::TabRef {
                    id: entry.id,
                    workspace_id: entry.workspace_id,
                    title: entry.title,
                    panes: leaves
                        .into_iter()
                        .map(|id| move_pick::PaneRef {
                            title: panels::plain(&self.move_pane_name(&id), 60),
                            id,
                        })
                        .collect(),
                }
            })
            .collect();
        move_pick::Layout { workspaces, tabs }
    }

    /// The name the sidebar shows for a pane, else the title the pane has.
    pub(super) fn move_pane_name(&self, id: &str) -> String {
        self.panels
            .rows
            .iter()
            .find(|row| row.pane == id && !row.title.is_empty())
            .map_or_else(|| self.pane_title(id), |row| row.title.clone())
    }

    /// Opens the picker for `source` in the palette's place.
    pub(super) fn open_move_picker(&mut self, source: Source) {
        match MovePick::new(&self.move_layout_view(), source) {
            Ok(mover) => {
                self.set_overlay(Overlay::Palette);
                self.enter_pick(pick::Pick::for_move(mover));
            }
            Err(reason) => self.confirm(reason),
        }
    }

    /// Cmd+I and Move Pane…: the focused pane. Without one, the tab.
    pub(super) fn open_move_picker_for_focus(&mut self) {
        let source = if self.focused.is_empty() {
            Source::Tab(self.tab.clone())
        } else {
            Source::Pane(self.focused.clone())
        };
        self.open_move_picker(source);
    }

    /// Enter on a destination of the picker.
    pub(super) fn choose_move(&mut self, mover: &MovePick, index: usize) {
        let Some(entry) = self
            .filtered
            .get(index)
            .and_then(|row| row["pick"].as_u64())
            .and_then(|at| mover.entries.get(at as usize))
        else {
            return;
        };
        if entry.reason.is_some() {
            return;
        }
        let (destination, done) = (entry.destination.clone(), entry.done.clone());
        self.pick = None;
        self.set_overlay(Overlay::None);
        self.move_layout(&mover.source, destination, &done);
    }

    /// The one way a pane or tab moves. The moved pane (or the tab) is shown and has the keys,
    /// and the notice offers Undo with its key. A refusal changes nothing.
    pub(super) fn move_layout(&mut self, source: &Source, destination: Value, done: &str) -> bool {
        let params = json!({"source":source.json(),"destination":destination,"focus":true});
        match self.rt.call("layout.move", params) {
            Ok(reply) if reply["tab"].is_string() => {
                if let Source::Pane(pane) = source {
                    self.focused = pane.clone();
                }
                self.refresh_layout();
                self.offer_move_undo(done);
                self.force_dirty = true;
                true
            }
            Ok(_) => {
                self.failed("Couldn\u{2019}t move it", "That place has no room for it.");
                false
            }
            Err(error) => {
                self.failed("Couldn\u{2019}t move it", error.message);
                false
            }
        }
    }

    fn offer_move_undo(&mut self, done: &str) {
        if self.toast_mode == notices::Mode::Off {
            return;
        }
        let Some(revision) = self
            .rt
            .call("edit.history", json!({}))
            .ok()
            .and_then(|h| h["revision"].as_u64())
        else {
            self.confirm(text_safe::clean(done));
            return;
        };
        let mut toast = pane_close::UndoToast::new(
            pane_close::Toast {
                title: text_safe::clean(done),
                body: "It keeps running while it moves.".into(),
                can_undo: true,
                pane: String::new(),
                secs: 10,
            },
            Instant::now(),
        );
        toast.edit = Some((revision, self.rt.restarts()));
        self.undo_toast = Some(toast);
    }
}
