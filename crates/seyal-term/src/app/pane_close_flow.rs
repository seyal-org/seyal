//! Closing a pane: what the window does with `pane_close::plan`. A pane with nothing running
//! closes at once and an undo toast offers the way back; a pane with a running program asks in
//! one strip inside the pane. Core still needs `confirm: true`; the strip or the plan sets it.

use super::*;
use pane_close::{Facts, Focus, Outcome, Plan, ToastButton};

impl App {
    /// Cmd+W, the header's close button, the palette's Close Pane: the one way a single pane closes.
    pub(super) fn request_pane_close(&mut self, pane: &str) {
        let Some(facts) = self.close_facts(pane) else {
            // Nothing is known about the pane (or it is not on screen): ask with the card
            // rather than do nothing.
            self.open_confirm_card("pane.close", json!({"pane": pane}));
            return;
        };
        let confirm_pane =
            self.call("settings.get", json!({"key":"confirm.pane"}))["value"] != false;
        match pane_close::plan(&facts, confirm_pane) {
            Plan::Now { toast } => {
                self.close_pane_now(&facts, toast);
            }
            // A second close that asks replaces the open strip (which counts as Keep).
            Plan::Ask(strip) => {
                // A strip lives in its pane: a pane that is not on screen asks with the card.
                if !self.views.iter().any(|v| v.pane == pane) {
                    self.open_confirm_card("pane.close", json!({"pane": pane}));
                    return;
                }
                self.strip = Some(*strip);
                // The question is answered from the keyboard: the asked pane takes the focus.
                if self.focused != pane {
                    self.action("pane.focus", json!({"pane": pane}));
                    self.focused = pane.to_owned();
                }
                self.force_dirty = true;
            }
        }
    }

    fn close_pane_now(&mut self, facts: &Facts, toast: Option<pane_close::Toast>) {
        self.pending_undo = toast.map(|t| (t, Instant::now()));
        let params = json!({"pane":facts.pane,"confirm":true,"close_empty_workspace":facts.closes_workspace});
        self.launch_action("pane.close".into(), params);
        // Without an event loop the action ran in place; with one, its completion shows the toast.
        if self.proxy.is_none() {
            self.finish_pane_close(true);
        }
    }

    /// The close ran: show the undo notice (unless pop-ups are off).
    pub(super) fn finish_pane_close(&mut self, ok: bool) {
        let Some((toast, asked_at)) = self.pending_undo.take() else {
            return;
        };
        // With `ui.toasts` off there is no undo toast; leader+P still reopens within Core's window.
        if ok && self.toast_mode != notices::Mode::Off && toast.secs > 0 {
            self.undo_toast = Some(pane_close::UndoToast::new(toast, asked_at));
            self.force_dirty = true;
        }
    }

    /// What the decision and the words need, from the layout and the running state.
    pub(super) fn close_facts(&mut self, pane: &str) -> Option<Facts> {
        self.refresh_layout();
        let model = &self.last_layout["model"];
        let panes = model["panes"].as_array()?;
        let this = panes.iter().find(|p| p["id"] == pane)?;
        let mut found = None;
        for w in model["workspaces"].as_array()? {
            for t in w["tabs"].as_array().into_iter().flatten() {
                let mut ids = vec![];
                collect_pane_ids(&t["root"], &mut ids);
                if ids.iter().any(|i| i == pane) {
                    found = Some((w, t, ids));
                }
            }
        }
        let (workspace, tab, ids) = found?;
        let tabs = workspace["tabs"].as_array().map_or(0, Vec::len);
        let other_workspaces: Vec<String> = model["workspaces"]
            .as_array()?
            .iter()
            .filter(|w| w["id"] != workspace["id"])
            .filter_map(|w| w["name"].as_str().map(str::to_owned))
            .collect();
        let only_pane_in_tab = ids.len() == 1;
        let panels = &self.panels;
        let agents = &self.agent_status;
        let name_of = |id: &str| {
            let cwd = panels.pane_metadata(id).and_then(|m| m.cwd.as_deref());
            let agent = agents.get(id).map(|(name, _, _)| name.as_str());
            pane_close::display_name(cwd, panes.iter().find(|p| p["id"] == id), agent)
        };
        let mut facts = Facts {
            pane: pane.to_owned(),
            name: name_of(pane),
            other_panes: {
                let mut names: Vec<String> = vec![];
                for name in ids.iter().filter(|i| *i != pane).map(|i| name_of(i)) {
                    if !names.contains(&name) {
                        names.push(name);
                    }
                }
                names
            },
            other_count: ids.len().saturating_sub(1),
            tab_name: tab["name"].as_str().unwrap_or("").to_owned(),
            only_pane_in_tab,
            other_tabs: tabs.saturating_sub(1),
            workspace_name: workspace["name"].as_str().unwrap_or("").to_owned(),
            closes_workspace: only_pane_in_tab && tabs == 1 && !other_workspaces.is_empty(),
            other_workspaces,
            cwd: this["cwd"].as_str().map(display_cwd),
            reopen_key: self.reopen_chord().unwrap_or_default(),
            ..Facts::default()
        };
        facts.undo_secs = self.call("settings.get", json!({"key":"mux.undo_close_secs"}))["value"]
            .as_u64()
            .unwrap_or(10);
        // Ask about this one pane only: the answer is exact however many panes are busy.
        let running = self
            .rt
            .call(
                "session.running",
                json!({"pane": pane, "include_ignored": true}),
            )
            .ok()?;
        for item in running["items"].as_array().into_iter().flatten() {
            if item["pane"] != pane {
                continue;
            }
            // The program actually in front, as the pane's row knows it; an agent's kind is only
            // what it was started as.
            facts.program = self
                .panels
                .pane_metadata(pane)
                .and_then(|m| m.process.clone())
                .filter(|p| !p.is_empty())
                .or_else(|| item["name"].as_str().map(str::to_owned))
                .or(Some("A program".into()));
            if item["kind"] == "agent" && item["pending_requests"].as_u64().unwrap_or(0) > 0 {
                facts.waiting_agent = item["agent"].as_str().map(str::to_owned);
            }
        }
        Some(facts)
    }

    /// The strip is shown only while its pane is. If the pane is gone or hidden (another tab),
    /// the question lapses as a Keep, so keys are never swallowed by something not on screen.
    pub(super) fn strip_visible(&mut self) -> bool {
        let shown = self
            .strip
            .as_ref()
            .is_some_and(|s| self.views.iter().any(|v| v.pane == s.pane));
        if !shown {
            self.strip = None;
        }
        shown
    }

    /// Keys belong to the strip only while its own pane has the focus; a key for another pane
    /// goes to that pane (the strip is not modal).
    pub(super) fn strip_has_keys(&mut self) -> bool {
        self.strip_visible() && self.strip.as_ref().is_some_and(|s| s.pane == self.focused)
    }

    pub(super) fn strip_key(&mut self, key: &WinitKey) {
        let shift = self.modifiers.shift_key();
        let outcome = self
            .strip
            .as_mut()
            .map_or(Outcome::Keep, |s| s.key(key, shift));
        self.finish_strip(outcome);
    }

    pub(super) fn strip_layout(&self) -> Option<pane_close::Layout> {
        let strip = self.strip.as_ref()?;
        Some(pane_close::Layout::new(self.geometry().viewport, strip))
    }

    /// A click while the dialog is open: its buttons act, a click inside it is used up, and a click
    /// on the scrim counts as Cancel (and is used up too).
    pub(super) fn strip_click(&mut self) -> bool {
        if !self.strip_visible() {
            return false;
        }
        let point = self.logical_pointer();
        let outcome = match self.strip_layout().and_then(|l| l.target(point)) {
            Some(Focus::Keep) => Outcome::Keep,
            Some(Focus::Close) => Outcome::Close,
            Some(Focus::Remember) => self
                .strip
                .as_mut()
                .map_or(Outcome::Keep, |s| s.toggle_remember()),
            None if self.strip_layout().is_some_and(|l| l.contains(point)) => Outcome::Pending,
            // A click on the scrim counts as Cancel and is used up: the dialog is modal.
            None => Outcome::Keep,
        };
        self.finish_strip(outcome);
        true
    }

    pub(super) fn strip_hover(&mut self) {
        let point = self.logical_pointer();
        let target = self.strip_layout().and_then(|l| l.target(point));
        if let (Some(target), Some(s)) = (target, self.strip.as_mut())
            && s.focus != target
        {
            s.focus = target;
            self.force_dirty = true;
        }
    }

    fn finish_strip(&mut self, outcome: Outcome) {
        match outcome {
            Outcome::Pending => {}
            Outcome::Keep => self.strip = None,
            Outcome::Close => {
                if let Some(strip) = self.strip.take() {
                    if strip.dont_ask {
                        self.call("settings.set", json!({"key":"confirm.pane","value":false}));
                    }
                    if strip.action == "pane.close" {
                        self.pending_undo = strip.toast.clone().map(|t| (t, Instant::now()));
                    }
                    self.launch_action(strip.action.clone(), strip.params.clone());
                    if self.proxy.is_none() && strip.action == "pane.close" {
                        self.finish_pane_close(true);
                    }
                }
            }
        }
        self.force_dirty = true;
        self.sync();
    }

    /// Prefer a working custom sequence. When the default was claimed by another action,
    /// there is no default hint to display.
    pub(super) fn reopen_chord(&self) -> Option<String> {
        use keyboard::{KeySequenceStep, key_sequence_step};
        let is_reopen = |binding: &Value| {
            matches!(
                binding["action"].as_str(),
                Some("pane.reopen" | "closed.reopen_last")
            )
        };
        if let Some(chord) = self
            .user_bindings
            .iter()
            .filter(|binding| binding["default"] == false && is_reopen(binding))
            .filter_map(|binding| binding["chord"].as_str())
            .find(|chord| {
                matches!(
                    key_sequence_step(&self.user_bindings, chord),
                    KeySequenceStep::Exact(binding)
                        if is_reopen(&binding)
                ) && chord.match_indices(' ').all(|(end, _)| {
                    matches!(
                        key_sequence_step(&self.user_bindings, &chord[..end]),
                        KeySequenceStep::Prefix(_)
                    )
                })
            })
        {
            return Some(kit::format_chord(chord, kit::MAC));
        }
        let (mods, key) = keys::chord_of_command(kit::MAC, keys::Command::ReopenClosed)?;
        let chord = palette_rows::chord_string(mods, key);
        matches!(
            key_sequence_step(&self.user_bindings, &chord),
            KeySequenceStep::None
        )
        .then(|| kit::format_chord(&chord, kit::MAC))
    }

    pub(super) fn toast_layout(&self) -> Option<pane_close::ToastLayout> {
        let toast = self.undo_toast.as_ref()?;
        Some(pane_close::ToastLayout::new(
            self.geometry().workspace,
            toast.toast.can_undo,
            &toast.toast.body,
            self.toast_undo_chord(toast).as_deref(),
        ))
    }

    pub(super) fn toast_undo_chord(&self, toast: &pane_close::UndoToast) -> Option<String> {
        if toast.edit.is_some() {
            return self
                .user_bindings
                .iter()
                .filter(|binding| binding["action"] == "edit.undo" && binding["params"].is_object())
                .filter_map(|binding| binding["chord"].as_str())
                .next()
                .map(|chord| kit::format_chord(chord, kit::MAC));
        }
        self.reopen_chord()
    }

    pub(super) fn offer_layout_undo(&mut self, name: &str, revision: u64) {
        if self.toast_mode == notices::Mode::Off {
            return;
        }
        let mut toast = pane_close::UndoToast::new(
            pane_close::Toast {
                title: format!("Deleted “{}”", text_safe::clean(name)),
                body: String::new(),
                can_undo: true,
                pane: String::new(),
                secs: 10,
            },
            Instant::now(),
        );
        toast.edit = Some((revision, self.rt.restarts()));
        self.undo_toast = Some(toast);
        self.force_dirty = true;
    }

    pub(super) fn undo_toast_action(&mut self) {
        if let Some((revision, generation)) = self.undo_toast.as_ref().and_then(|toast| toast.edit)
        {
            self.undo_toast = None;
            if self.rt.restarts() == generation {
                self.launch_action("edit.undo".into(), json!({"expected_revision":revision}));
            }
        } else {
            self.undo_reopen();
        }
    }

    /// Undo: Core reopens the most recently closed pane. Says so when that is a different pane
    /// than this toast's, and when the window has passed.
    pub(super) fn undo_reopen(&mut self) {
        let wanted = self.undo_toast.take().map(|t| t.toast.pane);
        let message = match self.rt.call("pane.reopen", json!({})) {
            Ok(reopened) => wanted
                .zip(reopened["pane"].as_str().map(str::to_owned))
                .filter(|(want, got)| want != got)
                .map(|_| "Reopened the most recently closed pane, which is a different one"),
            Err(_) => Some("Too late: the pane can no longer be reopened"),
        };
        if let Some(message) = message {
            self.result = Some((message.into(), Instant::now()));
        }
        self.request_layout();
    }

    /// A click on the undo toast: Undo brings the pane back, Dismiss hides it. Returns whether the
    /// click was on the toast.
    pub(super) fn toast_click(&mut self) -> bool {
        let point = self.logical_pointer();
        let Some(layout) = self.toast_layout().filter(|l| l.contains(point)) else {
            return false;
        };
        match layout.hit(point) {
            Some(ToastButton::Undo) => {
                self.undo_toast_action();
            }
            Some(ToastButton::Dismiss) => {
                if self.motion_allowed() {
                    if let Some(toast) = &mut self.undo_toast {
                        toast.dismissed.get_or_insert_with(Instant::now);
                    }
                } else {
                    self.undo_toast = None;
                }
            }
            None => {}
        }
        self.force_dirty = true;
        true
    }

    /// Expires the toast when its time is up; true while it is still fading or waiting.
    pub(super) fn toast_tick(&mut self, now: Instant) {
        self.recently_closed_tick(now);
        if self.undo_toast.as_ref().is_some_and(|t| t.expired(now)) {
            self.undo_toast = None;
            self.force_dirty = true;
        }
    }

    /// Frames are only needed during the fade.
    pub(super) fn toast_fading(&self, now: Instant) -> bool {
        self.motion_allowed()
            && (self
                .undo_toast
                .as_ref()
                .is_some_and(|t| t.remaining(now) < pane_close::FADE || t.animating(now))
                || self.notices.arriving(self.toast_mode, now, motion::TOAST))
    }

    pub(super) fn toast_wake(&self, now: Instant) -> Option<Instant> {
        let toast = self
            .undo_toast
            .as_ref()
            .and_then(|toast| toast.next_change(now))
            .map(|at| {
                // Wake at the start of the fade, then the fade itself runs frames.
                at.checked_sub(pane_close::FADE)
                    .filter(|s| *s > now)
                    .unwrap_or(at)
            });
        toast
            .into_iter()
            .chain(self.recently_closed_wake(now))
            .min()
    }
}

fn collect_pane_ids(node: &Value, out: &mut Vec<String>) {
    if let Some(id) = node["pane"].as_str() {
        out.push(id.to_owned());
    }
    for child in ["a", "b"] {
        if node[child].is_object() {
            collect_pane_ids(&node[child], out);
        }
    }
}
