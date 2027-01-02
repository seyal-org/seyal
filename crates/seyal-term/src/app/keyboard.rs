use super::*;
use crate::clipboard::Clipboard;

#[path = "prefix_gate.rs"]
mod prefix_gate;

/// What a key press carries that the key policy reads (see [`App::handle_key`]).
#[derive(Clone, Debug)]
pub(super) struct KeyInput {
    pub(super) logical: WinitKey,
    /// The key as if no modifier were held (`KeyEvent::key_without_modifiers`).
    pub(super) bare: WinitKey,
    pub(super) text: Option<String>,
    pub(super) repeat: bool,
}

impl From<&winit::event::KeyEvent> for KeyInput {
    fn from(event: &winit::event::KeyEvent) -> Self {
        Self {
            logical: event.logical_key.clone(),
            bare: event.key_without_modifiers(),
            text: event.text.as_ref().map(ToString::to_string),
            repeat: event.repeat,
        }
    }
}

impl App {
    pub(super) fn switch_relative(&mut self, workspace_delta: i32, tab_delta: i32) {
        self.release_review_keys();
        let Some(workspaces) = self.last_layout["model"]["workspaces"].as_array() else {
            return;
        };
        if workspaces.is_empty() {
            return;
        }
        let wi = workspaces
            .iter()
            .position(|w| w["id"] == self.workspace)
            .unwrap_or(0);
        if workspace_delta != 0 {
            let len = workspaces.len() as i32;
            let target = (wi as i32 + workspace_delta).rem_euclid(len) as usize;
            let id = workspaces[target]["id"].as_str().unwrap_or("");
            let _ = self.rt.call("workspace.activate", json!({"workspace":id}));
        } else {
            let direction = if tab_delta < 0 { "previous" } else { "next" };
            let _ = self.rt.call("tab.navigate", json!({"direction":direction}));
        }
        self.refresh_layout();
        self.pane_sizes.clear();
    }
    pub(super) fn send(&self, press: &KeyPress) {
        for session in self.input_sessions() {
            self.send_to(&session, press);
        }
    }
    pub(super) fn send_to(&self, session: &str, press: &KeyPress) {
        let key = &press.key;
        let (name, text) = match key {
            Key::Char(c) => (
                c.to_string(),
                press.text.clone().or_else(|| Some(c.to_string())),
            ),
            Key::Enter => ("Enter".into(), None),
            Key::Tab => ("Tab".into(), None),
            Key::Backspace => ("Backspace".into(), None),
            Key::Escape => ("Escape".into(), None),
            Key::Up => ("Up".into(), None),
            Key::Down => ("Down".into(), None),
            Key::Left => ("Left".into(), None),
            Key::Right => ("Right".into(), None),
            Key::Home => ("Home".into(), None),
            Key::End => ("End".into(), None),
            Key::PageUp => ("PageUp".into(), None),
            Key::PageDown => ("PageDown".into(), None),
            Key::Insert => ("Insert".into(), None),
            Key::Delete => ("Delete".into(), None),
            Key::Function(n) => (format!("F{n}"), None),
        };
        let option_as_alt = self.modifiers.alt_key() && self.option_as_alt_for_current_key();
        // What a Mac's Option composed is typed as it is (never behind ESC, ASCII or not).
        if let Some(t) =
            input::composed_option_text(press, cfg!(target_os = "macos") && !option_as_alt)
        {
            self.terminal_input("session.type_text", json!({"session":session,"text":t}));
            return;
        }
        if let Some(t) = &text
            && !press.mods.ctrl
            && !press.mods.alt
            && !press.mods.logo
        {
            self.terminal_input("session.type_text", json!({"session":session,"text":t}));
            return;
        }
        let mut params = json!({"session":session,"key":name,"ctrl":self.modifiers.control_key(),"alt":self.modifiers.alt_key(),"shift":self.modifiers.shift_key(),"logo":self.modifiers.super_key(),
            "text": if self.modifiers.alt_key() { text } else { None }});
        // Only a service with the new enabled setting needs the explicit Alt text treatment.
        if option_as_alt {
            params["option_as_alt"] = json!(true);
        }
        self.terminal_input("session.send_key", params);
    }
    /// Whether a person's own binding (or the start of one) uses this key; theirs win over defaults.
    pub(super) fn user_binding_claims(&self, key: &WinitKey) -> bool {
        if self.pending_key_sequence.is_some() {
            return true;
        }
        key_chord(key, self.modifiers).is_some_and(|chord| {
            !matches!(
                key_sequence_step(&self.user_bindings, &chord),
                KeySequenceStep::None
            )
        })
    }
    fn window_default_disabled(&self, key: &WinitKey, base: Option<keys::Key>) -> bool {
        let chord = base
            .map(|base| palette_rows::chord_string(commands::mods_of(self.modifiers), base))
            .or_else(|| key_chord(key, self.modifiers));
        chord.is_some_and(|chord| window_chord_disabled(&self.user_bindings, &chord))
    }

    /// Puts the focused pane's selected text on the clipboard (nothing when nothing is selected).
    pub(super) fn copy_selection(&mut self, clipboard: &mut impl Clipboard) {
        if self.overlay == Overlay::ChooseLayout {
            if let Some(text) = self
                .layout_picker_editable_line()
                .and_then(|line| line.selected())
            {
                self.copy_text(clipboard, "The selection", &text);
            }
            return;
        }
        // A comment being written has the selection the person means.
        if self.composer_focused() {
            if let Some(text) = self.composer_selection() {
                self.copy_text(clipboard, "The selection", &text);
            }
            return;
        }
        if let Some(session) = self.active_session() {
            let selection = self.call("session.selection", json!({"session":session}));
            if let Some(text) = selection["text"].as_str().filter(|text| !text.is_empty()) {
                self.copy_text(clipboard, "The selection", text);
            }
        }
    }

    pub(super) fn handle_paste(&mut self) {
        if self.overlay == Overlay::ChooseLayout {
            if self.layout_picker_editable_line().is_some()
                && let Ok(text) = crate::clipboard::RealClipboard.get_text()
            {
                self.layout_picker_text(&text);
            }
            return;
        }
        if self.composer_focused() {
            return self.composer_paste();
        }
        if self.cx_open() {
            return self.cx_paste();
        }
        let Some(session) = self.active_session().map(str::to_owned) else {
            return;
        };
        if let (Some(worker), Some(proxy)) = (&self.input_dispatch, self.proxy.clone()) {
            if worker.submit(move |worker| {
                let (text, result) =
                    read_paste(&session, |method, params| worker.call(method, params));
                let _ = proxy.send_event(UserEvent::PasteReady(session, text, result));
            }) {
                self.input_transition.pending = true;
            } else {
                self.input_lost("input_queue_full", "Seyal is busy");
            }
        } else {
            let (text, result) =
                read_paste(&session, |method, params| self.rt.call(method, params));
            self.finish_paste(session, text, result);
            self.sync();
        }
    }

    /// A key while the paste prompt is up. Y pastes; Enter does what the focused button says (Cancel
    /// is focused first); Tab and the arrows move focus; modifier keys alone do nothing; any other
    /// key cancels, so a stray key never pastes.
    pub(super) fn paste_key(&mut self, key: &WinitKey) {
        use super::request_layout::Target;
        let finish = |app: &mut Self, accept: bool| app.paste_finish(accept);
        match key {
            WinitKey::Named(
                NamedKey::Shift
                | NamedKey::Control
                | NamedKey::Alt
                | NamedKey::Super
                | NamedKey::Meta
                | NamedKey::CapsLock
                | NamedKey::Fn,
            ) => {}
            WinitKey::Named(
                NamedKey::Tab
                | NamedKey::ArrowLeft
                | NamedKey::ArrowRight
                | NamedKey::ArrowUp
                | NamedKey::ArrowDown,
            ) => {
                self.paste_focus = if self.paste_focus == Target::Send {
                    Target::NotNow
                } else {
                    Target::Send
                };
            }
            WinitKey::Named(NamedKey::Enter) => {
                let accept = self.paste_focus == Target::Send;
                finish(self, accept);
            }
            _ if keys::window::accepts_paste(press_of(key)) => finish(self, true),
            _ => finish(self, false),
        }
    }

    /// A press while the paste prompt is up.
    pub(super) fn paste_click(&mut self) {
        use super::request_layout::{Target, hit_at};
        let Some(summary) = &self.paste_summary else {
            return;
        };
        let [_, _, w, h] = self.geometry().viewport;
        let laid = super::paste_card::lay_out(summary, self.paste_focus, (w, h));
        match hit_at(&laid, self.logical_pointer()) {
            Some(Target::Send) => self.paste_finish(true),
            Some(Target::NotNow) => self.paste_finish(false),
            _ => {}
        }
        self.force_dirty = true;
        self.sync();
    }

    /// Ends the paste prompt: pastes when `accept`, otherwise drops the text.
    pub(super) fn paste_finish(&mut self, accept: bool) {
        self.paste_summary = None;
        let pending = self.pending_paste.take();
        let upload = self.pending_upload.take();
        self.set_overlay(Overlay::None);
        if let Some(upload) = upload {
            if accept {
                self.start_upload(upload);
            }
            return;
        }
        if let Some((session, text)) = pending
            && accept
        {
            self.confirm_paste(session, text);
        }
    }

    /// The title a pane shows, for words about it.
    pub(super) fn pane_title(&self, id: &str) -> String {
        self.last_layout["model"]["panes"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|p| p["id"] == id)
            .and_then(|p| {
                p["title_override"]
                    .as_str()
                    .filter(|t| !t.is_empty())
                    .or_else(|| p["title"].as_str().filter(|t| !t.is_empty()))
            })
            .unwrap_or("this terminal")
            .to_owned()
    }

    fn confirm_paste(&mut self, session: String, text: String) {
        if let (Some(worker), Some(proxy)) = (&self.input_dispatch, self.proxy.clone()) {
            if worker.submit(move |worker| {
                let result = seyal_client::bulk::paste(
                    &mut |method, params| worker.call(method, params),
                    &session,
                    &text,
                    true,
                );
                let _ = proxy.send_event(UserEvent::PasteReady(session, None, result));
            }) {
                self.input_transition.pending = true;
            } else {
                self.input_lost("input_queue_full", "Seyal is busy");
            }
        } else {
            let result = seyal_client::bulk::paste(
                &mut |method, params| self.rt.call(method, params),
                &session,
                &text,
                true,
            );
            self.finish_paste(session, None, result);
        }
    }

    pub(super) fn finish_paste(
        &mut self,
        session: String,
        text: Option<String>,
        result: backend::CallResult,
    ) -> bool {
        if self.active_session() != Some(session.as_str()) {
            self.input_lost(
                "focus_changed_while_pasting",
                "the focus changed while pasting",
            );
            return false;
        }
        match result {
            Ok(value) if value["needs_confirm"] == true => {
                if let Some(text) = text {
                    let reasons: Vec<String> = value["reasons"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(|r| r.as_str().map(str::to_owned))
                        .collect();
                    let pane = self.pane_title(&self.focused.clone());
                    let mut summary = super::paste_card::summarize(&text, &reasons, &pane);
                    summary.protected =
                        super::environment_tag::parse(&value["protected"]).map(|tag| tag.display);
                    self.announce(match &summary.protected {
                        Some(label) => format!(
                            "Protected target, {label}. {}",
                            super::paste_card::title(&summary)
                        ),
                        None => format!(
                            "Paste needs a check. {}",
                            super::paste_card::title(&summary)
                        ),
                    });
                    self.paste_summary = Some(summary);
                    self.paste_focus = super::request_layout::Target::NotNow;
                    self.pending_paste = Some((session, text));
                    // A persistent prompt, not a toast: it stays until answered.
                    self.set_overlay(Overlay::Paste);
                }
                // Only accept an answer typed after the confirmation is visible.
                false
            }
            Ok(_) => true,
            Err(error) => {
                self.failed("Couldn\u{2019}t paste", error.message);
                false
            }
        }
    }
}

fn read_paste(
    session: &str,
    mut call: impl FnMut(&str, Value) -> backend::CallResult,
) -> (Option<String>, backend::CallResult) {
    let mut clipboard = crate::clipboard::RealClipboard;
    let image_paste =
        call("settings.get", json!({"key":"terminal.image_paste"})).unwrap_or_default();
    let text = clipboard.get_text().ok();
    if prefer_image(
        image_paste["value"].as_str().unwrap_or("auto"),
        text.as_deref().is_some_and(|t| !t.is_empty()),
    ) && let Ok(image) = clipboard.get_image()
        && let Ok(path) = crate::clipboard::save_image(&crate::clipboard::paste_dir(), &image)
    {
        return (
            None,
            call(
                "session.paste_image",
                json!({"session":session,"path":path}),
            ),
        );
    }
    let Some(text) = text else {
        return (None, Ok(Value::Null));
    };
    let result = seyal_client::bulk::paste(&mut call, session, &text, false);
    (Some(text), result)
}

/// Whether a paste should send the clipboard image's file path. `ctrl_v` never does (the program
/// reads the clipboard itself); `path` always does when there is an image; `auto` only when the
/// clipboard holds no text, because apps that copy cells or rich text put a picture next to it.
fn prefer_image(mode: &str, has_text: bool) -> bool {
    match mode {
        "ctrl_v" => false,
        "path" => true,
        _ => !has_text,
    }
}

/// A pressed key as the key table reads it.
pub(super) fn press_of(key: &WinitKey) -> keys::window::Press<'_> {
    use keys::window::{Named, Press};
    match key {
        WinitKey::Character(c) => Press::Text(c.as_str()),
        WinitKey::Named(named) => Press::Named(match named {
            NamedKey::Tab => Named::Tab,
            NamedKey::Backspace => Named::Backspace,
            NamedKey::Escape => Named::Escape,
            NamedKey::ArrowLeft => Named::Left,
            NamedKey::ArrowRight => Named::Right,
            NamedKey::ArrowUp => Named::Up,
            NamedKey::ArrowDown => Named::Down,
            NamedKey::PageUp => Named::PageUp,
            NamedKey::PageDown => Named::PageDown,
            NamedKey::Home => Named::Home,
            NamedKey::End => Named::End,
            _ => Named::Other,
        }),
        _ => Press::Named(Named::Other),
    }
}
pub(super) fn key_sequence_expired(started: Instant, now: Instant) -> bool {
    keys::prefix::expired(started, now)
}
pub(super) enum KeySequenceStep {
    Exact(Value),
    Prefix(String),
    None,
}
/// Whether a binding is one of a key mode (`focus`, `tab`, `pane`) for a key that types: the
/// window has no key modes, so it must not swallow that key in every terminal.
fn typed_in_a_mode(binding: &Value) -> bool {
    matches!(binding["context"].as_str(), Some("focus" | "tab" | "pane"))
        && binding["chord"].as_str().is_some_and(|chord| {
            let first = chord.split(' ').next().unwrap_or("");
            first.chars().count() == 1 || first == "escape"
        })
}
pub(super) fn window_chord_disabled(bindings: &[Value], chord: &str) -> bool {
    bindings.iter().any(|binding| {
        binding["disabled"] == true && binding["context"] == "global" && binding["chord"] == chord
    })
}

pub(super) fn key_sequence_step(bindings: &[Value], candidate: &str) -> KeySequenceStep {
    let active = || {
        bindings
            .iter()
            .filter(|binding| binding["default"] == false && !typed_in_a_mode(binding))
    };
    if let Some(binding) = active().find(|binding| binding["chord"] == candidate) {
        return KeySequenceStep::Exact(binding.clone());
    }
    let prefix = format!("{candidate} ");
    if active().any(|binding| {
        binding["chord"]
            .as_str()
            .is_some_and(|chord| chord.starts_with(&prefix))
    }) {
        return KeySequenceStep::Prefix(candidate.to_owned());
    }
    KeySequenceStep::None
}
pub(super) fn key_chord(key: &WinitKey, mods: ModifiersState) -> Option<String> {
    let key = match key {
        WinitKey::Character(c) => c.chars().next()?.to_lowercase().to_string(),
        WinitKey::Named(named) => commands::binding_key_name(*named)?.to_owned(),
        _ => return None,
    };
    let mut parts: Vec<String> = Vec::new();
    if mods.control_key() {
        parts.push("ctrl".into());
    }
    if mods.alt_key() {
        parts.push("alt".into());
    }
    if mods.shift_key() {
        parts.push("shift".into());
    }
    if mods.super_key() {
        parts.push("cmd".into());
    }
    parts.push(key);
    Some(parts.join("+"))
}
pub(super) fn window_mode_action(key: &WinitKey) -> Option<&'static str> {
    use keys::window::WindowModeKey::*;
    Some(match keys::window::window_mode_key(press_of(key))? {
        Exit => "exit",
        Focus("left") => "focus.left",
        Focus("down") => "focus.down",
        Focus("up") => "focus.up",
        Focus(_) => "focus.right",
        Split("right") => "split.right",
        Split(_) => "split.down",
        Zoom => "zoom",
    })
}

impl App {
    /// Opens the pane search overlay with an empty query.
    pub(super) fn open_pane_search(&mut self) {
        self.clear_overlay_query();
        self.selected = 0;
        self.set_overlay(Overlay::Search);
        self.refresh_search_results();
    }

    /// Opens the key bindings overlay with the current bindings and their conflicts.
    pub(super) fn open_keymap(&mut self) {
        // Keep the current bindings if the read does not answer -- a slow action holding the
        // window connection returns busy, and coercing that to an empty list would both show an
        // empty keymap and wipe the active custom bindings until the next reload (#420).
        if let Some(bindings) = self.read_bindings() {
            self.user_bindings = bindings;
            self.key_bindings = self.displayed_bindings();
            let actions = self.call("actions.list", json!({"presentation": true}));
            super::overlay_rows::name_bindings(&mut self.key_bindings, &actions);
            self.warm_param_cache();
        }
        if let Some(conflicts) = self.read_answer("keys.conflicts", json!({})) {
            self.key_conflicts = conflicts["conflicts"]
                .as_array()
                .cloned()
                .unwrap_or_default();
            self.key_problems = conflicts["problems"]
                .as_array()
                .cloned()
                .unwrap_or_default();
        } else {
            self.reread_failed(super::reread::what::BINDINGS);
        }
        self.selected = 0;
        self.set_overlay(Overlay::Keymap);
    }

    /// Opens the hints overlay for what is on screen.
    pub(super) fn open_hints(&mut self) {
        self.refresh_hint_results();
        self.set_overlay(Overlay::Hints);
    }
}

impl App {
    pub(super) fn key_pressed(&mut self, event: winit::event::KeyEvent) {
        let was_picker = self.overlay == Overlay::ChooseLayout;
        self.handle_key(&KeyInput::from(&event));
        if !was_picker && self.overlay == Overlay::ChooseLayout {
            self.layout_picker_keys.hold(event.physical_key);
        }
    }

    /// Whether keys go to something of the window's own, not to the focused pane's program.
    pub(super) fn surface_has_keys(&mut self) -> bool {
        self.composer_focused()
            || self.cx_open()
            || self.chip_menu_open()
            || (self.overlay != Overlay::None
                && (self.overlay != Overlay::Attention || self.attention_focused))
            || self.strip_has_keys()
            || self.renaming_sidebar_item()
            || self.settings_open()
            || self.pending_paste.is_some()
    }

    /// What Return would act on in Sessions or the inbox.
    fn list_lit(&self) -> Option<String> {
        match self.overlay {
            Overlay::Sessions => filtered_session_tabs(self)
                .get(self.selected)
                .map(|tab| tab.id.clone()),
            Overlay::Bell => {
                let entries = self.inbox_entries();
                let entry = entries.get(self.selected)?;
                let row = self.panels.bell.get(entry.source)?;
                let act = entry.acts.get(self.inbox_act).unwrap_or(&entry.primary);
                Some(format!(
                    "{act:?} {} {} {} {} {}",
                    entry.title, row["notice_id"], row["alert_id"], row["request_id"], row["pane"]
                ))
            }
            _ => None,
        }
    }

    /// Looks at the lit row: before a frame, and before a key.
    pub(super) fn watch_list(&mut self) {
        if matches!(self.overlay, Overlay::Sessions | Overlay::Bell) {
            let now = self.list_lit();
            self.lit_list.look(now);
        }
    }

    /// The person's own key or pointer put the lit row where it is.
    pub(super) fn list_is_mine(&mut self) {
        if matches!(self.overlay, Overlay::Sessions | Overlay::Bell) {
            let now = self.list_lit();
            self.lit_list.mine(now);
        }
    }

    /// The whole key policy, on the four facts of a press it uses. Tests call this directly because
    /// a `winit::event::KeyEvent` has a platform-private field and cannot be built outside winit.
    pub(super) fn handle_key(&mut self, input: &KeyInput) {
        let key = input.logical.clone();
        if self.window_mode {
            self.arrange_input(Instant::now());
        }
        // A held key moves and edits on any surface; it never presses anything.
        if input.repeat && self.surface_has_keys() && !self.held_key_goes_on(&key) {
            return;
        }
        self.typed_before = self.last_typed_at;
        self.cx.held_key = input.repeat;
        if self.overlay == Overlay::None {
            self.last_typed_at = Some(Instant::now());
        }
        if self.popover_transition.is_some_and(|(started, opening)| {
            !opening && started.elapsed() < self.popover_span(false)
        }) {
            self.overlay = Overlay::None;
            self.popover_transition = None;
            self.force_dirty = true;
        }
        let base = commands::base_key(&input.bare).or_else(|| commands::base_key(&key));
        if self.overlay == Overlay::Quit {
            self.quit_key(&key);
            return;
        }
        if self.settings_open() && self.inspect_shortcut(input) {
            return;
        }
        if self.is_quit_chord(base) {
            self.request_quit(quit::Verb::Quit);
            return;
        }
        if self.overlay == Overlay::ChooseLayout {
            self.layout_picker_key(&key, input.text.as_deref());
            return self.sync();
        }
        if keys::window::cancels(press_of(&key))
            && (self.review_drag_cancel() || self.move_drag_cancel())
        {
            return self.sync();
        }
        if self.command_menu_key(&key) || self.waiting_key(&key, input.repeat) {
            return;
        }
        // A comment being written has its keys before any window or pane command.
        if self.composer_key(input, base) {
            return;
        }
        if self.cx_open() {
            return self.cx_input(input, base);
        }
        if self.strip_has_keys() {
            self.strip_key(&key);
            return;
        }
        if self.renaming_sidebar_item() {
            self.workspace_rename_key(&key);
            return;
        }
        if self.settings_open() {
            if self.settings_recording() {
                self.settings_record_key(&key);
                return;
            }
            if keys::window::settings_chord(commands::mods_of(self.modifiers), press_of(&key)) {
                let bare = input.bare.to_text().unwrap_or("").to_owned();
                self.settings_chord(&bare, &mut crate::clipboard::RealClipboard);
                return;
            }
            self.settings_key(&key, input.text.as_deref(), self.modifiers.shift_key());
            return;
        }
        if self.overlay == Overlay::Confirm {
            self.confirm_key(&key);
            return;
        }
        if self.overlay == Overlay::Find {
            self.find_key(&key, base);
            return;
        }
        if self.overlay == Overlay::None
            && !self.copy_mode
            && !self.window_mode
            && self.pending_paste.is_none()
            && !self.reread.bindings_loaded
            && base.is_some_and(|base| {
                keys::waits_for_keymap(keys::window::MAC, commands::mods_of(self.modifiers), base)
            })
        {
            return;
        }
        if self.overlay == Overlay::None
            && !self.copy_mode
            && !self.window_mode
            && self.pending_paste.is_none()
            && let Some(base) = base
            && let Some(command) =
                keys::command(keys::window::MAC, commands::mods_of(self.modifiers), base)
            && !self.window_default_disabled(&key, Some(base))
            && !self.user_binding_claims(&key)
            && (key == input.bare || !self.user_binding_claims(&input.bare))
        {
            // A held chord opens, closes and starts nothing more.
            if input.repeat && !repeats_command(&command) {
                return;
            }
            self.run_command(command);
            return;
        }
        // A text field's editing shortcuts (undo, redo) are not the window's.
        if self.form_takes(&key) {
            self.form_key(&key);
            self.force_dirty = true;
            self.sync();
            return;
        }
        let mac = keys::window::MAC;
        let mods = commands::mods_of(self.modifiers);
        let leader = keys::window::leader(mac, mods);
        if self.field_history_key(&key, leader) {
            return;
        }
        use keys::window::{Clip, WindowChord};
        match keys::window::window_chord(mac, mods, press_of(&key)) {
            Some(WindowChord::Palette) => {
                self.set_overlay(Overlay::Palette);
                self.force_dirty = true;
                self.clear_overlay_query();
                self.reset_palette_items();
                self.selected = 0;
                self.sync();
                return;
            }
            Some(WindowChord::RotateSplit) => {
                let _ = self
                    .rt
                    .call("pane.rotate_split", json!({"pane":self.focused}));
                self.refresh_layout();
                self.force_dirty = true;
                self.sync();
                return;
            }
            Some(WindowChord::Sessions) => {
                self.clear_overlay_query();
                self.selected = 0;
                self.overflow_first = 0;
                self.set_overlay(Overlay::Sessions);
                self.sync();
                return;
            }
            Some(WindowChord::Attention) => {
                self.attention_focused = true;
                self.selected = 0;
                self.attention_query.clear();
                self.attention_edit = Default::default();
                self.set_overlay(Overlay::Attention);
                self.reload_pending(true);
                self.force_dirty = true;
                self.sync();
                return;
            }
            // Dismiss the newest pop-up from the keyboard (Esc belongs to the terminal here).
            // With no pop-up up, the chord goes on to whatever else wants it.
            Some(WindowChord::DismissPopup) => {
                if self.overlay == Overlay::None
                    && let Some(popup) = self.popup_layout().first().map(|p| p.id)
                {
                    self.notices.dismiss_popup(popup);
                    self.force_dirty = true;
                    self.sync();
                    return;
                }
            }
            Some(WindowChord::Hints) => {
                self.open_hints();
                self.force_dirty = true;
                self.sync();
                return;
            }
            None => {}
        }
        if self.overlay == Overlay::None
            && !self.user_binding_claims(&key)
            && (key == input.bare || !self.user_binding_claims(&input.bare))
            && let Some(copy) = keys::window::command_copy(mac, mods, press_of(&key))
                .or_else(|| keys::window::command_copy(mac, mods, press_of(&input.bare)))
            && self.command_copy_key(copy)
        {
            return;
        }
        if self.overlay == Overlay::None
            && let Some(clip) = keys::window::clipboard(mac, mods, press_of(&key))
        {
            match clip {
                Clip::Copy => self.copy_selection(&mut crate::clipboard::RealClipboard),
                Clip::Paste => self.handle_paste(),
            }
            return;
        }
        if self.pending_paste.is_some() {
            self.paste_key(&key);
            self.force_dirty = true;
            self.sync();
            return;
        }
        if self.overlay == Overlay::None && !input.repeat {
            if keys::window::cancels(press_of(&key)) && self.pending_key_sequence.take().is_some() {
                self.force_dirty = true;
                self.sync();
                return;
            }
            let logical = key_chord(&key, self.modifiers);
            let bare = (key != input.bare)
                .then(|| key_chord(&input.bare, self.modifiers))
                .flatten();
            // A modifier by itself is not a step in a pending sequence.
            if logical.is_some() || bare.is_some() {
                let pending = self
                    .pending_key_sequence
                    .take()
                    .filter(|(_, at)| !key_sequence_expired(*at, Instant::now()))
                    .map(|(sequence, _)| sequence);
                let waiting = pending.clone();
                let candidate = |chord: String| match &pending {
                    Some(prefix) => format!("{prefix} {chord}"),
                    None => chord,
                };
                let logical = logical.map(candidate);
                let step = |candidate: &str| key_sequence_step(&self.user_bindings, candidate);
                let binding = logical.as_deref().map_or(KeySequenceStep::None, step);
                // Option and keyboard layouts can change the logical character. A binding
                // entered using the base key still takes precedence over a window default.
                let binding = match binding {
                    KeySequenceStep::None => bare
                        .map(candidate)
                        .as_deref()
                        .map_or(KeySequenceStep::None, step),
                    binding => binding,
                };
                let Some(binding) = self.prefix_gate(waiting.as_deref(), binding, logical.as_deref())
                else {
                    self.force_dirty = true;
                    self.sync();
                    return;
                };
                match binding {
                    KeySequenceStep::Exact(binding) => {
                        let action = binding["action"].as_str().unwrap_or("").to_owned();
                        let params = binding["params"].clone();
                        // One path runs the binding: null params become `{}`, the scope the action
                        // declares is filled in, destructive window actions ask first, and a matched
                        // chord is always consumed (never leaked on to the shell).
                        self.run_user_binding(&action, &params);
                        self.sync();
                        return;
                    }
                    KeySequenceStep::Prefix(prefix) => {
                        self.pending_key_sequence = Some((prefix, Instant::now()));
                        self.result = Some((
                            keys::prefix::waiting_text(),
                            Instant::now(),
                        ));
                        self.force_dirty = true;
                        self.sync();
                        return;
                    }
                    KeySequenceStep::None => {
                        let action = logical
                            .as_ref()
                            .and_then(|candidate| {
                                self.user_bindings.iter().find(|binding| {
                                    binding["default"] == true && binding["chord"] == *candidate
                                })
                            })
                            .and_then(|binding| binding["action"].as_str())
                            .map(str::to_owned);
                        if let Some(action) = action
                            && self.rename_focused(&action, &Value::Null)
                        {
                            self.sync();
                            return;
                        }
                    }
                }
            }
        }
        if self.overlay == Overlay::Search {
            if self.overlay_query_key(&key, input.text.as_deref()) {
                return;
            }
            match key {
                WinitKey::Named(NamedKey::Escape) => self.set_overlay(Overlay::None),
                WinitKey::Named(NamedKey::ArrowDown) => {
                    self.selected =
                        (self.selected + 1).min(self.search_results.len().saturating_sub(1))
                }
                WinitKey::Named(NamedKey::ArrowUp) => {
                    self.selected = self.selected.saturating_sub(1)
                }
                WinitKey::Named(NamedKey::Enter) => {
                    if let Some(result) = self.search_results.get(self.selected).cloned() {
                        if let Some(workspace) = result["workspace"].as_str() {
                            let _ = self
                                .rt
                                .call("workspace.activate", json!({"workspace":workspace}));
                        }
                        if let Some(tab) = result["tab"].as_str() {
                            let _ = self.rt.call("tab.activate", json!({"tab":tab}));
                        }
                        if let Some(pane) = result["pane"].as_str() {
                            let _ = self.rt.call("pane.focus", json!({"pane":pane}));
                            self.focused = pane.to_owned();
                        }
                        self.refresh_layout();
                        self.set_overlay(Overlay::None);
                    }
                }
                _ => {}
            }
            self.force_dirty = true;
            self.sync();
            return;
        }
        if self.overlay == Overlay::Hints {
            match key {
                WinitKey::Named(NamedKey::Escape) => self.set_overlay(Overlay::None),
                WinitKey::Named(NamedKey::ArrowDown) => {
                    self.selected =
                        (self.selected + 1).min(self.hint_results.len().saturating_sub(1));
                }
                WinitKey::Named(NamedKey::ArrowUp) => {
                    self.selected = self.selected.saturating_sub(1)
                }
                WinitKey::Named(NamedKey::Enter) => {
                    if let Some(text) = self
                        .hint_results
                        .get(self.selected)
                        .and_then(|item| item["text"].as_str())
                        .map(str::to_owned)
                    {
                        self.copy_hint(&text);
                    }
                }
                _ => match keys::window::hint_key(press_of(&key)) {
                    Some(keys::window::HintKey::Open) => {
                        if let Some(item) = self.hint_results.get(self.selected) {
                            let url = item["text"].as_str().unwrap_or("");
                            if hint_can_open(item) {
                                let _ = super::links::open_web(url);
                            }
                        }
                    }
                    Some(keys::window::HintKey::Copy(index)) => {
                        if let Some(text) = self
                            .hint_results
                            .get(index)
                            .and_then(|item| item["text"].as_str())
                            .map(str::to_owned)
                        {
                            self.copy_hint(&text);
                        }
                    }
                    None => {}
                },
            }
            self.force_dirty = true;
            self.sync();
            return;
        }
        if self.overlay == Overlay::Workspaces {
            if self.overlay_query_key(&key, input.text.as_deref()) {
                return;
            }
            let count = self.workspace_row_count();
            match key {
                WinitKey::Named(NamedKey::Escape) => self.set_overlay(Overlay::None),
                WinitKey::Named(NamedKey::ArrowDown) => {
                    self.selected = (self.selected + 1).min(count.saturating_sub(1));
                }
                WinitKey::Named(NamedKey::ArrowUp) => {
                    self.selected = self.selected.saturating_sub(1);
                }
                WinitKey::Named(NamedKey::Enter) => {
                    if let Some(target) = self.selected_workspace_target() {
                        self.run_workspace_target(target);
                    }
                }
                _ => {}
            }
            self.force_dirty = true;
            self.sync();
            return;
        }
        // A row that came or went under Return by itself waits (`rules`).
        if matches!(self.overlay, Overlay::Sessions | Overlay::Bell) {
            self.watch_list();
            if self.overlay == Overlay::Sessions
                && self.overlay_query_key(&key, input.text.as_deref())
            {
                return;
            }
            if !self.lit_list.moved.key(&key, self.modifiers) {
                self.force_dirty = true;
                return;
            }
        }
        if self.overlay == Overlay::Sessions {
            let tabs = filtered_session_tabs(self);
            match key {
                WinitKey::Named(NamedKey::Escape) => self.set_overlay(Overlay::None),
                WinitKey::Named(NamedKey::ArrowDown) => {
                    self.selected = (self.selected + 1).min(tabs.len().saturating_sub(1));
                    self.overflow_follow_selection();
                }
                WinitKey::Named(NamedKey::ArrowUp) => {
                    self.selected = self.selected.saturating_sub(1);
                    self.overflow_follow_selection();
                }
                WinitKey::Named(NamedKey::Enter) => {
                    if let Some(tab) = tabs.get(self.selected) {
                        self.activate_tab(&tab.id);
                    }
                }
                WinitKey::Character(ref text) if keys::window::session_modifier(mac, mods) => {
                    match keys::window::session_chord(mac, mods, text) {
                        Some(keys::window::SessionChord::NewTab) => self.new_tab(),
                        Some(keys::window::SessionChord::Tab(index)) => {
                            if let Some(tab) = tabs.get(index - 1) {
                                self.activate_tab(&tab.id);
                            }
                        }
                        None => {}
                    }
                }
                _ => {}
            }
            self.list_is_mine();
            self.force_dirty = true;
            self.sync();
            return;
        }
        if self.overlay == Overlay::Keymap {
            match key {
                WinitKey::Named(NamedKey::Escape) => self.set_overlay(Overlay::None),
                WinitKey::Named(NamedKey::ArrowDown) => {
                    self.selected =
                        (self.selected + 1).min(self.key_bindings.len().saturating_sub(1))
                }
                WinitKey::Named(NamedKey::ArrowUp) => {
                    self.selected = self.selected.saturating_sub(1)
                }
                _ => {}
            }
            self.force_dirty = true;
            self.sync();
            return;
        }
        if self.overlay == Overlay::WorkspaceMenu {
            self.workspace_menu_key(&key);
            return;
        }
        if self.overlay == Overlay::Bell {
            // The chord that opens the inbox closes it.
            if base.is_some_and(|base| {
                keys::command(keys::window::MAC, commands::mods_of(self.modifiers), base)
                    == Some(keys::Command::ToggleInbox)
            }) {
                self.show_notifications();
                return;
            }
            self.bell_key(&key);
            self.list_is_mine();
            return;
        }
        if !input.repeat
            && !self.window_mode
            && self.panel_unobstructed()
            && self.open_sidebar_row_actions(&key)
        {
            return;
        }
        // A request card that has not taken the keys does not send the panel's to the pane.
        if self.panel_unobstructed()
            && self.panels.focus.is_some()
            && keys::window::panel_gets_keys(mods)
            && self.panel_key(&key)
        {
            return;
        }
        if self.overlay == Overlay::Palette {
            if self.form.is_some() {
                self.form_key(&key);
            } else if self.pending_action.is_some() {
                self.param_prompt_key(&key, input.text.as_deref());
            } else {
                self.palette_list_key(&key, leader);
            }
            self.open_attention_if_allowed();
            self.force_dirty = true;
            self.sync();
            return;
        }
        if self.overlay == Overlay::Attention && self.attention_focused {
            self.attention_key(&key, input.repeat, leader);
            self.force_dirty = true;
            self.sync();
            return;
        }
        if self.overlay == Overlay::Attention && !self.attention_focused {
            // A notification must never consume keystrokes intended for the PTY.
        }
        if self.window_mode {
            match window_mode_action(&key) {
                Some("exit") => {
                    self.window_mode = false;
                    self.arrange_input(Instant::now());
                }
                Some(action @ ("focus.left" | "focus.down" | "focus.up" | "focus.right")) => {
                    let direction = action.strip_prefix("focus.").unwrap_or(action);
                    self.action(
                        "pane.focus_directional",
                        json!({"pane":self.focused,"direction":direction}),
                    );
                }
                Some("split.right" | "split.down") => {
                    let dir = if window_mode_action(&key) == Some("split.right") {
                        "right"
                    } else {
                        "down"
                    };
                    self.action("pane.split", json!({"pane":self.focused,"dir":dir}));
                }
                Some("zoom") => self.toggle_zoom(),
                _ => {} // Management mode consumes unbound keys; none leak to a PTY.
            }
            self.force_dirty = true;
            self.sync();
            return;
        }
        if self.copy_mode {
            let sessions = self.copy_sessions.clone();
            match keys::window::copy_mode_key(mods, press_of(&key)) {
                Some(keys::window::CopyModeKey::Move(motion)) => {
                    for session in &sessions {
                        let _ = self
                            .rt
                            .call("copymode.move", json!({"session":session,"motion":motion}));
                    }
                }
                Some(keys::window::CopyModeKey::Select(mode)) => {
                    for session in &sessions {
                        let _ = self
                            .rt
                            .call("copymode.select", json!({"session":session,"mode":mode}));
                    }
                }
                Some(keys::window::CopyModeKey::Yank) => {
                    let mut copied = Vec::new();
                    for session in &sessions {
                        if let Ok(value) = self.rt.call("copymode.yank", json!({"session":session}))
                            && let Some(text) = value["text"].as_str()
                            && !text.is_empty()
                        {
                            copied.push(text.to_owned());
                        }
                        let _ = self.rt.call("copymode.cancel", json!({"session":session}));
                    }
                    // Nothing yanked leaves the clipboard as it was.
                    if !copied.is_empty() {
                        let text = copied.join("\n");
                        if self.copy_text(
                            &mut crate::clipboard::RealClipboard,
                            "The yanked text",
                            &text,
                        ) {
                            self.confirm("Copied");
                        }
                    }
                    self.copy_mode = false;
                    self.copy_sessions.clear();
                }
                Some(keys::window::CopyModeKey::Cancel) => {
                    for session in &sessions {
                        let _ = self.rt.call("copymode.cancel", json!({"session":session}));
                    }
                    self.copy_mode = false;
                    self.copy_sessions.clear();
                }
                None => {}
            }
            self.force_dirty = true;
            self.sync();
            return;
        }
        if let Some(chord) = keys::window::pane_chord(mac, mods, press_of(&key))
            && !self.window_default_disabled(&key, base)
        {
            use keys::window::PaneAction::*;
            match chord.action {
                WindowMode => self.arrange_panes(),
                Split(dir) => self.action("pane.split", json!({"pane":self.focused,"dir":dir})),
                ClosePane => self.confirm_focused_pane_close(),
                NewTab => self.create_tab(json!({"workspace":self.workspace,"name":"tab"})),
                StepTab(delta) => self.switch_relative(0, delta),
                StepWorkspace(delta) => self.switch_relative(delta, 0),
                NewWorkspace => self.new_workspace(),
                Balance => self.action("pane.balance", json!({"tab":self.tab})),
                RotateSplit => self.action("pane.rotate_split", json!({"pane":self.focused})),
                Reopen => self.action("pane.reopen", json!({})),
                Activity => self.toggle_panel("activity"),
                PaneSearch => self.open_pane_search(),
                Keymap => self.open_keymap(),
                Palette(name) => self.open_palette_for(name),
                CloseOthers => {
                    self.confirm_action("pane.close_others", "pane", &self.focused.clone());
                }
                Terminate => self.confirm_action("pane.terminate", "pane", &self.focused.clone()),
                Focus(direction) => self.action(
                    "pane.focus_directional",
                    json!({"pane":self.focused,"direction":direction}),
                ),
                CopyMode => {
                    self.copy_sessions =
                        multifocus_copy_sessions(&self.last_layout, &self.views, &self.focused);
                    for session in &self.copy_sessions {
                        let _ = self.rt.call("copymode.enter", json!({"session":session}));
                    }
                    self.copy_mode = !self.copy_sessions.is_empty();
                    self.force_dirty = true;
                }
                WorkspaceSlot(slot) => {
                    self.action("workspace.activate_slot", json!({"slot":slot}));
                }
                NavigateTab(direction) => {
                    self.action("tab.navigate", json!({"direction":direction}));
                }
                Swallow => {}
            }
            if chord.consumed {
                return;
            }
        }
        // Command is the window's key on macOS; only the line-editing keys go on to the
        // program (Command+Left/Right start/end of line, Command+Backspace kill line).
        if keys::window::command_is_the_window_s(mac, mods, press_of(&key)) {
            return;
        }
        if self.recovery_takes(&key, input.repeat) {
            return;
        }
        let key = input::pressed_key(&key, &input.bare, self.modifiers);
        if let Some(p) = key_press(&key, self.modifiers, input.text.clone()) {
            self.send(&p);
        }
    }
}

impl App {
    pub(super) fn ime_commit(&mut self, t: String) {
        self.preedit.clear();
        if self.overlay == Overlay::ChooseLayout {
            self.layout_picker_text(&t);
            return self.sync();
        }
        if self.composer_focused() {
            return self.composer_text(&t);
        }
        // Composed text (dead keys, an input method) is a key press too: the strip swallows it.
        if self.strip_has_keys() {
            return;
        }
        if self.popover_transition.is_some_and(|(started, opening)| {
            !opening && started.elapsed() < self.popover_span(false)
        }) {
            self.overlay = Overlay::None;
            self.popover_transition = None;
            self.force_dirty = true;
        }
        if self.cx_open() {
            self.cx_text(&t);
        } else if self.settings_open() {
            self.settings_text(&t);
        } else if self.overlay == Overlay::Confirm {
            // Committed composed text goes into the typed word, as it is or not at all.
            if let Some(card) = self.confirm.as_mut()
                && let Err(why) = card.type_text(&t)
            {
                self.failed("Not added", why);
            }
            self.force_dirty = true;
            self.sync();
        } else if self.overlay == Overlay::Find {
            self.find_text(&t);
        } else if matches!(
            self.overlay,
            Overlay::Search | Overlay::Sessions | Overlay::Workspaces
        ) {
            self.overlay_query_text(&t);
            self.list_is_mine();
            self.force_dirty = true;
            self.sync();
        } else if self.overlay == Overlay::Attention && self.attention_focused {
            if self
                .eligible_request()
                .is_some_and(|r| r["kind"] == "prompt")
            {
                self.answer_text(&t);
            }
            self.force_dirty = true;
            self.sync();
        } else if self.renaming_sidebar_item() {
            self.workspace_rename_text(&t);
            self.force_dirty = true;
            self.sync();
        } else if self.overlay == Overlay::Palette {
            if self.form.is_some() {
                self.form_text(&t);
            } else if self.pick.is_some() {
                self.pick_text(&t);
            } else if self.form_prep.is_some() {
                // Loading a form: the hidden search is not edited.
            } else if self.pending_action.is_some() {
                self.overlay_query_text(&t);
            } else {
                self.type_palette_query(&t);
            }
            self.force_dirty = true;
            self.sync();
        } else if !self.copy_mode
            && (self.overlay == Overlay::None || self.overlay == Overlay::Attention)
        {
            self.last_typed_at = Some(Instant::now());
            for session in self.input_sessions() {
                self.terminal_input("session.type_text", json!({"session":session,"text":t}));
            }
        }
    }
}

/// The app commands a held chord repeats: they move, scroll or size, and change nothing else.
fn repeats_command(command: &keys::Command) -> bool {
    use keys::Command::*;
    matches!(
        command,
        NextTab
            | PreviousTab
            | NextPane
            | PreviousPane
            | FocusPane(_)
            | FontLarger
            | FontSmaller
            | ScrollLines(_)
            | ScrollPages(_)
            | ScrollTop
            | ScrollBottom
            | PreviousPrompt
            | NextPrompt
    )
}

#[cfg(test)]
mod prefer_image_tests {
    use super::prefer_image;

    #[test]
    fn auto_pastes_text_when_the_clipboard_has_both() {
        assert!(prefer_image("auto", false));
        assert!(!prefer_image("auto", true));
        assert!(prefer_image("path", true));
        assert!(!prefer_image("ctrl_v", false));
    }
}
