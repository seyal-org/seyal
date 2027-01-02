//! The keyboard update appears once in the window's ordinary notices after an idle pause.

#[cfg(test)]
use super::super::Runtime;
use super::super::{App, Overlay, keyboard, keys, kit, palette_rows};
use super::Level;
use keys::Command;
use std::time::{Duration, Instant};

const QUIET: Duration = Duration::from_millis(750);
pub(in crate::app) const NOTICE_ID: &str = "keyboard-update";
const TITLE: &str = "What’s New · Shortcuts";

pub(in crate::app) fn claim_args() -> serde_json::Value {
    serde_json::json!({"notice": NOTICE_ID})
}

#[derive(Default)]
pub(super) struct State {
    pending: Option<Instant>,
    hidden: bool,
}

fn quiet_until(start: Instant, typed: Option<Instant>) -> Instant {
    typed.map_or(start, |at| start.max(at + QUIET))
}

impl App {
    pub(in crate::app) fn begin_whats_new(&mut self) {
        self.notices.whats_new.pending = Some(Instant::now() + QUIET);
    }

    pub(in crate::app) fn whats_new_visible(&self, now: Instant) -> bool {
        self.overlay == Overlay::None
            && !self.cx_open()
            && !self.window_mode
            && self.preedit.is_empty()
            && self
                .last_typed_at
                .is_none_or(|typed| now.saturating_duration_since(typed) >= QUIET)
    }

    pub(in crate::app) fn whats_new_tick(&mut self, now: Instant) -> Option<Instant> {
        let active = self.notices.recent().find(|n| n.level == Level::Release);
        if let Some(notice) = active
            && (!self.preedit.is_empty()
                || self.last_typed_at.is_some_and(|typed| typed >= notice.at))
        {
            self.notices.dismiss_popup(notice.id);
            self.force_dirty = true;
        } else {
            let hidden = !self.whats_new_visible(now);
            if active.is_some() && self.notices.whats_new.hidden != hidden {
                self.force_dirty = true;
            }
            self.notices.whats_new.hidden = hidden;
        }
        let start = self.notices.whats_new.pending?;
        if self.overlay != Overlay::None
            || self.cx_open()
            || self.window_mode
            || !self.window_focused
            || !self.preedit.is_empty()
        {
            return None;
        }
        let next = quiet_until(start, self.last_typed_at);
        if next > now {
            return Some(next);
        }
        if !self.reread.bindings_loaded || self.bindings_pending() {
            return None;
        }
        // Read before the claim: the claim is given once, and the words must not be lost with it.
        let ended = match self.access_ended() {
            Ok(ended) => ended,
            Err(error) if crate::app::reread::unanswered(&error.code) => {
                let retry = now + QUIET;
                self.notices.whats_new.pending = Some(retry);
                return Some(retry);
            }
            Err(_) => false,
        };
        self.notices.whats_new.pending = None;
        match self.rt.call("notice.claim", claim_args()) {
            Ok(reply) if reply["first"] == true => self.push_shortcut_update(ended, now),
            Err(error) if crate::app::reread::unanswered(&error.code) => {
                let retry = now + QUIET;
                self.notices.whats_new.pending = Some(retry);
                return Some(retry);
            }
            _ => {}
        }
        None
    }

    pub(in crate::app) fn show_shortcut_update(&mut self, now: Instant) {
        let ended = self.access_ended().unwrap_or(false);
        self.push_shortcut_update(ended, now);
    }

    /// Access given out before the rules changed has ended: said only to a person it concerns.
    fn access_ended(&self) -> Result<bool, seyal_protocol::ErrorBody> {
        let tokens = self.rt.call("token.list", serde_json::json!({}))?;
        Ok(ended_by_update(&tokens))
    }

    fn push_shortcut_update(&mut self, ended: bool, now: Instant) {
        let mut body = release_rows(self, kit::MAC);
        if ended {
            body = format!("{ACCESS_ENDED} · {body}");
        }
        self.notices
            .push_titled(Level::Release, Some(TITLE), &body, None, now);
        self.force_dirty = true;
    }
}

const ACCESS_ENDED: &str = "Access tokens from before this update no longer work. Make a new one for each script or agent that uses one";

/// Whether a token that a person or a tool made for later use stopped working with this update.
/// A pane's own token is made anew with the pane, so it does not count.
fn ended_by_update(list: &serde_json::Value) -> bool {
    list.as_array().is_some_and(|items| {
        items.iter().any(|t| {
            t["unusable_reason"] == "policy_revision"
                && t["panes"].as_array().is_none_or(Vec::is_empty)
        })
    })
}

fn release_rows(app: &App, mac: bool) -> String {
    let changes = [
        (Command::Undo, "Undo"),
        (Command::Redo, "Redo"),
        (Command::ZoomPane, "Expand pane"),
        (Command::FocusPane("up"), "Pane above"),
        (Command::FocusPane("down"), "Pane below"),
        (Command::PreviousPrompt, "Previous prompt"),
        (Command::NextPrompt, "Next prompt"),
        (Command::JumpToAttention, "Go to what needs you"),
        (Command::ToggleBroadcast, "Type in all panes"),
        (Command::ReopenClosed, "Reopen last closed"),
        (Command::ChooseLayout, "Choose Layout…"),
        (Command::MovePane, "Move pane\u{2026}"),
    ];
    let mut rows: Vec<_> = changes
        .iter()
        .map(|(command, name)| {
            let default = keys::chord_of_command(mac, *command)
                .map(|(mods, key)| palette_rows::chord_string(mods, key));
            let effective = app.effective_command_key(*command, mac);
            let kept = effective != default;
            let label = effective
                .as_ref()
                .or(default.as_ref())
                .map(|chord| kit::format_chord(chord, mac))
                .unwrap_or_else(|| "No default shortcut".into());
            if kept && effective.is_none() {
                format!("{name} {label} (your binding kept)")
            } else if kept {
                format!("{name} {label} (your shortcut kept)")
            } else {
                format!("{name} {label}")
            }
        })
        .collect();
    let row_actions = super::super::row_actions::actions_key(&app.palette_actions_key, mac);
    rows.push(format!(
        "Sidebar row actions {}",
        kit::format_chord(&row_actions, mac)
    ));
    use super::super::command_results::Part;
    rows.push(format!(
        "Copy command output {}",
        super::super::command_results_draw::chord(Part::Output)
    ));
    rows.push(format!(
        "Copy command and output {}",
        super::super::command_results_draw::chord(Part::Both)
    ));
    if let Some(old) = keys::released_reopen_key(mac) {
        let chord = palette_rows::chord_string(old.0, old.1);
        let label = kit::format_chord(&chord, mac);
        let note = if matches!(
            keyboard::key_sequence_step(&app.user_bindings, &chord),
            keyboard::KeySequenceStep::None
        ) {
            "is free for your own binding"
        } else {
            "stays your own binding"
        };
        rows.push(format!("{label} {note}"));
    }
    rows.join(" · ")
}

#[cfg(test)]
#[test]
fn p08b_whats_new_preserves_custom_keys_and_waits_for_idle() {
    let mut app = App::with_runtime(None, Runtime::new());
    app.user_bindings =
        vec![serde_json::json!({"default":false,"action":"pane.zoom_toggle","chord":"cmd+z"})];
    let text = release_rows(&app, true);
    assert!(text.contains("Undo ⌘Z (your binding kept)"), "{text}");
    assert!(
        text.contains("Expand pane ⌘Z (your shortcut kept)"),
        "{text}"
    );
    assert!(text.contains("⌘P is free for your own binding"), "{text}");
    assert!(text.contains("Choose Layout… ⇧⌘L"), "{text}");
    let start = Instant::now();
    assert_eq!(quiet_until(start, Some(start)), start + QUIET);

    let dir = crate::test_support::unique_dir("whats-new");
    let state = dir.join("terminal-runtime.json");
    let mut app = App::with_runtime(None, Runtime::with_state(Some(state.clone())));
    app.window_focused = true;
    app.notices.whats_new.pending = Some(start);
    app.last_typed_at = Some(start);
    assert_eq!(app.whats_new_tick(start), Some(start + QUIET));
    assert!(app.notices.recent().next().is_none());
    app.preedit = "日".into();
    assert_eq!(app.whats_new_tick(start + QUIET), None);
    assert!(app.notices.recent().next().is_none());
    app.preedit.clear();
    assert_eq!(app.whats_new_tick(start + QUIET), None);

    let notice = app.notices.recent().next().unwrap();
    assert_eq!(notice.title.as_deref(), Some(TITLE));
    app.last_typed_at = Some(start + QUIET);
    app.whats_new_tick(start + QUIET);
    app.whats_new_tick(start + QUIET * 2);
    assert!(app.notices.recent().next().is_none());
    drop(app);
    let mut app = App::with_runtime(None, Runtime::with_state(Some(state)));
    app.window_focused = true;
    app.notices.whats_new.pending = Some(start);
    assert_eq!(app.whats_new_tick(start + QUIET), None);
    assert!(app.notices.recent().next().is_none());
}

#[cfg(test)]
#[test]
fn whats_new_tells_a_person_whose_tokens_the_update_ended_and_nobody_else() {
    let token = |reason: serde_json::Value, panes: serde_json::Value| serde_json::json!([{"unusable_reason": reason, "panes": panes}]);
    assert!(ended_by_update(&token(
        "policy_revision".into(),
        serde_json::Value::Null
    )));
    for quiet in [
        token(serde_json::Value::Null, serde_json::Value::Null),
        token("expired".into(), serde_json::Value::Null),
        token("policy_revision".into(), serde_json::json!(["p1"])),
        serde_json::json!([]),
    ] {
        assert!(!ended_by_update(&quiet), "{quiet}");
    }
    let mut app = App::with_runtime(None, Runtime::new());
    app.show_shortcut_update(Instant::now());
    let shown = app.notices.recent().next().unwrap().text.clone();
    assert!(!shown.contains("Access tokens"), "{shown}");

    // A real token of the release before: made, then given the older number in its file.
    let dir = crate::test_support::unique_dir("whats-new-token");
    let state = dir.join("terminal-runtime.json");
    let rt = Runtime::with_state(Some(state.clone()));
    rt.call(
        "token.issue",
        serde_json::json!({"label": "ci", "kind": "agent", "subject": "s", "scopes": ["read"], "ttl_secs": 600}),
    )
    .unwrap();
    let now = rt.call("token.list", serde_json::json!({})).unwrap();
    let revision = now[0]["policy_revision"].as_u64().unwrap();
    drop(app);
    let _ = rt.shutdown(Duration::from_secs(5));
    drop(rt);
    let file = dir.join("ext/tokens.json");
    let text = std::fs::read_to_string(&file).unwrap();
    let old = text.replace(
        &format!("\"policy_revision\":{revision}"),
        "\"policy_revision\":30",
    );
    assert_ne!(old, text);
    std::fs::write(&file, old).unwrap();
    let mut app = App::with_runtime(None, Runtime::with_state(Some(state)));
    app.show_shortcut_update(Instant::now());
    let shown = app.notices.recent().next().unwrap().text.clone();
    assert!(shown.starts_with("Access tokens from before"), "{shown}");
}
