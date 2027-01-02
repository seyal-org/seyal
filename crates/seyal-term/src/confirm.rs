//! The confirmation dialog for destructive actions (close pane, tab or workspace, close others,
//! terminate, quit and end all shells): a card with the question, what will end, and two buttons.
//! Core still requires `confirm: true`; accepting the dialog is what sets it.
//!
//! Keys: Esc cancels; Enter presses the focused button; Tab, Shift+Tab and the arrow keys move
//! between the buttons. Cancel is focused first, so a stray Enter never destroys anything.

use serde_json::{Value, json};
use winit::keyboard::{Key as WinitKey, NamedKey};

use super::gpu::UiRect;

const MARGIN: f32 = 16.0;
const PAD: f32 = 14.0;
const WIDTH: f32 = 460.0;
const CONTENT_HEIGHT: f32 = 136.0;
const BUTTON_HEIGHT: f32 = 32.0;
const BUTTON_GAP: f32 = 8.0;
/// Most running programs the card names.
const MAX_NAMED: usize = 3;

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Confirm {
    pub title: String,
    /// The pane, tab or workspace the question is about.
    pub subject: String,
    /// What will end.
    pub detail: String,
    /// The agents that end with it, from `agent.close_impact`.
    pub agents: Option<String>,
    pub action: String,
    pub params: Value,
    pub label: String,
    /// 0 is Cancel, 1 the action.
    pub focus: usize,
    /// The settings kind (`confirm.<kind>`) the "Don't ask again" box turns off; offered only
    /// when nothing is running in what will close.
    pub remember: Option<&'static str>,
    pub dont_ask: bool,
    /// What `confirm` is set to when accepted: `true`, or the word Core asks for. `None` for an
    /// action that has no confirm parameter (it carries its own flag in `params`).
    pub confirm_value: Option<Value>,
    /// The plain-language body of a card built from the registry (see `confirm_generic`).
    pub rich: Option<Rich>,
}

/// The body of a card built from the registry: lead, every parameter, a warning, and the word to
/// type when the loss cannot be undone and cannot be recreated.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Rich {
    pub lead: String,
    pub rows: Vec<(String, String)>,
    pub note: Option<String>,
    pub typed: Option<Typed>,
    pub review: Option<ReviewBody>,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ReviewBody {
    pub sections: Vec<(String, String)>,
    pub scroll: usize,
}

impl ReviewBody {
    pub(crate) fn lines(&self, width: f32) -> Vec<(bool, String)> {
        let mut lines = Vec::new();
        for (label, value) in &self.sections {
            lines.extend(
                wrap_review_text(label, width, 12.0)
                    .into_iter()
                    .map(|line| (true, line)),
            );
            for paragraph in value.split('\n') {
                if paragraph.is_empty() {
                    lines.push((false, String::new()));
                    continue;
                }
                lines.extend(
                    wrap_review_text(paragraph, width, 13.0)
                        .into_iter()
                        .map(|line| (false, line)),
                );
            }
        }
        lines
    }

    fn max_scroll(&self, width: f32, visible: usize) -> usize {
        self.lines(width).len().saturating_sub(visible.max(1))
    }
}

pub(crate) fn wrap_review_text(text: &str, width: f32, size: f32) -> Vec<String> {
    let chars: Vec<char> = text.chars().collect();
    if chars.is_empty() {
        return vec![String::new()];
    }
    let width = width.max(1.0);
    let mut lines = Vec::new();
    let mut start = 0;
    while start < chars.len() {
        let mut end = start;
        let mut used = 0.0;
        let mut last_space = None;
        while end < chars.len() {
            let advance = crate::app::approval::char_px(chars[end], size);
            if used + advance > width && end > start {
                break;
            }
            used += advance;
            if chars[end].is_whitespace() {
                last_space = Some(end + 1);
            }
            end += 1;
        }
        if end < chars.len()
            && let Some(space_end) = last_space.filter(|space_end| *space_end > start)
        {
            end = space_end;
        }
        lines.push(chars[start..end].iter().collect());
        start = end;
    }
    lines
}

/// Typed confirmation: the exact word shown, and what has been typed so far.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Typed {
    pub word: String,
    pub input: String,
    pub prompt: String,
    pub(super) edit: super::text_edit::TextEditState,
}

impl Rich {
    /// A plain list of names (no values): shown in two columns and never cut short, because
    /// the person must see everything the action touches.
    pub(crate) fn list_only(&self) -> bool {
        !self.rows.is_empty() && self.rows.iter().all(|(_, v)| v.is_empty())
    }

    /// How many lines the rows take.
    pub(crate) fn row_lines(&self) -> usize {
        if self.list_only() {
            self.rows.len().div_ceil(2)
        } else {
            self.rows.len().min(MAX_ROWS + 1)
        }
    }
}

impl Typed {
    pub(super) const LIMIT: usize = 64;

    pub(crate) fn new(word: &str, prompt: String) -> Self {
        Self {
            word: word.to_owned(),
            input: String::new(),
            edit: Default::default(),
            prompt,
        }
    }

    pub(super) fn line<'a>(&'a self, preedit: &'a str) -> super::field_editor::Line<'a> {
        super::field_editor::Line {
            text: &self.input,
            edit: &self.edit,
            preedit: Some(preedit),
        }
    }

    pub(crate) fn matches(&self) -> bool {
        self.input == self.word
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Outcome {
    Pending,
    Cancel,
    Accept,
}

/// Where the card and its buttons are, in logical pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Layout {
    pub panel: UiRect,
    pub cancel: UiRect,
    pub accept: UiRect,
    /// The "Don't ask again" box and its label.
    pub checkbox: UiRect,
    /// The field the word is typed in (typed confirmation only).
    pub input: UiRect,
    pub review_body: UiRect,
    pub review_visible_lines: usize,
}

/// Widest the card of a registry-derived question gets.
const RICH_WIDTH: f32 = 560.0;
/// Most rows listed; more are summarised on the last line, never silently dropped.
pub(crate) const MAX_ROWS: usize = 10;
/// Most lines of the warning box.
pub(crate) const MAX_NOTE_LINES: usize = 7;

impl Layout {
    pub(crate) fn new(width: f32, height: f32, label: &str) -> Self {
        Self::sized(width, height, label, WIDTH, CONTENT_HEIGHT, 0.0)
    }

    /// The layout of a card: the small one, or the taller one of a registry-derived question.
    pub(crate) fn of(card: &Confirm, width: f32, height: f32) -> Self {
        match &card.rich {
            None => Self::new(width, height, &card.label),
            Some(rich) => {
                if rich.review.is_some() {
                    let w = (width - 2.0 * MARGIN).clamp(0.0, RICH_WIDTH);
                    let h = (height - 2.0 * MARGIN).clamp(250.0, 520.0);
                    let panel = [(width - w) * 0.5, (height - h) * 0.5, w, h];
                    let row_y = panel[1] + panel[3] - PAD - BUTTON_HEIGHT;
                    let accept_w =
                        (card.label.chars().count() as f32 * 8.0 + 32.0).clamp(96.0, 220.0);
                    let right = panel[0] + panel[2] - PAD;
                    let accept = [right - accept_w, row_y, accept_w, BUTTON_HEIGHT];
                    let cancel = [accept[0] - BUTTON_GAP - 96.0, row_y, 96.0, BUTTON_HEIGHT];
                    let top = panel[1] + 18.0 + 34.0 + 30.0;
                    let body = [
                        panel[0] + 52.0,
                        top,
                        (panel[2] - 72.0).max(0.0),
                        (row_y - top - 14.0).max(0.0),
                    ];
                    return Self {
                        panel,
                        cancel,
                        accept,
                        checkbox: [0.0; 4],
                        input: [0.0; 4],
                        review_body: body,
                        review_visible_lines: (body[3] / 19.0).floor() as usize,
                    };
                }
                let rows = rich.row_lines() as f32;
                let note = rich.note.as_ref().map_or(0.0, |n| {
                    n.lines().count().min(MAX_NOTE_LINES) as f32 * 20.0 + 30.0
                });
                let typed = if rich.typed.is_some() { 96.0 } else { 0.0 };
                let content = 34.0 + 30.0 + rows * 26.0 + note + typed + 52.0;
                // The input sits above the buttons; its height is part of `typed`.
                Self::sized(width, height, &card.label, RICH_WIDTH, content, typed)
            }
        }
    }

    fn sized(
        width: f32,
        height: f32,
        label: &str,
        preferred: f32,
        content: f32,
        typed: f32,
    ) -> Self {
        let w = (width - 2.0 * MARGIN).clamp(0.0, preferred);
        let h = (height - 2.0 * MARGIN).clamp(0.0, content + 2.0 * PAD);
        let panel = [(width - w) * 0.5, (height - h) * 0.5, w, h];
        let row_y = panel[1] + panel[3] - PAD - BUTTON_HEIGHT;
        let accept_w = (label.chars().count() as f32 * 8.0 + 32.0).clamp(96.0, 220.0);
        let cancel_w = 96.0;
        let right = panel[0] + panel[2] - PAD;
        let accept = [right - accept_w, row_y, accept_w, BUTTON_HEIGHT];
        let cancel = [
            accept[0] - BUTTON_GAP - cancel_w,
            row_y,
            cancel_w,
            BUTTON_HEIGHT,
        ];
        let checkbox = [
            panel[0] + PAD,
            row_y - 26.0,
            180.0_f32.min(panel[2] - 2.0 * PAD),
            20.0,
        ];
        let input = [
            // Under the prompt text, which starts at the card's 20 px margin plus the marker.
            panel[0] + 52.0,
            row_y - typed + 26.0,
            (panel[2] - 72.0).clamp(0.0, 300.0),
            36.0,
        ];
        Self {
            panel,
            cancel,
            accept,
            checkbox,
            input,
            review_body: [0.0; 4],
            review_visible_lines: 0,
        }
    }

    pub(crate) fn checkbox_at(&self, point: [f32; 2]) -> bool {
        let [x, y, w, h] = self.checkbox;
        point[0] >= x && point[0] < x + w && point[1] >= y && point[1] < y + h
    }

    /// The button under a point: 0 Cancel, 1 the action.
    pub(crate) fn button_at(&self, point: [f32; 2]) -> Option<usize> {
        let inside = |[x, y, w, h]: UiRect| {
            point[0] >= x && point[0] < x + w && point[1] >= y && point[1] < y + h
        };
        if inside(self.cancel) {
            Some(0)
        } else if inside(self.accept) {
            Some(1)
        } else {
            None
        }
    }
}

impl Confirm {
    /// What the button that does nothing is called.
    pub(crate) fn cancel_label(&self) -> &'static str {
        if self.action == "host.typed_remove" && self.params["all"] == true {
            "Keep Them"
        } else if self.action == "hooks.install" {
            "No"
        } else {
            "Cancel"
        }
    }

    /// The action button works: always, except while a word must be typed and does not match yet.
    pub(crate) fn accept_enabled(&self) -> bool {
        self.rich
            .as_ref()
            .and_then(|r| r.typed.as_ref())
            .is_none_or(Typed::matches)
    }

    /// Adds text to the typed word (typing, composing or paste). The word is taken as it is or not at all, since a match runs the action; the error says
    /// why nothing was added.
    pub(crate) fn type_text(&mut self, text: &str) -> Result<(), &'static str> {
        let line = super::form::field_line(text)?;
        let matched = self.accept_enabled();
        if let Some(t) = self.rich.as_mut().and_then(|r| r.typed.as_mut())
            && !line.is_empty()
            && !t.edit.insert_chars(&mut t.input, &line, Typed::LIMIT)
        {
            return Err(crate::app::cx::NOT_ADDED);
        }
        self.follow_typed(matched);
        Ok(())
    }

    pub(super) fn edit_typed(&mut self, command: super::text_edit::EditCommand) {
        let matched = self.accept_enabled();
        if let Some(t) = self.rich.as_mut().and_then(|r| r.typed.as_mut()) {
            t.edit.apply(&mut t.input, command, 4 * Typed::LIMIT);
        }
        self.follow_typed(matched);
    }

    /// The button is the default as soon as the word matches (Tab or Esc still reach Cancel);
    /// it stops being the default when the word stops matching.
    fn follow_typed(&mut self, previously_matched: bool) {
        let matched = self.accept_enabled();
        if matched != previously_matched {
            self.focus = usize::from(matched);
        }
    }

    #[cfg(test)]
    pub(crate) fn key(&mut self, key: &WinitKey, shift: bool) -> Outcome {
        self.key_with_review_metrics(key, shift, RICH_WIDTH - 96.0, 12)
    }

    pub(crate) fn key_with_review_metrics(
        &mut self,
        key: &WinitKey,
        shift: bool,
        review_width: f32,
        review_visible: usize,
    ) -> Outcome {
        if let Some(review) = self.rich.as_mut().and_then(|rich| rich.review.as_mut()) {
            let max = review.max_scroll(review_width, review_visible);
            match key {
                WinitKey::Named(NamedKey::ArrowUp) => {
                    review.scroll = review.scroll.saturating_sub(1);
                    return Outcome::Pending;
                }
                WinitKey::Named(NamedKey::ArrowDown) => {
                    review.scroll = (review.scroll + 1).min(max);
                    return Outcome::Pending;
                }
                WinitKey::Named(NamedKey::PageUp) => {
                    review.scroll = review.scroll.saturating_sub(12);
                    return Outcome::Pending;
                }
                WinitKey::Named(NamedKey::PageDown) => {
                    review.scroll = (review.scroll + 12).min(max);
                    return Outcome::Pending;
                }
                WinitKey::Named(NamedKey::Home) => {
                    review.scroll = 0;
                    return Outcome::Pending;
                }
                WinitKey::Named(NamedKey::End) => {
                    review.scroll = max;
                    return Outcome::Pending;
                }
                _ => {}
            }
        }
        if self.rich.as_ref().is_some_and(|r| r.typed.is_some()) {
            if let Some(command) = super::text_edit::edit_command(
                key,
                if shift {
                    winit::keyboard::ModifiersState::SHIFT
                } else {
                    winit::keyboard::ModifiersState::empty()
                },
                false,
                super::text_edit::Platform::current(),
            ) {
                self.edit_typed(command);
                return Outcome::Pending;
            }
            match key {
                WinitKey::Character(s) => {
                    // A key's own text; one that cannot be shown adds nothing.
                    let _ = self.type_text(s);
                    return Outcome::Pending;
                }
                WinitKey::Named(NamedKey::Space) => {
                    let _ = self.type_text(" ");
                    return Outcome::Pending;
                }
                // Enter does nothing until the word matches (Esc and Tab still reach Cancel).
                WinitKey::Named(NamedKey::Enter) if !self.accept_enabled() => {
                    return Outcome::Pending;
                }
                _ => {}
            }
        }
        match key {
            WinitKey::Named(NamedKey::Escape) => Outcome::Cancel,
            WinitKey::Named(NamedKey::Enter) => {
                if self.focus == 1 {
                    if self.accept_enabled() {
                        Outcome::Accept
                    } else {
                        Outcome::Pending
                    }
                } else {
                    Outcome::Cancel
                }
            }
            WinitKey::Named(NamedKey::Space) if self.remember.is_some() => {
                self.dont_ask = !self.dont_ask;
                Outcome::Pending
            }
            WinitKey::Named(
                NamedKey::Tab
                | NamedKey::ArrowLeft
                | NamedKey::ArrowRight
                | NamedKey::ArrowUp
                | NamedKey::ArrowDown,
            ) => {
                let _ = shift; // two buttons: either direction lands on the other one
                // A disabled action cannot be reached by keyboard until the word matches.
                self.focus = if self.focus == 0 && self.accept_enabled() {
                    1
                } else {
                    0
                };
                Outcome::Pending
            }
            _ => Outcome::Pending,
        }
    }

    /// The parameters to run the action with: the question's own, plus `confirm: true`.
    pub(crate) fn accepted_params(&self) -> Value {
        let mut params = self.params.clone();
        if let Some(value) = &self.confirm_value {
            params["confirm"] = value.clone();
        } else if !params.is_object() {
            params = json!({});
        }
        params
    }
}

#[cfg(test)]
mod review_tests {
    use super::*;

    #[test]
    fn review_body_wraps_unbroken_unicode_and_preserves_explicit_lines() {
        let body = ReviewBody {
            sections: vec![
                ("Folder".into(), format!("/work/{}", "界".repeat(90))),
                ("Brief".into(), "one\n  two".into()),
            ],
            scroll: 0,
        };
        let lines = body.lines(96.0);
        assert!(lines.iter().filter(|(heading, _)| !heading).count() > 4);
        assert!(lines.contains(&(false, "one".into())));
        assert!(lines.contains(&(false, "  two".into())));
        assert_eq!(lines[0], (true, "Folder".into()));
    }

    #[test]
    fn review_scroll_keys_reach_the_bottom_and_return_to_the_top() {
        let mut card = Confirm {
            title: "Review hand-off".into(),
            subject: String::new(),
            detail: String::new(),
            agents: None,
            action: "agent.handover".into(),
            params: json!({}),
            label: "Hand Off".into(),
            focus: 0,
            remember: None,
            dont_ask: false,
            confirm_value: None,
            rich: Some(Rich {
                lead: "Review exact values".into(),
                rows: vec![],
                note: None,
                typed: None,
                review: Some(ReviewBody {
                    sections: vec![("Brief".into(), "line ".repeat(500))],
                    scroll: 0,
                }),
            }),
        };
        let layout = Layout::of(&card, 1280.0, 720.0);
        assert!(
            card.rich
                .as_ref()
                .unwrap()
                .review
                .as_ref()
                .unwrap()
                .lines(layout.review_body[2])
                .len()
                > layout.review_visible_lines
        );
        card.key(&WinitKey::Named(NamedKey::End), false);
        assert!(card.rich.as_ref().unwrap().review.as_ref().unwrap().scroll > 0);
        card.key(&WinitKey::Named(NamedKey::Home), false);
        assert_eq!(
            card.rich.as_ref().unwrap().review.as_ref().unwrap().scroll,
            0
        );
        card.key(&WinitKey::Named(NamedKey::Tab), false);
        assert_eq!(card.focus, 1);
    }
}

/// What the card says for an action, from the layout model. `running` names the program in front
/// of a session, if one is running there (not the shell itself).
pub(crate) fn describe(
    action: &str,
    params: &Value,
    layout: &Value,
    running: &dyn Fn(&str) -> Option<String>,
    impact: &dyn Fn(&Value) -> Option<Value>,
) -> Confirm {
    // Names come from folders, titles and programs: nothing that reorders or hides text is shown.
    let mut card = describe_raw(action, params, layout, running, impact);
    let clean = super::confirm_generic::clean;
    card.subject = clean(&card.subject);
    card.detail = clean(&card.detail);
    card.agents = card.agents.map(|a| clean(&a));
    card
}

fn describe_raw(
    action: &str,
    params: &Value,
    layout: &Value,
    running: &dyn Fn(&str) -> Option<String>,
    impact: &dyn Fn(&Value) -> Option<Value>,
) -> Confirm {
    let model = &layout["model"];
    let panes = model["panes"].as_array().map_or(&[][..], Vec::as_slice);
    let pane = |id: &str| panes.iter().find(|p| p["id"] == id);
    let pane_name = |p: &Value| {
        p["title_override"]
            .as_str()
            .filter(|t| !t.is_empty())
            .or_else(|| {
                p["title"]
                    .as_str()
                    .filter(|t| !t.is_empty() && *t != "terminal")
            })
            .unwrap_or("Shell")
            .to_owned()
    };
    let tabs: Vec<&Value> = model["workspaces"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|w| w["tabs"].as_array())
        .flatten()
        .collect();
    let tab_panes = |tab: &Value| {
        let mut out = Vec::new();
        collect_panes(&tab["root"], &mut out);
        out
    };
    // The running programs among some panes, named once each, as text.
    let programs = |ids: &[String]| -> Option<String> {
        let mut names: Vec<String> = Vec::new();
        for id in ids {
            if let Some(name) = pane(id)
                .and_then(|p| p["session"].as_str())
                .and_then(running)
                && !names.contains(&name)
            {
                names.push(name);
            }
        }
        if names.is_empty() {
            return None;
        }
        let more = names.len().saturating_sub(MAX_NAMED);
        names.truncate(MAX_NAMED);
        let mut text = names.join(", ");
        if more > 0 {
            text.push_str(&format!(" and {more} more"));
        }
        Some(text)
    };
    let panes_word = |n: usize| {
        if n == 1 {
            "1 pane".to_owned()
        } else {
            format!("{n} panes")
        }
    };
    let (title, subject, detail, label) = match action {
        "pane.close" | "pane.terminate" => {
            let id = params["pane"].as_str().unwrap_or("");
            let p = pane(id);
            let ids = [id.to_owned()];
            let program = programs(&ids);
            let terminate = action == "pane.terminate";
            let detail = match (&program, terminate) {
                (Some(p), _) => format!("{p} is running and will be ended."),
                (None, true) => "Its shell is killed now.".to_owned(),
                (None, false) => "The shell in this pane will end.".to_owned(),
            };
            // Core closes the workspace only if this empties it; say so before it happens.
            let detail = if params["close_empty_workspace"] == true {
                format!(
                    "{detail} If it is the last pane of its workspace and another workspace remains, the workspace closes too."
                )
            } else {
                detail
            };
            (
                if terminate {
                    "Terminate pane?"
                } else {
                    "Close pane?"
                },
                p.map(pane_name).unwrap_or_else(|| id.to_owned()),
                detail,
                if terminate { "Terminate" } else { "Close pane" },
            )
        }
        "pane.close_others" => {
            let id = params["pane"].as_str().unwrap_or("");
            let others: Vec<String> = tabs
                .iter()
                .map(|t| tab_panes(t))
                .find(|ids| ids.iter().any(|i| i == id))
                .unwrap_or_default()
                .into_iter()
                .filter(|i| i != id)
                .collect();
            let mut detail = format!("{} in this tab will end.", panes_word(others.len()));
            if let Some(p) = programs(&others) {
                detail.push_str(&format!(" Running: {p}."));
            }
            (
                "Close other panes?",
                pane(id).map(pane_name).unwrap_or_default(),
                detail,
                "Close others",
            )
        }
        "tab.close" | "tab.close_others" => {
            let id = params["tab"].as_str().unwrap_or("");
            let tab = tabs.iter().find(|t| t["id"] == id);
            let (ids, subject, title, label) = if action == "tab.close" {
                (
                    tab.map(|t| tab_panes(t)).unwrap_or_default(),
                    tab.and_then(|t| t["name"].as_str())
                        .unwrap_or(id)
                        .to_owned(),
                    "Close tab?",
                    "Close tab",
                )
            } else {
                let workspace = model["workspaces"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .find(|w| {
                        w["tabs"]
                            .as_array()
                            .is_some_and(|t| t.iter().any(|t| t["id"] == id))
                    });
                let ids = workspace
                    .and_then(|w| w["tabs"].as_array())
                    .into_iter()
                    .flatten()
                    .filter(|t| t["id"] != id)
                    .flat_map(tab_panes)
                    .collect();
                (
                    ids,
                    tab.and_then(|t| t["name"].as_str())
                        .unwrap_or(id)
                        .to_owned(),
                    "Close other tabs?",
                    "Close others",
                )
            };
            // A closed tab keeps its shells for the undo window and can be reopened until it ends.
            let mut detail = if action == "tab.close" {
                format!(
                    "{} will close; the tab can be reopened until the undo window ends.",
                    panes_word(ids.len())
                )
            } else {
                format!("{} and their shells will end.", panes_word(ids.len()))
            };
            if let Some(p) = programs(&ids) {
                detail.push_str(&format!(" Running: {p}."));
            }
            (title, subject, detail, label)
        }
        "workspace.close" => {
            let id = params["workspace"].as_str().unwrap_or("");
            let workspace = model["workspaces"]
                .as_array()
                .into_iter()
                .flatten()
                .find(|w| w["id"] == id);
            let ids: Vec<String> = workspace
                .and_then(|w| w["tabs"].as_array())
                .into_iter()
                .flatten()
                .flat_map(tab_panes)
                .collect();
            let mut detail = format!("{} and their shells will end.", panes_word(ids.len()));
            if let Some(p) = programs(&ids) {
                detail.push_str(&format!(" Running: {p}."));
            }
            (
                "Close workspace?",
                workspace
                    .and_then(|w| w["name"].as_str())
                    .unwrap_or(id)
                    .to_owned(),
                detail,
                "Close workspace",
            )
        }
        "app.quit_all" => {
            let ids: Vec<String> = panes
                .iter()
                .filter_map(|p| p["id"].as_str().map(str::to_owned))
                .collect();
            let mut detail =
                "Every shell ends; the layout comes back with fresh shells.".to_owned();
            if let Some(p) = programs(&ids) {
                detail.push_str(&format!(" Running: {p}."));
            }
            (
                "Quit and end all shells?",
                "Seyal".to_owned(),
                detail,
                "Quit and end all",
            )
        }
        other => (
            "Confirm?",
            other.to_owned(),
            "This action asks for confirmation before it runs.".to_owned(),
            "Confirm",
        ),
    };
    let agents = ["pane", "tab", "workspace"]
        .into_iter()
        .find(|k| params[*k].is_string() && !action.ends_with("_others"))
        .and_then(|k| impact(&json!({ k: params[k] })))
        .and_then(|v| agent_line(&v));
    let agents_none = agents.is_none();
    let no_program = !detail.contains("Running:") && !detail.contains(" is running");
    let remember = match action {
        "pane.close" => Some("pane"),
        "tab.close" => Some("tab"),
        "workspace.close" => Some("workspace"),
        _ => None,
    };
    Confirm {
        title: title.to_owned(),
        subject,
        detail,
        agents,
        action: action.to_owned(),
        params: params.clone(),
        label: label.to_owned(),
        focus: 0,
        remember: remember.filter(|_| agents_none && no_program),
        dont_ask: false,
        confirm_value: Some(json!(true)),
        rich: None,
    }
}

/// One line about the agents a close ends (`agent.close_impact`), or none when there are none.
fn agent_line(impact: &Value) -> Option<String> {
    let agents = impact["agents"].as_array().filter(|a| !a.is_empty())?;
    let mut parts: Vec<String> = Vec::new();
    for a in agents.iter().take(MAX_NAMED) {
        let state = a["state"].as_str().unwrap_or("idle");
        let mut part = format!("{} ({state})", a["agent"].as_str().unwrap_or("agent"));
        let kids = a["children"].as_array().map_or(0, Vec::len);
        let open = a["open_delegations"].as_array().map_or(0, Vec::len);
        if kids > 0 {
            part.push_str(&format!(", {kids} child agent(s) detached"));
        }
        if open > 0 {
            part.push_str(&format!(", {open} open delegation(s) orphaned"));
        }
        parts.push(part);
    }
    let more = agents.len().saturating_sub(MAX_NAMED);
    let mut text = format!("Agents ending: {}", parts.join("; "));
    if more > 0 {
        text.push_str(&format!(" and {more} more"));
    }
    Some(text)
}

fn collect_panes(node: &Value, out: &mut Vec<String>) {
    if let Some(id) = node["pane"].as_str() {
        out.push(id.to_owned());
    }
    for child in ["a", "b"] {
        if node[child].is_object() {
            collect_panes(&node[child], out);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn review_wrapping_measures_wide_glyphs_and_keeps_every_space_and_byte() {
        let value = format!("{0}  {0}   {0} {1}", "界😀", "x".repeat(240));
        let review = ReviewBody {
            sections: vec![("Destination details".into(), value.clone())],
            scroll: 0,
        };
        let width = 92.0;
        let lines = review.lines(width);
        let body: Vec<&String> = lines
            .iter()
            .filter_map(|(heading, line)| (!heading).then_some(line))
            .collect();
        assert_eq!(
            body.iter().map(|line| line.as_str()).collect::<String>(),
            value
        );
        for line in &body {
            let measured: f32 = line
                .chars()
                .map(|c| crate::app::approval::char_px(c, 13.0))
                .sum();
            assert!(measured <= width + 0.01, "line width {measured}: {line:?}");
        }
        assert!(body.iter().any(|line| line.contains("  ")));
    }

    fn layout() -> Value {
        json!({"model": {
            "panes": [
                {"id": "p1", "session": "s1", "title": "terminal", "title_override": "build"},
                {"id": "p2", "session": "s2", "title": "zsh"},
                {"id": "p3", "session": "s3", "title": "zsh"},
            ],
            "workspaces": [{"id": "w1", "name": "Work", "tabs": [
                {"id": "t1", "name": "main", "root": {"type":"split","dir":"right","ratio":0.5,
                    "a": {"type":"pane","pane":"p1"}, "b": {"type":"pane","pane":"p2"}}},
                {"id": "t2", "name": "logs", "root": {"type":"pane","pane":"p3"}},
            ]}],
        }})
    }

    fn no_impact(_: &Value) -> Option<Value> {
        None
    }

    fn running(session: &str) -> Option<String> {
        (session == "s1").then(|| "cargo".to_owned())
    }

    #[test]
    fn a_pane_close_that_may_close_the_workspace_says_so() {
        let text =
            |params: Value| describe("pane.close", &params, &layout(), &running, &no_impact).detail;
        assert!(!text(json!({"pane":"p1"})).contains("workspace"));
        assert!(
            text(json!({"pane":"p1","close_empty_workspace":true}))
                .contains("workspace closes too")
        );
    }

    #[test]
    fn a_pane_close_names_the_pane_and_the_program_that_will_end() {
        let c = describe(
            "pane.close",
            &json!({"pane":"p1"}),
            &layout(),
            &running,
            &no_impact,
        );
        assert_eq!(c.title, "Close pane?");
        assert_eq!(c.subject, "build");
        assert_eq!(c.detail, "cargo is running and will be ended.");
        assert_eq!(c.label, "Close pane");
        let idle = describe(
            "pane.close",
            &json!({"pane":"p2"}),
            &layout(),
            &running,
            &no_impact,
        );
        assert_eq!(idle.subject, "zsh");
        assert_eq!(idle.detail, "The shell in this pane will end.");
        let t = describe(
            "pane.terminate",
            &json!({"pane":"p2"}),
            &layout(),
            &running,
            &no_impact,
        );
        assert_eq!(
            (t.title.as_str(), t.label.as_str()),
            ("Terminate pane?", "Terminate")
        );
    }

    #[test]
    fn agents_that_end_with_a_close_are_listed() {
        let impact = |p: &Value| {
            (p["pane"] == "p1").then(|| {
                json!({"agents":[{"agent":"coder","state":"working","running":true,
                    "children":["helper"],"open_delegations":["T1"]}],"running":true})
            })
        };
        let c = describe(
            "pane.close",
            &json!({"pane":"p1"}),
            &layout(),
            &running,
            &impact,
        );
        assert_eq!(
            c.agents.as_deref(),
            Some(
                "Agents ending: coder (working), 1 child agent(s) detached, 1 open delegation(s) orphaned"
            )
        );
        let none = describe(
            "pane.close",
            &json!({"pane":"p2"}),
            &layout(),
            &running,
            &impact,
        );
        assert_eq!(none.agents, None);
    }

    #[test]
    fn bigger_actions_count_what_they_end() {
        let l = layout();
        let tab = describe("tab.close", &json!({"tab":"t1"}), &l, &running, &no_impact);
        assert_eq!(
            (tab.title.as_str(), tab.subject.as_str()),
            ("Close tab?", "main")
        );
        assert_eq!(
            tab.detail,
            "2 panes will close; the tab can be reopened until the undo window ends. Running: cargo."
        );
        let others = describe(
            "tab.close_others",
            &json!({"tab":"t1"}),
            &l,
            &running,
            &no_impact,
        );
        assert_eq!(others.detail, "1 pane and their shells will end.");
        let ws = describe(
            "workspace.close",
            &json!({"workspace":"w1"}),
            &l,
            &running,
            &no_impact,
        );
        assert_eq!(ws.subject, "Work");
        assert!(ws.detail.starts_with("3 panes"), "{}", ws.detail);
        let panes = describe(
            "pane.close_others",
            &json!({"pane":"p1"}),
            &l,
            &running,
            &no_impact,
        );
        assert_eq!(panes.detail, "1 pane in this tab will end.");
        let quit = describe("app.quit_all", &json!({}), &l, &running, &no_impact);
        assert_eq!(quit.title, "Quit and end all shells?");
        assert!(quit.detail.contains("cargo"));
    }

    #[test]
    fn keys_cancel_first_and_move_between_buttons() {
        let mut c = describe(
            "pane.close",
            &json!({"pane":"p2"}),
            &layout(),
            &running,
            &no_impact,
        );
        assert_eq!(c.focus, 0, "Cancel is focused first");
        let named = |k| WinitKey::Named(k);
        assert_eq!(c.key(&named(NamedKey::Enter), false), Outcome::Cancel);
        assert_eq!(c.key(&named(NamedKey::Escape), false), Outcome::Cancel);
        assert_eq!(c.key(&named(NamedKey::Tab), false), Outcome::Pending);
        assert_eq!(c.focus, 1);
        assert_eq!(c.key(&named(NamedKey::Enter), false), Outcome::Accept);
        assert_eq!(c.key(&named(NamedKey::ArrowLeft), false), Outcome::Pending);
        assert_eq!(c.focus, 0);
        assert_eq!(c.key(&named(NamedKey::ArrowRight), false), Outcome::Pending);
        assert_eq!(c.key(&named(NamedKey::Tab), true), Outcome::Pending);
        assert_eq!(c.focus, 0);
        assert_eq!(
            c.key(&WinitKey::Character("y".into()), false),
            Outcome::Pending
        );
        assert_eq!(c.accepted_params(), json!({"pane":"p2","confirm":true}));
    }

    #[test]
    fn buttons_have_hit_areas_inside_the_card() {
        let l = Layout::new(800.0, 600.0, "Close pane");
        let centre = |[x, y, w, h]: UiRect| [x + w / 2.0, y + h / 2.0];
        assert_eq!(l.button_at(centre(l.cancel)), Some(0));
        assert_eq!(l.button_at(centre(l.accept)), Some(1));
        assert_eq!(l.button_at([l.panel[0] + 2.0, l.panel[1] + 2.0]), None);
        assert!(l.accept[0] + l.accept[2] <= l.panel[0] + l.panel[2]);
        assert!(l.cancel[0] + l.cancel[2] < l.accept[0]);
        // A small window keeps the card inside it.
        let s = Layout::new(300.0, 200.0, "Quit and end all");
        assert!(s.panel[0] >= 0.0 && s.panel[0] + s.panel[2] <= 300.0);
    }

    #[test]
    fn dont_ask_again_is_offered_only_when_nothing_is_running() {
        let idle = describe(
            "pane.close",
            &json!({"pane":"p2"}),
            &layout(),
            &running,
            &no_impact,
        );
        assert_eq!(idle.remember, Some("pane"));
        let busy = describe(
            "pane.close",
            &json!({"pane":"p1"}),
            &layout(),
            &running,
            &no_impact,
        );
        assert_eq!(busy.remember, None);
        let quit = describe("app.quit_all", &json!({}), &layout(), &running, &no_impact);
        assert_eq!(quit.remember, None);
        let tab = describe(
            "tab.close",
            &json!({"tab":"t2"}),
            &layout(),
            &running,
            &no_impact,
        );
        assert_eq!(tab.remember, Some("tab"));
    }

    #[test]
    fn space_toggles_the_box_and_the_box_is_clickable() {
        let mut c = describe(
            "pane.close",
            &json!({"pane":"p2"}),
            &layout(),
            &running,
            &no_impact,
        );
        assert!(!c.dont_ask);
        assert_eq!(
            c.key(&WinitKey::Named(NamedKey::Space), false),
            Outcome::Pending
        );
        assert!(c.dont_ask);
        let l = Layout::new(800.0, 600.0, &c.label);
        let [x, y, _, h] = l.checkbox;
        assert!(l.checkbox_at([x + 4.0, y + h / 2.0]));
        assert!(l.button_at([x + 4.0, y + h / 2.0]).is_none());
        // The box never overlaps the buttons.
        assert!(l.checkbox[1] + l.checkbox[3] <= l.cancel[1]);
    }
}
