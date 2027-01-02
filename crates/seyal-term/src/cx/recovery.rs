//! The card under a pane whose saved-host ssh has ended: the likely reason and the next step.
//!
//! A card exists only for a pane whose row Core marked `ended`, which Core does only after the
//! program's exit, and only while the pane still shows that program's session: while ssh runs,
//! only ssh talks to the person. Nothing here reads a pane's text; the reason selects
//! words and starts nothing. Only a press (or Return in the focused pane) runs a button.

use std::{
    collections::HashMap,
    time::{Duration, Instant},
};

use serde_json::{Value, json};
use winit::keyboard::{Key as WinitKey, ModifiersState, NamedKey};

use super::{A11Y_RECOVERY, App, Overlay, UiRect, UiScene, a11y_ids, contains, panels};
use crate::app::gpu::{UiShape, UiText};
use crate::app::kit::{self, ButtonKind, ButtonState};
use crate::app::rules;
use crate::app::{chrome, tokens};

pub(super) const KEYS_OWNER: &str = "recovery-keys";

#[cfg(test)]
#[path = "recovery_tests.rs"]
mod tests;

/// What a card's button does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::app) enum Act {
    Retry,
    Reconnect,
    EditHost,
    ClosePane,
    InstallKey,
    CopyPublicKey,
    Test,
    CopyKnownHostsPath,
}

impl Act {
    fn label(self) -> &'static str {
        match self {
            Act::Retry => "Retry",
            Act::Reconnect => "Reconnect",
            Act::EditHost => "Edit Host",
            Act::ClosePane => "Close Pane",
            Act::InstallKey => "Install Key\u{2026}",
            Act::CopyPublicKey => "Copy Public Key",
            Act::Test => "Test Connection",
            Act::CopyKnownHostsPath => "Copy Known Hosts Path",
        }
    }

    /// What the button says while its request may be out.
    fn said(self, under_way: bool) -> &'static str {
        match self {
            Act::Retry if under_way => "Retrying\u{2026}",
            Act::Reconnect if under_way => "Reconnecting\u{2026}",
            act => act.label(),
        }
    }
}

/// The words and buttons of one card.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::app) struct Words {
    pub title: String,
    pub text: String,
    /// The first one is what Return runs.
    pub acts: Vec<Act>,
    /// A Retry or Reconnect of this pane is out: its button says so and does nothing.
    pub under_way: bool,
    /// A lost or unexplained end is a caution, not a failure.
    pub caution: bool,
}

/// The card for Core's likely reason. A word this window does not know reads as `unknown`.
/// `at` is the local time the program ended, `HH:MM`, when Core could tell it.
pub(in crate::app) fn words(
    reason: &str,
    host: &str,
    at: Option<&str>,
    key: Option<&str>,
) -> Words {
    use Act::*;
    let card = |title: String, text: String, acts: &[Act], caution: bool| Words {
        title,
        text,
        acts: acts.to_vec(),
        under_way: false,
        caution,
    };
    match reason {
        "no_answer" => card(
            format!("{host} likely did not answer"),
            "It may be switched off, or on a network you can\u{2019}t reach. On a VPN? Check that \
             it is on."
                .into(),
            &[Retry, EditHost, ClosePane],
            false,
        ),
        "refused" => card(
            format!("{host} likely refused the connection"),
            "It answered, but ssh is likely not running there, or not on this port.".into(),
            &[Retry, EditHost, ClosePane],
            false,
        ),
        "name_not_found" => card(
            "The address was likely not found".into(),
            "Check the address for a typo, or your network\u{2019}s DNS.".into(),
            &[EditHost, Retry, ClosePane],
            false,
        ),
        "sign_in_refused" => card(
            "It likely did not accept your key".into(),
            match key {
                Some(key) => format!("Check the user name, or put your key {key} on the host."),
                None => "Check the user name, or put one of your keys on the host.".into(),
            },
            &[InstallKey, CopyPublicKey, Retry],
            false,
        ),
        "host_key_changed" => card(
            "The host\u{2019}s identity has likely changed".into(),
            "A rebuilt server causes this. So does someone intercepting you. Ask whoever runs it \
             before you go on."
                .into(),
            &[CopyKnownHostsPath],
            false,
        ),
        "dropped" => card(
            match at {
                Some(at) => format!("ssh ended at {at}, likely a lost connection"),
                None => "ssh ended, likely a lost connection".into(),
            },
            "Reconnect opens a fresh shell in this pane. Your scrollback stays, and nothing is \
             run again."
                .into(),
            &[Reconnect, ClosePane],
            true,
        ),
        _ => card(
            "ssh ended with an error".into(),
            "Its own message is above. A test signs in once more and names the step that fails."
                .into(),
            &[Test, Retry, ClosePane],
            true,
        ),
    }
}

/// The card of one pane.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::app) struct Card {
    pub host_id: String,
    pub at_ms: u64,
    reason: String,
    /// The host's set key, as a path.
    pub identity_file: Option<String>,
    pub words: Words,
}

/// How long a read of a host's settings is used before it is read again.
const HOST_FRESH: Duration = Duration::from_secs(2);
/// Most ended panes remembered.
const REMEMBERED: usize = 256;

/// The test stand-in for Core: what was asked, and what it answers.
#[cfg(test)]
#[derive(Default)]
pub(in crate::app) struct Stub {
    pub asked: Vec<(String, Value)>,
    pub replies: HashMap<String, Value>,
    /// Keep the reads a draw asks for, unanswered.
    pub hold_reads: bool,
    pub held: Vec<Value>,
}

#[derive(Default)]
pub(in crate::app) struct State {
    /// Stands in for every action of the cards and chip menus that would run something.
    #[cfg(test)]
    pub stub: Option<Stub>,
    /// `identity_file` per host, for the cards that name or copy the key.
    keys: HashMap<String, (Instant, Option<String>)>,
    /// The hosts whose key is being read, by request number, and when a read last failed.
    reading_keys: HashMap<String, u64>,
    unread_keys: HashMap<String, Instant>,
    /// By pane and end time, the session that ended: said to a screen reader when first seen.
    /// A row that still says `ended` after the pane's session was replaced gets no card.
    seen: HashMap<(String, u64), String>,
    /// The button `Tab` moved to, on the card of one pane's one end; the first one otherwise.
    button: Option<(String, u64, usize)>,
    /// When each card, by pane and end, was first drawn.
    pub(in crate::app) drawn: rules::Drawn<(String, u64)>,
    /// The card a key has already been taken by: it waits no more.
    armed: Option<(String, u64)>,
    /// The key list was asked for, to copy a public key from: the request, pane and its button.
    picking: Option<(u64, String, UiRect)>,
    /// The known-hosts path was asked for.
    finding_path: Option<u64>,
    copying_key: Option<u64>,
    /// The Retry or Reconnect each pane waits for: its request number and the end it is for.
    reopening: HashMap<String, (u64, u64)>,
}

// ---------------------------------------------------------------- asking Core
//
// Every action of the cards and chip menus that runs a program goes through one of these three,
// so that a test can stand in for Core and nothing is run.

impl App {
    #[cfg(test)]
    fn stubbed(&mut self, name: &str, params: &Value) -> Option<Value> {
        let stub = self.cx.recovery.stub.as_mut()?;
        stub.asked.push((name.to_owned(), params.clone()));
        Some(stub.replies.get(name).cloned().unwrap_or(Value::Null))
    }

    /// An action that changes the window, with the usual notice when it fails.
    pub(super) fn hook_action(&mut self, name: &str, params: Value) {
        #[cfg(test)]
        if self.stubbed(name, &params).is_some() {
            return;
        }
        self.action(name, params);
    }

    /// A read that may be slow: it runs on the window's worker.
    pub(super) fn hook_launch_asked(&mut self, name: &str, params: Value, asked: Value) {
        #[cfg(test)]
        if self.stubbed(name, &params).is_some() {
            return;
        }
        self.launch_asked(name.to_owned(), params, asked);
    }
}

// ---------------------------------------------------------------- layout

const INSET: f32 = 12.0;
const PAD: f32 = 14.0;
/// Where the title, text and buttons start, right of the warning mark.
const COLUMN: f32 = 44.0;
const TITLE_LINE: f32 = 20.0;
const TEXT_LINE: f32 = 17.0;
const TEXT_SIZE: f32 = 12.0;
const GAP: f32 = 8.0;
const BUTTON: f32 = kit::BUTTON_HEIGHT;
/// Narrower than this, the explanation shows only in a card that takes at most half the pane's
/// height. Narrower than [`LINE_ONLY`]: one line.
const NARROW: f32 = 360.0;
const LINE_ONLY: f32 = 220.0;

/// Where a card and its parts sit, in the same points as the pane's body.
#[derive(Clone, Debug, PartialEq)]
pub(in crate::app) struct Layout {
    pub card: UiRect,
    mark: [f32; 2],
    pub title: UiRect,
    pub text: Vec<(UiRect, String)>,
    pub buttons: Vec<(Act, UiRect)>,
}

fn button_width(act: Act, first: bool, under_way: bool) -> f32 {
    let waits = act.said(under_way) != act.label();
    let chord = (first && enter_cap(act) && !waits).then_some("\u{23ce}");
    let glyph = if act == Act::InstallKey { 20.0 } else { 0.0 };
    kit::button_width(act.said(under_way), chord, false) + glyph
}

/// The first button shows the Return cap where the design does.
fn enter_cap(act: Act) -> bool {
    matches!(act, Act::Retry | Act::Reconnect | Act::EditHost)
}

impl Layout {
    /// Moves everything up by `by`.
    fn lift(&mut self, by: f32) {
        self.card[1] -= by;
        self.mark[1] -= by;
        self.title[1] -= by;
        for (rect, _) in &mut self.text {
            rect[1] -= by;
        }
        for (_, rect) in &mut self.buttons {
            rect[1] -= by;
        }
    }
}

/// The card in `body`, or `None` when the pane has no room for even one line.
pub(in crate::app) fn layout(body: UiRect, words: &Words) -> Option<Layout> {
    let [bx, by, bw, bh] = body;
    let (x, w) = (bx + INSET, bw - 2.0 * INSET);
    let room = bh - 2.0 * INSET;
    let one_line = |first: Act| {
        let h = BUTTON + 2.0 * GAP;
        let button = button_width(first, true, words.under_way).min(w - 36.0);
        if room < h || button < 40.0 {
            return None;
        }
        let y = by + bh - INSET - h;
        let rect = [x + w - button - GAP, y + GAP, button, BUTTON];
        Some(Layout {
            card: [x, y, w, h],
            mark: [x + 16.0, y + h * 0.5],
            title: [x + 30.0, y + GAP, (rect[0] - x - 36.0).max(0.0), BUTTON],
            text: Vec::new(),
            buttons: vec![(first, rect)],
        })
    };
    let first = *words.acts.first()?;
    if bw < LINE_ONLY {
        return one_line(first);
    }
    let column = if bw < NARROW { 34.0 } else { COLUMN };
    let inner = w - column - PAD;
    let narrow = bw < NARROW;
    // A narrow card wraps to more lines rather than cut the sentence short.
    let most = if narrow { 8 } else { 3 };
    let lines = kit::wrap_lines(&words.text, inner, TEXT_SIZE, most);
    // Buttons flow left to right and wrap.
    let mut flow: Vec<(Act, f32, f32, f32)> = Vec::new();
    let (mut left, mut row) = (0.0_f32, 0.0_f32);
    for (i, act) in words.acts.iter().enumerate() {
        let width = button_width(*act, i == 0, words.under_way).min(inner);
        if left > 0.0 && left + width > inner {
            (left, row) = (0.0, row + BUTTON + GAP);
        }
        flow.push((*act, left, row, width));
        left += width + GAP;
    }
    let buttons_h = row + BUTTON;
    let height = |text: usize| {
        PAD + TITLE_LINE
            + if text > 0 {
                4.0 + text as f32 * TEXT_LINE
            } else {
                0.0
            }
            + 10.0
            + buttons_h
            + PAD
    };
    // A short pane loses the explanation first, a narrow one sooner.
    let fits = if narrow { bh * 0.5 } else { room };
    let lines = if height(lines.len()) > fits {
        Vec::new()
    } else {
        lines
    };
    let h = height(lines.len());
    if h > room {
        return one_line(first);
    }
    let y = by + bh - INSET - h;
    let title = [x + column, y + PAD, inner, TITLE_LINE];
    let text: Vec<(UiRect, String)> = lines
        .into_iter()
        .enumerate()
        .map(|(i, line)| {
            let top = title[1] + TITLE_LINE + 4.0 + i as f32 * TEXT_LINE;
            ([x + column, top, inner, TEXT_LINE], line)
        })
        .collect();
    let top = y + h - PAD - buttons_h;
    let buttons = flow
        .into_iter()
        .map(|(act, left, row, width)| (act, [x + column + left, top + row, width, BUTTON]))
        .collect();
    Some(Layout {
        card: [x, y, w, h],
        mark: [x + column * 0.5, title[1] + TITLE_LINE * 0.5],
        title,
        text,
        buttons,
    })
}

// ---------------------------------------------------------------- state and drawing

/// The warning mark: a triangle with its bar and dot.
fn warning(scene: &mut UiScene, [x, y]: [f32; 2], color: [u8; 4]) {
    let (top, left, right) = ([x, y - 7.0], [x - 8.0, y + 6.5], [x + 8.0, y + 6.5]);
    for (a, b) in [(top, left), (left, right), (right, top)] {
        scene.shape(UiShape::stroke(a, b, 1.5, color));
    }
    scene.shape(UiShape::stroke([x, y - 2.0], [x, y + 1.5], 1.5, color));
    scene.shape(UiShape::stroke([x, y + 4.0], [x, y + 4.3], 1.6, color));
}

/// A small key, for `Install Key…`.
fn key_mark(scene: &mut UiScene, [x, y]: [f32; 2], color: [u8; 4]) {
    scene.shape(UiShape {
        rect: [x - 7.0, y - 3.0, 6.0, 6.0],
        border: color,
        border_width: Some(1.4),
        radii: [3.0; 4],
        ..UiShape::default()
    });
    for (a, b) in [
        ([-1.0, 0.0], [6.5, 0.0]),
        ([3.5, 0.0], [3.5, 3.0]),
        ([6.5, 0.0], [6.5, 2.5]),
    ] {
        let at = |p: [f32; 2]| [x + p[0], y + p[1]];
        scene.shape(UiShape::stroke(at(a), at(b), 1.4, color));
    }
}

impl App {
    /// The card `pane` has, if it has one now.
    pub(in crate::app) fn recovery_card(&self, pane: &str) -> Option<Card> {
        let row = self.panels.pane_metadata(pane)?;
        let ended = row.ended.as_ref()?;
        // Saved hosts only, and only once the program is gone.
        let saved = row.saved_host.as_ref()?;
        let state = &self.cx.recovery;
        let view = self.views.iter().find(|view| view.pane == pane)?;
        if state
            .seen
            .get(&(pane.to_owned(), ended.at_ms))
            .is_some_and(|session| *session != view.session)
        {
            return None;
        }
        let identity_file = state
            .keys
            .get(&ended.host_id)
            .and_then(|(_, file)| file.clone());
        let key = identity_file.as_deref().and_then(|file| {
            std::path::Path::new(file)
                .file_name()
                .map(|name| panels::plain(&name.to_string_lossy(), 64))
        });
        let host = panels::plain(&saved.label, 64);
        let mut words = words(&ended.reason, &host, ended.at.as_deref(), key.as_deref());
        words.under_way = state.reopening.contains_key(pane);
        Some(Card {
            host_id: ended.host_id.clone(),
            at_ms: ended.at_ms,
            reason: ended.reason.clone(),
            identity_file,
            words,
        })
    }

    /// Before a frame is drawn: reads what a new card names and says each card once.
    pub(in crate::app) fn recovery_refresh(&mut self) {
        let panes: Vec<(String, String)> = self
            .views
            .iter()
            .map(|view| (view.pane.clone(), view.session.clone()))
            .collect();
        for (pane, session) in panes {
            let Some(card) = self.recovery_card(&pane) else {
                continue;
            };
            let stale = self
                .cx
                .recovery
                .keys
                .get(&card.host_id)
                .is_none_or(|(at, _)| at.elapsed() > HOST_FRESH);
            if card.reason == "sign_in_refused" && stale {
                self.read_host_key(&card.host_id);
            }
            let state = &mut self.cx.recovery;
            if state.seen.len() >= REMEMBERED {
                state.seen.clear();
            }
            let key = (pane.clone(), card.at_ms);
            // A card under a floating pane is said when it comes into sight.
            let hidden =
                self.recovery_shown(&pane).is_none() && self.recovery_layout_under(&pane).is_some();
            let state = &mut self.cx.recovery;
            if hidden || state.seen.contains_key(&key) {
                continue;
            }
            state.seen.insert(key, session);
            if let Some(card) = self.recovery_card(&pane)
                && let Some(first) = card.words.acts.first()
            {
                self.announce(format!("{}. {}, button.", card.words.title, first.label()));
            }
        }
    }

    /// Reads the host's set key off the drawing path; the card is drawn without it until then.
    fn read_host_key(&mut self, host_id: &str) {
        let state = &mut self.cx.recovery;
        let failed = state.unread_keys.get(host_id);
        if state.reading_keys.contains_key(host_id)
            || failed.is_some_and(|at| at.elapsed() < HOST_FRESH)
        {
            return;
        }
        let n = super::requests::next();
        state.reading_keys.insert(host_id.to_owned(), n);
        let mut asked = super::requests::tag("host-key", n);
        asked["host"] = json!(host_id);
        #[cfg(test)]
        if let Some(stub) = self.cx.recovery.stub.as_mut()
            && stub.hold_reads
        {
            stub.held.push(asked);
            return;
        }
        self.launch_asked("host.list".to_owned(), json!({}), asked);
    }

    fn host_key_read(&mut self, value: &Value) -> bool {
        let asked = super::requests::asked(value);
        let Some(host_id) = asked["host"].as_str() else {
            return false;
        };
        let n = self.cx.recovery.reading_keys.get(host_id);
        if asked["owner"] != "host-key" || n.copied() != asked["n"].as_u64() {
            return false;
        }
        self.cx.recovery.reading_keys.remove(host_id);
        // A read that failed is not taken for "no key": it is made again.
        let Some(hosts) = super::requests::body(value).as_array() else {
            let now = Instant::now();
            self.cx.recovery.unread_keys.insert(host_id.to_owned(), now);
            return true;
        };
        let file = hosts
            .iter()
            .find(|host| host["host_id"] == host_id)
            .and_then(|host| host["identity_file"].as_str().map(str::to_owned));
        self.cx.recovery.unread_keys.remove(host_id);
        self.cx
            .recovery
            .keys
            .insert(host_id.to_owned(), (Instant::now(), file));
        self.force_dirty = true;
        true
    }

    /// The pane's own rectangle, which the card is inset from, when the pane is shown.
    fn pane_frame(&self, pane: &str) -> Option<UiRect> {
        let view = self.views.iter().find(|view| view.pane == pane)?;
        Some(self.geometry().view(view).card)
    }

    /// The pane's card where it is shown: what is drawn, takes keys and presses, and is read
    /// aloud. None under a floating pane that covers any of the card's own box.
    fn recovery_shown(&self, pane: &str) -> Option<(Card, Layout)> {
        let (card, layout) = self.recovery_layout_under(pane)?;
        let view = self.views.iter().find(|view| view.pane == pane)?;
        let [bx, by, bw, bh] = layout.card;
        let geometry = self.geometry();
        let covered = !view.floating
            && self.views.iter().filter(|over| over.floating).any(|over| {
                let [x, y, w, h] = geometry.view(over).card;
                bx < x + w && bx + bw > x && by < y + h && by + bh > y
            });
        (!covered).then_some((card, layout))
    }

    #[cfg(test)]
    fn recovery_layout(&self, pane: &str) -> Option<(Card, Layout)> {
        self.recovery_shown(pane)
    }

    /// Where the card goes in its pane, whatever lies over it.
    fn recovery_layout_under(&self, pane: &str) -> Option<(Card, Layout)> {
        let card = self.recovery_card(pane)?;
        let mut layout = layout(self.pane_frame(pane)?, &card.words)?;
        // ssh's own words stay in sight: they are the lines above the cursor, so on a full
        // screen the card goes to the top of the pane instead of over them.
        let view = self.views.iter().find(|view| view.pane == pane)?;
        let content = self.geometry().view(view).content;
        let written = self
            .rt
            .screen(&view.session)
            .and_then(|(screen, _)| screen.cursor)
            .map(|cursor| content[1] + (f32::from(cursor.y) + 1.0) * self.cell.1 / self.scale);
        if written.is_some_and(|bottom| bottom > layout.card[1]) {
            layout.lift(layout.card[1] - content[1]);
        }
        Some((card, layout))
    }

    /// Called once per visible pane, over its text.
    pub(in crate::app) fn recovery_draw(&self, scene: &mut UiScene, pane: &str, _body: UiRect) {
        let Some((card, at)) = self.recovery_shown(pane) else {
            return;
        };
        self.cx.recovery.drawn.show((pane.to_owned(), card.at_ms));
        let colors = self.chrome_colors();
        let focused = pane == self.focused && self.overlay == Overlay::None && !self.cx_open();
        kit::popover_surface(scene, at.card, kit::Radius::HoverCard, colors);
        let mark = if card.words.caution {
            colors.status_color(crate::app::appearance::Status::AwaitingInput)
        } else {
            colors.danger
        };
        warning(scene, at.mark, mark);
        scene.text(UiText {
            rect: at.title,
            text: card.words.title.clone(),
            color: colors.text,
            size: 13.0,
            weight: true,
            ..UiText::default()
        });
        for (rect, line) in &at.text {
            chrome::label(
                scene,
                *rect,
                line,
                TEXT_SIZE,
                tokens::text_secondary(colors.dark),
                false,
            );
        }
        let pointer = self.logical_pointer();
        let on = self.recovery_button(pane, &card);
        for (i, (act, rect)) in at.buttons.iter().enumerate() {
            let kind = match act {
                Act::ClosePane => ButtonKind::Plain,
                // A changed identity offers nothing to hurry into.
                Act::CopyKnownHostsPath => ButtonKind::Secondary,
                _ if i == 0 => ButtonKind::Primary,
                _ => ButtonKind::Secondary,
            };
            let label = act.said(card.words.under_way);
            let waits = label != act.label();
            let state = ButtonState {
                hot: !waits && contains(*rect, pointer),
                focused: focused && i == on,
                ..ButtonState::default()
            };
            let chord = (i == 0 && on == 0 && !waits && enter_cap(*act)).then_some("\u{23ce}");
            if *act == Act::InstallKey {
                kit::pill_button(scene, *rect, "", kind, state, None, colors);
                let ink = if kind == ButtonKind::Primary {
                    tokens::ON_LENS
                } else {
                    colors.text
                };
                let label = kit::text_width_w(act.label(), 12.5, kit::Weight::Medium);
                let left = rect[0] + (rect[2] - label - 20.0).max(0.0) * 0.5;
                key_mark(scene, [left + 7.0, rect[1] + rect[3] * 0.5], ink);
                chrome::label(
                    scene,
                    [
                        left + 20.0,
                        rect[1],
                        rect[0] + rect[2] - left - 20.0,
                        rect[3],
                    ],
                    act.label(),
                    12.5,
                    ink,
                    false,
                );
            } else {
                kit::pill_button(scene, *rect, label, kind, state, chord, colors);
            }
        }
    }

    /// Runs one button. Only a person's press or Return gets here.
    fn recovery_run(&mut self, pane: &str, card: &Card, act: Act, button: UiRect) {
        let host_id = card.host_id.clone();
        match act {
            Act::Retry | Act::Reconnect => {
                // What is typed for the host is saved first, or nothing is started.
                if self.cx.recovery.reopening.contains_key(pane)
                    || !super::panel::settle(self, &host_id)
                {
                    return;
                }
                let n = super::requests::next();
                let reopening = &mut self.cx.recovery.reopening;
                reopening.insert(pane.to_owned(), (n, card.at_ms));
                let mut asked = super::requests::tag("reopen", n);
                asked["pane"] = json!(pane);
                self.hook_launch_asked("remote.reopen_session", json!({"pane": pane}), asked);
            }
            Act::EditHost => {
                self.cx_ask(json!({"view": "manage", "host_id": host_id, "tab": "details"}));
            }
            Act::ClosePane => self.request_pane_close(pane),
            Act::InstallKey => self.cx_card(super::cards::Card::InstallKey {
                host_id,
                key: card.identity_file.clone(),
            }),
            Act::CopyPublicKey => match &card.identity_file {
                Some(file) => self.copy_public_key(file),
                None => {
                    let n = super::requests::next();
                    self.cx.recovery.picking = Some((n, pane.to_owned(), button));
                    let asked = super::requests::tag(KEYS_OWNER, n);
                    self.hook_launch_asked("sshkey.list", json!({"usage": false}), asked);
                }
            },
            Act::Test => {
                if super::panel::settle(self, &host_id) {
                    self.cx_card(super::cards::Card::Test { host_id });
                }
            }
            Act::CopyKnownHostsPath => {
                let n = super::requests::next();
                self.cx.recovery.finding_path = Some(n);
                let asked = super::requests::tag("known-hosts", n);
                self.hook_launch_asked("host.known_hosts_path", json!({"host_id": host_id}), asked);
            }
        }
        self.force_dirty = true;
    }

    /// Core reads the public file; this window only copies what it answers.
    pub(in crate::app) fn copy_public_key(&mut self, file: &str) {
        let n = super::requests::next();
        self.cx.recovery.copying_key = Some(n);
        self.hook_launch_asked(
            "sshkey.public_key",
            json!({"file": file}),
            super::requests::tag("copy-public-key", n),
        );
    }

    fn copied_public_key(&mut self, value: &Value) -> bool {
        let Some(_) = self
            .cx
            .recovery
            .copying_key
            .take_if(|n| super::requests::answers(value, "copy-public-key", *n))
        else {
            return false;
        };
        if let Some(error) = value.get("error") {
            self.fail(
                "sshkey.public_key",
                error["code"].as_str().unwrap_or(""),
                &panels::plain(error["message"].as_str().unwrap_or(""), 200),
            );
        } else if let Some(key) = value["public_key"].as_str().filter(|k| !k.is_empty()) {
            let mut clipboard = crate::clipboard::RealClipboard;
            if self.copy_text(&mut clipboard, "The public key", key) {
                self.confirm("Public key copied");
            }
        }
        true
    }

    /// A press in `pane`'s body, before a selection starts; `point` is in the pane's coordinates.
    pub(in crate::app) fn recovery_click(&mut self, pane: &str, point: (f32, f32)) -> bool {
        let Some((card, at)) = self.recovery_shown(pane) else {
            return false;
        };
        let point = [point.0, point.1];
        if !contains(at.card, point) {
            return false;
        }
        match at.buttons.iter().find(|(_, rect)| contains(*rect, point)) {
            Some(&(act, rect)) => self.recovery_run(pane, &card, act, rect),
            None if pane != self.focused => self.action("pane.focus", json!({"pane": pane})),
            None => {}
        }
        self.force_dirty = true;
        self.sync();
        true
    }

    /// A key on the focused pane when its row has `ended` and its program has exited.
    pub(in crate::app) fn recovery_key(&mut self, key: &WinitKey) -> bool {
        // While typing goes to several panes, a key here is for the others too.
        if self.input_sessions().len() > 1 {
            return false;
        }
        let pane = self.focused.clone();
        let Some((card, at)) = self.recovery_shown(&pane) else {
            // A card that is out of sight still keeps the key from the ended program.
            return self.recovery_card(&pane).is_some();
        };
        // The card appeared by itself: a key on its way to the program goes nowhere.
        let this = (pane.clone(), card.at_ms);
        if self.cx.recovery.armed.as_ref() != Some(&this) {
            let shown = self.cx.recovery.drawn.since(&this);
            if !rules::seen_long_enough(shown, self.typed_before, Instant::now()) {
                return true;
            }
            self.cx.recovery.armed = Some(this);
        }
        let on = self.recovery_button(&pane, &card);
        let shift = self.modifiers.shift_key();
        let plain = self.modifiers.is_empty();
        let count = at.buttons.len();
        let space = match key {
            WinitKey::Named(NamedKey::Space) => true,
            WinitKey::Character(c) => c.as_str() == " ",
            _ => false,
        };
        if *key == WinitKey::Named(NamedKey::Tab)
            && (self.modifiers - ModifiersState::SHIFT).is_empty()
        {
            let next = (on + if shift { count.saturating_sub(1) } else { 1 }) % count.max(1);
            self.cx.recovery.button = Some((pane, card.at_ms, next));
            self.force_dirty = true;
            self.sync();
        } else if (space || *key == WinitKey::Named(NamedKey::Enter))
            && plain
            && let Some(&(act, rect)) = at.buttons.get(on)
        {
            self.recovery_run(&pane, &card, act, rect);
            self.sync();
        }
        true
    }

    /// The button of `card` that has the keyboard: the first one when the card arrives.
    fn recovery_button(&self, pane: &str, card: &Card) -> usize {
        match &self.cx.recovery.button {
            Some((on, at_ms, button)) if on == pane && *at_ms == card.at_ms => *button,
            _ => 0,
        }
    }

    /// The cards of the shown panes, then their host chips, by place.
    fn recovery_rows(&self) -> Vec<(u64, String, bool)> {
        let mut rows = Vec::new();
        for (i, view) in self.views.iter().enumerate() {
            let Some((card, _)) = self.recovery_shown(&view.pane) else {
                continue;
            };
            let id = A11Y_RECOVERY + 0x100 + i as u64 * 8;
            rows.push((
                id,
                format!("{}. {}", card.words.title, card.words.text),
                false,
            ));
            for (k, act) in card.words.acts.iter().enumerate() {
                let focused =
                    view.pane == self.focused && k == self.recovery_button(&view.pane, &card);
                rows.push((
                    id + 1 + k as u64,
                    format!("{}, button", act.said(card.words.under_way)),
                    focused,
                ));
            }
        }
        rows.extend(self.chip_rows());
        rows
    }

    /// What each button among [`Self::recovery_rows`] stands for: a pane, the ending its card is
    /// about and the action; or a pane's chip. A screen reader's id is bound to that.
    fn recovery_keys(&self) -> a11y_ids::Keys {
        let mut keys = a11y_ids::Keys::new();
        for (i, view) in self.views.iter().enumerate() {
            let Some((card, _)) = self.recovery_shown(&view.pane) else {
                continue;
            };
            let id = A11Y_RECOVERY + 0x100 + i as u64 * 8;
            for (k, act) in card.words.acts.iter().enumerate() {
                let key = format!("card {} {} {} {act:?}", view.pane, card.host_id, card.at_ms);
                keys.push((id + 1 + k as u64, key));
            }
        }
        keys.extend(self.chip_keys());
        keys
    }

    pub(in crate::app) fn recovery_accessible(&self) -> Option<panels::AccessiblePanel> {
        let mut rows = self.recovery_rows();
        self.cx.ids.bind(&mut rows, self.recovery_keys());
        (!rows.is_empty()).then(|| panels::AccessiblePanel {
            id: A11Y_RECOVERY,
            label: "Pane connections".into(),
            rows,
        })
    }

    pub(in crate::app) fn recovery_accessible_click(&mut self, node: accesskit::NodeId) -> bool {
        // Its target where it is now, else nothing.
        let Some(at) = self.cx.ids.place(node.0, self.recovery_keys()) else {
            return false;
        };
        if self.chip_row_click(accesskit::NodeId(at)) {
            return true;
        }
        let Some(slot) = at.checked_sub(A11Y_RECOVERY + 0x100) else {
            return false;
        };
        let (Some(view), Some(k)) = (
            self.views.get((slot / 8) as usize),
            (slot % 8).checked_sub(1),
        ) else {
            return false;
        };
        let pane = view.pane.clone();
        let Some((card, layout)) = self.recovery_shown(&pane) else {
            return false;
        };
        let Some(&act) = card.words.acts.get(k as usize) else {
            return false;
        };
        let drawn = layout.buttons.iter().find(|(a, _)| *a == act);
        let button = drawn.map_or_else(|| layout.card, |(_, rect)| *rect);
        self.recovery_run(&pane, &card, act, button);
        self.sync();
        true
    }

    /// A Retry or Reconnect answered. For a pane that has closed, or runs again, nothing is
    /// said; the layout is still read, so a session that did start is shown.
    fn reopened(&mut self, value: &Value) -> bool {
        let asked = super::requests::asked(value);
        let pane = match asked["pane"].as_str() {
            Some(pane) => Some(pane.to_owned()),
            // Only a test's hand-made reply has no tag: it stands for whatever is waiting.
            None if cfg!(test) => self.cx.recovery.reopening.keys().next().cloned(),
            None => None,
        };
        let waiting = pane.and_then(|pane| {
            let (n, at_ms) = *self.cx.recovery.reopening.get(&pane)?;
            super::requests::answers(value, "reopen", n).then_some((pane, at_ms))
        });
        let Some((pane, at_ms)) = waiting else {
            return false;
        };
        self.cx.recovery.reopening.remove(&pane);
        self.force_dirty = true;
        let same_end = self
            .panels
            .pane_metadata(&pane)
            .and_then(|row| row.ended.as_ref())
            .is_some_and(|ended| ended.at_ms == at_ms);
        let same_session = self
            .views
            .iter()
            .find(|view| view.pane == pane)
            .is_none_or(|view| {
                let seen = self.cx.recovery.seen.get(&(pane.clone(), at_ms));
                seen.is_none_or(|session| *session == view.session)
            });
        match value.get("error") {
            None => {
                self.result = None;
                self.after_action("remote.reopen_session", value);
                self.request_layout();
            }
            Some(error) if same_end && same_session => {
                let code = error["code"].as_str().unwrap_or("");
                let message = error["message"].as_str().unwrap_or("");
                self.fail("remote.reopen_session", code, &panels::plain(message, 200));
            }
            Some(_) => {}
        }
        true
    }

    /// A new menu or overlay supersedes the pending picker, even if it closes before the reply.
    pub(in crate::app) fn cancel_recovery_key_picker(&mut self) {
        self.cx.recovery.picking = None;
    }

    pub(in crate::app) fn recovery_answered(&mut self, name: &str, value: &Value) -> bool {
        if self.card_answered(name, value) {
            return true;
        }
        match name {
            "sshkey.public_key" => self.copied_public_key(value),
            "remote.reopen_session" => self.reopened(value),
            "host.list" => self.host_key_read(value),
            "sshkey.list" => {
                let Some((_, pane, button)) = self
                    .cx
                    .recovery
                    .picking
                    .take_if(|(n, ..)| super::requests::answers(value, KEYS_OWNER, *n))
                else {
                    return false;
                };
                if self.overlay != Overlay::None || self.recovery_card(&pane).is_none() {
                    return true;
                }
                if let Some(error) = value.get("error") {
                    let message = error["message"].as_str().unwrap_or("");
                    self.failed(
                        "Couldn\u{2019}t list your keys",
                        panels::plain(message, 200),
                    );
                } else {
                    self.chip_keys_menu(&pane, button, value);
                }
                true
            }
            "host.known_hosts_path"
                if self
                    .cx
                    .recovery
                    .finding_path
                    .is_some_and(|n| super::requests::answers(value, "known-hosts", n)) =>
            {
                self.cx.recovery.finding_path = None;
                if let Some(error) = value.get("error") {
                    let code = error["code"].as_str().unwrap_or("");
                    let message = error["message"].as_str().unwrap_or("");
                    self.fail(name, code, &panels::plain(message, 200));
                } else {
                    let path = crate::app::panels::path(value["path"].as_str().unwrap_or(""));
                    let mut clipboard = crate::clipboard::RealClipboard;
                    if path.is_empty() {
                        self.failed(
                            "Nothing was copied",
                            "There is no known hosts file path that can be used".to_owned(),
                        );
                    } else if self.copy_text(&mut clipboard, "The path", &path) {
                        self.confirm("Path copied");
                    }
                }
                true
            }
            _ => false,
        }
    }
}
