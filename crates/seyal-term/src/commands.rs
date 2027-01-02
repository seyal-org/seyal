//! What the default keys and the modifier-mouse gestures do: each is a Core action (or a window
//! effect that has no meaning in Core, like full screen), so a script can do the same.

use super::keys::{self, Command, Key as BaseKey, Mods};
use super::*;
use winit::window::Fullscreen;

/// Find in scrollback: the query and where the current match is.
#[derive(Default)]
pub(super) struct FindState {
    pub session: String,
    pub query: FindQuery,
    pub case_sensitive: bool,
    pub matches: u64,
    pub index: Option<i64>,
    /// Cells of the current match inside the view: row, first column, length.
    pub hit: Option<(u16, u16, u16)>,
}

/// Scrollback search text and its local edit history.
#[derive(Default)]
pub(super) struct FindQuery {
    text: String,
    edit: text_edit::TextEditState,
}

impl std::ops::Deref for FindQuery {
    type Target = str;

    fn deref(&self) -> &str {
        &self.text
    }
}

impl FindQuery {
    const LIMIT: usize = 256;

    fn insert_line(&mut self, value: &str) {
        if let Ok(line) = form::field_line(value)
            && !line.is_empty()
        {
            self.edit.insert_chars(&mut self.text, &line, Self::LIMIT);
        }
    }

    pub(super) fn line<'a>(&'a self, preedit: &'a str) -> field_editor::Line<'a> {
        field_editor::Line {
            text: &self.text,
            edit: &self.edit,
            preedit: Some(preedit),
        }
    }
}

/// A link under the pointer while the link modifier is held.
pub(super) struct HoverLink {
    pub session: String,
    /// The address the hover showed (and the click is checked against).
    pub url: String,
    /// Where an OSC 8 link really goes: its label is whatever the program printed.
    pub target: Option<String>,
    pub spans: Vec<(u16, u16, u16)>,
}

/// A tab being dragged along the tab strip.
pub(super) struct TabDrag {
    pub tab: String,
    pub start: Point,
    pub moved: bool,
    pub to: Option<usize>,
    /// The tab that was shown before the press took this one: a drag brings it back, so its
    /// panes are there to drop on.
    pub from: Option<String>,
}

/// The base key a pressed key means, ignoring modifiers' effect on the character.
pub(super) fn base_key(key: &WinitKey) -> Option<BaseKey> {
    match key {
        WinitKey::Character(c) => c.chars().next().map(|c| BaseKey::Char(keys::base_char(c))),
        WinitKey::Named(NamedKey::PageUp) => Some(BaseKey::PageUp),
        WinitKey::Named(NamedKey::PageDown) => Some(BaseKey::PageDown),
        WinitKey::Named(NamedKey::Home) => Some(BaseKey::Home),
        WinitKey::Named(NamedKey::End) => Some(BaseKey::End),
        WinitKey::Named(NamedKey::Enter) => Some(BaseKey::Enter),
        WinitKey::Named(NamedKey::ArrowLeft) => Some(BaseKey::Left),
        WinitKey::Named(NamedKey::ArrowRight) => Some(BaseKey::Right),
        WinitKey::Named(NamedKey::ArrowUp) => Some(BaseKey::Up),
        WinitKey::Named(NamedKey::ArrowDown) => Some(BaseKey::Down),
        WinitKey::Named(NamedKey::F11) => Some(BaseKey::F11),
        _ => None,
    }
}

pub(super) fn mods_of(state: ModifiersState) -> Mods {
    Mods {
        ctrl: state.control_key(),
        alt: state.alt_key(),
        shift: state.shift_key(),
        logo: state.super_key(),
    }
}

/// A chord written as in scripts and docs ("Cmd+Shift+]", "Ctrl+Alt+Up", "F11").
pub(super) fn parse_chord(text: &str) -> Option<(Mods, BaseKey)> {
    let mut mods = Mods {
        ctrl: false,
        alt: false,
        shift: false,
        logo: false,
    };
    let mut key = None;
    for part in text.split('+') {
        match part.to_ascii_lowercase().as_str() {
            "cmd" | "super" | "logo" => mods.logo = true,
            "ctrl" => mods.ctrl = true,
            "alt" | "opt" | "option" => mods.alt = true,
            "shift" => mods.shift = true,
            "pageup" => key = Some(BaseKey::PageUp),
            "pagedown" => key = Some(BaseKey::PageDown),
            "home" => key = Some(BaseKey::Home),
            "end" => key = Some(BaseKey::End),
            "enter" | "return" => key = Some(BaseKey::Enter),
            "left" => key = Some(BaseKey::Left),
            "right" => key = Some(BaseKey::Right),
            "up" => key = Some(BaseKey::Up),
            "down" => key = Some(BaseKey::Down),
            "f11" => key = Some(BaseKey::F11),
            other if other.chars().count() == 1 => {
                key = other.chars().next().map(keys::base_char).map(BaseKey::Char)
            }
            _ => return None,
        }
    }
    // A bare "+" key splits into two empty parts.
    if text.ends_with('+') && key.is_none() {
        key = Some(BaseKey::Char('='));
        mods.shift = true;
    }
    key.map(|key| (mods, key))
}

const NAMED_BINDING_KEYS: &[(&str, NamedKey)] = &[
    ("space", NamedKey::Space),
    ("enter", NamedKey::Enter),
    ("tab", NamedKey::Tab),
    ("escape", NamedKey::Escape),
    ("up", NamedKey::ArrowUp),
    ("down", NamedKey::ArrowDown),
    ("left", NamedKey::ArrowLeft),
    ("right", NamedKey::ArrowRight),
    ("home", NamedKey::Home),
    ("end", NamedKey::End),
    ("pageup", NamedKey::PageUp),
    ("pagedown", NamedKey::PageDown),
    ("backspace", NamedKey::Backspace),
    ("delete", NamedKey::Delete),
    ("f2", NamedKey::F2),
    ("f3", NamedKey::F3),
    ("f4", NamedKey::F4),
    ("f11", NamedKey::F11),
];

pub(super) fn named_binding_key(name: &str) -> Option<NamedKey> {
    NAMED_BINDING_KEYS
        .iter()
        .find_map(|&(label, key)| (name == label).then_some(key))
}

pub(super) fn binding_key_name(key: NamedKey) -> Option<&'static str> {
    NAMED_BINDING_KEYS
        .iter()
        .find_map(|&(label, named)| (key == named).then_some(label))
}

/// Sessions typed input goes to: the focused pane's, or every selected pane's when the focused
/// pane is one of two or more selected (broadcast).
pub(super) fn input_targets(
    views: &[(&str, &str)],
    selected: &HashSet<&str>,
    focused: &str,
) -> Vec<String> {
    let mine = views.iter().find(|(pane, _)| *pane == focused);
    let group: Vec<String> = views
        .iter()
        .filter(|(pane, _)| selected.contains(pane))
        .map(|(_, session)| (*session).to_owned())
        .collect();
    if selected.contains(focused) && group.len() > 1 {
        return group;
    }
    mine.map(|(_, session)| vec![(*session).to_owned()])
        .unwrap_or_default()
}

/// Whether a press with these modifiers may start moving a pane from its content: ⌘ on macOS,
/// Ctrl+Shift elsewhere (plain Ctrl only opens links there).
pub(super) fn pane_move_gesture(mac: bool, mods: Mods) -> bool {
    if mac {
        mods.logo && !mods.ctrl
    } else {
        mods.ctrl && mods.shift
    }
}

/// Whether a press is aimed at the program or at the terminal's own selection: programs that ask
/// for the mouse get it unless Shift is held.
pub(super) fn mouse_goes_to_program(mouse_mode: bool, shift: bool) -> bool {
    mouse_mode && !shift
}

impl App {
    pub(super) fn link_modifier_held(&self) -> bool {
        if cfg!(target_os = "macos") {
            self.modifiers.super_key()
        } else {
            self.modifiers.control_key()
        }
    }

    /// Something the person asked for did not happen. `title` names the action ("Couldn't
    /// paste"); `message` says why. It pops up unless toasts are off, stays until dismissed, is
    /// announced, and is kept in the notification centre. The same failure again is one toast
    /// with a count.
    pub(super) fn failed(&mut self, title: &str, message: impl Into<String>) {
        let message = message.into();
        let (text, _) = super::notices::failure("", "", &message);
        self.notify_error(title, &text, None);
    }

    /// The toast title for a failed registry action: the catalogue's own title for it
    /// ("Couldn't run Keep Mac Awake"), else "That did not work".
    pub(super) fn failure_title(&self, action: &str) -> String {
        let title = self.action_titles.get(action);
        if title.is_none() {
            // Never wait for the service here: one background read fills the cache, and
            // until it has, the action id stands in for the title.
            self.action_titles.fill_in_background(self.rt.clone());
        }
        super::notices::failure_title(title.as_deref(), action)
    }

    /// A failed call: the catalogue title of the action, Core's message as the headline, the
    /// code behind a disclosure.
    pub(super) fn fail(&mut self, action: &str, code: &str, message: &str) {
        #[cfg(test)]
        super::app_commands::REFUSED
            .with(|log| log.borrow_mut().push((action.to_owned(), code.to_owned())));
        // A service older than this window says so in words a person can act on.
        let message = super::cx::older_words(action, code).unwrap_or(message);
        if super::notices::is_no_neighbour(action, code, message) {
            return;
        }
        let (text, detail) = super::notices::failure(action, code, message);
        let title = self.failure_title(action);
        self.notify_error(&title, &text, detail);
    }

    /// An action of the person's was dropped because Seyal could not take it now. One merged
    /// toast, so a burst of clicks does not stack.
    pub(super) fn busy(&mut self, title: &str, kind: &'static str) {
        diagnostic_note(kind, title);
        self.failed(title, "Seyal is busy. Try again in a moment.");
    }

    pub(super) fn notify_error(&mut self, title: &str, text: &str, detail: Option<String>) {
        self.record_error_notice(title, text, detail, false);
    }

    pub(super) fn agent_access_denied(&mut self, reason: &str) {
        let (title, text, settings) = match reason {
            "shared_mcp_off" => (
                "Agent integration is off",
                "Review shared access in Agent Settings, then retry the action.",
                true,
            ),
            "pane_credential" => (
                "Pane access is unavailable",
                "Reconnect the agent from its Seyal pane, then retry the action.",
                false,
            ),
            "connection_credential" => (
                "Reconnect the agent tool",
                "This connection needs a current grant. Reconnect, then retry the action.",
                false,
            ),
            "outside_grant" => (
                "Agent access denied",
                "Check the tool reply for the target and its access limits. Try from a pane the agent can access.",
                false,
            ),
            _ => return,
        };
        self.record_error_notice(title, text, None, settings);
    }

    fn record_error_notice(
        &mut self,
        title: &str,
        text: &str,
        detail: Option<String>,
        agent_settings: bool,
    ) {
        let id = self.notices.push_titled(
            super::notices::Level::Error,
            Some(title),
            text,
            detail,
            Instant::now(),
        );
        if agent_settings {
            self.notices.offer_agent_settings(id);
        }
        if self.toast_mode != super::notices::Mode::Off
            && self.notices.should_announce(id, Instant::now())
        {
            self.announce(format!("{title}. {text}"));
        }
        self.force_dirty = true;
    }

    /// An internal race or back-pressure event nobody can act on: it goes to diagnostics, not the
    /// screen (see `diagnostics::note`).
    pub(super) fn internal(&mut self, kind: &'static str, detail: &str) {
        diagnostic_note(kind, detail);
    }

    /// Typed input was really lost (a full queue, a dropped paste, a session that ended):
    /// diagnostics, plus one hint with the reason that repeats merge into.
    pub(super) fn input_lost(&mut self, kind: &'static str, reason: &str) {
        diagnostic_note(kind, reason);
        let reason = crate::app::text_safe::clean(reason);
        let reason: String = reason
            .trim()
            .trim_end_matches('.')
            .chars()
            .take(80)
            .collect();
        self.confirm(if reason.is_empty() {
            super::notices::LOST_INPUT.to_owned()
        } else {
            format!("{}: {reason}", super::notices::LOST_INPUT)
        });
    }

    /// Feedback for something the person just did. Shown briefly under `important` and `all`;
    /// never kept in the notification centre or counted as unseen.
    pub(super) fn confirm(&mut self, message: impl Into<String>) {
        let message = message.into();
        self.notices.calm = self.reduced_motion || self.os_reduced_motion;
        self.notices.push(
            super::notices::Level::Transient,
            &message,
            None,
            Instant::now(),
        );
        self.force_dirty = true;
    }

    /// Routine successes stay silent; only a failed action is surfaced.
    pub(super) fn note_action_result(&mut self, name: &str, value: &Value) {
        if name == "tab.broadcast" && value["remembered"] == false {
            self.confirm("Broadcast is on. Seyal couldn’t save your choice.");
            return;
        }
        if name == "edit.history" {
            #[cfg(target_os = "macos")]
            if value.get("error").is_none() || value["error"]["code"] == "unknown_method" {
                macos_menu::update_edit_labels(self.rt.restarts(), value);
                self.force_dirty = true;
            }
            return;
        }
        if name == "edit.undo"
            && value["layout_close_confirmation"] == true
            && let Some(revision) = value["revision"].as_u64()
        {
            self.confirm = Some(super::confirm::Confirm {
                title: "Close the new layout tab?".into(),
                subject: String::new(),
                detail: "This closes the new tab and its shells.".into(),
                agents: None,
                action: name.into(),
                params: json!({"expected_revision":revision}),
                label: "Close Tab".into(),
                focus: 0,
                remember: None,
                dont_ask: false,
                confirm_value: Some(json!(true)),
                rich: None,
            });
            self.set_overlay(Overlay::Confirm);
            return;
        }
        if name == pick::recently_closed::REOPEN_LAST && value["reopen_confirmation"].is_object() {
            if let Some(reason) = value["skipped"].as_str() {
                self.confirm(text_safe::clean(reason));
            }
            self.confirm_closed_reconnect(&value["reopen_confirmation"], value["params"].clone());
            return;
        }
        if name == "edit.redo"
            && value["error"]["code"] == "confirmation_required"
            && let history = self.call("edit.history", json!({}))
            && let Some(revision) = history["revision"].as_u64()
        {
            // Redoing would end what has started since the undo, or change many settings at once:
            // the card names that edit, never another one.
            let edit = text_safe::clean(history["redo"]["label"].as_str().unwrap_or("Redo"));
            self.confirm = Some(super::confirm::Confirm {
                title: format!("{edit}?"),
                subject: String::new(),
                detail: text_safe::clean(value["error"]["message"].as_str().unwrap_or("")),
                agents: None,
                action: name.into(),
                params: json!({"expected_revision":revision}),
                label: edit,
                focus: 0,
                remember: None,
                dont_ask: false,
                confirm_value: Some(json!(true)),
                rich: None,
            });
            self.set_overlay(Overlay::Confirm);
            return;
        }
        if let Some(error) = value.get("error") {
            if matches!(name, "edit.undo" | "edit.redo") && error["code"] == "unknown_method" {
                #[cfg(target_os = "macos")]
                macos_menu::update_edit_labels(self.rt.restarts(), value);
                return;
            }
            if name == "theme.apply" {
                // The colours that were tried stay in Core until something ends them.
                self.call("theme.revert", json!({}));
            }
            let message = error["message"].as_str().or_else(|| error.as_str());
            let code = error["code"].as_str().unwrap_or("error");
            if super::notices::is_no_neighbour(name, code, message.unwrap_or_default()) {
                return;
            }
            let (text, detail) = super::notices::failure(
                name,
                error["code"].as_str().unwrap_or("error"),
                message.unwrap_or("That did not work"),
            );
            let title = self.failure_title(name);
            self.notify_error(&title, &text, detail);
        } else {
            self.after_action(name, value);
        }
    }

    /// Closing works like a document app: the last pane of a tab closes the tab, and closing the
    /// last tab closes the window. The service and its shells keep running either way.
    pub(super) fn after_action(&mut self, name: &str, value: &Value) {
        // Something this window launched answered with a pane or tab that is new or shown: a
        // window tab in front makes way, whatever started it.
        self.answer_may_leave_the_page(name, value);
        if name == "layout.template.delete"
            && let (Some(name), Some(revision)) = (
                value["deleted_layout"].as_str(),
                value["undo_revision"].as_u64(),
            )
        {
            self.offer_layout_undo(name, revision);
        }
        if name == "host.remove"
            && let Some(revision) = value["undo_revision"].as_u64()
        {
            self.offer_layout_undo(value["label"].as_str().unwrap_or("host"), revision);
        }
        if matches!(
            name,
            "edit.undo"
                | "edit.redo"
                | pick::recently_closed::REOPEN
                | pick::recently_closed::REOPEN_LAST
        ) {
            self.request_layout();
            if let Some(message) = value["notice"].as_str() {
                self.confirm(text_safe::clean(message));
            }
            if self.undo_toast.as_ref().is_some_and(|toast| {
                (name == "edit.undo" && toast.edit.is_some())
                    || value["pane"] == toast.toast.pane
                    || value["panes"]
                        .as_array()
                        .is_some_and(|panes| panes.iter().any(|pane| pane == &toast.toast.pane))
            }) {
                self.undo_toast = None;
            }
        }
        if matches!(name, "agent.start" | "agent.start_preset")
            && value["prompt"] == "queued"
            && value["initial_prompt"]["status"] == "waiting"
        {
            self.confirm("Task is waiting for the agent to be ready.");
            return;
        }
        if name == update::ACTION {
            self.update_checked(value);
            return;
        }
        if name == "agent.focus" && value.get("error").is_none() {
            self.clear_run_detail_for_context_change();
            return;
        }
        // A new workspace starts with one terminal, like a new window would.
        if name == "workspace.create"
            && let Some(workspace) = value["workspace"].as_str()
        {
            let mut params = json!({"workspace":workspace});
            if self.snapshot_mode {
                params["argv"] = json!(["/bin/sh", "-i"]);
            }
            self.create_tab(params);
            return;
        }
        if matches!(name, "pane.close" | "pane.terminate")
            && let Some(id) = value["closed_workspace"].as_str()
        {
            let closed = self.last_layout["model"]["workspaces"]
                .as_array()
                .and_then(|all| all.iter().find(|w| w["id"] == id))
                .and_then(|w| w["name"].as_str());
            let subject = closed.map_or_else(
                || "the emptied workspace".to_owned(),
                |name| format!("workspace {name}"),
            );
            let suffix = if value["closed_id"].is_number() {
                ""
            } else {
                "; reopen is unavailable"
            };
            self.confirm(format!("Closed {subject}{suffix}"));
        }
        if self.snapshot_mode
            || !matches!(
                name,
                "pane.close"
                    | "pane.terminate"
                    | "tab.close"
                    | "tab.close_others"
                    | "workspace.close"
            )
        {
            return;
        }
        self.reap_empty_tabs();
    }

    /// Removes tabs that closing left empty (while another tab remains) and closes the window
    /// when nothing is left. Runs after the window's own closes and when the service closed a
    /// pane (a shell that exited).
    pub(super) fn reap_empty_tabs(&mut self) {
        if self.snapshot_mode {
            return;
        }
        self.refresh_layout();
        for tab in empty_tabs_with_siblings(&self.last_layout) {
            let _ = self.rt.call("tab.close", json!({"tab":tab,"confirm":true}));
        }
        self.refresh_layout();
        // A window tab with text not kept keeps the window; closing that tab asks first.
        if layout_is_empty(&self.last_layout) && !self.window_tabs_hold_text() {
            self.close_window = true;
            self.force_dirty = true;
        }
    }

    /// Runs a default-key command. The focused pane and active tab are the targets.
    pub(super) fn run_command(&mut self, command: Command) {
        // A window tab in front has no pane: what belongs to one is not done to the pane behind.
        if self.window_tab_front() && !self.page_allows(&command) {
            self.refused_in_page();
            return;
        }
        let focused = self.focused.clone();
        let session = self.active_session().map(str::to_owned);
        match command {
            Command::NewTab => self.new_tab(),
            Command::NewWorkspace => self.new_workspace(),
            Command::NewAgentTask => self.open_palette_for("agent.start"),
            Command::TabAt(n) => {
                let tabs = self.shown_tabs();
                if let Some(id) = tabs
                    .get(usize::from(n) - 1)
                    .and_then(|t| t["id"].as_str())
                    .map(str::to_owned)
                {
                    self.activate_tab(&id);
                }
            }
            Command::NextTab => self.step_tab(1),
            Command::PreviousTab => self.step_tab(-1),
            Command::SplitRight => self.action("pane.split", json!({"pane":focused,"dir":"right"})),
            Command::SplitDown => self.action("pane.split", json!({"pane":focused,"dir":"down"})),
            Command::NextPane => self.action(
                "pane.cycle",
                json!({"pane":focused,"direction":"next","wrap":true}),
            ),
            Command::PreviousPane => self.action(
                "pane.cycle",
                json!({"pane":focused,"direction":"previous","wrap":true}),
            ),
            Command::ClosePane => self.confirm_focused_pane_close(),
            Command::JumpToAttention if self.jump_from_inbox_projection() => {}
            Command::JumpToAttention => match self.rt.call("attention.jump", json!({})) {
                Ok(v) if v["jumped"] == false => self.confirm("No agent is waiting for you"),
                Ok(v) => {
                    // Core has moved focus; the window follows through the same confirmed focus
                    // change as a click, so keys typed meanwhile wait and reach the jumped-to pane.
                    match v["pane"].as_str() {
                        Some(pane) => self.reveal_pane(pane.to_owned()),
                        None => self.refresh_layout(),
                    }
                    self.force_dirty = true;
                }
                Err(e) => self.fail("attention.jump", &e.code, &e.message),
            },
            Command::ToggleInbox => self.show_notifications(),
            Command::ChooseLayout => self.open_layout_picker(),
            Command::MovePane => self.open_move_picker_for_focus(),
            Command::ToggleConnections => self.cx_request(super::cx::View::Quick),
            Command::OpenConnections => self.cx_request(super::cx::View::Manage),
            Command::CompactSidebar => self.compact_sidebar(),
            Command::ToggleSidebar => self.toggle_panel("sidebar"),
            Command::ToggleChanges => self.toggle_panel("changes"),
            Command::ToggleFiles => self.toggle_panel("files"),
            Command::Activity => self.toggle_panel("activity"),
            Command::OpenSettings => {
                self.set_overlay(Overlay::None);
                self.open_settings(None);
            }
            Command::ToggleFullscreen => {
                if let Some(window) = &self.window {
                    let next = window
                        .fullscreen()
                        .is_none()
                        .then_some(Fullscreen::Borderless(None));
                    window.set_fullscreen(next);
                }
            }
            Command::FontLarger | Command::FontSmaller | Command::FontReset => {
                let step = match command {
                    Command::FontLarger => "in",
                    Command::FontSmaller => "out",
                    _ => "reset",
                };
                match self.rt.call("font.adjust", json!({"step":step})) {
                    Ok(v) => {
                        // The setting is shared; reload it here without waiting for the event.
                        self.settings();
                        self.confirm(format!("Font size {}", v["size"]));
                    }
                    Err(e) => self.fail("font.adjust", &e.code, &e.message),
                }
            }
            Command::Find => self.open_find(),
            Command::Undo => self.run_user_binding("edit.undo", &Value::Null),
            Command::Redo => self.run_user_binding("edit.redo", &Value::Null),
            Command::ReopenClosed => self.reopen_last_closed(),
            Command::ZoomPane => self.toggle_zoom(),
            Command::ArrangePanes => self.arrange_panes(),
            Command::FocusPane(direction) => self.action(
                "pane.focus_directional",
                json!({"pane":focused,"direction":direction}),
            ),
            Command::PopOutPane => self.action("pane.float_toggle", json!({"pane":self.focused})),
            Command::ToggleBroadcast => match self.rt.call(
                "tab.broadcast",
                json!({"tab": (!self.tab.is_empty()).then_some(&self.tab)}),
            ) {
                Ok(v) if self.ask_protected_broadcast("tab.broadcast", &v) => {}
                Ok(reply) => {
                    self.note_action_result("tab.broadcast", &reply);
                    self.refresh_layout();
                }
                Err(e) => self.fail("tab.broadcast", &e.code, &e.message),
            },
            Command::ScrollLines(n) => self.scroll(session, json!({"lines":n})),
            Command::ScrollPages(n) => self.scroll(session, json!({"pages":n})),
            Command::ScrollTop => self.scroll(session, json!({"to":"top"})),
            Command::ScrollBottom => self.scroll(session, json!({"to":"bottom"})),
            Command::PreviousPrompt | Command::NextPrompt => {
                if let Some(session) = session {
                    let direction = if command == Command::NextPrompt {
                        "next"
                    } else {
                        "previous"
                    };
                    if let Err(e) = self.rt.call(
                        "session.prompt_jump",
                        json!({"session":session,"direction":direction}),
                    ) {
                        self.fail("session.prompt_jump", &e.code, &e.message);
                    } else {
                        self.command_jumped(&session);
                    }
                }
            }
            Command::WorkspaceSlot(n) => self.action("workspace.activate_slot", json!({"slot":n})),
        }
        self.force_dirty = true;
        self.sync();
    }

    fn scroll(&mut self, session: Option<String>, mut motion: Value) {
        if let Some(session) = session {
            motion["session"] = json!(session);
            let _ = self.rt.call("session.scroll", motion);
        }
    }

    /// Sessions that receive typed input now.
    pub(super) fn input_sessions(&self) -> Vec<String> {
        // Nothing typed in a window tab reaches a shell, whatever else is on screen.
        if self.window_tab_front() {
            return Vec::new();
        }
        let views: Vec<(&str, &str)> = self
            .views
            .iter()
            .map(|v| (v.pane.as_str(), v.session.as_str()))
            .collect();
        let selected: HashSet<&str> = self.last_layout["model"]["panes"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|p| p["selected"] == true)
            .filter_map(|p| p["id"].as_str())
            .collect();
        input_targets(&views, &selected, &self.focused)
    }

    /// Whether this pane is one of several that receive the same typing.
    pub(super) fn broadcasting(&self, pane: &str) -> bool {
        let sessions = self.input_sessions();
        sessions.len() > 1
            && self
                .views
                .iter()
                .any(|v| v.pane == pane && sessions.contains(&v.session))
    }

    pub(super) fn open_find(&mut self) {
        let Some(session) = self.active_session().map(str::to_owned) else {
            return;
        };
        let previous = self.find.take().filter(|f| f.session == session);
        self.find = Some(previous.unwrap_or(FindState {
            session,
            ..FindState::default()
        }));
        self.set_overlay(Overlay::Find);
        self.find_run(None);
    }

    pub(super) fn close_find(&mut self) {
        self.find = None;
        self.set_overlay(Overlay::None);
    }

    /// Searches the focused terminal: first match from the view, or the next/previous one from
    /// the current match.
    pub(super) fn find_run(&mut self, direction: Option<&str>) {
        let Some(find) = &self.find else {
            return;
        };
        if find.query.is_empty() {
            if let Some(find) = &mut self.find {
                find.matches = 0;
                find.index = None;
                find.hit = None;
            }
            self.force_dirty = true;
            return;
        }
        let mut params = json!({"session":find.session,"query":find.query.text,
            "case_sensitive":find.case_sensitive,"reveal":true,"direction":direction.unwrap_or("next")});
        if direction.is_some()
            && let Some(index) = find.index
        {
            params["current"] = json!(index);
        }
        let answer = self.rt.call("session.find", params);
        let Some(find) = &mut self.find else {
            return;
        };
        match answer {
            Ok(v) => {
                find.matches = v["matches"].as_u64().unwrap_or(0);
                find.index = v["index"].as_i64();
                find.hit = match (
                    v["viewport_row"].as_u64(),
                    v["match"]["start"].as_u64(),
                    v["match"]["len"].as_u64(),
                ) {
                    (Some(row), Some(start), Some(len)) => {
                        Some((row as u16, start as u16, len as u16))
                    }
                    _ => None,
                };
            }
            Err(_) => {
                find.matches = 0;
                find.index = None;
                find.hit = None;
            }
        }
        self.force_dirty = true;
    }

    /// "3/12", "No matches" or empty before typing.
    pub(super) fn find_status(&self) -> String {
        match &self.find {
            Some(f) if f.query.is_empty() => String::new(),
            Some(f) if f.matches == 0 => "No matches".into(),
            Some(f) => format!("{}/{}", f.index.map_or(0, |i| i + 1), f.matches),
            None => String::new(),
        }
    }

    /// Keys while the find bar is open. Always consumes the key.
    pub(super) fn find_key(&mut self, key: &WinitKey, base: Option<BaseKey>) {
        let mods = self.modifiers;
        let selected = self.find.as_ref().and_then(|f| f.query.line("").selected());
        if let Some(edit) = self.line_key(key, selected) {
            use field_editor::LineKey;
            self.edit_find_query(|query| match edit {
                LineKey::Paste(text) => query.insert_line(&text),
                LineKey::Edit(command) => {
                    query
                        .edit
                        .apply(&mut query.text, command, 4 * FindQuery::LIMIT);
                }
                LineKey::Consumed => {}
            });
        } else {
            match key {
                WinitKey::Named(NamedKey::Escape) => self.close_find(),
                WinitKey::Named(NamedKey::Enter) => {
                    self.find_run(Some(if mods.shift_key() { "previous" } else { "next" }));
                }
                _ if mods.alt_key() && base == Some(BaseKey::Char('c')) => {
                    if let Some(find) = &mut self.find {
                        find.case_sensitive = !find.case_sensitive;
                    }
                    self.find_run(None);
                }
                WinitKey::Character(_) | WinitKey::Named(NamedKey::Space)
                    if !mods.control_key()
                        && !mods.super_key()
                        && !text_edit::alt_shortcut(mods, text_edit::Platform::current()) =>
                {
                    let text = match key {
                        WinitKey::Character(text) => text.as_str(),
                        _ => " ",
                    };
                    self.edit_find_query(|query| query.insert_line(text));
                }
                _ => {}
            }
        }
        self.force_dirty = true;
        self.sync();
    }

    fn edit_find_query(&mut self, edit: impl FnOnce(&mut FindQuery)) {
        if let Some(find) = &mut self.find {
            let before = find.query.text.clone();
            edit(&mut find.query);
            if find.query.text != before {
                self.find_run(None);
            }
        }
    }

    pub(super) fn find_text(&mut self, text: &str) {
        self.edit_find_query(|query| query.insert_line(text));
        self.force_dirty = true;
        self.sync();
    }

    pub(super) fn find_press(&mut self, point: Point) -> bool {
        if self.overlay != Overlay::Find {
            return false;
        }
        let (rect, toggle) = chrome::find_controls(self.geometry().workspace);
        let Some(find) = &mut self.find else {
            return false;
        };
        if contains(toggle, point) {
            find.case_sensitive = !find.case_sensitive;
            self.find_run(None);
        } else if contains(rect, point) {
            let at = find.query.line(&self.preedit).hit(rect, 13.0, point[0]);
            find.query
                .edit
                .with_editor(&mut find.query.text, false, 4 * FindQuery::LIMIT, |e| {
                    e.point(at, false, self.modifiers.shift_key());
                });
        } else {
            return false;
        }
        self.force_dirty = true;
        self.sync();
        true
    }

    /// A left press while the link modifier is held: a click opens the link under it, a drag
    /// (with the move gesture) moves the pane. Which one it is is only known on release.
    pub(super) fn press_with_modifier(&mut self) {
        // In a comment's text it places the caret; it never opens a link.
        if self.composer_press() || self.cx_press() {
            return;
        }
        let pointer = self.logical_pointer();
        if self.overlay != Overlay::None {
            return;
        }
        let Some((v, pane, point)) = self.pane_at(pointer) else {
            return;
        };
        if !contains(pane.content, point) {
            return;
        }
        let (x, y) = self.geometry().terminal_cell(&pane, point);
        let (session, pane_id) = (v.session.clone(), v.pane.clone());
        self.pending_link = self.link_at(&session, x, y);
        // The banner showed the address under the pointer a moment ago: a click that would open
        // a different one (the output changed in between) is not opened.
        if let Some(super::links::Click::Target(url)) = &self.pending_link
            && !super::links::click_matches_hover(
                self.hover_link.as_ref().map(|h| h.url.as_str()),
                url,
            )
        {
            self.pending_link = None;
            self.confirm("Link changed; not opened");
        }
        if pane_move_gesture(cfg!(target_os = "macos"), mods_of(self.modifiers)) {
            self.pane_drag = Some(pane_id);
            self.pane_drag_start = Some(pointer);
            self.pane_drag_moved = false;
            self.content_drag = true;
            self.drop_preview = None;
        } else if let Some(link) = self.pending_link.take() {
            self.activate_link_click(link);
        }
    }

    /// Looks under the pointer for a link while the link modifier is held, to underline it.
    pub(super) fn update_hover_link(&mut self) {
        let busy =
            self.pane_drag.is_some() || self.resize_drag.is_some() || self.selecting.is_some();
        let found = if self.link_modifier_held()
            && self.overlay == Overlay::None
            && !self.cx_open()
            && !busy
        {
            let point = self.logical_pointer();
            self.pane_at(point)
                .filter(|(_, pane, p)| contains(pane.content, *p))
                .map(|(view, pane, p)| {
                    let (x, y) = self.geometry().terminal_cell(&pane, p);
                    (view.session.clone(), x, y)
                })
        } else {
            None
        };
        let Some(probe) = found else {
            self.clear_hover_link();
            return;
        };
        if self.link_probe.as_ref() == Some(&probe) {
            return;
        }
        self.link_probe = Some(probe.clone());
        let (session, x, y) = probe;
        let answer = self.call("session.link_at", json!({"session":session,"x":x,"y":y}));
        let spans: Vec<(u16, u16, u16)> = if answer["valid"] == true {
            answer["spans"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|s| {
                    Some((
                        s["x"].as_u64()? as u16,
                        s["y"].as_u64()? as u16,
                        s["len"].as_u64()? as u16,
                    ))
                })
                .collect()
        } else {
            Vec::new()
        };
        if spans.is_empty() {
            self.set_link_cursor(false);
            if self.hover_link.take().is_some() {
                self.force_dirty = true;
            }
        } else {
            let target = matches!(answer["kind"].as_str(), Some("osc8" | "markdown"))
                .then(|| answer["url"].as_str().map(super::links::link_target))
                .flatten();
            self.hover_link = Some(HoverLink {
                session,
                url: answer["url"].as_str().unwrap_or("").to_owned(),
                target,
                spans,
            });
            self.set_link_cursor(true);
            self.force_dirty = true;
        }
    }

    pub(super) fn clear_hover_link(&mut self) {
        self.link_probe = None;
        if self.hover_link.take().is_some() {
            self.set_link_cursor(false);
            self.force_dirty = true;
        }
    }

    fn set_link_cursor(&self, on: bool) {
        if let Some(window) = &self.window {
            window.set_cursor(if on {
                winit::window::CursorIcon::Pointer
            } else {
                winit::window::CursorIcon::Default
            });
        }
    }

    fn link_at(&self, session: &str, x: u16, y: u16) -> Option<super::links::Click> {
        let answer = self.call("session.link_at", json!({"session":session,"x":x,"y":y}));
        super::links::Click::from_reply(&answer)
    }

    /// Tab strip drag: follows the pointer and remembers the tab it is over.
    pub(super) fn update_tab_drag(&mut self) {
        let point = self.logical_pointer();
        let Some(drag) = &self.tab_drag else {
            return;
        };
        let moved = drag.moved
            || (drag.start[0] - point[0]).abs() + (drag.start[1] - point[1]).abs() >= 5.0;
        let slots = Toolbar::new(self, self.geometry().viewport[2]).tab_slots();
        let tabs = self.shown_tabs();
        let to = moved
            .then(|| tab_drop_index(&slots, point[0]))
            .flatten()
            .and_then(|id| tabs.iter().position(|t| t["id"] == id));
        if let Some(drag) = &mut self.tab_drag {
            drag.moved = moved;
            drag.to = to;
        }
        self.tab_drop_preview();
        self.force_dirty = true;
    }

    pub(super) fn finish_tab_drag(&mut self) {
        // A drag that moved nothing keeps the tab that was clicked, as a plain click does.
        let clicked = self
            .tab_drag
            .as_ref()
            .filter(|d| d.moved && d.from.is_some())
            .map(|d| d.tab.clone());
        if self.finish_tab_move() {
            self.force_dirty = true;
            self.sync();
            return;
        }
        self.drop_preview = None;
        let Some(drag) = self.tab_drag.take() else {
            return;
        };
        if let Some(tab) = clicked.filter(|tab| *tab != self.tab && !window_tabs::is_window_id(tab))
        {
            self.focus_tab(tab, None);
            self.refresh_layout();
        }
        self.force_dirty = true;
        if let (true, Some(to)) = (drag.moved, drag.to) {
            let from = self.shown_index(&drag.tab);
            if from != Some(to) {
                // A window tab is placed in the window's list; Core is told only of ordinary
                // tabs, and counts only them.
                if let Some(index) = self.move_shown_tab(&drag.tab, to) {
                    self.action("tab.reorder", json!({"tab":drag.tab,"index":index}));
                }
            }
        }
        self.sync();
    }
}

/// The tab the pointer is over, or the nearest end tab when it is past either side.
pub(super) fn tab_drop_index(slots: &[(Rect, String)], x: f32) -> Option<&str> {
    let first = slots.first()?;
    let last = slots.last()?;
    if x < first.0[0] {
        return Some(&first.1);
    }
    if x >= last.0[0] + last.0[2] {
        return Some(&last.1);
    }
    slots
        .iter()
        .find(|(rect, _)| x >= rect[0] && x < rect[0] + rect[2] + 4.0)
        .map(|(_, id)| id.as_str())
}

fn tab_has_panes(tab: &Value) -> bool {
    fn any(node: &Value) -> bool {
        node["pane"].is_string()
            || (node["type"] == "split" && (any(&node["a"]) || any(&node["b"])))
    }
    any(&tab["root"])
}

/// Tabs left without a pane, in workspaces that have another tab to show.
pub(super) fn empty_tabs_with_siblings(layout: &Value) -> Vec<String> {
    layout["model"]["workspaces"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|w| w["tabs"].as_array())
        .filter(|tabs| tabs.len() > 1)
        .flatten()
        .filter(|tab| !tab_has_panes(tab))
        .filter_map(|tab| tab["id"].as_str().map(str::to_owned))
        .collect()
}

/// No pane is left in any workspace.
pub(super) fn layout_is_empty(layout: &Value) -> bool {
    !layout["model"]["workspaces"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|w| w["tabs"].as_array())
        .flatten()
        .any(tab_has_panes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typing_goes_to_the_selected_group_only_when_the_focused_pane_is_in_it() {
        let views = [("p1", "s1"), ("p2", "s2"), ("p3", "s3")];
        let none = HashSet::new();
        assert_eq!(input_targets(&views, &none, "p2"), vec!["s2"]);
        let all: HashSet<&str> = ["p1", "p2", "p3"].into();
        assert_eq!(input_targets(&views, &all, "p2"), vec!["s1", "s2", "s3"]);
        // Selected panes elsewhere do not capture typing in an unselected one.
        let two: HashSet<&str> = ["p1", "p3"].into();
        assert_eq!(input_targets(&views, &two, "p2"), vec!["s2"]);
        // One selected pane is not a broadcast.
        let one: HashSet<&str> = ["p2"].into();
        assert_eq!(input_targets(&views, &one, "p2"), vec!["s2"]);
        // A selected pane that is not shown is left out.
        let hidden: HashSet<&str> = ["p1", "p2", "gone"].into();
        assert_eq!(input_targets(&views, &hidden, "p1"), vec!["s1", "s2"]);
        assert!(input_targets(&views, &none, "missing").is_empty());
    }

    #[test]
    fn mouse_belongs_to_the_program_unless_shift_selects() {
        assert!(mouse_goes_to_program(true, false));
        assert!(!mouse_goes_to_program(true, true));
        assert!(!mouse_goes_to_program(false, false));
        assert!(!mouse_goes_to_program(false, true));
    }

    #[test]
    fn pane_move_needs_the_platform_modifier() {
        let m = |ctrl, shift, logo| Mods {
            ctrl,
            alt: false,
            shift,
            logo,
        };
        assert!(pane_move_gesture(true, m(false, false, true)));
        assert!(!pane_move_gesture(true, m(false, false, false)));
        assert!(pane_move_gesture(false, m(true, true, false)));
        assert!(!pane_move_gesture(false, m(true, false, false)));
    }

    #[test]
    fn tab_drop_picks_the_tab_under_the_pointer_or_the_nearest_end() {
        let slots = vec![
            ([10.0, 6.0, 100.0, 39.0], "a".to_owned()),
            ([114.0, 6.0, 100.0, 39.0], "b".to_owned()),
            ([218.0, 6.0, 100.0, 39.0], "c".to_owned()),
        ];
        assert_eq!(tab_drop_index(&slots, 0.0), Some("a"));
        assert_eq!(tab_drop_index(&slots, 60.0), Some("a"));
        assert_eq!(tab_drop_index(&slots, 112.0), Some("a"));
        assert_eq!(tab_drop_index(&slots, 150.0), Some("b"));
        assert_eq!(tab_drop_index(&slots, 300.0), Some("c"));
        assert_eq!(tab_drop_index(&slots, 900.0), Some("c"));
        assert_eq!(tab_drop_index(&[], 5.0), None);
    }

    #[test]
    fn script_chords_parse_like_the_docs() {
        let (mods, key) = parse_chord("Cmd+Shift+]").unwrap();
        assert!(mods.logo && mods.shift && !mods.ctrl);
        assert_eq!(key, BaseKey::Char(']'));
        let (mods, key) = parse_chord("Ctrl+Alt+Up").unwrap();
        assert!(mods.ctrl && mods.alt);
        assert_eq!(key, BaseKey::Up);
        assert_eq!(parse_chord("F11").unwrap().1, BaseKey::F11);
        assert!(parse_chord("Cmd+Banana").is_none());
        assert!(parse_chord("Cmd+Shift").is_none());
    }

    #[test]
    fn base_keys_ignore_shift_and_case() {
        assert_eq!(
            base_key(&WinitKey::Character("}".into())),
            Some(BaseKey::Char(']'))
        );
        assert_eq!(
            base_key(&WinitKey::Character("D".into())),
            Some(BaseKey::Char('d'))
        );
        assert_eq!(
            base_key(&WinitKey::Named(NamedKey::PageUp)),
            Some(BaseKey::PageUp)
        );
        assert_eq!(
            base_key(&WinitKey::Named(NamedKey::Enter)),
            Some(BaseKey::Enter)
        );
    }
}

/// The catalogue titles of actions, read once off the UI thread. A lookup never calls the
/// service: it answers from what has arrived, or nothing yet.
#[derive(Clone, Default)]
pub(super) struct TitleCache {
    titles: std::sync::Arc<std::sync::Mutex<std::collections::HashMap<String, String>>>,
    started: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

impl TitleCache {
    pub(super) fn get(&self, action: &str) -> Option<String> {
        self.titles.try_lock().ok()?.get(action).cloned()
    }

    pub(super) fn fill_in_background(&self, rt: super::backend::Backend) {
        if cfg!(test) || self.started.swap(true, std::sync::atomic::Ordering::AcqRel) {
            return;
        }
        let cache = self.clone();
        if std::thread::Builder::new()
            .name("action-titles".into())
            .spawn(move || cache.load(&rt))
            .is_err()
        {
            self.started
                .store(false, std::sync::atomic::Ordering::Release);
        }
    }

    /// Reads the catalogue through `rt` (blocking: call it only off the UI thread).
    pub(super) fn load(&self, rt: &super::backend::Backend) {
        let Ok(listed) = rt.call("actions.list", json!({"presentation": true})) else {
            self.started
                .store(false, std::sync::atomic::Ordering::Release);
            return;
        };
        let map = listed
            .as_array()
            .or(listed["actions"].as_array())
            .into_iter()
            .flatten()
            .filter_map(|a| {
                let id = a["name"].as_str().or(a["id"].as_str())?;
                let title = a["presentation"]["title"]
                    .as_str()
                    .or(a["title"].as_str())?;
                Some((id.to_owned(), title.to_owned()))
            })
            .collect();
        *self.titles.lock().unwrap_or_else(|e| e.into_inner()) = map;
    }
}

/// Keeps an internal event for a bug report. Only the embedded build has the diagnostics bundle
/// that reads these notes; a service-only build has nowhere to put them, so it drops them (what
/// the person sees does not depend on this).
fn diagnostic_note(kind: &'static str, detail: &str) {
    #[cfg(feature = "embedded")]
    super::diagnostics::note(kind, detail);
    #[cfg(not(feature = "embedded"))]
    let _ = (kind, detail);
}
