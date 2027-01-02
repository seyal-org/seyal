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
                    process: self
                        .panels
                        .tab_tile(&entry.id)
                        .or_else(|| self.panels.tab_process(&entry.id))
                        .map(str::to_owned),
                    id: entry.id,
                    workspace_id: entry.workspace_id,
                    title: entry.title,
                    panes: leaves
                        .into_iter()
                        .map(|id| move_pick::PaneRef {
                            title: panels::plain(&self.move_pane_name(&id), 60),
                            base: panels::plain(&self.pane_base_name(&id), 60),
                            id,
                        })
                        .collect(),
                }
            })
            .collect();
        move_pick::Layout { workspaces, tabs }
    }

    /// The name the header and the close question show for a pane.
    fn pane_base_name(&self, id: &str) -> String {
        let pane = self.last_layout["model"]["panes"]
            .as_array()
            .and_then(|all| all.iter().find(|p| p["id"] == id));
        if let Some(title) = pane
            .and_then(|p| p["title_override"].as_str())
            .filter(|t| !t.is_empty())
        {
            return text_safe::clean(title);
        }
        if let Some((name, _, _)) = self.agent_status.get(id).filter(|(n, _, _)| !n.is_empty()) {
            return text_safe::clean(name);
        }
        // Otherwise the folder, spelled as the header and the sidebar spell it.
        let cwd = self
            .panels
            .pane_metadata(id)
            .and_then(|m| m.cwd.as_deref())
            .or_else(|| pane.and_then(|p| p["cwd"].as_str()));
        match cwd {
            Some(cwd) => text_safe::clean(&tabstrip::cwd_name(cwd)),
            None => "Terminal".into(),
        }
    }

    /// [`Self::pane_base_name`], with where the pane is when another pane of its tab has the
    /// same name ("Home, left").
    pub(super) fn move_pane_name(&self, id: &str) -> String {
        let name = self.pane_base_name(id);
        let mut siblings = Vec::new();
        for tab in self.last_layout["model"]["workspaces"]
            .as_array()
            .into_iter()
            .flatten()
            .flat_map(|w| w["tabs"].as_array().into_iter().flatten())
        {
            let mut leaves = Vec::new();
            tabstrip::collect(&tab["root"], &mut leaves);
            if leaves.iter().any(|l| l == id) {
                siblings = leaves;
            }
        }
        let same: Vec<&String> = siblings
            .iter()
            .filter(|s| self.pane_base_name(s) == name)
            .collect();
        if same.len() < 2 {
            return name;
        }
        let at = |pane: &str| {
            self.views
                .iter()
                .find(|v| v.pane == pane)
                .map(|v| [v.rect[0], v.rect[1]])
        };
        if same.len() == 2
            && let (Some(me), Some(other)) = (
                at(id),
                same.iter().find(|s| s.as_str() != id).and_then(|s| at(s)),
            )
        {
            let word = if (me[0] - other[0]).abs() >= (me[1] - other[1]).abs() {
                if me[0] < other[0] { "left" } else { "right" }
            } else if me[1] < other[1] {
                "top"
            } else {
                "bottom"
            };
            return format!("{name}, {word}");
        }
        let number = same.iter().position(|s| s.as_str() == id).unwrap_or(0) + 1;
        format!("{name}, {number} of {}", same.len())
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

    /// Left or Right in the picker: the highlight goes to the place beside the first other pane
    /// of its tab, on that side. Nothing moves until Enter.
    pub(super) fn move_beside_reference(&mut self, edge: &str) {
        let Some(mover) = self.pick.as_ref().and_then(|p| p.mover.clone()) else {
            return;
        };
        let wanted = move_pick::Shape::Beside(match edge {
            "left" => "left",
            _ => "right",
        });
        if let Some(row) = self.filtered.iter().position(|row| {
            row["pick"]
                .as_u64()
                .and_then(|at| mover.entries.get(at as usize))
                .is_some_and(|entry| entry.shape == wanted)
        }) {
            self.selected = row;
            self.pick_preview();
            self.force_dirty = true;
        }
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
                // Only the edit this move recorded is offered for Undo; a move that changed
                // nothing recorded none and says nothing.
                self.offer_move_undo(done, reply["edit_revision"].as_u64());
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

    fn offer_move_undo(&mut self, done: &str, revision: Option<u64>) {
        let Some(revision) = revision else {
            return;
        };
        if self.toast_mode == notices::Mode::Off {
            return;
        }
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::keyboard::KeyInput;
    use crate::app::ui_tests::app_with_real_tabs;
    use winit::keyboard::{Key as WinitKey, NamedKey};

    fn press(app: &mut App, named: NamedKey) {
        let key = WinitKey::Named(named);
        app.handle_key(&KeyInput {
            logical: key.clone(),
            bare: key,
            text: None,
            repeat: false,
        });
        app.settle_palette();
    }

    fn highlighted(app: &App) -> String {
        app.filtered[app.selected]["title"]
            .as_str()
            .unwrap_or_default()
            .to_owned()
    }

    #[test]
    fn c4_left_and_right_in_the_move_picker_move_the_highlight_and_enter_moves_the_pane() {
        let (mut app, _) = app_with_real_tabs(1);
        app.snapshot_mode = true;
        app.animations = false;
        app.viewport_size = (1220, 800);
        app.scale = 2.0;
        app.refresh_layout();
        let first = app.views.first().expect("one pane").pane.clone();
        app.call("pane.split", json!({"pane": first, "dir": "right"}));
        app.refresh_layout();
        assert_eq!(app.views.len(), 2);
        let before = app.call("layout.get", json!({}))["model"].clone();
        app.open_move_picker_for_focus();
        assert!(app.pick.as_ref().is_some_and(|p| p.mover.is_some()));
        press(&mut app, NamedKey::ArrowLeft);
        assert!(
            highlighted(&app).starts_with("Left of"),
            "{} in {:?}",
            highlighted(&app),
            app.filtered
                .iter()
                .map(|r| r["title"].clone())
                .collect::<Vec<_>>()
        );
        assert!(app.pick.is_some(), "the picker stays open");
        press(&mut app, NamedKey::ArrowRight);
        assert!(
            highlighted(&app).starts_with("Right of"),
            "{}",
            highlighted(&app)
        );
        assert_eq!(
            app.call("layout.get", json!({}))["model"],
            before,
            "nothing moved before Enter"
        );
        press(&mut app, NamedKey::Enter);
        assert!(app.pick.is_none(), "Enter chooses the highlighted place");
    }
}
