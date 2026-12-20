//! Closing the window and quitting: when to ask, what to ask, and what each answer does.
//!
//! Closing the window (the red button) and quitting (Cmd+Q) share one rule: ask only when
//! something running would be lost, and then ask once, in one dialog. Keeping everything running
//! is the window simply closing (the service keeps the shells); stopping everything is Core's
//! `app.quit_all` with `confirm: true`.

use super::*;

/// What closing or quitting should do, before any dialog is drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Decision {
    /// Ask in the dialog.
    Ask,
    /// Close the window and leave everything running; `notice` says whether the first-time
    /// "still running in the background" notice may be shown.
    Keep { notice: bool },
    /// End everything (nothing would be lost, or the person chose "always stop").
    Stop,
}

/// The `quit.behavior` setting and what is running decide. Only an agent that is working or
/// waiting, or a pending request, makes "stop" ask; an idle terminal never asks anything.
pub(super) fn decide(verb: quit::Verb, behavior: &str, running: &Value) -> Decision {
    let any = quit::running_count(running) > 0;
    match behavior {
        "keep" => Decision::Keep { notice: false },
        "stop" if quit::needs_attention(running) => Decision::Ask,
        "stop" => Decision::Stop,
        _ if any => Decision::Ask,
        // Nothing running: quitting ends the idle shells (nothing is lost, so nothing is asked and
        // there is no notice because nothing stays running); closing the window leaves them.
        _ if verb == quit::Verb::Quit => Decision::Stop,
        _ => Decision::Keep { notice: true },
    }
}

/// What the first background close says, in the system's notification centre.
pub(super) const NOTICE: (&str, &str) = (
    "Seyal is still running in the background",
    "Idle terminals are kept. Open Seyal from the Dock to continue.",
);

impl App {
    /// Cmd+Q (macOS). A second press while the dialog is open never means yes: the dialog's own
    /// key handling runs first and ignores it.
    /// `base` is the key as if no modifier were held, so a layout whose Q is on another label
    /// (or a dead-key layout) still reaches it.
    pub(super) fn is_quit_chord(&self, base: Option<super::keys::Key>) -> bool {
        cfg!(target_os = "macos")
            && self.modifiers.super_key()
            && !self.modifiers.shift_key()
            && base == Some(super::keys::Key::Char('q'))
    }

    /// The window's close button (or the menu's Quit while it is mapped to closing).
    pub(super) fn window_close_requested(&mut self, el: &ActiveEventLoop) {
        // A window that hosts its own runtime (`--local`) takes its shells with it: nothing to ask.
        if !self.rt.is_remote() && !self.snapshot_mode {
            el.exit();
            return;
        }
        self.request_quit(quit::Verb::Close);
    }

    pub(super) fn request_quit(&mut self, verb: quit::Verb) {
        if self.quit.is_some() {
            return;
        }
        let behavior = self.call("settings.get", json!({"key":"quit.behavior"}))["value"]
            .as_str()
            .unwrap_or("ask")
            .to_owned();
        let Ok(running) = self.rt.call("session.running", json!({})) else {
            // Cannot tell what is running: close the window and leave things as they are.
            self.close_window = true;
            return;
        };
        match decide(verb, &behavior, &running) {
            Decision::Keep { notice } => {
                if notice {
                    self.show_background_notice();
                }
                self.close_window = true;
            }
            Decision::Stop => self.stop_everything(),
            Decision::Ask => {
                self.refresh_layout();
                let requests = self
                    .rt
                    .call("attention.list", json!({}))
                    .unwrap_or_default();
                self.quit = Some(self.describe_quit(verb, &running, &requests));
                // A dialog still fading out from a cancel is replaced, not reused.
                if self.overlay == Overlay::Quit {
                    self.overlay = Overlay::None;
                }
                self.set_overlay(Overlay::Quit);
            }
        }
        self.force_dirty = true;
    }

    /// The dialog's content, with each pane's folder from the panel metadata where it has one.
    pub(super) fn describe_quit(
        &self,
        verb: quit::Verb,
        running: &Value,
        requests: &Value,
    ) -> quit::Dialog {
        quit::describe_with(verb, running, &self.last_layout, requests, &|pane| {
            self.panels.pane_metadata(pane)?.cwd.clone()
        })
    }

    fn stop_everything(&mut self) {
        self.launch_action("app.quit_all".into(), json!({"confirm": true}));
    }

    /// The first background close: one system notification, ever, unless notifications are off.
    /// Returns the text when it is due (the caller shows it).
    pub(super) fn background_notice(&mut self) -> Option<(&'static str, &'static str)> {
        let channel = self.call("settings.get", json!({"key":"notify.channel"}));
        if channel["value"] == "off" {
            return None;
        }
        let claim = self.call("notice.claim", json!({"notice":"background"}));
        (claim["first"] == true).then_some(NOTICE)
    }

    fn show_background_notice(&mut self) {
        #[cfg(feature = "embedded")]
        if let Some((title, body)) = self.background_notice() {
            notify::show_now(title, body);
        }
    }

    pub(super) fn quit_key(&mut self, key: &WinitKey) {
        let (shift, command) = (self.modifiers.shift_key(), self.modifiers.super_key());
        let outcome = self
            .quit
            .as_mut()
            .map_or(quit::Outcome::Cancel, |d| d.key(key, shift, command));
        self.finish_quit(outcome);
    }

    pub(super) fn quit_layout(&self) -> Option<quit::Layout> {
        let dialog = self.quit.as_ref()?;
        let [_, _, w, h] = self.geometry().viewport;
        Some(quit::Layout::new(w, h, dialog))
    }

    pub(super) fn quit_click(&mut self) {
        let point = self.logical_pointer();
        let target = self.quit_layout().and_then(|l| l.target(point));
        let outcome = match target {
            Some(quit::Focus::Keep) => quit::Outcome::Keep,
            Some(quit::Focus::Stop) => quit::Outcome::Stop,
            Some(quit::Focus::Settings) => quit::Outcome::Settings,
            Some(quit::Focus::Cancel) => quit::Outcome::Cancel,
            None => quit::Outcome::Pending,
        };
        self.finish_quit(outcome);
    }

    /// The pointer over a button moves the focus to it.
    pub(super) fn quit_hover(&mut self) {
        let point = self.logical_pointer();
        let target = self.quit_layout().and_then(|l| l.target(point));
        if let (Some(target), Some(d)) = (target, self.quit.as_mut())
            && d.focus != target
        {
            d.focus = target;
            self.force_dirty = true;
        }
    }

    pub(super) fn finish_quit(&mut self, outcome: quit::Outcome) {
        match outcome {
            quit::Outcome::Pending => {}
            quit::Outcome::Cancel => self.close_quit_dialog(),
            quit::Outcome::Keep => {
                self.close_quit_dialog();
                self.close_window = true;
            }
            quit::Outcome::Stop => {
                // Read again: a request or an agent that needs you may have arrived while the
                // dialog was open. Then it is shown first and nothing is stopped. If the
                // state cannot be read, nothing is stopped either.
                if let Some(shown) = self.quit.clone() {
                    let Some(running) = self.read_running() else {
                        self.result = Some((
                            "Could not check what is running, so nothing was stopped".into(),
                            Instant::now(),
                        ));
                        self.force_dirty = true;
                        self.sync();
                        return;
                    };
                    self.refresh_layout();
                    let requests = self
                        .rt
                        .call("attention.list", json!({}))
                        .unwrap_or_default();
                    let mut fresh = self.describe_quit(shown.verb, &running, &requests);
                    // Only something not shown before reopens the dialog: a new request, or an
                    // agent that needs you and was not in the list (not one that finished).
                    let changed = fresh.pending > shown.pending
                        || fresh
                            .request_ids
                            .iter()
                            .any(|id| !shown.request_ids.contains(id))
                        || fresh
                            .attention_ids
                            .iter()
                            .any(|id| !shown.attention_ids.contains(id));
                    if changed {
                        fresh.focus = quit::Focus::Cancel;
                        self.quit = Some(fresh);
                        self.force_dirty = true;
                        self.sync();
                        return;
                    }
                }
                self.close_quit_dialog();
                self.stop_everything();
            }
            quit::Outcome::Settings => {
                self.close_quit_dialog();
                // The setting is edited in Settings; until that window is the one place, the
                // palette's parameter prompt edits the same key.
                self.open_palette_for("settings.set");
                self.param_values
                    .insert("key".into(), json!("quit.behavior"));
                self.param_index = 1;
            }
        }
        self.force_dirty = true;
        self.sync();
    }

    /// What runs now, or nothing when it cannot be read (the tests can make it fail).
    fn read_running(&self) -> Option<Value> {
        #[cfg(test)]
        if self.fail_running_read {
            return None;
        }
        self.rt.call("session.running", json!({})).ok()
    }

    fn close_quit_dialog(&mut self) {
        self.quit = None;
        self.set_overlay(Overlay::None);
    }
}
