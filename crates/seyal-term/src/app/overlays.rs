use super::*;

impl App {
    pub(super) fn set_overlay(&mut self, next: Overlay) {
        if next == self.overlay {
            return;
        }
        if self.overlay == Overlay::Palette {
            self.palette_closed();
        }
        // Another overlay replacing the paste prompt is a Cancel: a later Y must not paste.
        if self.overlay == Overlay::Paste && next != Overlay::Paste {
            self.pending_paste = None;
            self.paste_summary = None;
        }
        if next == Overlay::None {
            *self.drawn_approval.borrow_mut() = None;
            self.attention_focused = false;
            self.attention_query.clear();
            self.attention_shown_at = None;
            // The settings view fills the window: it is shown and removed whole, never scaled.
            if self.motion_allowed()
                && !matches!(
                    self.overlay,
                    Overlay::None | Overlay::WorkspaceMenu | Overlay::Settings
                )
            {
                self.popover_transition = Some((Instant::now(), false));
            } else {
                self.overlay = Overlay::None;
                self.popover_transition = None;
            }
        } else {
            self.overlay = next;
            if next == Overlay::Attention {
                self.attention_shown_at = Some(Instant::now());
            }
            self.popover_transition = (self.motion_allowed()
                && !matches!(next, Overlay::WorkspaceMenu | Overlay::Settings))
            .then_some((Instant::now(), true));
        }
        self.force_dirty = true;
    }
    /// A click on a link in output: web links open, file links are only ever revealed, and the
    /// outcome is shown (see `links.rs`).
    pub(super) fn activate_link(&mut self, url: &str) {
        let outcome = super::links::activate(url);
        if outcome.done {
            self.confirm(outcome.text);
        } else {
            self.toast(outcome.text);
        }
        self.force_dirty = true;
    }
    /// Creates and focuses a workspace with a name Core generates.
    pub(super) fn new_workspace(&mut self) {
        self.new_workspace_named(None);
    }

    /// Creates and focuses a workspace; without a name Core generates one (quiet-harbor).
    pub(super) fn new_workspace_named(&mut self, name: Option<&str>) {
        self.set_overlay(Overlay::None);
        self.overlay = Overlay::None;
        self.popover_transition = None;
        let mut tab = json!({});
        if self.snapshot_mode {
            tab["argv"] = json!(["/bin/sh", "-i"]);
        }
        let mut workspace = json!({"focus":true,"unique_name":true});
        if let Some(name) = name {
            workspace["name"] = json!(name);
        }
        self.open_terminal(tab, Some(workspace));
        self.sync();
    }

    /// Asks for the active workspace's new name, starting from the current one.
    pub(super) fn rename_workspace_prompt(&mut self) {
        self.rename_workspace_at(&self.workspace.clone());
    }

    pub(super) fn rename_workspace_at(&mut self, id: &str) {
        let Some(name) = self.last_layout["model"]["workspaces"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|workspace| workspace["id"] == id)
            .and_then(|workspace| workspace["name"].as_str())
            .map(str::to_owned)
        else {
            return;
        };
        self.ask_sidebar_name("workspace.rename", "name", json!({"workspace":id}), name);
        self.inline_rename = Some(accessibility::NavigationTarget::Workspace(id.to_owned()));
    }

    pub(super) fn change_workspace_color(&mut self, id: &str) {
        let Some(workspace) = self.last_layout["model"]["workspaces"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|workspace| workspace["id"] == id)
        else {
            return;
        };
        let initial = workspace["color"].as_str().unwrap_or_default().to_owned();
        let mut params = json!({"workspace":id,"color":""});
        if self.saves_portable_preferences("workspace.defaults") {
            params["config"] = json!(true);
        }
        self.ask_sidebar_name("workspace.defaults", "color", params, initial);
        self.param_fields[0].optional = true;
    }

    pub(super) fn rename_pane_at(&mut self, id: &str) {
        let Some(pane) = self.last_layout["model"]["panes"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|pane| pane["id"] == id)
        else {
            return;
        };
        let title = pane["title_override"]
            .as_str()
            .map(str::to_owned)
            .or_else(|| {
                self.panels.navigator.iter().find_map(|row| match row {
                    panels::NavigatorRow::Pane(pane) if pane.id == id => Some(pane.title.clone()),
                    _ => None,
                })
            })
            .or_else(|| {
                pane["title"]
                    .as_str()
                    .filter(|title| *title != id)
                    .map(str::to_owned)
            })
            .unwrap_or_else(|| "Terminal".into());
        self.ask_sidebar_name("pane.title", "title", json!({"pane":id}), title);
        self.inline_rename = Some(accessibility::NavigationTarget::Pane(id.to_owned()));
    }

    pub(super) fn rename_tab_at(&mut self, id: &str) {
        let Some((index, tab)) = self.last_layout["model"]["workspaces"]
            .as_array()
            .into_iter()
            .flatten()
            .flat_map(|workspace| {
                workspace["tabs"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .enumerate()
            })
            .find(|(_, tab)| tab["id"] == id)
        else {
            return;
        };
        let title = tabstrip::tab_title(tab, index);
        self.ask_sidebar_name("tab.rename", "name", json!({"tab":id}), title);
        self.inline_rename = Some(accessibility::NavigationTarget::Tab(id.to_owned()));
    }

    pub(super) fn rename_focused(&mut self, action: &str, params: &Value) -> bool {
        if !params.is_null() && !params.as_object().is_some_and(|params| params.is_empty()) {
            return false;
        }
        match action {
            "workspace.rename" => self.rename_workspace_prompt(),
            "tab.rename" => self.rename_tab_at(&self.tab.clone()),
            "pane.title" => self.rename_pane_at(&self.focused.clone()),
            _ => return false,
        }
        true
    }

    #[cfg(test)]
    pub(super) fn active_workspace_name(&self) -> String {
        self.last_layout["model"]["workspaces"]
            .as_array()
            .and_then(|all| all.iter().find(|w| w["id"] == self.workspace.as_str()))
            .and_then(|w| w["name"].as_str())
            .unwrap_or("")
            .to_owned()
    }
    fn ask_sidebar_name(&mut self, action: &str, field: &str, preset: Value, initial: String) {
        self.set_overlay(Overlay::Palette);
        self.param_fields = parse_param_fields(&format!("{{{field}:string}}"));
        self.param_index = 0;
        self.param_values = preset.as_object().cloned().unwrap_or_default();
        self.pending_action = Some(action.to_owned());
        self.query = initial;
        self.selected = 0;
        self.workspace_name_selected = true;
        self.workspace_name_caret = self.query.len();
        self.popover_transition = None;
        self.inline_rename = None;
        self.force_dirty = true;
    }

    /// Where the name being edited is shown, when it is on screen: the field goes there instead
    /// of in a dialog. A name that is not visible (the compact rail, a tab of another workspace)
    /// is edited in the dialog.
    pub(super) fn inline_rename_rect(&self) -> Option<Rect> {
        let target = self.inline_rename.as_ref()?;
        let geometry = self.geometry();
        let width = geometry.viewport[2];
        match target {
            accessibility::NavigationTarget::Workspace(_) => {
                let button = Toolbar::new(self, width).workspace_button()?;
                Some([
                    button[0],
                    button[1] + 4.0,
                    button[2].max(190.0),
                    button[3] - 8.0,
                ])
            }
            accessibility::NavigationTarget::Tab(id) => {
                let sidebar = geometry
                    .left_panel
                    .filter(|_| !self.panels.tabs_titlebar && !self.panels.rail);
                if let Some(rect) = sidebar {
                    let index = self
                        .panels
                        .navigator
                        .iter()
                        .position(|row| row.target() == *target)?;
                    let layout = self.panels.sidebar_view(rect);
                    let (row, _) = layout.rows.iter().find(|(_, i)| *i == index)?;
                    let text_x = row[0] + 10.0 + 22.0 + 10.0 - 6.0;
                    return Some([
                        text_x,
                        row[1] + 4.0,
                        (row[0] + row[2] - 8.0 - text_x).max(80.0),
                        24.0,
                    ]);
                }
                let (rect, _) = Toolbar::new(self, width)
                    .tab_slots()
                    .into_iter()
                    .find(|(_, tab)| tab == id)?;
                Some([
                    rect[0] + 4.0,
                    rect[1] + 4.0,
                    (rect[2] - 8.0).max(90.0),
                    rect[3] - 8.0,
                ])
            }
            accessibility::NavigationTarget::Pane(_) => {
                let rect = geometry
                    .left_panel
                    .filter(|_| !self.panels.tabs_titlebar && !self.panels.rail)?;
                let index = self
                    .panels
                    .navigator
                    .iter()
                    .position(|row| row.target() == *target)?;
                let layout = self.panels.sidebar_view(rect);
                let (row, _) = layout.rows.iter().find(|(_, i)| *i == index)?;
                let text_x = row[0] + 24.0 + 8.0 + 18.0 + 9.0 - 6.0;
                Some([
                    text_x,
                    row[1] + 3.0,
                    (row[0] + row[2] - 8.0 - text_x).max(80.0),
                    row[3] - 6.0,
                ])
            }
            _ => None,
        }
    }

    /// True when a press on `target` follows another on it within a double click.
    pub(super) fn double_clicked_name(&mut self, target: &accessibility::NavigationTarget) -> bool {
        let now = Instant::now();
        let repeat = self.last_name_click.as_ref().is_some_and(|(at, last)| {
            last == target && now.duration_since(*at) < Duration::from_millis(400)
        });
        self.last_name_click = if repeat {
            None
        } else {
            Some((now, target.clone()))
        };
        repeat
    }

    /// Starts editing the name of `target` where it is shown.
    pub(super) fn start_inline_rename(&mut self, target: &accessibility::NavigationTarget) {
        match target {
            accessibility::NavigationTarget::Workspace(id) => self.rename_workspace_at(id),
            accessibility::NavigationTarget::Tab(id) => self.rename_tab_at(id),
            accessibility::NavigationTarget::Pane(id) => self.rename_pane_at(id),
            _ => {}
        }
        self.sync();
    }
    pub(super) fn renaming_sidebar_item(&self) -> bool {
        self.overlay == Overlay::Palette
            && self.param_fields.len() == 1
            && match self.pending_action.as_deref() {
                Some("workspace.rename") => self.param_values.contains_key("workspace"),
                Some("workspace.defaults") => self.editing_workspace_color(),
                Some("tab.rename") => self.param_values.contains_key("tab"),
                Some("pane.title") => self.param_values.contains_key("pane"),
                _ => false,
            }
    }

    pub(super) fn editing_workspace_color(&self) -> bool {
        self.pending_action.as_deref() == Some("workspace.defaults")
            && self
                .param_fields
                .first()
                .is_some_and(|field| field.name == "color")
            && self.param_values.contains_key("workspace")
    }

    pub(super) fn sidebar_edit_can_apply(&self) -> bool {
        let value = self.query.trim();
        if self.editing_workspace_color() {
            value.is_empty() || appearance::hex_color(value).is_some()
        } else {
            !value.is_empty()
        }
    }

    pub(super) fn sidebar_rename_labels(&self) -> (&'static str, &'static str) {
        match self.pending_action.as_deref() {
            Some("workspace.defaults") => (
                "Change Workspace Color",
                "Hex color (#RRGGBB). Leave blank to reset.",
            ),
            Some("pane.title") => ("Rename Pane", "Pane name"),
            Some("tab.rename") => ("Rename Tab", "Tab name"),
            _ => ("Rename Workspace", "Workspace name"),
        }
    }

    pub(super) fn workspace_rename_click(&mut self) {
        if let Some(field) = self.inline_rename_rect() {
            // The field edits in place: a press inside moves the caret, a press anywhere else
            // leaves it, which keeps the edit (or drops an empty one).
            if contains(field, self.logical_pointer()) {
                self.workspace_name_selected = false;
                self.workspace_name_caret = self.query.len();
                self.force_dirty = true;
                self.sync();
            } else {
                let keep = self.sidebar_edit_can_apply();
                self.finish_workspace_rename(keep);
            }
            return;
        }
        let [_, _, w, h] = self.geometry().viewport;
        let layout = super::popover::WorkspaceRenameLayout::new(w, h);
        let point = self.logical_pointer();
        if let Some(index) = layout.buttons.iter().position(|r| contains(*r, point)) {
            self.finish_workspace_rename(index == 1);
        } else if contains(layout.field, point) {
            self.selected = 0;
            self.workspace_name_selected = false;
            self.workspace_name_caret = self.query.len();
            self.force_dirty = true;
            self.sync();
        }
    }

    pub(super) fn finish_workspace_rename(&mut self, accept: bool) {
        if accept {
            if !self.sidebar_edit_can_apply() {
                self.selected = 0;
                self.force_dirty = true;
                self.sync();
                return;
            }
            self.accept_param_field();
        } else {
            self.pending_action = None;
            self.param_fields.clear();
            self.param_values.clear();
            self.query.clear();
            self.set_overlay(Overlay::None);
        }
        self.workspace_name_selected = false;
        self.inline_rename = None;
        self.overlay = Overlay::None;
        self.popover_transition = None;
        self.sync();
    }

    pub(super) fn workspace_rename_key(&mut self, key: &WinitKey) {
        let command = self.modifiers.super_key() || self.modifiers.control_key();
        match key {
            WinitKey::Named(NamedKey::Escape) => return self.finish_workspace_rename(false),
            WinitKey::Named(NamedKey::Enter) => {
                return self.finish_workspace_rename(self.selected != 1);
            }
            WinitKey::Named(NamedKey::Space) if self.selected != 0 => {
                return self.finish_workspace_rename(self.selected == 2);
            }
            // An inline field has no buttons to tab to: Tab keeps the name, like a click away.
            WinitKey::Named(NamedKey::Tab) if self.inline_rename_rect().is_some() => {
                let keep = self.sidebar_edit_can_apply();
                return self.finish_workspace_rename(keep);
            }
            WinitKey::Named(NamedKey::Tab) => {
                self.selected =
                    (self.selected + if self.modifiers.shift_key() { 2 } else { 1 }) % 3;
            }
            WinitKey::Named(NamedKey::Backspace | NamedKey::Delete) if self.selected == 0 => {
                if std::mem::take(&mut self.workspace_name_selected) {
                    self.query.clear();
                    self.workspace_name_caret = 0;
                } else {
                    let caret = self.workspace_name_caret;
                    if *key == WinitKey::Named(NamedKey::Backspace) {
                        let previous = self.workspace_name_previous();
                        self.query.drain(previous..caret);
                        self.workspace_name_caret = previous;
                    } else {
                        self.query.drain(caret..self.workspace_name_next());
                    }
                }
            }
            WinitKey::Named(
                named @ (NamedKey::ArrowLeft
                | NamedKey::ArrowRight
                | NamedKey::End
                | NamedKey::Home),
            ) if self.selected == 0 => {
                let selected = std::mem::take(&mut self.workspace_name_selected);
                self.workspace_name_caret = match named {
                    NamedKey::Home => 0,
                    NamedKey::End => self.query.len(),
                    NamedKey::ArrowLeft if selected => 0,
                    NamedKey::ArrowLeft => self.workspace_name_previous(),
                    NamedKey::ArrowRight if selected => self.query.len(),
                    _ => self.workspace_name_next(),
                };
            }
            WinitKey::Character(c) if command && c.eq_ignore_ascii_case("a") => {
                self.selected = 0;
                self.workspace_name_selected = true;
            }
            WinitKey::Character(c) if command && c.eq_ignore_ascii_case("v") => {
                use crate::clipboard::Clipboard;
                if let Ok(text) = crate::clipboard::RealClipboard.get_text() {
                    self.workspace_rename_text(&text);
                }
            }
            WinitKey::Character(c) if !command && self.selected == 0 => {
                self.workspace_rename_text(c);
            }
            WinitKey::Named(NamedKey::Space) if !command && self.selected == 0 => {
                self.workspace_rename_text(" ");
            }
            _ => {}
        }
        self.force_dirty = true;
        self.sync();
    }

    fn workspace_name_previous(&self) -> usize {
        self.query[..self.workspace_name_caret]
            .char_indices()
            .next_back()
            .map_or(0, |(i, _)| i)
    }

    fn workspace_name_next(&self) -> usize {
        let caret = self.workspace_name_caret;
        self.query[caret..]
            .chars()
            .next()
            .map_or(caret, |c| caret + c.len_utf8())
    }

    pub(super) fn workspace_rename_text(&mut self, text: &str) {
        if self.selected != 0 {
            return;
        }
        if std::mem::take(&mut self.workspace_name_selected) {
            self.query.clear();
            self.workspace_name_caret = 0;
        }
        // These byte bounds mirror Core's workspace name and pane title limits.
        let limit: usize = if self.pending_action.as_deref() == Some("pane.title") {
            256
        } else {
            128
        };
        let mut remaining = limit.saturating_sub(self.query.len());
        let insertion: String = text
            .chars()
            .filter(|c| !c.is_control())
            .take_while(|c| {
                if let Some(next) = remaining.checked_sub(c.len_utf8()) {
                    remaining = next;
                    true
                } else {
                    false
                }
            })
            .collect();
        self.query.insert_str(self.workspace_name_caret, &insertion);
        self.workspace_name_caret += insertion.len();
    }

    pub(super) fn confirm_action(&mut self, name: &str, target_key: &str, target: &str) {
        self.open_confirm(name, json!({ target_key: target }));
    }
    /// Asks before a destructive action runs; accepting the card runs it with `confirm: true`.
    pub(super) fn open_confirm(&mut self, name: &str, params: Value) {
        // A single pane closes through the inline strip (or at once), never through the card.
        if name == "pane.close"
            && let Some(pane) = params["pane"].as_str().map(str::to_owned)
        {
            self.pending_action = None;
            self.param_fields.clear();
            self.param_values.clear();
            self.set_overlay(Overlay::None);
            self.request_pane_close(&pane);
            return;
        }
        if name == "app.quit_all" {
            self.pending_action = None;
            self.param_fields.clear();
            self.param_values.clear();
            self.request_end_all();
            return;
        }
        // Anything the card has no words for: the registry-derived question.
        if !matches!(
            name,
            "pane.terminate"
                | "pane.close_others"
                | "tab.close"
                | "tab.close_others"
                | "workspace.close"
        ) {
            self.open_generic_confirm(name, params);
            return;
        }
        self.open_confirm_card(name, params);
    }

    /// The centred card: what a close falls back to when the pane cannot be asked in place.
    pub(super) fn open_confirm_card(&mut self, name: &str, mut params: Value) {
        // Closing a workspace's last pane closes its emptied workspace too (another remains).
        if matches!(name, "pane.close" | "pane.terminate") {
            params["close_empty_workspace"] = json!(true);
        }
        self.pending_action = None;
        self.param_fields.clear();
        self.param_values.clear();
        self.refresh_layout();
        let rt = self.rt.clone();
        let running = move |session: &str| {
            let v = rt
                .call("session.foreground", json!({"session":session}))
                .ok()?;
            (v["running"] == true)
                .then(|| v["name"].as_str().map(str::to_owned))
                .flatten()
        };
        let rt = self.rt.clone();
        let impact = move |target: &Value| rt.call("agent.close_impact", target.clone()).ok();
        let card = confirm::describe(name, &params, &self.last_layout, &running, &impact);
        // "Don't ask again" was chosen earlier for this kind and nothing is running: just do it.
        if let Some(kind) = card.remember
            && self.call("settings.get", json!({"key":format!("confirm.{kind}")}))["value"] == false
        {
            self.set_overlay(Overlay::None);
            self.overlay = Overlay::None;
            self.popover_transition = None;
            self.launch_action(card.action.clone(), card.accepted_params());
            self.force_dirty = true;
            return;
        }
        self.confirm = Some(card);
        self.set_overlay(Overlay::Confirm);
        self.force_dirty = true;
    }
    pub(super) fn confirm_key(&mut self, key: &WinitKey) {
        let paste = if cfg!(target_os = "macos") {
            self.modifiers.super_key()
        } else {
            self.modifiers.control_key() && self.modifiers.shift_key()
        };
        if paste && matches!(key, WinitKey::Character(s) if s.eq_ignore_ascii_case("v")) {
            self.confirm_paste_text();
            self.sync();
            return;
        }
        // A command chord (Cmd+letter, Ctrl+letter) never types its letter into the word field.
        let chord = self.modifiers.super_key() || self.modifiers.control_key();
        if chord && matches!(key, WinitKey::Character(_)) {
            return;
        }
        let outcome = self.confirm.as_mut().map_or(confirm::Outcome::Cancel, |c| {
            c.key(key, self.modifiers.shift_key())
        });
        match outcome {
            confirm::Outcome::Pending => self.force_dirty = true,
            confirm::Outcome::Cancel => self.close_confirm(false),
            confirm::Outcome::Accept => self.close_confirm(true),
        }
        self.sync();
    }
    /// The card's layout in logical pixels for the current window.
    pub(super) fn confirm_layout(&self) -> Option<confirm::Layout> {
        let card = self.confirm.as_ref()?;
        let [_, _, w, h] = self.geometry().viewport;
        Some(confirm::Layout::of(card, w, h))
    }
    /// A click on the card: a button runs, anywhere else does nothing.
    pub(super) fn confirm_click(&mut self) {
        let point = self.logical_pointer();
        let layout = self.confirm_layout();
        if let (Some(layout), Some(card)) = (&layout, self.confirm.as_mut())
            && card.remember.is_some()
            && layout.checkbox_at(point)
        {
            card.dont_ask = !card.dont_ask;
            self.force_dirty = true;
            self.sync();
            return;
        }
        match layout.and_then(|l| l.button_at(point)) {
            Some(0) => self.close_confirm(false),
            Some(_)
                if self
                    .confirm
                    .as_ref()
                    .is_some_and(confirm::Confirm::accept_enabled) =>
            {
                self.close_confirm(true)
            }
            Some(_) => {}
            None => {}
        }
        self.sync();
    }
    /// The pointer over a button moves the focus to it.
    pub(super) fn confirm_hover(&mut self) {
        let point = self.logical_pointer();
        let button = self.confirm_layout().and_then(|l| l.button_at(point));
        if let (Some(button), Some(c)) = (button, self.confirm.as_mut())
            && c.focus != button
            // A disabled button is never given the focus.
            && (button == 0 || c.accept_enabled())
        {
            c.focus = button;
            self.force_dirty = true;
        }
    }
    pub(super) fn close_confirm(&mut self, accept: bool) {
        let asked = self.confirm.take();
        self.set_overlay(Overlay::None);
        if accept && let Some(asked) = asked {
            if let Some(kind) = asked.remember.filter(|_| asked.dont_ask) {
                self.call(
                    "settings.set",
                    json!({"key":format!("confirm.{kind}"),"value":false}),
                );
            }
            self.launch_action(asked.action.clone(), asked.accepted_params());
        }
        self.force_dirty = true;
    }
    /// The palette reached a `confirm` parameter: the card asks instead of a text box.
    pub(super) fn confirm_if_next_is_confirm(&mut self) -> bool {
        let Some(field) = self.param_fields.get(self.param_index) else {
            return false;
        };
        if field.name != "confirm" || field.optional {
            return false;
        }
        let Some(name) = self.pending_action.clone() else {
            return false;
        };
        // A value only the person has is typed, not confirmed by a card.
        let entry = self.action_entry(&name);
        if confirm_generic::kind(entry.as_ref()) == confirm_generic::Kind::Value {
            // Everything else is asked first; the value comes last.
            if self.param_index + 1 < self.param_fields.len() {
                let mut confirm = self.param_fields.remove(self.param_index);
                confirm.hint = Some("the digest the preview showed".to_owned());
                self.param_fields.push(confirm);
            }
            return false;
        }
        self.pending_action = None;
        let params = Value::Object(std::mem::take(&mut self.param_values));
        self.param_fields.clear();
        self.open_confirm(&name, params);
        true
    }
    pub(super) fn confirm_focused_pane_close(&mut self) {
        self.request_pane_close(&self.focused.clone());
    }
    pub(super) fn accept_param_field(&mut self) {
        let Some(field) = self.param_fields.get(self.param_index).cloned() else {
            return;
        };
        if self.query.trim().is_empty() {
            if !field.optional {
                self.toast(format!("{} is required", field.name));
                return;
            }
        } else {
            let value = parse_param_value(&self.query, field.hint.as_deref());
            self.param_values.insert(field.name, value);
        }
        self.query.clear();
        self.param_index += 1;
        if self.confirm_if_next_is_confirm() {
            return;
        }
        if self.param_index >= self.param_fields.len() {
            if let Some(name) = self.pending_action.take() {
                let mut values = Value::Object(std::mem::take(&mut self.param_values));
                // Saving a visual setting from the UI follows the same path as a preset.
                if matches!(name.as_str(), "settings.set" | "settings.reset")
                    && values["client"].is_null()
                    && values["config"].is_null()
                    && self.saves_portable_preferences(&name)
                    && values["key"]
                        .as_str()
                        .is_some_and(|key| self.is_portable_setting(key))
                {
                    values["config"] = json!(true);
                }
                let values = agent_ui::shape_params(&name, values);
                self.launch_action(name, values);
            }
            self.set_overlay(Overlay::None);
        }
        self.force_dirty = true;
    }
    pub(super) fn refresh_work_page(&mut self) {
        self.work_rows.clear();
        match self.work_page {
            0 => {
                self.work_title = "Background activity · inbox reports and managed jobs".into();
                let inbox = self.call("inbox.list", json!({"include_hidden":false, "limit": 30}));
                for item in inbox["items"].as_array().into_iter().flatten().take(30) {
                    self.work_rows.push(work_inbox_line(item));
                }
                let jobs = self.call("job.list", json!({}));
                for job in jobs.as_array().into_iter().flatten().take(30) {
                    self.work_rows.push(work_job_line(job));
                }
                if self.work_rows.is_empty() {
                    self.work_rows
                        .push("No recent inbox items or managed jobs".into());
                }
            }
            1 | 2 => {
                let path = std::env::current_dir()
                    .ok()
                    .map(|p| p.to_string_lossy().into_owned())
                    .unwrap_or_default();
                let changes = self.call("changes.get", json!({"path":path}));
                if changes["error"].is_string() || changes["error"].is_object() {
                    self.work_title = "Changes unavailable".into();
                    self.work_rows.push(
                        changes["error"]["message"]
                            .as_str()
                            .or(changes["error"].as_str())
                            .unwrap_or("No repository changes available")
                            .to_owned(),
                    );
                } else if self.work_page == 1 {
                    self.work_title = format!(
                        "Changes · observed against {}",
                        changes["baseline"].as_str().unwrap_or("HEAD")
                    );
                    for file in changes["files"].as_array().into_iter().flatten().take(50) {
                        self.work_rows.push(work_change_line(file));
                    }
                    if self.work_rows.is_empty() {
                        self.work_rows.push("No observed file changes".into());
                    }
                } else {
                    self.work_title = "Review · observed diff (no decision recorded)".into();
                    let diff = changes["diff"].as_str().unwrap_or("");
                    self.work_rows = diff.lines().take(80).map(str::to_owned).collect();
                    if self.work_rows.is_empty() {
                        self.work_rows.push("No diff to review".into());
                    }
                }
            }
            _ => {}
        }
        self.selected = self.selected.min(self.work_rows.len().saturating_sub(1));
    }
    pub(super) fn refresh_search_results(&mut self) {
        if self.query.trim().is_empty() {
            self.search_results.clear();
            return;
        }
        let response = self.call("session.search", json!({"query":self.query,"limit":100}));
        self.search_results = pane_search_results(response);
        self.selected = self
            .selected
            .min(self.search_results.len().saturating_sub(1));
    }
    pub(super) fn refresh_hint_results(&mut self) {
        let mut results = Vec::new();
        let mut sessions = HashSet::new();
        for view in &self.views {
            if !sessions.insert(view.session.clone()) {
                continue;
            }
            let response = self.call("session.hints", json!({"session":view.session}));
            for item in response["items"].as_array().into_iter().flatten() {
                let mut item = item.clone();
                item["pane"] = json!(view.pane);
                results.push(item);
                if results.len() >= 128 {
                    break;
                }
            }
            if results.len() >= 128 {
                break;
            }
        }
        self.hint_results = results;
        self.selected = 0;
    }
}

pub(super) fn hint_can_open(item: &Value) -> bool {
    item["kind"] == "url" && item["text"].as_str().is_some_and(super::links::is_web)
}
pub(super) fn work_inbox_line(item: &Value) -> String {
    format!(
        "Inbox {} · {} [{}]",
        item["group"].as_str().unwrap_or("unknown"),
        item["title"].as_str().unwrap_or(""),
        item["kind"].as_str().unwrap_or("item")
    )
}
pub(super) fn work_job_line(job: &Value) -> String {
    format!(
        "Managed job {} · {} · exit {}",
        job["state"].as_str().unwrap_or("unknown"),
        job["job"].as_str().unwrap_or(""),
        job["exit"]
            .as_i64()
            .map_or("unknown".into(), |n| n.to_string())
    )
}
pub(super) fn work_change_line(file: &Value) -> String {
    format!(
        "{} {}",
        file[1].as_str().unwrap_or("?"),
        file[0].as_str().unwrap_or("")
    )
}
pub(super) fn multifocus_copy_sessions(
    layout: &Value,
    views: &[PaneView],
    focused: &str,
) -> Vec<String> {
    let selected: HashSet<&str> = layout["model"]["panes"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|p| p["selected"] == true)
        .filter_map(|p| p["id"].as_str())
        .collect();
    let sessions: Vec<String> = views
        .iter()
        .filter(|view| selected.contains(view.pane.as_str()))
        .map(|view| view.session.clone())
        .collect();
    if sessions.is_empty() {
        views
            .iter()
            .find(|view| view.pane == focused)
            .map(|view| vec![view.session.clone()])
            .unwrap_or_default()
    } else {
        sessions
    }
}
pub(super) fn pane_search_results(response: Value) -> Vec<Value> {
    response["results"]
        .as_array()
        .cloned()
        .unwrap_or_default()
        .into_iter()
        .filter(|result| result["kind"] == "pane")
        .collect()
}
pub(super) fn search_preview(result: &Value, selected: bool) -> String {
    format!(
        "{} {} · {} · {}",
        if selected { ">" } else { " " },
        result["title"]
            .as_str()
            .or(result["name"].as_str())
            .unwrap_or(""),
        result["tab_name"].as_str().unwrap_or(""),
        result["workspace_name"].as_str().unwrap_or("")
    )
}
pub(super) fn parse_param_fields(spec: &str) -> Vec<ParamField> {
    let body = spec.trim().trim_start_matches('{').trim_end_matches('}');
    split_param_fields(body)
        .into_iter()
        .filter_map(|part| {
            let part = part.trim();
            if part.is_empty() {
                return None;
            }
            let (name, hint) = part
                .split_once(':')
                .map_or((part, None), |(n, h)| (n.trim(), Some(h.trim().to_owned())));
            let optional = name.ends_with('?');
            Some(ParamField {
                name: name.trim_end_matches('?').to_owned(),
                optional,
                hint,
            })
        })
        .collect()
}
pub(super) fn split_param_fields(body: &str) -> Vec<&str> {
    let mut fields = Vec::new();
    let mut start = 0;
    let mut depth = 0i32;
    let mut quoted = false;
    let mut escaped = false;
    for (index, ch) in body.char_indices() {
        if quoted {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                quoted = false;
            }
            continue;
        }
        match ch {
            '"' => quoted = true,
            '[' | '{' | '(' | '<' => depth += 1,
            ']' | '}' | ')' | '>' => depth -= 1,
            ',' if depth == 0 => {
                fields.push(body[start..index].trim());
                start = index + ch.len_utf8();
            }
            _ => {}
        }
    }
    if start < body.len() {
        fields.push(body[start..].trim());
    }
    fields
}
pub(super) fn parse_param_value(input: &str, hint: Option<&str>) -> Value {
    let text = input.trim();
    if let Some(hint) = hint {
        let hint = hint.trim();
        if hint == "string" {
            return json!(text);
        }
        if hint == "bool" {
            return Value::Bool(matches!(
                text.to_ascii_lowercase().as_str(),
                "1" | "true" | "yes" | "on"
            ));
        }
        if (hint.starts_with("u") || hint.starts_with("i"))
            && let Ok(n) = text.parse::<i64>()
        {
            return json!(n);
        }
        if hint.starts_with('[') {
            if let Ok(v) = serde_json::from_str::<Value>(text) {
                return v;
            }
            return Value::Array(text.split_whitespace().map(|s| json!(s)).collect());
        }
    }
    if let Ok(v) = serde_json::from_str::<Value>(text) {
        v
    } else {
        json!(text)
    }
}
