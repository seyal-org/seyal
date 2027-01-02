//! The actions menu of a highlighted row (⌘K, `palette.actions_key`): the key, asking Core what
//! the row can do, showing it in the palette's own pick list, and running the chosen item as
//! the typed action it is (`row_actions.rs` is the model). The key belongs to the palette and
//! its lists and the workspace navigator. It is never handled by this flow in a terminal pane.

use super::*;
use super::{form_build, move_pick, pick, row_actions};

/// Menu items whose result `edit.undo` reverses in Core, and whose notice offers Undo.
const UNDOABLE: &[&str] = &["layout.template.delete", "host.remove"];

/// Whether an `actions.search` reply lists `edit.undo`: the service keeps the edit history that
/// brings a deletion back. An older service does not, so nothing there may skip the question.
pub(super) fn undo_is_known(reply: &Value) -> bool {
    reply["results"]
        .as_array()
        .is_some_and(|rows| rows.iter().any(|row| row["id"] == "edit.undo"))
}

impl App {
    /// The palette's favorite and actions chords are the lists' too; reads the live settings.
    pub(super) fn read_list_keys(&mut self, read: impl Fn(&mut Self, &str) -> Option<String>) {
        if let Some(chord) = read(self, "palette.favorite_key").filter(|c| !c.is_empty()) {
            self.palette_favorite_key = chord;
        }
        if let Some(chord) = read(self, "palette.actions_key") {
            self.palette_actions_key =
                crate::app::row_actions::actions_key(&chord, cfg!(target_os = "macos"));
        }
    }

    /// Whether `key` is the chord that opens the highlighted row's actions.
    pub(super) fn is_actions_key(&self, key: &WinitKey) -> bool {
        keyboard::key_chord(key, self.modifiers).as_deref()
            == Some(self.palette_actions_key.as_str())
    }

    /// The sidebar uses the same menu as its mouse and accessibility actions.
    pub(super) fn open_sidebar_row_actions(&mut self, key: &WinitKey) -> bool {
        if self.overlay != Overlay::None
            || self.panels.focus != Some(panels::PanelFocus::Sidebar)
            || !self.is_actions_key(key)
        {
            return false;
        }
        if let Some(selected) = &self.panels.agent_keyboard {
            // An agent is highlighted: its menu, or nothing when it is gone, never a tab's.
            let activity = &self.panels.activity;
            if let Some(&at) = activity
                .tree
                .iter()
                .find(|&&i| selected.matches(&activity.agents[i]))
            {
                let name = activity.agents[at].name.clone();
                self.sidebar_menu_for_target(accessibility::NavigationTarget::Agent(format!(
                    "agent:{name}"
                )));
            }
            return true;
        }
        let Some(row) = self.panels.navigator.get(self.panels.sidebar_sel) else {
            return false;
        };
        self.sidebar_menu_for_target(row.target());
        true
    }

    /// The highlighted row as something with a menu: a thing in a pick list (a saved layout, an
    /// agent) or a tab in the palette's list. A command row has no menu here.
    pub(super) fn highlighted_subject(&self) -> Option<row_actions::Subject> {
        let row = self.filtered.get(self.selected)?;
        match &self.pick {
            Some(chosen) => chosen.subject(row),
            None => row_actions::subject_of_list_row(row),
        }
    }

    /// Opens the menu of the highlighted row: the list becomes its actions, under a token that
    /// names the row. Esc returns to the list with the row still highlighted.
    pub(super) fn open_row_actions(&mut self) {
        let Some(subject) = self.highlighted_subject() else {
            return;
        };
        let menu = if subject.kind == "closed" {
            let row = self
                .filtered
                .get(self.selected)
                .cloned()
                .unwrap_or_default();
            crate::app::panel_ctl::row_menu::closed_menu(subject, &row)
        } else {
            let asked = json!({"row": subject.kind, "context": self.palette_scope(), "limit": 20});
            let Ok(reply) = self.rt.call("actions.search", asked) else {
                return;
            };
            let mut menu = row_actions::Menu::from_reply(subject, &reply);
            self.add_window_items(&mut menu);
            crate::app::panel_ctl::row_menu::add_layout_items(&mut menu);
            menu
        };
        if menu.items.is_empty() {
            return;
        }
        let saved = pick::Saved {
            query: self.query.clone(),
            query_edit: self.query_edit.clone(),
            rows: self.filtered.clone(),
            selected: self.selected,
        };
        if let Some(chosen) = pick::Pick::for_menu(menu, saved, self.pick.clone()) {
            self.enter_pick(chosen);
        }
    }

    /// Asks the service once whether it lists `edit.undo` (an older one does not).
    pub(in crate::app) fn service_keeps_undo(&self) -> bool {
        self.rt
            .call(
                "actions.search",
                json!({"query": "edit.undo", "limit": 10, "brief": true}),
            )
            .is_ok_and(|reply| undo_is_known(&reply))
    }

    /// Runs item `option` of the open menu: its action with the row and the item's values
    /// filled in, asking only for what is still open. Destructive or confirmable actions ask first.
    pub(super) fn run_row_item(&mut self, menu: &row_actions::Menu, option: usize) {
        let Some(item) = menu.item(option) else {
            return;
        };
        if item.action.starts_with("window:") {
            let item = item.clone();
            self.run_named_window_item(&menu.subject, &item);
            return;
        }
        if let Some(own) = item.own {
            self.pick = None;
            self.set_overlay(Overlay::None);
            self.run_window_item(&menu.subject, own);
            return;
        }
        if menu.subject.kind == "host"
            && crate::app::cx::panel::runs_on_host(&item.action)
            && !crate::app::cx::panel::settle(self, &menu.subject.id)
        {
            return;
        }
        // Moving asks where to: the row's own tab or pane, never the current one.
        let moving = match (menu.subject.kind.as_str(), item.action.as_str()) {
            ("tab", "tab.move") => Some(move_pick::Source::Tab(menu.subject.id.clone())),
            ("pane", "pane.move") => Some(move_pick::Source::Pane(menu.subject.id.clone())),
            _ => None,
        };
        if let Some(source) = moving {
            self.pick = None;
            self.open_move_picker(source);
            return;
        }
        self.pick = None;
        self.row_item_words = Some((item.action.clone(), item.title.clone()));
        let mut row = item.form_row();
        // The agents a form can name are read now: a window whose palette was never opened has
        // none yet.
        if menu.subject.kind == "agent" {
            self.read_palette_agents();
        }
        let mut context = self.form_context();
        if menu.subject.kind == "pane" && context.pane.as_deref() != Some(menu.subject.id.as_str())
        {
            // The visible folder belongs to the focused pane. Let Core default to the target's.
            context.cwd = None;
        }
        // The kinds of agent a recovery choice can name are read here, as the palette's own form
        // reads them, so the choice is offered, not typed.
        if item.action == "resume.recovery" {
            let kinds = self
                .rt
                .call("agent.presets", json!({}))
                .unwrap_or(Value::Null);
            form_build::choices::fill(&json!({"kinds": kinds}), &mut context);
        }
        // Quiet Alerts is the palette's own list of durations (with the custom one), for this
        // agent: the same list, opened with the agent already set.
        if item.action == "agent.snooze" && menu.subject.kind == "agent" {
            context.agent = Some(menu.subject.id.clone());
            if let Some(preset) = row["preset"].as_object_mut() {
                preset.remove("agent");
            }
            let form = form_build::generic(&row, &context);
            if let Some(list) =
                pick::Pick::for_quiet_alerts(form.clone(), false, pick::Saved::default())
                    .and_then(|asking| asking.quiet_duration(&form, pick::Saved::default()))
            {
                self.enter_pick(list);
                self.force_dirty = true;
                return;
            }
        }
        let mut form = form_build::generic(&row, &context);
        // What Core can put back (`edit.undo`) does not ask: the notice offers Undo. Everything
        // else that destroys asks first, as before.
        // A host removal that ends something Undo cannot bring back keeps its question.
        let ends_something = item.action == "host.remove"
            && !crate::app::cx::panel::removal_ends(self, &menu.subject.id).is_empty();
        let undoable = UNDOABLE.contains(&item.action.as_str())
            && !ends_something
            && self.service_keeps_undo();
        form.confirm = !undoable && (item.destructive || form_build::asks_confirmation(&row));
        if form.fields.is_empty() && form.blocked.is_none() {
            self.run_form(form);
        } else {
            form.can_back = false;
            self.form = Some(form);
            self.force_dirty = true;
        }
    }
}
