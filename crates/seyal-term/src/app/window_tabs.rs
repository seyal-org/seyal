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
    /// The wide review of one project's changes (`window_review`); the text is its checkout.
    Review(String),
    /// The whole output of one finished command, read only (`output_view`). It is a snapshot:
    /// one tab; opening another command replaces what it shows, and it is never restored.
    Output,
}

impl WindowTabKind {
    pub(super) fn id(&self) -> String {
        match self {
            Self::Connections => format!("{ID_PREFIX}connections"),
            Self::Review(repo) => format!("{ID_PREFIX}review:{repo}"),
            Self::Output => format!("{ID_PREFIX}output"),
        }
    }

    pub(super) fn title(&self) -> String {
        match self {
            Self::Connections => "Connections".to_owned(),
            Self::Review(_) => "Review".to_owned(),
            Self::Output => "Output".to_owned(),
        }
    }

    /// The glyph the tab's tile shows, when it is not the servers of Connections.
    pub(super) fn glyph(&self) -> Option<&'static str> {
        match self {
            Self::Connections => None,
            Self::Review(_) => Some(crate::app::process_glyph::REVIEW),
            Self::Output => Some("logs"),
        }
    }

    /// The line under the name on a hover card.
    pub(super) fn about(&self) -> &'static str {
        match self {
            Self::Connections => "Saved hosts, keys and forwards \u{b7} a tab of this window",
            Self::Review(_) => "Changes by agent, comments and send \u{b7} a tab of this window",
            Self::Output => "The output of one command, read only \u{b7} a tab of this window",
        }
    }

    pub(super) fn from_id(id: &str) -> Option<Self> {
        match id.strip_prefix(ID_PREFIX)? {
            "connections" => Some(Self::Connections),
            "output" => Some(Self::Output),
            rest => rest
                .strip_prefix("review:")
                .map(|repo| Self::Review(repo.to_owned())),
        }
    }
}

/// The card that asks before a window tab with unsaved text closes.
pub(super) const CLOSE_ACTION: &str = "window_tab.close";

/// The card that asks before the window closes or Seyal quits with text not kept in a window tab.
pub(super) const LEAVE_ACTION: &str = "window_tab.leave";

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

#[derive(Debug)]
pub(super) struct WindowTab {
    pub kind: WindowTabKind,
    pub anchor: Anchor,
    /// What the list says under the name (the project and its files, for a review).
    pub detail: String,
    /// What a review had on screen when another tab came to the front.
    pub saved: Option<super::window_review::Saved>,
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

    pub(super) fn ids_all(&self) -> Vec<String> {
        self.tabs.iter().map(|tab| tab.kind.id()).collect()
    }

    #[cfg(test)]
    pub(super) fn ids(&self) -> Vec<String> {
        self.ids_all()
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

    /// Adds the tab when there is none of its id, and brings it to the front. Returns whether it
    /// is new, and the window tab that was in front.
    pub(super) fn open(&mut self, kind: WindowTabKind) -> (bool, Option<String>) {
        let id = kind.id();
        let new = self.get(&id).is_none();
        if new {
            self.tabs.push(WindowTab {
                kind,
                anchor: Anchor::End,
                detail: String::new(),
                saved: None,
            });
        }
        (new, self.front.replace(id))
    }

    /// Brings an existing tab to the front: the window tab that was in front, if it was one.
    pub(super) fn bring_front(&mut self, id: &str) -> Option<String> {
        if self.get(id).is_some() {
            self.front.replace(id.to_owned())
        } else {
            None
        }
    }

    /// An ordinary tab is in front again: the window tab that was.
    pub(super) fn leave(&mut self) -> Option<String> {
        self.front.take()
    }

    pub(super) fn get_mut(&mut self, id: &str) -> Option<&mut WindowTab> {
        self.tabs.iter_mut().find(|tab| tab.kind.id() == id)
    }

    /// The title a tab carries in the lists: reviews of several projects name theirs.
    pub(super) fn title_of(&self, tab: &WindowTab) -> String {
        match &tab.kind {
            WindowTabKind::Review(repo)
                if self
                    .tabs
                    .iter()
                    .filter(|t| matches!(t.kind, WindowTabKind::Review(_)))
                    .count()
                    > 1 =>
            {
                format!("Review \u{b7} {}", super::window_review::project_name(repo))
            }
            kind => kind.title(),
        }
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

    /// The list of tabs is in `order` (every id, window tabs among the ordinary ones): each
    /// window tab stands after the ordinary tab before it, or first, or last, and the window tabs
    /// keep their order among themselves.
    pub(super) fn arrange(&mut self, order: &[String]) {
        let mut last: Option<String> = None;
        for (at, id) in order.iter().enumerate() {
            if !is_window_id(id) {
                last = Some(id.clone());
                continue;
            }
            let ordinary_after = order[at + 1..].iter().any(|other| !is_window_id(other));
            let anchor = match (&last, ordinary_after) {
                (Some(after), _) if ordinary_after => Anchor::After(after.clone()),
                (_, false) => Anchor::End,
                (None, true) => Anchor::Start,
                (Some(after), true) => Anchor::After(after.clone()),
            };
            self.set_anchor(id, anchor);
        }
        self.tabs.sort_by_key(|tab| {
            let id = tab.kind.id();
            order
                .iter()
                .position(|other| *other == id)
                .unwrap_or(usize::MAX)
        });
    }
}

/// The tab as the lists of tabs read it: an object with the keys an ordinary tab has, none that
/// says it holds panes.
pub(super) fn tab_value(tab: &WindowTab, title: &str) -> Value {
    json!({
        "id": tab.kind.id(),
        "name": title,
        "name_is_custom": true,
        "window": true,
        "glyph": tab.kind.glyph(),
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

/// What a window tab in front has no pane for: actions on a pane, a session or a tab's panes.
fn acts_on_a_pane(name: &str) -> bool {
    name.starts_with("pane.")
        || name.starts_with("session.")
        || matches!(
            name,
            "tab.broadcast" | "tab.close_others" | "layout.choose" | "move.pick_tab"
        )
}

/// Actions that take a person somewhere: this window started them, so a window tab in front
/// makes way. What Core or another window does changes nothing here.
fn navigates(name: &str) -> bool {
    matches!(
        name,
        "tab.create"
            | "tab.activate"
            | "tab.navigate"
            | "workspace.activate"
            | "workspace.activate_slot"
            | "workspace.create"
            | "agent.focus"
            | "agent.show"
            | "agent.start"
            | "agent.start_preset"
            | "kube.logs_pane"
            | "kube.exec_pane"
            | "kube.port_forward"
            | "layout.template.load"
            | "worktree.create"
            | "pane.focus"
            | "pane.focus_directional"
            | "pane.reveal"
            | "attention.jump"
            | "diff.view"
            | "closed.reopen"
            | "closed.reopen_last"
            | "remote.open_session"
            | "remote.open_typed"
            | "kube.open_pane"
    )
}

/// The answer of an action names a pane or tab it opened or showed.
/// Actions whose answer may name a pane or tab they opened or showed.
const OPENING: [&str; 13] = [
    "agent.start",
    "agent.focus",
    "agent.show",
    "kube.",
    "layout.template.load",
    "remote.open",
    "worktree.create",
    "pane.new",
    "pane.split",
    "tab.create",
    "workspace.create",
    "diff.view",
    "closed.reopen",
];

fn answer_opens(name: &str) -> bool {
    OPENING.iter().any(|prefix| name.starts_with(prefix))
}

/// The answer of an action names a pane or tab it opened or showed.
fn answer_shows_a_pane(name: &str, value: &Value) -> bool {
    value.get("error").is_none()
        && answer_opens(name)
        && (value["pane"].is_string()
            || value["tab"].is_string()
            || value["panes"]
                .as_array()
                .is_some_and(|panes| !panes.is_empty()))
}

impl App {
    /// The person used a page tab (came to it, typed, clicked, pasted): an answer that was
    /// asked for earlier must not take it away.
    pub(super) fn page_touched(&mut self) {
        self.page_touch = self.page_touch.wrapping_add(1);
    }

    /// Every key, composed text, paste, press and wheel passes here before it is handed out, so
    /// a page tab in front counts all use of itself (its boxes and sheets too) in one place.
    pub(super) fn page_input(&mut self) {
        if self.window_tab_front() {
            self.page_touched();
        }
    }

    /// An action that may open or show a pane is launched: its answer may leave the page only if
    /// the page has not been used again by then.
    pub(super) fn remember_open(&mut self, name: &str) {
        if answer_opens(name) {
            self.pending_opens.retain(|(asked, _)| asked != name);
            if self.pending_opens.len() >= 16 {
                self.pending_opens.remove(0);
            }
            self.pending_opens.push((name.to_owned(), self.page_touch));
        }
    }

    /// The answer of an action this window launched names a pane or tab it opened or showed: a
    /// page tab in front makes way, unless the person used the page again since the launch.
    ///
    /// The rule: an answer never changes what has the keyboard once the person has used it
    /// again. The new pane or tab waits in the list of tabs.
    pub(super) fn answer_may_leave_the_page(&mut self, name: &str, value: &Value) {
        let Some(at) = self
            .pending_opens
            .iter()
            .position(|(asked, _)| asked == name)
        else {
            return;
        };
        let (_, touched) = self.pending_opens.remove(at);
        if self.window_tab_front() && touched == self.page_touch && answer_shows_a_pane(name, value)
        {
            self.leave_window_tab();
        }
    }

    /// Before an action runs: navigation leaves the window tab, and an action on a pane is refused
    /// while a window tab is in front (it would change what nobody sees). True: refused.
    pub(super) fn page_refuses(&mut self, name: &str, params: &Value) -> bool {
        self.remember_open(name);
        if !self.window_tab_front() {
            return false;
        }
        if navigates(name) {
            self.leave_window_tab();
            return false;
        }
        if self.page_blocks(name, params) {
            self.refused_in_page();
            return true;
        }
        false
    }

    /// An action on a pane is refused while a window tab is in front, unless the person chose that
    /// pane (its row in the sidebar, its menu, its name): then it is done.
    pub(super) fn page_blocks(&self, name: &str, params: &Value) -> bool {
        self.window_tab_front()
            && acts_on_a_pane(name)
            && !params["pane"]
                .as_str()
                .is_some_and(|pane| self.picked_pane.as_deref() == Some(pane))
    }

    /// The person chose `pane` in the sidebar: what they do with it is not refused.
    pub(super) fn pick_pane(&mut self, pane: &str) {
        self.picked_pane = Some(pane.to_owned());
    }

    /// Says, where the person looks, that what was asked is not for a window tab.
    pub(super) fn refused_in_page(&mut self) {
        self.confirm("Not available in this tab");
    }

    /// Whether the command can be run while a window tab is in front.
    pub(super) fn page_allows(&self, command: &Command) -> bool {
        page_takes(command)
            || matches!(
                command,
                Command::OpenConnections | Command::ToggleConnections
            )
    }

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
        // A comment being written takes every key but the few that move between tabs.
        let writing = self.composer_focused();
        // A person's own key for a tab or a workspace works here as it does everywhere.
        if !writing
            && !input.repeat
            && let Some(chord) = super::keyboard::key_chord(&input.logical, self.modifiers)
            && let Some(binding) = self
                .user_bindings
                .iter()
                .find(|b| {
                    b["chord"] == chord.as_str()
                        && b["action"].as_str().is_some_and(|action| {
                            (action.starts_with("tab.") || action.starts_with("workspace."))
                                && !acts_on_a_pane(action)
                        })
                })
                .cloned()
        {
            let action = binding["action"].as_str().unwrap_or("").to_owned();
            self.run_user_binding(&action, &binding["params"]);
            return true;
        }
        let mods = commands::mods_of(self.modifiers);
        // The palette is the window's search over actions and tabs: it opens from a page too.
        if !writing
            && !input.repeat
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
            || (writing
                && !matches!(
                    command,
                    Command::ClosePane
                        | Command::TabAt(_)
                        | Command::NextTab
                        | Command::PreviousTab
                        | Command::NewTab
                ))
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
        if !self.connections_front() {
            self.show_window_tab(WindowTabKind::Connections);
        }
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
                Slot::Window(at) => self
                    .window_tabs
                    .tab_at(at)
                    .map(|t| tab_value(t, &self.window_tabs.title_of(t))),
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
        let id = kind.id();
        self.picked_pane = None;
        self.page_touched();
        let (new, left) = self.window_tabs.open(kind);
        let moved_in = left.as_deref() != Some(id.as_str());
        self.window_tab_left(left);
        self.window_tab_entered(new, moved_in);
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
        self.picked_pane = None;
        self.page_touched();
        let left = self.window_tabs.bring_front(id);
        let moved_in = left.as_deref() != Some(id);
        self.window_tab_left(left);
        self.window_tab_entered(false, moved_in);
        self.window_tab_changed();
        true
    }

    /// An ordinary tab or pane is being shown: no window tab is in front.
    pub(super) fn leave_window_tab(&mut self) {
        if let Some(left) = self.window_tabs.leave() {
            self.window_tab_left(Some(left));
            // The tab behind is looked at again: Core is told, and what it finished is seen.
            self.panels.seen_pane = None;
            self.window_tab_changed();
            self.refresh_panels();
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
            WindowTabKind::Review(_) => self.review_tab_closed(),
            WindowTabKind::Output => self.commands.output = None,
        }
        self.window_tab_changed();
        // A window that was only held open by the tab has nothing left to show.
        if !self.snapshot_mode && super::commands::layout_is_empty(&self.last_layout) {
            self.close_window = true;
        }
        true
    }

    /// What closing window tab `id` would lose: text typed and not kept.
    fn window_tab_unsaved(&self, id: &str) -> bool {
        match WindowTabKind::from_id(id) {
            Some(WindowTabKind::Connections) => self.cx_unsaved(),
            // A review loses nothing: Core keeps the comments, the window the text written.
            Some(WindowTabKind::Review(_) | WindowTabKind::Output) | None => false,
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
            detail: "What you typed stays for the next time you open it. Nothing connected is \
                     disconnected."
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

    /// Whether some window tab holds text that leaving the window would lose.
    pub(super) fn window_tabs_hold_text(&self) -> bool {
        self.window_tabs
            .ids_all()
            .iter()
            .any(|id| self.window_tab_unsaved(id))
            || self.review_text_at_risk()
    }

    /// The window is to close or Seyal to quit (`verb`: `close`, `quit` or `exit`). With text
    /// in a window tab that is not kept, it asks first; true when it did, and the caller
    /// stops. Accepting runs [`App::leave_now`].
    pub(super) fn ask_before_leaving(&mut self, verb: &str) -> bool {
        if !self.window_tabs_hold_text() {
            return false;
        }
        let quit = verb != "close";
        self.confirm = Some(super::confirm::Confirm {
            title: if quit {
                "Quit Seyal?".into()
            } else {
                "Close this window?".into()
            },
            subject: String::new(),
            detail: "What you typed in a tab of this window and did not save or send is lost."
                .into(),
            agents: None,
            action: LEAVE_ACTION.into(),
            params: json!({"verb": verb}),
            label: if quit { "Quit" } else { "Close Window" }.into(),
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

    /// The question of [`App::ask_before_leaving`] was accepted: what was asked goes on.
    pub(super) fn leave_now(&mut self, verb: &str) {
        match verb {
            "exit" => {
                self.revert_open_preview();
                self.close_window = true;
            }
            "quit" => self.request_quit(super::quit::Verb::Quit),
            _ if !self.rt.is_remote() && !self.snapshot_mode => {
                self.revert_open_preview();
                self.close_window = true;
            }
            _ => self.request_quit(super::quit::Verb::Close),
        }
        self.force_dirty = true;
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

    /// Moves tab `id` to `to` of the list of tabs as a person sees it. The window tabs are
    /// placed again so that each stays where it is seen; what Core is to do comes back: the index
    /// of an ordinary tab among the ordinary tabs, when it changed. A window tab is only placed
    /// in the window's list.
    pub(super) fn move_shown_tab(&mut self, id: &str, to: usize) -> Option<usize> {
        let mut order = self.shown_ids();
        let from = order.iter().position(|tab| tab == id)?;
        let moved = order.remove(from);
        order.insert(to.min(order.len()), moved);
        self.window_tabs.arrange(&order);
        self.window_tab_changed();
        if is_window_id(id) {
            return None;
        }
        let was = self.core_tab_ids().iter().position(|tab| tab == id)?;
        let now = order
            .iter()
            .filter(|tab| !is_window_id(tab))
            .position(|tab| tab == id)?;
        (now != was).then_some(now)
    }

    /// The ids of the list of tabs a person sees, in order.
    fn shown_ids(&self) -> Vec<String> {
        self.shown_tabs()
            .iter()
            .filter_map(|tab| tab["id"].as_str().map(str::to_owned))
            .collect()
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
        assert!(tabs.open(WindowTabKind::Connections).0);
        assert!(!tabs.open(WindowTabKind::Connections).0);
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
        tabs.arrange(&ids(&["a", "b", "window:connections", "c"]));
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
        tabs.arrange(&ids(&["window:connections", "a", "b"]));
        assert_eq!(order(&tabs, &core), ["window:connections", "a", "b"]);
        tabs.arrange(&ids(&["a", "b", "window:connections"]));
        assert_eq!(order(&tabs, &core), ["a", "b", "window:connections"]);
        tabs.arrange(&ids(&["a", "window:connections", "b"]));
        assert_eq!(order(&tabs, &core), ["a", "window:connections", "b"]);
    }

    #[test]
    fn another_workspace_shows_the_tab_at_the_end() {
        let mut tabs = WindowTabs::default();
        tabs.open(WindowTabKind::Connections);
        tabs.arrange(&ids(&["window:connections", "a"]));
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
