use super::*;
use crate::clipboard::Clipboard;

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
    /// Puts the focused pane's selected text on the clipboard (nothing when nothing is selected).
    pub(super) fn copy_selection(&mut self, clipboard: &mut impl Clipboard) {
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
            WinitKey::Character(c) if c.eq_ignore_ascii_case("y") => finish(self, true),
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

/// Command+Left / Command+Right on macOS belong to the program (start / end of the line), so
/// they do not move pane focus; Command+Option+Left / Right do.
pub(super) fn command_line_edit_arrow(key: &WinitKey, mods: ModifiersState) -> bool {
    cfg!(target_os = "macos")
        && mods.super_key()
        && !mods.alt_key()
        && matches!(
            key,
            WinitKey::Named(NamedKey::ArrowLeft | NamedKey::ArrowRight)
        )
}
pub(super) fn key_sequence_expired(started: Instant, now: Instant) -> bool {
    now.saturating_duration_since(started) >= Duration::from_millis(900)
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
        WinitKey::Named(named) => match named {
            NamedKey::Space => "space".into(),
            NamedKey::Enter => "enter".into(),
            NamedKey::Tab => "tab".into(),
            NamedKey::Escape => "escape".into(),
            NamedKey::ArrowUp => "up".into(),
            NamedKey::ArrowDown => "down".into(),
            NamedKey::ArrowLeft => "left".into(),
            NamedKey::ArrowRight => "right".into(),
            NamedKey::Backspace => "backspace".into(),
            NamedKey::Delete => "delete".into(),
            NamedKey::F2 => "f2".into(),
            NamedKey::F3 => "f3".into(),
            NamedKey::F4 => "f4".into(),
            _ => return None,
        },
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
    match key {
        WinitKey::Named(NamedKey::Escape | NamedKey::Tab) => Some("exit"),
        WinitKey::Character(c) => match c.to_lowercase().as_str() {
            "h" => Some("focus.left"),
            "j" => Some("focus.down"),
            "k" => Some("focus.up"),
            "l" => Some("focus.right"),
            "d" => Some("split.right"),
            "s" => Some("split.down"),
            "z" => Some("zoom"),
            _ => None,
        },
        _ => None,
    }
}

impl App {
    /// Opens the pane search overlay with an empty query.
    pub(super) fn open_pane_search(&mut self) {
        self.query.clear();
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
            self.key_bindings = bindings;
            let actions = self.call("actions.list", json!({"presentation": true}));
            super::overlay_rows::name_bindings(&mut self.key_bindings, &actions);
            self.user_bindings = self.key_bindings.clone();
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
        self.handle_key(&KeyInput::from(&event));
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
        if self.is_quit_chord(base) {
            self.request_quit(quit::Verb::Quit);
            return;
        }
        if key == WinitKey::Named(NamedKey::Escape) && self.review_drag_cancel() {
            return self.sync();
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
            let chord = self.modifiers.super_key()
                || (self.modifiers.control_key() && !self.modifiers.alt_key());
            if chord && let WinitKey::Character(_) = &key {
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
            && let Some(base) = base
            && let Some(command) = keys::command(
                cfg!(target_os = "macos"),
                commands::mods_of(self.modifiers),
                base,
            )
            && !self.user_binding_claims(&key)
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
        let leader = if cfg!(target_os = "macos") {
            self.modifiers.super_key() && !self.modifiers.shift_key()
        } else {
            self.modifiers.control_key() && self.modifiers.shift_key()
        };
        let palette_leader = if cfg!(target_os = "macos") {
            self.modifiers.super_key() && self.modifiers.shift_key()
        } else {
            leader
        };
        if palette_leader && matches!(key,WinitKey::Character(ref c) if c.eq_ignore_ascii_case("p"))
        {
            self.set_overlay(Overlay::Palette);
            self.force_dirty = true;
            self.query.clear();
            self.reset_palette_items();
            self.selected = 0;
            self.sync();
            return;
        }
        if leader && matches!(key, WinitKey::Character(ref c) if c.eq_ignore_ascii_case("z")) {
            self.toggle_zoom();
            return;
        }
        if leader && matches!(key, WinitKey::Character(ref c) if c.eq_ignore_ascii_case("r")) {
            let _ = self
                .rt
                .call("pane.rotate_split", json!({"pane":self.focused}));
            self.refresh_layout();
            self.force_dirty = true;
            self.sync();
            return;
        }
        if palette_leader
            && matches!(key, WinitKey::Character(ref c) if c.eq_ignore_ascii_case("s"))
        {
            self.query.clear();
            self.selected = 0;
            self.overflow_first = 0;
            self.set_overlay(Overlay::Sessions);
            self.sync();
            return;
        }
        if palette_leader && matches!(key,WinitKey::Character(ref c) if c.eq_ignore_ascii_case("a"))
        {
            self.attention_focused = true;
            self.selected = 0;
            self.attention_query.clear();
            self.set_overlay(Overlay::Attention);
            self.reload_pending(true);
            self.force_dirty = true;
            self.sync();
            return;
        }
        // Dismiss the newest pop-up from the keyboard (Esc belongs to the terminal here): the
        // palette leader with Backspace, a chord nothing else uses on any platform. With no pop-up
        // up, the chord goes on to whatever else wants it.
        if palette_leader
            && self.overlay == Overlay::None
            && matches!(key, WinitKey::Named(NamedKey::Backspace))
            && let Some(popup) = self.popup_layout().first().map(|p| p.id)
        {
            self.notices.dismiss_popup(popup);
            self.force_dirty = true;
            self.sync();
            return;
        }
        if palette_leader && matches!(key,WinitKey::Character(ref c) if c.eq_ignore_ascii_case("h"))
        {
            self.open_hints();
            self.force_dirty = true;
            self.sync();
            return;
        }
        let shortcut_text = key.to_text().unwrap_or("");
        let copy_shortcut = (cfg!(target_os = "macos") && self.modifiers.super_key())
            || (!cfg!(target_os = "macos")
                && self.modifiers.control_key()
                && self.modifiers.shift_key());
        if self.overlay == Overlay::None
            && copy_shortcut
            && (shortcut_text.eq_ignore_ascii_case("c") || shortcut_text.eq_ignore_ascii_case("v"))
        {
            if shortcut_text.eq_ignore_ascii_case("c") {
                self.copy_selection(&mut crate::clipboard::RealClipboard);
            } else {
                self.handle_paste();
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
            if key == WinitKey::Named(NamedKey::Escape)
                && self.pending_key_sequence.take().is_some()
            {
                self.force_dirty = true;
                self.sync();
                return;
            }
            if let Some(chord) = key_chord(&key, self.modifiers) {
                let pending = self
                    .pending_key_sequence
                    .take()
                    .filter(|(_, at)| !key_sequence_expired(*at, Instant::now()))
                    .map(|(sequence, _)| sequence);
                let candidate = pending
                    .as_ref()
                    .map_or_else(|| chord.clone(), |prefix| format!("{prefix} {chord}"));
                match key_sequence_step(&self.user_bindings, &candidate) {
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
                            "Key sequence prefix · wait 0.9s or Esc cancels".into(),
                            Instant::now(),
                        ));
                        self.force_dirty = true;
                        self.sync();
                        return;
                    }
                    KeySequenceStep::None => {
                        let action = self
                            .user_bindings
                            .iter()
                            .find(|binding| {
                                binding["default"] == true && binding["chord"] == candidate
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
            match key {
                WinitKey::Named(NamedKey::Escape) => self.set_overlay(Overlay::None),
                WinitKey::Named(NamedKey::ArrowDown) => {
                    self.selected =
                        (self.selected + 1).min(self.search_results.len().saturating_sub(1))
                }
                WinitKey::Named(NamedKey::ArrowUp) => {
                    self.selected = self.selected.saturating_sub(1)
                }
                WinitKey::Named(NamedKey::Backspace) => {
                    self.query.pop();
                    self.selected = 0;
                    self.refresh_search_results();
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
                WinitKey::Character(ref text) if !leader => {
                    if let Some(line) = self.field_text(text) {
                        self.query.push_str(&line);
                        self.selected = 0;
                        self.refresh_search_results();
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
                WinitKey::Character(ref c) if c.eq_ignore_ascii_case("o") => {
                    if let Some(item) = self.hint_results.get(self.selected) {
                        let url = item["text"].as_str().unwrap_or("");
                        if hint_can_open(item) {
                            let _ = super::links::open_web(url);
                        }
                    }
                }
                WinitKey::Character(ref c)
                    if c.len() == 1 && c.as_bytes()[0].is_ascii_digit() && c != "0" =>
                {
                    let index = c.parse::<usize>().unwrap_or(0).saturating_sub(1);
                    if let Some(text) = self
                        .hint_results
                        .get(index)
                        .and_then(|item| item["text"].as_str())
                        .map(str::to_owned)
                    {
                        self.copy_hint(&text);
                    }
                }
                _ => {}
            }
            self.force_dirty = true;
            self.sync();
            return;
        }
        if self.overlay == Overlay::Workspaces {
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
                WinitKey::Named(NamedKey::Backspace) => {
                    self.query.pop();
                    self.selected = 0;
                }
                // A plain key press reaches the window as a key event carrying its text (the
                // platform sends a commit only for composed text), so the filter takes it here.
                WinitKey::Character(_)
                    if !self.modifiers.control_key()
                        && !self.modifiers.super_key()
                        && !self.modifiers.alt_key() =>
                {
                    if let Some(text) = input.text.as_deref().filter(|t| !t.is_empty())
                        && let Some(line) = self.field_text(text)
                    {
                        self.query.push_str(&line);
                        self.selected = 0;
                    }
                }
                WinitKey::Named(NamedKey::Space) if input.text.is_some() => {
                    self.query.push(' ');
                    self.selected = 0;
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
                WinitKey::Named(NamedKey::Backspace) => {
                    self.query.pop();
                    self.selected = 0;
                    self.overflow_first = 0;
                }
                WinitKey::Character(ref text) if self.modifiers.super_key() || leader => {
                    if text.eq_ignore_ascii_case("n") || text.eq_ignore_ascii_case("t") {
                        self.new_tab();
                    } else if let Some(index) = text
                        .parse::<usize>()
                        .ok()
                        .filter(|index| (1..=9).contains(index))
                        && let Some(tab) = tabs.get(index - 1)
                    {
                        self.activate_tab(&tab.id);
                    }
                }
                WinitKey::Character(ref text) if !self.modifiers.control_key() => {
                    if let Some(line) = self.field_text(text) {
                        self.query.push_str(&line);
                        self.selected = 0;
                        self.overflow_first = 0;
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
                keys::command(
                    cfg!(target_os = "macos"),
                    commands::mods_of(self.modifiers),
                    base,
                ) == Some(keys::Command::ToggleInbox)
            }) {
                self.show_notifications();
                return;
            }
            self.bell_key(&key);
            self.list_is_mine();
            return;
        }
        // A request card that has not taken the keys does not send the panel's to the pane.
        if self.panel_unobstructed()
            && self.panels.focus.is_some()
            && !self.modifiers.super_key()
            && !self.modifiers.control_key()
            && self.panel_key(&key)
        {
            return;
        }
        if self.overlay == Overlay::Palette {
            if self.form.is_some() {
                self.form_key(&key);
            } else if self.pending_action.is_some() {
                self.param_prompt_key(&key, leader);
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
                Some("exit") => self.window_mode = false,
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
            let motion = match key {
                WinitKey::Named(NamedKey::ArrowLeft) => Some("left"),
                WinitKey::Named(NamedKey::ArrowRight) => Some("right"),
                WinitKey::Named(NamedKey::ArrowUp) => Some("up"),
                WinitKey::Named(NamedKey::ArrowDown) => Some("down"),
                WinitKey::Named(NamedKey::Home) => Some("line_start"),
                WinitKey::Named(NamedKey::End) => Some("line_end"),
                WinitKey::Named(NamedKey::PageUp) => Some("page_up"),
                WinitKey::Named(NamedKey::PageDown) => Some("page_down"),
                WinitKey::Character(ref c) => match c.to_lowercase().as_str() {
                    "h" => Some("left"),
                    "j" => Some("down"),
                    "k" => Some("up"),
                    "l" => Some("right"),
                    _ => None,
                },
                _ => None,
            };
            if let Some(motion) = motion {
                for session in &sessions {
                    let _ = self
                        .rt
                        .call("copymode.move", json!({"session":session,"motion":motion}));
                }
            } else if let WinitKey::Character(ref c) = key {
                match c.to_lowercase().as_str() {
                    "v" => {
                        for session in &sessions {
                            let mode = if self.modifiers.control_key() {
                                "rect"
                            } else if self.modifiers.shift_key() {
                                "line"
                            } else {
                                "char"
                            };
                            let _ = self
                                .rt
                                .call("copymode.select", json!({"session":session,"mode":mode}));
                        }
                    }
                    "y" => {
                        let mut copied = Vec::new();
                        for session in &sessions {
                            if let Ok(value) =
                                self.rt.call("copymode.yank", json!({"session":session}))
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
                    _ => {}
                }
            } else if key == WinitKey::Named(NamedKey::Escape) {
                for session in &sessions {
                    let _ = self.rt.call("copymode.cancel", json!({"session":session}));
                }
                self.copy_mode = false;
                self.copy_sessions.clear();
            }
            self.force_dirty = true;
            self.sync();
            return;
        }
        if leader && key == WinitKey::Named(NamedKey::Tab) {
            self.window_mode = true;
            self.force_dirty = true;
            self.sync();
            return;
        }
        if leader {
            let mut handled = false;
            if let WinitKey::Character(ref c) = key {
                match c.to_lowercase().as_str() {
                    "d" => self.action("pane.split", json!({"pane":self.focused,"dir":"right"})),
                    "s" => self.action("pane.split", json!({"pane":self.focused,"dir":"down"})),
                    "w" => self.confirm_focused_pane_close(),
                    "z" => self.toggle_zoom(),
                    "t" => self.create_tab(json!({"workspace":self.workspace,"name":"tab"})),
                    "[" | "{" => {
                        self.switch_relative(0, -1);
                    }
                    "]" | "}" => {
                        self.switch_relative(0, 1);
                    }
                    "," => {
                        self.switch_relative(-1, 0);
                    }
                    "." => {
                        self.switch_relative(1, 0);
                    }
                    "n" => self.new_workspace(),
                    "b" => self.action("pane.balance", json!({"tab":self.tab})),
                    "r" => self.action("pane.rotate_split", json!({"pane":self.focused})),
                    "p" => self.action("pane.reopen", json!({})),
                    "0" => self.toggle_panel("activity"),
                    "/" => self.open_pane_search(),
                    "?" => self.open_keymap(),
                    "m" => self.open_palette_for("layout.master_stack"),
                    "c" => self.open_palette_for("layout.columns"),
                    "x" => self.open_palette_for("pane.swap"),
                    "v" => self.open_palette_for("pane.multifocus"),
                    "=" => self.open_palette_for("pane.resize"),
                    "+" => self.open_palette_for("pane.resize_percent"),
                    "q" => self.open_palette_for("pane.reorder"),
                    "i" => self.open_palette_for("pane.move"),
                    "a" => self.open_palette_for("tab.reorder"),
                    "u" => self.confirm_action("pane.close_others", "pane", &self.focused.clone()),
                    "e" => self.confirm_action("pane.terminate", "pane", &self.focused.clone()),
                    "h" | "j" | "k" | "l" => {
                        let direction = match c.to_lowercase().as_str() {
                            "h" => "left",
                            "j" => "down",
                            "k" => "up",
                            _ => "right",
                        };
                        self.action(
                            "pane.focus_directional",
                            json!({"pane":self.focused,"direction":direction}),
                        );
                    }
                    "y" => {
                        self.copy_sessions =
                            multifocus_copy_sessions(&self.last_layout, &self.views, &self.focused);
                        for session in &self.copy_sessions {
                            let _ = self.rt.call("copymode.enter", json!({"session":session}));
                        }
                        self.copy_mode = !self.copy_sessions.is_empty();
                        self.force_dirty = true;
                    }
                    slot if slot.len() == 1 && slot.chars().all(|ch| ('1'..='9').contains(&ch)) => {
                        if let Ok(slot) = c.parse::<u8>() {
                            self.action("workspace.activate_slot", json!({"slot":slot}));
                        }
                    }
                    _ => {}
                }
                handled = matches!(
                    c.to_lowercase().as_str(),
                    "d" | "s"
                        | "w"
                        | "z"
                        | "f"
                        | "t"
                        | "n"
                        | "["
                        | "]"
                        | "{"
                        | "}"
                        | ","
                        | "."
                        | "b"
                        | "r"
                        | "p"
                        | "m"
                        | "c"
                        | "g"
                        | "x"
                        | "v"
                        | "u"
                        | "e"
                        | "y"
                        | "h"
                        | "j"
                        | "k"
                        | "l"
                        | "="
                        | "+"
                        | "q"
                        | "i"
                        | "o"
                        | "a"
                );
                if let WinitKey::Character(ref slot) = key {
                    handled |= slot.len() == 1 && slot.chars().all(|ch| ('1'..='9').contains(&ch));
                }
            } else if let WinitKey::Named(
                NamedKey::ArrowLeft
                | NamedKey::ArrowRight
                | NamedKey::ArrowUp
                | NamedKey::ArrowDown,
            ) = key
                && !command_line_edit_arrow(&key, self.modifiers)
            {
                handled = true;
                let direction = match key {
                    WinitKey::Named(NamedKey::ArrowLeft) => "left",
                    WinitKey::Named(NamedKey::ArrowRight) => "right",
                    WinitKey::Named(NamedKey::ArrowUp) => "up",
                    _ => "down",
                };
                self.action(
                    "pane.focus_directional",
                    json!({"pane":self.focused,"direction":direction}),
                );
            } else if let WinitKey::Named(
                NamedKey::PageUp | NamedKey::PageDown | NamedKey::Home | NamedKey::End,
            ) = key
            {
                handled = true;
                match key {
                    WinitKey::Named(NamedKey::PageUp) => {
                        self.action("tab.navigate", json!({"direction":"previous"}));
                    }
                    WinitKey::Named(NamedKey::PageDown) => {
                        self.action("tab.navigate", json!({"direction":"next"}));
                    }
                    WinitKey::Named(NamedKey::Home) => self.switch_relative(-1, 0),
                    _ => self.switch_relative(1, 0),
                }
            }
            if handled {
                return;
            }
        }
        // Command is the window's key on macOS; only the line-editing keys go on to the
        // program (Command+Left/Right start/end of line, Command+Backspace kill line).
        if cfg!(target_os = "macos")
            && self.modifiers.super_key()
            && !matches!(
                key,
                WinitKey::Named(NamedKey::ArrowLeft | NamedKey::ArrowRight | NamedKey::Backspace)
            )
        {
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
            if let Some(find) = &mut self.find
                && find.query.chars().count() < 256
            {
                find.query.push_str(&t);
            }
            self.find_run(None);
            self.force_dirty = true;
            self.sync();
        } else if self.overlay == Overlay::Search {
            if let Some(line) = self.field_text(&t) {
                self.query.push_str(&line);
                self.selected = 0;
                self.refresh_search_results();
            }
            self.force_dirty = true;
            self.sync();
        } else if self.overlay == Overlay::Attention
            && self.attention_focused
            && self
                .eligible_request()
                .is_some_and(|r| r["kind"] == "prompt")
        {
            self.answer_text(&t);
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
            } else {
                self.push_palette_query(&t);
                if self.pending_action.is_none() {
                    self.refilter();
                }
            }
            self.force_dirty = true;
            self.sync();
        } else if matches!(self.overlay, Overlay::Sessions | Overlay::Workspaces) {
            if let Some(line) = self.field_text(&t) {
                self.query.push_str(&line);
                self.selected = 0;
                self.overflow_first = 0;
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
