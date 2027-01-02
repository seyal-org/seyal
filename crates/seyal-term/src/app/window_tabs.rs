//! Window tabs: pages that are tabs of the window and not of Core's layout (Manage Connections,
//! and the kinds that follow). Core never sees them, the saved layout never holds them and no
//! agent reads them. They sit in the list of tabs (left list, tabs on top, the rail) among the
//! ordinary tabs, count for ⌘1 to ⌘9 and can be moved there; they cannot be split or dropped on
//! a pane.
//!
//! A window tab is placed by what it stands after: a Core tab id (`Anchor::After`), the start
//! of the list or the end. Only the window's list is placed by it, so the order of ordinary
//! tabs that Core saves never holds a window tab.
//!
//! To add a kind: add a variant of [`WindowTabKind`], give it an `id`, a `title`, a `from_id`
//! arm, and make its page draw, take keys and speak where `cx` dispatches on the front kind.

use std::collections::HashSet;

use serde_json::{Value, json};

use super::keyboard::KeyInput;
use super::keys::{self, Command, Key};
use super::{App, commands};

/// The prefix of every window tab id: no Core id has it.
pub(super) const ID_PREFIX: &str = "window:";

/// What a window tab shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum WindowTabKind {
    /// Manage Connections (`cx`).
    Connections,
}

impl WindowTabKind {
    pub(super) fn id(&self) -> String {
        match self {
            Self::Connections => format!("{ID_PREFIX}connections"),
        }
    }

    pub(super) fn title(&self) -> String {
        match self {
            Self::Connections => "Connections".to_owned(),
        }
    }

    /// The line under the name on a hover card.
    pub(super) fn about(&self) -> &'static str {
        match self {
            Self::Connections => "Saved hosts, keys and forwards \u{b7} a tab of this window",
        }
    }

    pub(super) fn from_id(id: &str) -> Option<Self> {
        match id.strip_prefix(ID_PREFIX)? {
            "connections" => Some(Self::Connections),
            _ => None,
        }
    }
}

/// The card that asks before a window tab with unsaved text closes.
pub(super) const CLOSE_ACTION: &str = "window_tab.close";

/// Whether `id` names a window tab.
pub(super) fn is_window_id(id: &str) -> bool {
    id.starts_with(ID_PREFIX)
}

/// Where a window tab stands in the list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Anchor {
    Start,
    After(String),
    End,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct WindowTab {
    pub kind: WindowTabKind,
    pub anchor: Anchor,
}

/// One place of the merged list: an ordinary tab by its index in Core's list, or a window tab.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Slot {
    Core(usize),
    Window(usize),
}

#[derive(Debug, Default)]
pub(super) struct WindowTabs {
    tabs: Vec<WindowTab>,
    /// The id of the window tab in front, when one is.
    front: Option<String>,
}

impl WindowTabs {
    /// No window tab at all, for a list that has none.
    pub(super) const fn none() -> Self {
        Self {
            tabs: Vec::new(),
            front: None,
        }
    }

    #[cfg(test)]
    pub(super) fn ids(&self) -> Vec<String> {
        self.tabs.iter().map(|tab| tab.kind.id()).collect()
    }

    pub(super) fn is_empty(&self) -> bool {
        self.tabs.is_empty()
    }

    pub(super) fn get(&self, id: &str) -> Option<&WindowTab> {
        self.tabs.iter().find(|tab| tab.kind.id() == id)
    }

    /// The kind in front, if a window tab is.
    pub(super) fn front(&self) -> Option<&WindowTabKind> {
        let id = self.front.as_deref()?;
        self.get(id).map(|tab| &tab.kind)
    }

    pub(super) fn front_id(&self) -> Option<&str> {
        self.front.as_deref()
    }

    /// Adds the tab when there is none of its id, and brings it to the front. True when it is
    /// new.
    pub(super) fn open(&mut self, kind: WindowTabKind) -> bool {
        let id = kind.id();
        let new = self.get(&id).is_none();
        if new {
            self.tabs.push(WindowTab {
                kind,
                anchor: Anchor::End,
            });
        }
        self.front = Some(id);
        new
    }

    /// Brings an existing tab to the front.
    pub(super) fn bring_front(&mut self, id: &str) -> bool {
        let there = self.get(id).is_some();
        if there {
            self.front = Some(id.to_owned());
        }
        there
    }

    /// An ordinary tab is in front again.
    pub(super) fn leave(&mut self) {
        self.front = None;
    }

    pub(super) fn close(&mut self, id: &str) -> Option<WindowTabKind> {
        let at = self.tabs.iter().position(|tab| tab.kind.id() == id)?;
        if self.front.as_deref() == Some(id) {
            self.front = None;
        }
        Some(self.tabs.remove(at).kind)
    }

    /// The order of the tab list: window tabs among the `core` ordinary tabs. A tab standing
    /// after a tab that is not there goes to the end.
    pub(super) fn merged(&self, core: &[String]) -> Vec<Slot> {
        let mut out = Vec::with_capacity(core.len() + self.tabs.len());
        let mut placed = HashSet::new();
        let mut put = |anchor: &dyn Fn(&Anchor) -> bool, out: &mut Vec<Slot>| {
            for (at, tab) in self.tabs.iter().enumerate() {
                if anchor(&tab.anchor) && placed.insert(at) {
                    out.push(Slot::Window(at));
                }
            }
        };
        put(&|a| *a == Anchor::Start, &mut out);
        for (index, id) in core.iter().enumerate() {
            out.push(Slot::Core(index));
            put(
                &|a| matches!(a, Anchor::After(after) if after == id),
                &mut out,
            );
        }
        put(&|_| true, &mut out);
        out
    }

    pub(super) fn tab_at(&self, at: usize) -> Option<&WindowTab> {
        self.tabs.get(at)
    }

    /// Core's tabs changed from `old` to `new` (the same workspace): a tab that stood after one
    /// that is gone stands after the one before it that is left, else at the start.
    pub(super) fn reanchor(&mut self, old: &[String], new: &[String]) {
        for tab in &mut self.tabs {
            let Anchor::After(after) = &tab.anchor else {
                continue;
            };
            if new.contains(after) {
                continue;
            }
            let was = old.iter().position(|id| id == after).unwrap_or(old.len());
            tab.anchor = old[..was.min(old.len())]
                .iter()
                .rev()
                .find(|id| new.contains(id))
                .map_or(Anchor::Start, |id| Anchor::After(id.clone()));
        }
    }

    pub(super) fn set_anchor(&mut self, id: &str, anchor: Anchor) {
        if let Some(tab) = self.tabs.iter_mut().find(|tab| tab.kind.id() == id) {
            tab.anchor = anchor;
        }
    }

    /// Another workspace is shown: the tabs stand at the end of its list.
    pub(super) fn move_to_end(&mut self) {
        for tab in &mut self.tabs {
            tab.anchor = Anchor::End;
        }
    }

    /// Moves window tab `id` so that it stands at `to` of the merged list as it is without it.
    pub(super) fn place(&mut self, id: &str, to: usize, core: &[String]) {
        let Some(at) = self.tabs.iter().position(|tab| tab.kind.id() == id) else {
            return;
        };
        let mut tab = self.tabs.remove(at);
        let others = self.merged(core);
        let before = others.get(..to.min(others.len())).unwrap_or(&[]);
        // What stands right before the place: an ordinary tab, or the window tab that stands
        // after one (or at the start), the new tab following it in the list order.
        let anchor = before.iter().rev().find_map(|slot| match slot {
            Slot::Core(index) => Some(Anchor::After(core[*index].clone())),
            Slot::Window(_) => None,
        });
        tab.anchor = if to >= others.len() {
            Anchor::End
        } else {
            anchor.unwrap_or(Anchor::Start)
        };
        // Among the tabs sharing the anchor the list order is the order of standing: put the
        // tab after the window tabs that stand before the place.
        let behind = before
            .iter()
            .filter(|slot| matches!(slot, Slot::Window(_)))
            .filter_map(|slot| match slot {
                Slot::Window(i) => Some(*i),
                Slot::Core(_) => None,
            })
            .filter(|i| self.tabs[*i].anchor == tab.anchor)
            .max();
        let insert_at = behind.map_or_else(
            || {
                self.tabs
                    .iter()
                    .position(|other| other.anchor == tab.anchor)
                    .unwrap_or(self.tabs.len())
            },
            |i| i + 1,
        );
        self.tabs.insert(insert_at.min(self.tabs.len()), tab);
    }
}

/// The tab as the lists of tabs read it: an object with the keys an ordinary tab has, none that
/// says it holds panes.
pub(super) fn tab_value(kind: &WindowTabKind) -> Value {
    json!({
        "id": kind.id(),
        "name": kind.title(),
        "name_is_custom": true,
        "window": true,
        "root": Value::Null,
    })
}

/// The window commands a page tab takes: the ones about tabs, workspaces and the window. What
/// belongs to a pane (split, focus, scroll, zoom, find, broadcast) is not taken: the tab has
/// none.
fn page_takes(command: &Command) -> bool {
    use Command::*;
    matches!(
        command,
        NewTab
            | NewWorkspace
            | NewAgentTask
            | TabAt(_)
            | NextTab
            | PreviousTab
            | ClosePane
            | JumpToAttention
            | ToggleInbox
            | CompactSidebar
            | ToggleSidebar
            | ToggleChanges
            | ToggleFiles
            | Activity
            | OpenSettings
            | ToggleFullscreen
            | FontLarger
            | FontSmaller
            | FontReset
            | ReopenClosed
            | WorkspaceSlot(_)
    )
}

impl App {
    /// A key pressed while a page tab is in front and nothing is over it: the window's commands
    /// about tabs and the window run as everywhere; every other key is the page's. True when
    /// it ran one. No key of a page tab goes to a pane.
    pub(super) fn window_tab_command(&mut self, input: &KeyInput, base: Option<Key>) -> bool {
        if !self.window_tab_front() || self.overlay != super::Overlay::None {
            return false;
        }
        let Some(base) = base else {
            return false;
        };
        let mods = commands::mods_of(self.modifiers);
        // The palette is the window's search over actions and tabs: it opens from a page too.
        if !input.repeat
            && keys::window::window_chord(
                keys::window::MAC,
                mods,
                super::keyboard::press_of(&input.logical),
            ) == Some(keys::window::WindowChord::Palette)
        {
            self.open_palette_list("");
            self.sync();
            return true;
        }
        let Some(command) = keys::command(keys::window::MAC, mods, base) else {
            return false;
        };
        if !page_takes(&command)
            || self.window_default_disabled(&input.logical, Some(base))
            || self.user_binding_claims(&input.logical)
        {
            return false;
        }
        // A held chord steps through tabs and does nothing else twice.
        if input.repeat && !matches!(command, Command::NextTab | Command::PreviousTab) {
            return true;
        }
        self.run_command(command);
        true
    }

    /// The Connections tab in front, as a test sets the scene up.
    #[cfg(test)]
    pub(super) fn show_connections_for_test(&mut self) {
        self.overlay = super::Overlay::None;
        self.popover_transition = None;
        self.show_window_tab(WindowTabKind::Connections);
    }

    /// Whatever the Connections parts put up is put away: Quick Connect, and the tab.
    #[cfg(test)]
    pub(super) fn cx_reset_for_test(&mut self) {
        self.cx_close();
        let ids: Vec<String> = self.window_tabs.ids();
        for id in ids {
            self.close_window_tab(&id);
        }
    }

    /// The ids of the active workspace's ordinary tabs, in Core's order.
    pub(super) fn core_tab_ids(&self) -> Vec<String> {
        super::active_workspace_tabs(&self.last_layout)
            .iter()
            .filter_map(|tab| tab["id"].as_str().map(str::to_owned))
            .collect()
    }

    /// The list of tabs a person sees: the active workspace's tabs with the window tabs among
    /// them. Built when read; `last_layout` never holds a window tab.
    pub(super) fn shown_tabs(&self) -> Vec<Value> {
        let core = super::active_workspace_tabs(&self.last_layout);
        if self.window_tabs.is_empty() {
            return core.to_vec();
        }
        let ids = self.core_tab_ids();
        self.window_tabs
            .merged(&ids)
            .into_iter()
            .filter_map(|slot| match slot {
                Slot::Core(index) => core.get(index).cloned(),
                Slot::Window(at) => self.window_tabs.tab_at(at).map(|t| tab_value(&t.kind)),
            })
            .collect()
    }

    /// The id of the tab in front: a window tab's, else Core's active tab.
    pub(super) fn shown_tab_id(&self) -> &str {
        self.window_tabs.front_id().unwrap_or(&self.tab)
    }

    /// Whether a window tab is in front.
    pub(super) fn window_tab_front(&self) -> bool {
        self.window_tabs.front().is_some()
    }

    /// Shows window tab `kind`: brings it to the front, adding it when it is not there. True when
    /// it was added.
    pub(super) fn show_window_tab(&mut self, kind: WindowTabKind) -> bool {
        if !self.window_tab_front() {
            self.cx_let_go();
        }
        let new = self.window_tabs.open(kind);
        self.window_tab_changed();
        new
    }

    /// A window tab, or an ordinary one, is chosen. True when `id` was a window tab.
    pub(super) fn activate_window_tab(&mut self, id: &str) -> bool {
        if !is_window_id(id) {
            return false;
        }
        if !self.window_tab_front() {
            self.cx_let_go();
        }
        self.window_tabs.bring_front(id);
        self.window_tab_changed();
        true
    }

    /// An ordinary tab or pane is being shown: no window tab is in front.
    pub(super) fn leave_window_tab(&mut self) {
        if self.window_tabs.front_id().is_some() {
            self.window_tabs.leave();
            self.window_tab_changed();
        }
    }

    /// Closes window tab `id`: what the person did there is forgotten only now, and the tab that
    /// was in front before it comes back. True when `id` was a window tab.
    pub(super) fn close_window_tab(&mut self, id: &str) -> bool {
        let Some(kind) = self.window_tabs.close(id) else {
            return is_window_id(id);
        };
        match kind {
            WindowTabKind::Connections => self.cx_closed(),
        }
        self.window_tab_changed();
        true
    }

    /// What closing window tab `id` would lose: text typed and not kept.
    fn window_tab_unsaved(&self, id: &str) -> bool {
        match WindowTabKind::from_id(id) {
            Some(WindowTabKind::Connections) => self.cx_unsaved(),
            None => false,
        }
    }

    /// A person asked to close window tab `id` (⌘W, its button, a middle click): closed at once,
    /// or after a question when it holds text that is not kept. True when `id` was a window
    /// tab.
    pub(super) fn request_close_window_tab(&mut self, id: &str) -> bool {
        let Some(kind) = WindowTabKind::from_id(id) else {
            return false;
        };
        if self.window_tabs.get(id).is_none() {
            return true;
        }
        if !self.window_tab_unsaved(id) {
            self.close_window_tab(id);
            return true;
        }
        let title = kind.title();
        self.confirm = Some(super::confirm::Confirm {
            title: format!("Close {title}?"),
            subject: String::new(),
            detail: "What you typed and did not save is lost. Nothing connected is disconnected."
                .into(),
            agents: None,
            action: CLOSE_ACTION.into(),
            params: json!({"tab": id}),
            label: "Close Tab".into(),
            focus: 0,
            remember: None,
            dont_ask: false,
            confirm_value: None,
            rich: None,
        });
        self.set_overlay(super::Overlay::Confirm);
        self.force_dirty = true;
        true
    }

    /// An action of a palette row or a binding that names a window tab: the window does it.
    pub(super) fn window_tab_action(&mut self, name: &str, params: &Value) -> bool {
        let Some(id) = params["tab"].as_str().filter(|id| is_window_id(id)) else {
            return false;
        };
        let id = id.to_owned();
        match name {
            "tab.activate" => {
                self.activate_tab(&id);
                true
            }
            "tab.close" => {
                self.request_close_window_tab(&id);
                true
            }
            _ => false,
        }
    }

    /// Every list of tabs reads them again.
    fn window_tab_changed(&mut self) {
        self.refresh_navigator();
        self.force_dirty = true;
    }

    /// Core's tabs have changed: keep each window tab at a sensible place, and let an ordinary
    /// tab that became active take the front.
    pub(super) fn window_tabs_follow(&mut self, old: &[String], same_workspace: bool) {
        if self.window_tabs.is_empty() {
            return;
        }
        if same_workspace {
            let new = self.core_tab_ids();
            self.window_tabs.reanchor(old, &new);
        } else {
            self.window_tabs.move_to_end();
        }
    }

    /// The next (`1`) or the previous (`-1`) tab of the list, window tabs among them. Core's own
    /// step is used while there is none.
    pub(super) fn step_tab(&mut self, delta: i32) {
        if self.window_tabs.is_empty() {
            let direction = if delta < 0 { "previous" } else { "next" };
            self.action("tab.navigate", json!({"direction": direction}));
            return;
        }
        let shown = self.shown_tabs();
        let at = shown
            .iter()
            .position(|tab| tab["id"] == self.shown_tab_id())
            .unwrap_or(0);
        let next = (at as i32 + delta).rem_euclid(shown.len().max(1) as i32) as usize;
        if let Some(id) = shown.get(next).and_then(|tab| tab["id"].as_str()) {
            self.activate_tab(id);
        }
    }

    /// A window tab dropped at gap `index` of `workspace`'s ordinary tabs: it stands after the
    /// tab before the gap, or at the start.
    pub(super) fn place_window_tab_at_gap(&mut self, id: &str, workspace: &str, index: usize) {
        if workspace != self.workspace {
            return;
        }
        let core = self.core_tab_ids();
        let anchor = match index.checked_sub(1).and_then(|i| core.get(i)) {
            Some(after) => Anchor::After(after.clone()),
            None if index == 0 => Anchor::Start,
            None => Anchor::End,
        };
        self.window_tabs.set_anchor(id, anchor);
        self.window_tab_changed();
    }

    /// Where tab `id` of the list stands, counting the window tabs.
    pub(super) fn shown_index(&self, id: &str) -> Option<usize> {
        self.shown_tabs().iter().position(|tab| tab["id"] == id)
    }

    /// Moves tab `id` to `to` of the list of tabs as a person sees it. Core moves an ordinary
    /// tab to the place among ordinary tabs; a window tab is only placed in the window's list.
    /// Returns what Core is to do: the index among ordinary tabs.
    pub(super) fn move_shown_tab(&mut self, id: &str, to: usize) -> Option<usize> {
        let core = self.core_tab_ids();
        if is_window_id(id) {
            let without = to.min(self.shown_tabs().len().saturating_sub(1));
            self.window_tabs.place(id, without, &core);
            self.window_tab_changed();
            return None;
        }
        let shown = self.shown_tabs();
        let target = shown.get(to)?;
        let target_id = target["id"].as_str()?.to_owned();
        if is_window_id(&target_id) {
            // Dropped onto a window tab: it takes the place next to it, among the ordinary tabs.
            let before = shown
                .iter()
                .take(to)
                .filter(|tab| tab["window"] != true)
                .count();
            let from = core.iter().position(|c| c == id)?;
            let index = if from < before { before - 1 } else { before };
            return Some(index);
        }
        core.iter().position(|c| *c == target_id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| (*s).to_owned()).collect()
    }

    fn order(tabs: &WindowTabs, core: &[String]) -> Vec<String> {
        tabs.merged(core)
            .into_iter()
            .map(|slot| match slot {
                Slot::Core(i) => core[i].clone(),
                Slot::Window(i) => tabs.tab_at(i).unwrap().kind.id(),
            })
            .collect()
    }

    #[test]
    fn ids_of_window_tabs_are_never_core_ids() {
        let kind = WindowTabKind::Connections;
        assert!(is_window_id(&kind.id()));
        assert_eq!(WindowTabKind::from_id(&kind.id()), Some(kind));
        assert!(!is_window_id("tab-1"));
        assert_eq!(WindowTabKind::from_id("window:nothing"), None);
    }

    #[test]
    fn a_new_tab_stands_at_the_end_and_opening_it_again_finds_it() {
        let mut tabs = WindowTabs::default();
        assert!(tabs.open(WindowTabKind::Connections));
        assert!(!tabs.open(WindowTabKind::Connections));
        let core = ids(&["a", "b"]);
        assert_eq!(order(&tabs, &core), ["a", "b", "window:connections"]);
        assert_eq!(tabs.front(), Some(&WindowTabKind::Connections));
        tabs.leave();
        assert_eq!(tabs.front(), None);
        assert!(tabs.get("window:connections").is_some());
    }

    #[test]
    fn a_tab_stands_after_its_anchor_and_a_vanished_anchor_is_replaced() {
        let mut tabs = WindowTabs::default();
        tabs.open(WindowTabKind::Connections);
        let core = ids(&["a", "b", "c"]);
        tabs.place("window:connections", 2, &core);
        assert_eq!(order(&tabs, &core), ["a", "b", "window:connections", "c"]);
        // b closes: the tab stays after a, the tab before b.
        let new = ids(&["a", "c"]);
        tabs.reanchor(&core, &new);
        assert_eq!(order(&tabs, &new), ["a", "window:connections", "c"]);
        // a closes too: the tab goes to the start.
        let last = ids(&["c"]);
        tabs.reanchor(&new, &last);
        assert_eq!(order(&tabs, &last), ["window:connections", "c"]);
    }

    #[test]
    fn a_tab_can_be_placed_first_and_last() {
        let mut tabs = WindowTabs::default();
        tabs.open(WindowTabKind::Connections);
        let core = ids(&["a", "b"]);
        tabs.place("window:connections", 0, &core);
        assert_eq!(order(&tabs, &core), ["window:connections", "a", "b"]);
        tabs.place("window:connections", 2, &core);
        assert_eq!(order(&tabs, &core), ["a", "b", "window:connections"]);
        tabs.place("window:connections", 1, &core);
        assert_eq!(order(&tabs, &core), ["a", "window:connections", "b"]);
    }

    #[test]
    fn another_workspace_shows_the_tab_at_the_end() {
        let mut tabs = WindowTabs::default();
        tabs.open(WindowTabKind::Connections);
        tabs.place("window:connections", 0, &ids(&["a"]));
        tabs.move_to_end();
        assert_eq!(
            order(&tabs, &ids(&["x", "y"])),
            ["x", "y", "window:connections"]
        );
    }

    #[test]
    fn closing_the_front_tab_brings_an_ordinary_tab_back() {
        let mut tabs = WindowTabs::default();
        tabs.open(WindowTabKind::Connections);
        assert_eq!(
            tabs.close("window:connections"),
            Some(WindowTabKind::Connections)
        );
        assert_eq!(tabs.front(), None);
        assert!(tabs.is_empty());
        assert_eq!(tabs.close("window:connections"), None);
    }
}
