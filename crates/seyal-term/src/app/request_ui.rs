//! The window's side of the request card: building it from the pending list, and what keys and
//! clicks do to it. Every answer is a typed action Core already has (`request.answer`,
//! `schedule.approve`, `pane.focus`); nothing here decides what is allowed.

use super::field_editor::{Line, LineKey};
use super::request_card::{self as card, Card, Kind};
use super::request_layout::{self as layout, Laid, Target, View};
use super::text_edit::EditCommand;
use super::*;

const ANSWER_MAX: usize = 64 * 1024;

/// A card takes keyboard focus on its own only when the person is not typing.
const TYPING_QUIET: Duration = Duration::from_millis(1500);

/// Whether a card that just appeared may take keyboard focus: toasts are not off, the window is
/// the one in front, and no key went to a terminal a moment ago.
pub(super) fn takes_focus(
    mode: notices::Mode,
    window_focused: bool,
    last_typed: Option<Instant>,
    now: Instant,
) -> bool {
    mode != notices::Mode::Off
        && window_focused
        && last_typed.is_none_or(|at| now.saturating_duration_since(at) >= TYPING_QUIET)
}

fn unix_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

impl App {
    pub(super) fn remaining_ms(&self, card: &Card) -> Option<u64> {
        card.expires_in_ms
            .map(|ms| ms.saturating_sub(self.pending_read_at.elapsed().as_millis() as u64))
    }

    fn waiting_cards(&self) -> usize {
        self.pending_requests
            .iter()
            .filter(|r| {
                !self
                    .dismissed_approvals
                    .contains(r["id"].as_str().unwrap_or(""))
            })
            .count()
    }

    /// The card for `request` laid out for a window `w` by `h`.
    pub(super) fn lay_out_card(&self, request: &Value, w: f32, h: f32) -> (Card, Laid) {
        let card = Card::from_request(request);
        let cursor = if matches!(card.kind, Kind::Pick | Kind::Multi { .. }) {
            self.selected
        } else {
            0
        };
        let laid = layout::lay_out(&View {
            card: &card,
            position: (1, self.waiting_cards().max(1)),
            remaining_ms: self.remaining_ms(&card),
            now_ms: unix_ms(),
            cursor,
            checked: &self.card_checked,
            input: &self.attention_query,
            focus: self.card_focus,
            details_open: self.card_details,
            scroll: self.card_scroll,
            seen_end: self.card_seen_end,
            error: self.card_error.as_deref(),
            has_focus: self.attention_focused,
            window: (w, h),
        });
        (card, laid)
    }

    /// The button focus a fresh card starts on: Don't allow for an approval, Send for a question.
    pub(super) fn default_card_focus(request: &Value) -> Target {
        let card = Card::from_request(request);
        match &card.kind {
            Kind::AgentPrompt(_) if card.pane().is_some() => Target::OpenPane,
            Kind::AgentPrompt(_) => Target::NotNow,
            Kind::Unknown(kind) if kind == "agent_prompt" => Target::NotNow,
            Kind::Approve(_) | Kind::Unknown(_) => Target::Deny,
            _ => Target::Send,
        }
    }

    /// Text for the answer box of an agent's question: added as it is, or refused whole.
    pub(super) fn answer_text(&mut self, text: &str) {
        let error = match super::form::field_line(text) {
            Ok(line) if line.is_empty() => return,
            Ok(line) => {
                if self
                    .attention_edit
                    .insert(&mut self.attention_query, &line, ANSWER_MAX)
                {
                    self.card_error = None;
                    return;
                }
                cx::NOT_ADDED
            }
            Err(why) => why,
        };
        self.card_error = Some(error.to_owned());
        self.announce(error.to_owned());
    }

    pub(super) fn answer_line(&self) -> Line<'_> {
        Line {
            text: &self.attention_query,
            edit: &self.attention_edit,
            preedit: self.attention_focused.then_some(&self.preedit),
        }
    }

    /// Announces something a person must hear (a request, an error, a paste prompt). It has its
    /// own slot: terminal output, which feeds the throttled one, cannot replace it.
    pub(super) fn announce(&mut self, text: String) {
        self.last_announcement = text.clone();
        self.priority_announcement = Some((text, Instant::now()));
        self.pending_announcement = None;
        self.last_announcement_at = Instant::now();
    }

    /// What the status node says now: a recent priority announcement, else the latest line.
    pub(super) fn announcement_now(&self) -> &str {
        match &self.priority_announcement {
            Some((text, at)) if at.elapsed() < Duration::from_secs(15) => text,
            _ => &self.last_announcement,
        }
    }

    /// A request is first in line and nothing is open: show it. With toasts off it still shows,
    /// but never takes the keyboard (`takes_focus`): something you must decide is not hidden.
    pub(super) fn open_attention_if_allowed(&mut self) {
        // Never over what the person is writing; the bell still shows the request.
        if self.overlay != Overlay::None
            || self.eligible_request().is_none()
            || self.composer_owns()
        {
            return;
        }
        let focus = takes_focus(
            self.toast_mode,
            self.window_focused,
            self.last_typed_at,
            Instant::now(),
        );
        self.open_attention(focus);
    }

    /// Opens the card for the request first in line. `focus`: keyboard focus goes to it too.
    pub(super) fn open_attention(&mut self, focus: bool) {
        let Some(request) = self.eligible_request().cloned() else {
            return;
        };
        self.set_overlay(Overlay::Attention);
        self.attention_focused = focus;
        let [_, _, w, h] = self.geometry().viewport;
        let (card, laid) = self.lay_out_card(&request, w, h);
        let said = match card.facts() {
            Some(f) if laid.reviewable => format!(
                "{}. {} asks to: {}. Risk {}.",
                card.kicker().to_lowercase(),
                f.asker,
                f.summary
                    .as_deref()
                    .unwrap_or("something Seyal cannot describe"),
                f.risk.label()
            ),
            _ => format!("{}. {}", card.kicker().to_lowercase(), card.title),
        };
        self.announce(said);
    }

    /// Opens the exact pending request selected from a run's pane-scoped approval projection.
    pub(super) fn open_exact_request(&mut self, request: Value) -> bool {
        if request["status"] != "pending" || request["id"].as_str().is_none() {
            return false;
        }
        let id = request["id"].as_str().unwrap_or_default().to_owned();
        self.replace_pending(|app| {
            app.dismissed_approvals.remove(&id);
            app.pending_requests.retain(|existing| existing["id"] != id);
            app.pending_requests.insert(0, request);
            app.pending_total = app.pending_total.max(app.pending_requests.len());
        });
        self.attention_shown_at = Some(Instant::now());
        self.open_attention(true);
        self.force_dirty = true;
        true
    }

    /// Sets the request aside without answering. It stays pending: the notification centre and
    /// the needs-you mark still reach it, and it is not shown again by itself.
    pub(super) fn set_aside(&mut self, id: &str) {
        let id = id.to_owned();
        self.replace_pending(|app| {
            app.dismissed_approvals.insert(id);
        });
        self.set_overlay(Overlay::None);
        self.force_dirty = true;
    }

    /// Runs the typed call that answers the request, then drops it from the list. A refusal from
    /// Core stays as a notice and leaves the request where it was.
    pub(super) fn answer_with(&mut self, id: &str, method: &str, params: Value) {
        match self.rt.call(method, params) {
            Ok(_) => self.drop_request(id),
            // Core refused what was typed (a pattern it applies, a limit): say so by the field
            // and keep the request, instead of a notice that leaves the card unchanged.
            Err(error) if error.code == "invalid_params" && method == "request.answer" => {
                self.card_error = Some(error.message.clone());
                self.announce(format!("Answer refused. {}", error.message));
            }
            Err(error) => {
                let (text, detail) = notices::failure(method, &error.code, &error.message);
                let title = self.failure_title(method);
                self.notify_error(&title, &text, detail);
                // Another client may have answered it, or it expired: read the list again.
                self.reload_pending(false);
            }
        }
        // The card closes with its last request; the inbox, which also answers, stays open.
        if self.overlay == Overlay::Attention && self.eligible_request().is_none() {
            self.set_overlay(Overlay::None);
        }
        self.force_dirty = true;
    }

    /// What pressing `target` on the card in front does. `by_key` keys are checked against the
    /// half-second wait; a click is deliberate and takes focus (the wait still applies to Allow).
    pub(super) fn activate_card(
        &mut self,
        target: Target,
        request: &Value,
        laid: &Laid,
        repeat: bool,
    ) {
        let now = Instant::now();
        let card = Card::from_request(request);
        let id = card.id.clone();
        let shown = answer_enabled(repeat, true, self.attention_shown_at, now);
        match target {
            Target::Allow if laid.allow && shown && self.drawn_long_enough(&id, now) => {
                if let Some((method, params)) = card.allow_call() {
                    self.answer_with(&id, &method, params);
                }
            }
            Target::Deny if shown && card.deny_offered() => {
                let (method, params) = card.deny_call();
                self.answer_with(&id, &method, params);
            }
            Target::OpenPane => {
                if let Some(pane) = card.pane() {
                    let focused = match &card.kind {
                        Kind::AgentPrompt(prompt) => self.action_checked(
                            "agent.focus",
                            json!({"agent": prompt.agent, "session": prompt.session, "pane": pane}),
                        ),
                        _ => self.action_checked("pane.focus", json!({"pane": pane})),
                    };
                    if focused {
                        self.set_aside(&id);
                        self.sync();
                    }
                }
            }
            Target::NotNow => self.set_aside(&id),
            Target::Send if laid.send && shown => {
                let value = match &card.kind {
                    Kind::Pick => card
                        .items
                        .get(self.selected)
                        .map(|(i, _)| ("value", json!(i))),
                    Kind::Multi { .. } => Some((
                        "values",
                        json!(card::chosen_ids(&card.items, &self.card_checked)),
                    )),
                    Kind::Prompt(schema) => card::check_prompt(schema, &self.attention_query)
                        .ok()
                        .map(|v| ("value", v)),
                    _ => None,
                };
                if let Some((key, value)) = value {
                    self.answer_with(&id, "request.answer", json!({"id": id, key: value}));
                }
            }
            Target::Option(i) => {
                self.selected = i;
                if matches!(card.kind, Kind::Multi { .. }) && !self.card_checked.remove(&i) {
                    self.card_checked.insert(i);
                }
            }
            Target::Details => self.card_details = !self.card_details,
            Target::Panel => self.attention_focused = true,
            _ => {}
        }
        self.force_dirty = true;
    }

    /// A key while the card has keyboard focus. Only called with the card focused.
    pub(super) fn attention_key(&mut self, key: &WinitKey, repeat: bool, leader: bool) {
        let Some(request) = self.eligible_request().cloned() else {
            if *key == WinitKey::Named(NamedKey::Escape) {
                self.set_overlay(Overlay::None);
            }
            return;
        };
        let [_, _, w, h] = self.geometry().viewport;
        let (card, laid) = self.lay_out_card(&request, w, h);
        let id = card.id.clone();
        let now = Instant::now();
        if *key == WinitKey::Named(NamedKey::Escape) {
            self.set_aside(&id);
            return;
        }
        let order = layout::focus_order(&laid);
        let step = |app: &mut App, forward: bool| {
            if let Some(at) = order.iter().position(|t| *t == app.card_focus) {
                let next = if forward {
                    (at + 1) % order.len()
                } else {
                    (at + order.len() - 1) % order.len()
                };
                app.card_focus = order[next];
            } else if let Some(first) = order.first() {
                app.card_focus = *first;
            }
        };
        let typing = matches!(card.kind, Kind::Prompt(_));
        if typing && let Some(edit) = self.line_key(key, self.answer_line().selected()) {
            match edit {
                LineKey::Paste(text) => self.answer_text(&text),
                LineKey::Edit(command) => {
                    self.attention_edit
                        .apply(&mut self.attention_query, command, ANSWER_MAX);
                    self.card_error = None;
                }
                LineKey::Consumed => {}
            }
            self.force_dirty = true;
            return;
        }
        match key {
            WinitKey::Named(NamedKey::Tab) => step(self, !self.modifiers.shift_key()),
            WinitKey::Named(NamedKey::ArrowLeft) if !typing => step(self, false),
            WinitKey::Named(NamedKey::ArrowRight) if !typing => step(self, true),
            WinitKey::Named(NamedKey::PageDown) => self.scroll_card(laid.panel[3] * 0.6),
            WinitKey::Named(NamedKey::PageUp) => self.scroll_card(-laid.panel[3] * 0.6),
            WinitKey::Named(NamedKey::ArrowDown)
                if matches!(card.kind, Kind::Approve(_) | Kind::AgentPrompt(_)) =>
            {
                self.scroll_card(40.0);
            }
            WinitKey::Named(NamedKey::ArrowUp)
                if matches!(card.kind, Kind::Approve(_) | Kind::AgentPrompt(_)) =>
            {
                self.scroll_card(-40.0);
            }
            WinitKey::Named(NamedKey::ArrowDown) if !typing => {
                self.selected = (self.selected + 1).min(card.items.len().saturating_sub(1));
            }
            WinitKey::Named(NamedKey::ArrowUp) if !typing => {
                self.selected = self.selected.saturating_sub(1);
            }
            WinitKey::Named(NamedKey::Space) if matches!(card.kind, Kind::Multi { .. }) => {
                self.activate_card(Target::Option(self.selected), &request, &laid, repeat);
            }
            WinitKey::Named(NamedKey::Space) if matches!(card.kind, Kind::Pick) => {}
            WinitKey::Named(NamedKey::Space) if typing && !leader => {
                // winit delivers the space bar as NamedKey::Space, not Character(" "); without this
                // a free-text answer drops every space ("fix the login test" -> "fixthelogintest").
                self.answer_text(" ");
            }
            WinitKey::Named(NamedKey::Enter) => {
                let target = if order.contains(&self.card_focus) {
                    self.card_focus
                } else if matches!(card.kind, Kind::AgentPrompt(_)) {
                    card.pane().map_or(Target::NotNow, |_| Target::OpenPane)
                } else {
                    Target::Deny
                };
                self.activate_card(target, &request, &laid, repeat);
            }
            WinitKey::Character(text) if typing && !leader => {
                self.answer_text(text);
            }
            WinitKey::Character(text) if matches!(card.kind, Kind::Approve(_)) => {
                // Y and N answer only a card that was drawn whole for the half second.
                let reviewable = laid.reviewable && self.drawn_long_enough(&id, now);
                if !repeat
                    && let Some(approve) = approval_answer(
                        text,
                        reviewable && laid.allow,
                        self.attention_focused,
                        self.attention_shown_at,
                        now,
                    )
                {
                    self.activate_card(
                        if approve { Target::Allow } else { Target::Deny },
                        &request,
                        &laid,
                        repeat,
                    );
                }
            }
            _ => {}
        }
        self.force_dirty = true;
    }

    /// A press on the card or outside it. True when the card used it.
    pub(super) fn attention_click(&mut self) -> bool {
        let Some(request) = self.eligible_request().cloned() else {
            return false;
        };
        let [_, _, w, h] = self.geometry().viewport;
        let (_, laid) = self.lay_out_card(&request, w, h);
        let p = self.logical_pointer();
        if let Some(rect) =
            layout::answer_rect(&laid).filter(|&r| crate::app::scene::contains(r, p))
        {
            let at = self.answer_line().hit(rect, 14.0, p[0]);
            self.attention_focused = true;
            let edit = if self.modifiers.shift_key() {
                EditCommand::ExtendTo(at)
            } else {
                EditCommand::SetCaret(at)
            };
            self.attention_edit
                .apply(&mut self.attention_query, edit, ANSWER_MAX);
            self.force_dirty = true;
            self.sync();
            return true;
        }
        let Some(target) = layout::hit_at(&laid, p) else {
            return false;
        };
        // A click gives the card keyboard focus, then does what the part under it does.
        self.attention_focused = true;
        if matches!(
            target,
            Target::Allow | Target::Deny | Target::NotNow | Target::OpenPane | Target::Send
        ) {
            self.card_focus = target;
        }
        self.activate_card(target, &request, &laid, false);
        self.sync();
        true
    }
}

impl App {
    /// A screen reader pressing control number `index` of the card (or of the paste prompt).
    pub(super) fn accessible_card_click(&mut self, index: usize) {
        let [_, _, w, h] = self.geometry().viewport;
        if self.overlay == Overlay::Paste {
            let Some(summary) = &self.paste_summary else {
                return;
            };
            let laid = super::paste_card::lay_out(summary, self.paste_focus, (w, h));
            match laid
                .controls
                .get(index)
                .filter(|c| c.enabled)
                .map(|c| c.target)
            {
                Some(Target::Send) => self.paste_finish(true),
                Some(Target::NotNow) => self.paste_finish(false),
                _ => {}
            }
        } else if let Some(request) = self.eligible_request().cloned() {
            let (_, laid) = self.lay_out_card(&request, w, h);
            if let Some(target) = laid
                .controls
                .get(index)
                .filter(|c| c.enabled)
                .map(|c| c.target)
                && target != Target::Panel
            {
                self.attention_focused = true;
                self.activate_card(target, &request, &laid, false);
            }
        }
        self.force_dirty = true;
        self.sync();
    }

    /// Whether `point` is over the card in front.
    pub(super) fn card_contains(&self, point: Point) -> bool {
        let Some(request) = self.eligible_request() else {
            return false;
        };
        let [_, _, w, h] = self.geometry().viewport;
        let (_, laid) = self.lay_out_card(request, w, h);
        contains(laid.panel, point)
    }

    /// Scrolls the card body by `dy` logical pixels (when it is taller than the window), and
    /// remembers once the end has been in view: Allow waits for that.
    pub(super) fn scroll_card(&mut self, dy: f32) {
        let [_, _, w, h] = self.geometry().viewport;
        self.scroll_card_in(dy, w, h);
    }

    pub(super) fn scroll_card_in(&mut self, dy: f32, w: f32, h: f32) {
        let Some(request) = self.eligible_request().cloned() else {
            return;
        };
        let (_, laid) = self.lay_out_card(&request, w, h);
        if laid.scroll_max <= 0.0 {
            return;
        }
        self.card_scroll = (laid.scroll + dy).clamp(0.0, laid.scroll_max);
        let (_, again) = self.lay_out_card(&request, w, h);
        if again.at_end {
            self.card_seen_end = true;
        }
        self.force_dirty = true;
    }

    /// The pop-ups to draw now, laid out in the workspace.
    pub(super) fn popup_layout(&self) -> Vec<notices::Popup> {
        let now = Instant::now();
        let release_allowed = self.whats_new_visible(now);
        let mut shown = self.notices.popups(self.toast_mode, now);
        shown.retain(|notice| notice.level != notices::Level::Release || release_allowed);
        let workspace = self.geometry().workspace;
        // The close dialog is centred over a scrim: a toast that would touch it waits, and
        // nothing else moves.
        let dialog = self.strip_layout().map(|l| l.rect);
        let chord = self.command_chord(keys::Command::JumpToAttention);
        notices::clear_of(
            notices::layout_popups_with_key(workspace, 0.0, &shown, chord.as_deref()),
            dialog,
        )
    }

    /// Goes to the agent a toast is about (not to whichever agent waits next).
    pub(super) fn jump_from_toast(&mut self, id: u64) {
        let agent = self.notices.agent_of(id).map(str::to_owned);
        self.notices.dismiss_popup(id);
        match agent {
            Some(agent) => {
                // Focusing marks it seen; revealing brings its tab and workspace to the front.
                let pane = self.call("agent.get", json!({"agent": agent}))["pane"]
                    .as_str()
                    .map(str::to_owned);
                self.action("agent.focus", json!({"agent": agent}));
                if let Some(pane) = pane {
                    self.reveal_pane(pane);
                }
                self.sync();
            }
            None => self.run_command(keys::Command::JumpToAttention),
        }
    }

    /// An accessibility press on a pop-up's row: dismisses that pop-up. True when `node` is one of
    /// the rows (and so is handled), whichever overlay is open.
    pub(super) fn accessible_popup_click(&mut self, node: accesskit::NodeId) -> bool {
        // Rows 0..8 dismiss their pop-up; rows 8..16 are the Jump button of an attention toast.
        let Some(index) = node
            .0
            .checked_sub(accessibility::A11Y_POPUPS + 1)
            .filter(|i| *i < 16)
        else {
            return false;
        };
        let jump = index >= 8;
        if let Some(popup) = self.popup_layout().get(index as usize % 8) {
            let id = popup.id;
            if jump && popup.jump.is_some() {
                self.jump_from_toast(id);
            } else if jump && popup.agent_settings.is_some() {
                self.open_agent_settings_from_notice(id);
            } else {
                self.notices.dismiss_popup(id);
            }
            self.force_dirty = true;
            self.sync();
        }
        true
    }

    pub(super) fn open_agent_settings_from_notice(&mut self, id: u64) {
        self.notices.dismiss_popup(id);
        self.set_overlay(Overlay::None);
        self.open_settings_page("agents");
    }

    /// A press on a pop-up: dismiss it or open its details. True when the press landed on one.
    pub(super) fn popup_click(&mut self) -> bool {
        let popups = self.popup_layout();
        let point = self.logical_pointer();
        if !notices::popup_contains(&popups, point) {
            if self.find_press(point) {
                return true;
            }
            let field_open = matches!(
                self.overlay,
                Overlay::Search | Overlay::Workspaces | Overlay::Sessions
            ) || (self.overlay == Overlay::Palette
                && self.pending_action.is_some()
                && self.form.is_none()
                && self.form_prep.is_none());
            if field_open {
                let (progress, opening) = self.popover_progress(Instant::now());
                if opening {
                    let travel = if self.overlay == Overlay::Workspaces {
                        0.0
                    } else {
                        POPOVER_TRAVEL * (1.0 - progress)
                    };
                    return self.point_query([point[0], point[1] + travel]);
                }
            }
            return false;
        }
        match notices::popup_hit(&popups, point) {
            Some(notices::PopupHit::Dismiss(id)) => self.notices.dismiss_popup(id),
            Some(notices::PopupHit::Details(id)) => self.notices.toggle_details(id),
            Some(notices::PopupHit::AgentSettings(id)) => self.open_agent_settings_from_notice(id),
            Some(notices::PopupHit::Jump(id)) => {
                // Jump goes to the agent this toast is about.
                self.jump_from_toast(id);
            }
            None => {}
        }
        self.force_dirty = true;
        self.sync();
        true
    }

    /// What the notification centre lists: requests needing a person (set aside ones too), notices,
    /// then agents. Each row says what it is in its `type`.
    pub(super) fn centre_rows(&self) -> Vec<Value> {
        let mut rows: Vec<Value> = self
            .pending_requests
            .iter()
            .map(|r| {
                let card = Card::from_request(r);
                json!({
                    "type": "request",
                    "request_id": card.id,
                    "kind": match card.kind { Kind::Approve(_) => "Approval", Kind::AgentPrompt(_) => "Agent permission prompt", Kind::Unknown(_) => "Request", _ => "Question" },
                    "can_reject": matches!(&card.kind, Kind::AgentPrompt(prompt) if prompt.can_deny),
                    "headline": card.headline(),
                    "pane": card.pane(),
                    "aside": self.dismissed_approvals.contains(&card.id),
                    "age_secs": r["age_secs"],
                })
            })
            .collect();
        // Messages written for an agent that is gone and not sent: they wait for the person.
        let now_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_millis() as u64);
        rows.extend(self.waiting.gone.iter().map(|g| {
            json!({
                "type": "unsent",
                "agent": g.agent,
                "message_id": g.id,
                "text": g.text,
                "maybe_sent": g.maybe_sent,
                "age_secs": now_ms.saturating_sub(g.queued_ms) / 1000,
            })
        }));
        rows.extend(self.notices.recent().take(notices::CENTRE_ROWS).map(|n| {
            json!({
                "type": "notice",
                "notice_id": n.id,
                "error": n.level == notices::Level::Error,
                "agent_settings": n.agent_settings,
                "headline": if n.level == notices::Level::Release {
                    format!("What’s New · {}", n.text)
                } else { n.text.clone() },
                "age_secs": n.at.elapsed().as_secs(),
            })
        }));
        rows
    }
}
