//! Where each part of the request card sits (see `request_card.rs` for what it says). The same
//! function gives the draw list and the clickable rectangles, so a click lands on exactly what
//! was drawn, and tests can check both without a window.

use std::collections::BTreeSet;

use super::approval;
use super::request_card::{self as card, Card, Kind, Risk, wrap};

pub(super) type Rect = [f32; 4];

pub(super) const PANEL_W: f32 = 640.0;
const MARGIN: f32 = 16.0;
const PAD: f32 = 20.0;
const ROW: f32 = 20.0;
const TITLE_ROW: f32 = 23.0;
const LABEL_ROW: f32 = 16.0;
const BUTTON_H: f32 = 34.0;
const GAP: f32 = 10.0;
const NOTICE_H: f32 = 22.0;
const LABEL_W: f32 = 112.0;
const LABEL_ROW_H: f32 = 16.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Tone {
    Primary,
    Muted,
    Accent,
    /// Accent-coloured words: the accent moved until it reads on the surface.
    AccentText,
    OnAccent,
    Danger,
    Inset,
    Border,
    Tint,
    Risk(Risk),
}

#[derive(Clone, Debug, PartialEq)]
pub(super) enum Item {
    Box {
        rect: Rect,
        fill: Tone,
        border: Tone,
        radius: f32,
        shadow: f32,
    },
    Text {
        rect: Rect,
        text: String,
        size: f32,
        bold: bool,
        tone: Tone,
        caret: bool,
    },
    /// A kit button (K5): the painter draws it with the accent focus ring when `focused`.
    Button {
        rect: Rect,
        label: String,
        primary: bool,
        focused: bool,
        enabled: bool,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Target {
    Allow,
    Deny,
    OpenPane,
    NotNow,
    Send,
    Option(usize),
    Details,
    Panel,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ControlKind {
    Button,
    Radio,
    Check,
    Text,
}

/// One interactive part of the card, as the accessibility tree describes it.
#[derive(Clone, Debug)]
pub(super) struct Control {
    pub target: Target,
    pub kind: ControlKind,
    pub label: String,
    /// A text field's content.
    pub value: Option<String>,
    pub checked: bool,
    pub enabled: bool,
}

#[derive(Clone, Debug)]
pub(super) struct Hit {
    pub rect: Rect,
    pub target: Target,
}

/// Everything the layout depends on besides the card.
pub(super) struct View<'a> {
    pub card: &'a Card,
    /// `(this card, cards waiting)`.
    pub position: (usize, usize),
    pub remaining_ms: Option<u64>,
    pub now_ms: u64,
    pub cursor: usize,
    pub checked: &'a BTreeSet<usize>,
    pub input: &'a str,
    pub preedit: &'a str,
    pub focus: Target,
    pub details_open: bool,
    /// How far the body is scrolled, when the card is taller than the window.
    pub scroll: f32,
    /// The whole body has been in view at some point (Allow needs that).
    pub seen_end: bool,
    /// Core's refusal of the last answer, shown by the field it concerns.
    pub error: Option<&'a str>,
    /// Whether the card has keyboard focus (Y and N hints show only then).
    pub has_focus: bool,
    pub window: (f32, f32),
}

pub(super) struct Laid {
    pub panel: Rect,
    pub items: Vec<Item>,
    pub hits: Vec<Hit>,
    /// The whole card is on screen (nothing cut, nothing left out).
    pub reviewable: bool,
    /// Allow is offered and the card is whole.
    pub allow: bool,
    /// Send (pick, multi, prompt) is enabled.
    pub send: bool,
    /// How far the body can scroll (0: it all fits) and where it is now.
    pub scroll_max: f32,
    pub scroll: f32,
    pub at_end: bool,
    pub controls: Vec<Control>,
}

struct Builder {
    items: Vec<Item>,
    hits: Vec<Hit>,
    controls: Vec<Control>,
    y: f32,
    w: f32,
}

impl Builder {
    fn text(&mut self, span: [f32; 3], text: &str, size: f32, bold: bool, tone: Tone) {
        let [x, w, h] = span;
        self.items.push(Item::Text {
            rect: [x, self.y, w, h],
            text: text.to_owned(),
            size,
            bold,
            tone,
            caret: false,
        });
    }

    fn rows(&mut self, rows: &[String], size: f32, bold: bool, tone: Tone, row_h: f32, x: f32) {
        for row in rows {
            self.text([x, self.w - x, row_h], row, size, bold, tone);
            self.y += row_h;
        }
    }

    fn wrapped(&mut self, text: &str, size: f32, bold: bool, tone: Tone, row_h: f32) -> usize {
        let rows = wrap(text, self.w, size);
        self.rows(&rows, size, bold, tone, row_h, 0.0);
        rows.len()
    }

    fn label(&mut self, text: &str) {
        self.y += 6.0;
        self.text([0.0, self.w, LABEL_ROW], text, 11.0, true, Tone::Muted);
        self.y += LABEL_ROW;
    }

    /// A label on the left and its value on the right, as one block of rows.
    fn field(&mut self, label: &str, text: &str, tone: Tone) {
        self.y += 6.0;
        let value_w = self.w - LABEL_W;
        let rows = wrap(text, value_w, approval::SIZE);
        let label_rows = wrap(label, LABEL_W - 8.0, 12.0);
        let start = self.y;
        for (i, row) in label_rows.iter().enumerate() {
            self.y = start + i as f32 * LABEL_ROW_H;
            self.text(
                [0.0, LABEL_W - 8.0, LABEL_ROW_H],
                row,
                12.0,
                true,
                Tone::Muted,
            );
        }
        self.y = start;
        self.rows(&rows, approval::SIZE, false, tone, ROW, LABEL_W);
        let label_h = label_rows.len() as f32 * LABEL_ROW_H;
        self.y = self.y.max(start + label_h);
    }

    fn rule(&mut self) {
        self.y += 8.0;
        self.items.push(Item::Box {
            rect: [-PAD, self.y, self.w + 2.0 * PAD, 1.0],
            fill: Tone::Border,
            border: Tone::Border,
            radius: 0.0,
            shadow: 0.0,
        });
        self.y += 12.0;
    }

    fn button(
        &mut self,
        rect: Rect,
        label: &str,
        target: Target,
        primary: bool,
        focused: bool,
        enabled: bool,
    ) {
        self.items.push(Item::Button {
            rect,
            label: label.to_owned(),
            primary,
            focused: focused && enabled,
            enabled,
        });
        self.controls.push(Control {
            target,
            kind: ControlKind::Button,
            label: label.split("  ").next().unwrap_or(label).to_owned(),
            value: None,
            checked: false,
            enabled,
        });
        if enabled {
            self.hits.push(Hit { rect, target });
        }
    }
}

fn button_width(label: &str) -> f32 {
    // Button labels are fixed ASCII of Seyal's own, set in 13 px semibold.
    (label.chars().count() as f32 * 8.2 + 28.0).max(84.0)
}

fn tone_of(risk: Risk) -> Tone {
    Tone::Risk(risk)
}

/// Lays the card out for the window. `reviewable` is false when the whole card does not fit: the
/// layout is then the short refusal card, which cannot allow anything.
pub(super) fn lay_out(view: &View) -> Laid {
    let full = build(view, false);
    if full.reviewable {
        return full;
    }
    build(view, true)
}

fn build(view: &View, refusal: bool) -> Laid {
    let (win_w, win_h) = view.window;
    let panel_w = (win_w - 2.0 * MARGIN).clamp(0.0, PANEL_W);
    // The card hangs from the toolbar at the right, as in the approved design; the room it has
    // is what lies below the toolbar.
    let max_h = (win_h - super::TITLE_HEIGHT - 1.5 * MARGIN).max(0.0);
    let w = panel_w - 2.0 * PAD;
    let adv = approval::advance();
    let mut b = Builder {
        items: vec![],
        hits: vec![],
        controls: vec![],
        y: PAD,
        w,
    };
    let c = view.card;
    let mut fits = w >= adv * 12.0;
    let mut send_label = String::new();
    let mut send = false;

    // Kicker and position.
    let mut kicker = c.kicker().to_owned();
    if view.position.1 > 1 {
        kicker = format!("{kicker} - {} of {}", view.position.0, view.position.1);
    }
    b.text([0.0, w, 18.0], &kicker, 11.0, true, Tone::Muted);
    b.y += 20.0;

    let mut buttons: Vec<(String, Target, bool, bool)> = vec![];
    let allow_offered = c.allow_offered() && !refusal;
    let mut hint = String::new();

    if refusal {
        let text = match &c.kind {
            Kind::Approve(_) => "This request is too long to review in this window.",
            Kind::AgentPrompt { .. } => "This prompt is too long to review in this window.",
            Kind::Unknown(kind) if kind == "agent_prompt" => {
                "This agent prompt cannot be checked here. Open its pane to review it."
            }
            Kind::Unknown(_) => "Answer this in another client.",
            _ => "This question is too long to show in this window.",
        };
        b.wrapped(text, 15.0, true, Tone::Primary, TITLE_ROW);
        b.y += 6.0;
        b.wrapped(
            "Make the window taller, or read it with `seyal --ctl request.list` and answer it there. It can still be set aside or denied.",
            approval::SIZE,
            false,
            Tone::Muted,
            ROW,
        );
    } else {
        match &c.kind {
            Kind::Approve(Some(f)) => {
                let headline = c.headline();
                b.wrapped(&headline, 15.0, true, Tone::Primary, TITLE_ROW);
                b.field("Asked by", &f.asker, Tone::Primary);
                b.field(
                    if f.unattended.is_some() {
                        "What it runs"
                    } else {
                        "What changes"
                    },
                    f.summary
                        .as_deref()
                        .unwrap_or("Seyal has no description for this action."),
                    Tone::Primary,
                );
                if let Some(u) = &f.unattended {
                    b.field("Name (chosen by the agent)", &u.name, Tone::Muted);
                    b.field("How often", &card::frequency(u, view.now_ms), Tone::Primary);
                }
                if !f.targets.is_empty() {
                    b.field("Target", &f.targets.join("\n"), Tone::Primary);
                }
                b.y += 6.0;
                b.text(
                    [0.0, LABEL_W - 8.0, LABEL_ROW_H],
                    "Risk",
                    12.0,
                    true,
                    Tone::Muted,
                );
                let badge = format!(" {} ", f.risk.label());
                let badge_w = badge.chars().count() as f32 * 8.4 + 8.0;
                b.items.push(Item::Box {
                    rect: [LABEL_W, b.y, badge_w, ROW],
                    fill: Tone::Inset,
                    border: tone_of(f.risk),
                    radius: 6.0,
                    shadow: 0.0,
                });
                b.text([LABEL_W, badge_w, ROW], &badge, 12.0, true, tone_of(f.risk));
                let first = (b.w - LABEL_W - badge_w - 10.0).max(adv);
                let rows = wrap(&f.consequence, first, approval::SIZE);
                // The consequence starts beside the badge and continues below it.
                for (i, row) in rows.iter().enumerate() {
                    let x = if i == 0 {
                        LABEL_W + badge_w + 10.0
                    } else {
                        LABEL_W
                    };
                    b.text([x, b.w - x, ROW], row, approval::SIZE, false, Tone::Primary);
                    b.y += ROW;
                }
                if rows.is_empty() {
                    b.y += ROW;
                }
                if let Some(u) = &f.unattended {
                    b.field("Stop it", &card::stop_words(u), Tone::Primary);
                } else if let Some(ms) = view.remaining_ms {
                    b.field(
                        "Expires",
                        &format!(
                            "in {} - if you do nothing, it is not allowed",
                            card::countdown(ms)
                        ),
                        Tone::Primary,
                    );
                }
                if !c.allow_offered() {
                    let why = if f.params_truncated {
                        "The exact details Core can show are cut short, so this cannot be allowed from here."
                    } else if f.risk == Risk::Unrated || !f.rated {
                        "Seyal has no safety rating for this action, so it cannot be allowed from here."
                    } else {
                        "Seyal could not confirm how to record an allow for this request, so it cannot be allowed from here."
                    };
                    b.y += 8.0;
                    b.wrapped(why, approval::SIZE, true, Tone::Danger, ROW);
                }
                said(&mut b, c);
                exact(&mut b, view, f);
            }
            Kind::Approve(None) => {
                b.wrapped(
                    "Seyal has no safety review for this request",
                    15.0,
                    true,
                    Tone::Primary,
                    TITLE_ROW,
                );
                b.y += 4.0;
                b.wrapped(
                    "It cannot be allowed from here. Read what the agent said, then answer where it asked, or choose Don't allow.",
                    approval::SIZE,
                    false,
                    Tone::Muted,
                    ROW,
                );
                said(&mut b, c);
            }
            Kind::AgentPrompt { churning, .. } => {
                b.wrapped(
                    "Agent permission prompt",
                    15.0,
                    true,
                    Tone::Primary,
                    TITLE_ROW,
                );
                b.y += 4.0;
                let next = if *churning {
                    "This prompt keeps changing. Review the current prompt and answer in the agent's pane."
                } else {
                    "To allow this request, review the current prompt and answer in the agent's pane."
                };
                b.wrapped(next, approval::SIZE, false, Tone::Muted, ROW);
                if !c.detail.is_empty() {
                    b.y += 6.0;
                    b.label("Prompt shown by the agent (not checked by Seyal)");
                    b.wrapped(&c.detail, approval::SIZE, false, Tone::Primary, ROW);
                }
            }
            Kind::Unknown(kind) => {
                if kind == "agent_prompt" {
                    b.wrapped(
                        "Agent permission prompt",
                        15.0,
                        true,
                        Tone::Primary,
                        TITLE_ROW,
                    );
                    b.y += 4.0;
                    b.wrapped(
                        "Seyal cannot verify this prompt here. Open the pane to review the current request and decide there.",
                        approval::SIZE,
                        false,
                        Tone::Muted,
                        ROW,
                    );
                    if !c.detail.is_empty() {
                        b.y += 6.0;
                        b.label("Prompt text from the request (not checked by Seyal)");
                        b.wrapped(&c.detail, approval::SIZE, false, Tone::Primary, ROW);
                    }
                } else {
                    b.wrapped(
                        "Answer this in another client",
                        15.0,
                        true,
                        Tone::Primary,
                        TITLE_ROW,
                    );
                    b.y += 4.0;
                    let note = format!(
                        "Seyal cannot show requests of kind \"{kind}\". It can be set aside here and answered elsewhere."
                    );
                    b.wrapped(&note, approval::SIZE, false, Tone::Muted, ROW);
                    said(&mut b, c);
                }
            }
            Kind::Pick | Kind::Multi { .. } | Kind::Prompt(_) => {
                b.wrapped(&c.title, 15.0, true, Tone::Primary, TITLE_ROW);
                let mut who = String::new();
                if !c.agent.is_empty() {
                    who.push_str(&format!("Asked by {}", c.agent));
                } else if !c.requester.is_empty() {
                    who.push_str(&format!("Asked by client {}", c.requester));
                } else {
                    who.push_str("Asked by an agent");
                }
                if let Some(ms) = view.remaining_ms {
                    who.push_str(&format!(" - expires in {}", card::countdown(ms)));
                }
                b.wrapped(&who, 12.0, false, Tone::Muted, 18.0);
                if !c.detail.is_empty() {
                    b.y += 4.0;
                    b.wrapped(&c.detail, approval::SIZE, false, Tone::Muted, ROW);
                }
                b.y += 10.0;
                match &c.kind {
                    Kind::Pick => {
                        b.wrapped("Choose one.", approval::SIZE, false, Tone::Primary, ROW);
                        options(&mut b, view, max_h, false);
                        send = !c.items.is_empty();
                        send_label = "Choose".into();
                    }
                    Kind::Multi { min, max } => {
                        let n = view.checked.len();
                        b.wrapped(
                            &card::multi_status(*min, *max, n),
                            approval::SIZE,
                            false,
                            Tone::Primary,
                            ROW,
                        );
                        options(&mut b, view, max_h, true);
                        send = card::multi_valid(*min, *max, n);
                        send_label = card::send_label(n);
                    }
                    Kind::Prompt(schema) => {
                        let hint = card::prompt_hint(schema);
                        if !hint.is_empty() {
                            b.wrapped(&hint, approval::SIZE, false, Tone::Primary, ROW);
                        }
                        b.y += 6.0;
                        let field = [0.0, b.y, w, 36.0];
                        b.items.push(Item::Box {
                            rect: field,
                            fill: Tone::Inset,
                            border: Tone::Accent,
                            radius: 8.0,
                            shadow: 0.0,
                        });
                        b.controls.push(Control {
                            target: Target::Panel,
                            kind: ControlKind::Text,
                            label: "Your answer".into(),
                            value: Some(view.input.to_owned()),
                            checked: false,
                            enabled: true,
                        });
                        b.items.push(Item::Text {
                            rect: [field[0] + 12.0, field[1], field[2] - 24.0, field[3]],
                            text: format!("{}{}", view.input, view.preedit),
                            size: 14.0,
                            bold: false,
                            tone: Tone::Primary,
                            caret: true,
                        });
                        b.y += 36.0 + 6.0;
                        if let Some(error) = view.error {
                            b.wrapped(error, approval::SIZE, true, Tone::Danger, ROW);
                        }
                        match card::check_prompt(schema, view.input) {
                            Ok(_) => send = true,
                            Err(card::Invalid(message)) => {
                                send = false;
                                if !view.input.is_empty() {
                                    b.wrapped(&message, approval::SIZE, true, Tone::Danger, ROW);
                                }
                            }
                        }
                        send_label = "Send".into();
                    }
                    _ => {}
                }
            }
        }
    }

    // Buttons and the keyboard hint.
    let pane = match &c.kind {
        Kind::AgentPrompt { .. } => c.pane(),
        Kind::Unknown(kind) if kind == "agent_prompt" => c.pane(),
        _ => (!refusal).then(|| c.pane()).flatten(),
    };
    match &c.kind {
        Kind::Approve(_) => {
            if pane.is_some() {
                buttons.push(("Open pane".into(), Target::OpenPane, false, true));
            }
            buttons.push((
                if view.has_focus {
                    "Don't allow  N"
                } else {
                    "Don't allow"
                }
                .into(),
                Target::Deny,
                false,
                true,
            ));
            if allow_offered {
                let label = if view.has_focus {
                    format!("{}  Y", c.allow_label())
                } else {
                    c.allow_label().to_owned()
                };
                buttons.push((label, Target::Allow, true, true));
            }
            if view.has_focus {
                hint = if allow_offered {
                    "Y allows. N denies. Esc sets this aside without answering."
                } else {
                    "N denies. Esc sets this aside without answering."
                }
                .into();
            } else {
                hint = "Keyboard focus is in the terminal. Click this card to take focus.".into();
            }
        }
        Kind::AgentPrompt { can_deny, .. } => {
            if pane.is_some() {
                buttons.push(("Open pane".into(), Target::OpenPane, true, true));
            }
            if *can_deny {
                buttons.push(("Don't allow".into(), Target::Deny, false, true));
            } else {
                buttons.push(("Not now".into(), Target::NotNow, false, true));
            }
            hint = if view.has_focus {
                "Open the agent's pane to review and answer. Esc sets this aside without answering."
            } else {
                "Keyboard focus is in the terminal. Click this card to take focus."
            }
            .into();
        }
        Kind::Unknown(kind) if kind == "agent_prompt" => {
            if pane.is_some() {
                buttons.push(("Open pane".into(), Target::OpenPane, true, true));
            }
            buttons.push(("Not now".into(), Target::NotNow, false, true));
            hint = if view.has_focus {
                "Open the agent's pane to review and answer. Esc sets this aside without answering."
            } else {
                "Keyboard focus is in the terminal. Click this card to take focus."
            }
            .into();
        }
        Kind::Unknown(_) => {
            buttons.push(("Not now".into(), Target::NotNow, false, true));
        }
        _ => {
            if pane.is_some() {
                buttons.push(("Open pane".into(), Target::OpenPane, false, true));
            }
            buttons.push(("Not now".into(), Target::NotNow, false, true));
            if !refusal {
                buttons.push((send_label.clone(), Target::Send, true, send));
            }
            hint = if view.has_focus {
                if matches!(c.kind, Kind::Multi { .. }) {
                    "Space toggles. Enter sends. Esc sets this aside without answering."
                } else {
                    "Enter sends. Esc sets this aside without answering."
                }
            } else {
                "Keyboard focus is in the terminal. Click this card to take focus."
            }
            .into();
        }
    }

    // Footer: the hint, a rule and the buttons stay in view; only the body above scrolls.
    let footer = |ready: bool| {
        let mut f = Builder {
            items: vec![],
            hits: vec![],
            controls: vec![],
            y: 0.0,
            w,
        };
        // Y does nothing while Allow is locked, so the hint does not offer it.
        let hint = if ready {
            hint.clone()
        } else {
            hint.replace("Y allows. ", "")
        };
        if !hint.is_empty() {
            f.y += 10.0;
            let rows = wrap(&hint, w, 12.0);
            f.rows(&rows, 12.0, false, Tone::Muted, 17.0, 0.0);
        }
        f.rule();
        let row_y = f.y;
        let mut x_right = w;
        for (label, target, primary, enabled) in buttons
            .iter()
            .rev()
            .filter(|(_, t, ..)| *t != Target::OpenPane)
        {
            // A locked Allow does not answer Y, so it does not show the key.
            let locked = *target == Target::Allow && !ready;
            let label = if locked {
                label.trim_end_matches("  Y")
            } else {
                label.as_str()
            };
            let bw = button_width(label);
            x_right -= bw;
            let rect = [x_right, row_y, bw, BUTTON_H];
            let enabled = *enabled && !locked;
            f.button(
                rect,
                label,
                *target,
                *primary,
                view.focus == *target,
                enabled,
            );
            x_right -= GAP;
        }
        if let Some((label, ..)) = buttons.iter().find(|(_, t, ..)| *t == Target::OpenPane) {
            let rect = [0.0, row_y, button_width(label), BUTTON_H];
            f.button(
                rect,
                label,
                Target::OpenPane,
                false,
                view.focus == Target::OpenPane,
                true,
            );
        }
        let h = row_y + BUTTON_H + PAD;
        (f, h)
    };
    let (_, footer_h) = footer(true);

    // Place the panel. A body taller than the window scrolls by whole rows: a row is drawn whole
    // or not at all, so nothing is ever cut.
    let body_h = b.y;
    let mut scroll_max = 0.0_f32;
    let mut scroll = 0.0_f32;
    let mut height = body_h + footer_h;
    if height > max_h {
        let vis_h = max_h - footer_h - NOTICE_H;
        if vis_h < 140.0 {
            fits = false;
        } else {
            scroll_max = (body_h - vis_h).max(0.0);
            scroll = view.scroll.clamp(0.0, scroll_max);
            height = max_h;
        }
    }
    let scrolling = scroll_max > 0.0;
    let body_vis = if scrolling {
        height - footer_h - NOTICE_H
    } else {
        body_h
    };
    let at_end = scroll >= scroll_max - 0.5;
    let allow_ready = !scrolling || view.seen_end || at_end;
    let (f, _) = footer(allow_ready);
    let panel = [
        (win_w - panel_w - MARGIN).max(0.0),
        super::TITLE_HEIGHT + MARGIN * 0.5,
        panel_w,
        height,
    ];
    let (ox, oy) = (panel[0] + PAD, panel[1]);
    let shift = |r: Rect, dy: f32| [r[0] + ox, r[1] + oy + dy, r[2], r[3]];
    let visible = |r: Rect| r[1] >= scroll - 0.5 && r[1] + r[3] <= scroll + body_vis + 0.5;
    let mut items: Vec<Item> = vec![];
    for item in b.items {
        let r = match &item {
            Item::Box { rect, .. } | Item::Text { rect, .. } | Item::Button { rect, .. } => *rect,
        };
        if scrolling && !visible(r) {
            continue;
        }
        items.push(place(item, |r| shift(r, -scroll)));
    }
    let mut hits: Vec<Hit> = b
        .hits
        .into_iter()
        .filter(|h| !scrolling || visible(h.rect))
        .map(|h| Hit {
            rect: shift(h.rect, -scroll),
            target: h.target,
        })
        .collect();
    let mut controls = b.controls;
    controls.extend(f.controls);
    let foot_y = body_vis + if scrolling { NOTICE_H } else { 0.0 };
    items.extend(f.items.into_iter().map(|i| place(i, |r| shift(r, foot_y))));
    hits.extend(f.hits.into_iter().map(|h| Hit {
        rect: shift(h.rect, foot_y),
        target: h.target,
    }));
    if scrolling {
        let (text, tone) = if !at_end && allow_offered && !view.seen_end {
            (
                "More below. Scroll or press Page Down; Allow unlocks at the end.",
                Tone::Danger,
            )
        } else if !at_end {
            ("More below. Scroll or press Page Down.", Tone::Muted)
        } else {
            ("End of the card.", Tone::Muted)
        };
        items.push(Item::Text {
            rect: shift([0.0, body_vis + 2.0, w, 18.0], 0.0),
            text: text.into(),
            size: 12.0,
            bold: true,
            tone,
            caret: false,
        });
    }
    hits.push(Hit {
        rect: panel,
        target: Target::Panel,
    });
    let reviewable = fits && !refusal;
    Laid {
        panel,
        items,
        hits,
        reviewable,
        allow: reviewable && allow_offered && allow_ready,
        send: send && !refusal,
        scroll_max,
        scroll,
        at_end,
        controls,
    }
}

fn place(item: Item, f: impl Fn(Rect) -> Rect) -> Item {
    match item {
        Item::Box {
            rect,
            fill,
            border,
            radius,
            shadow,
        } => Item::Box {
            rect: f(rect),
            fill,
            border,
            radius,
            shadow,
        },
        Item::Text {
            rect,
            text,
            size,
            bold,
            tone,
            caret,
        } => Item::Text {
            rect: f(rect),
            text,
            size,
            bold,
            tone,
            caret,
        },
        Item::Button {
            rect,
            label,
            primary,
            focused,
            enabled,
        } => Item::Button {
            rect: f(rect),
            label,
            primary,
            focused,
            enabled,
        },
    }
}

/// What the agent said: title, detail and name, under their own label. Text Core itself wrote
/// (a schedule's digest, a plugin's hook list) is labelled as Seyal's, never as the agent's.
fn said(b: &mut Builder, c: &Card) {
    let core = c.facts().is_some_and(card::Facts::core_wrote_text);
    // Core's own title for an approval ("NAME asks to run ACTION") only repeats the facts above it
    // (who asked, what it runs), so it is not shown again as if it were the agent's words.
    let core_title = c
        .facts()
        .is_some_and(|f| c.title == format!("{} asks to run {}", c.agent, f.action));
    let plugin = c.facts().is_some_and(|f| f.action == "plugin.activate");
    let mut agent = String::new();
    if core {
        let mut text = String::new();
        if plugin {
            text.push_str(&c.title);
        }
        if !c.detail.is_empty() {
            if !text.is_empty() {
                text.push('\n');
            }
            text.push_str(&c.detail);
        }
        if !text.is_empty() {
            b.label("Details from Seyal (names and commands come from the item itself)");
            b.wrapped(&text, approval::SIZE, false, Tone::Primary, ROW);
        }
    } else {
        if !core_title {
            agent.push_str(&c.title);
        }
        // An approval's detail is its parameters, which "Exact details" already shows.
        if !c.detail.is_empty() && !(core_title && c.detail.trim_start().starts_with('{')) {
            if !agent.is_empty() {
                agent.push('\n');
            }
            agent.push_str(&c.detail);
        }
    }
    if !c.agent.is_empty() {
        if !agent.is_empty() {
            agent.push('\n');
        }
        agent.push_str(&format!("Agent name: {}", c.agent));
    }
    if !agent.is_empty() {
        b.label("What the agent said (not checked by Seyal)");
        b.wrapped(&agent, approval::SIZE, false, Tone::Muted, ROW);
    }
}

/// The exact action and parameters Core will run. For an effect that types, runs, writes or
/// destroys they are always shown; for the rest they sit behind a disclosure.
fn exact(b: &mut Builder, view: &View, f: &card::Facts) {
    b.y += 8.0;
    let always = f.exact_required();
    let open = always || view.details_open;
    let rect = [0.0, b.y, b.w, ROW + 4.0];
    let mark = if always {
        ""
    } else if open {
        "v  "
    } else {
        ">  "
    };
    b.text(
        [0.0, b.w, ROW + 4.0],
        &format!("{mark}Exact details (what Seyal will run)"),
        approval::SIZE,
        true,
        if always {
            Tone::Primary
        } else {
            Tone::AccentText
        },
    );
    if !always {
        b.controls.push(Control {
            target: Target::Details,
            kind: ControlKind::Button,
            label: "Exact details (what Seyal will run)".into(),
            value: None,
            checked: open,
            enabled: true,
        });
        b.hits.push(Hit {
            rect,
            target: Target::Details,
        });
    }
    b.y += ROW + 4.0;
    if open {
        let mut text = format!("action: {}\nparams: {}", f.action, f.params);
        if let Some(d) = &f.description {
            text.push_str(&format!("\nregistry description: {d}"));
        }
        b.wrapped(&text, approval::SIZE, false, Tone::Muted, ROW);
    }
}

/// The options of a pick or multi, windowed around the cursor to the room that is left.
fn options(b: &mut Builder, view: &View, max_h: f32, multi: bool) {
    let items = &view.card.items;
    b.y += 6.0;
    if items.is_empty() {
        b.wrapped(
            "This request has no options to choose from.",
            approval::SIZE,
            true,
            Tone::Danger,
            ROW,
        );
        return;
    }
    let reserve = 190.0;
    let room = (max_h - b.y - reserve).max(48.0);
    let rows: Vec<Vec<String>> = items
        .iter()
        .map(|(_, label)| wrap(label, b.w - 56.0, approval::SIZE))
        .collect();
    let height = |i: usize| rows[i].len() as f32 * ROW + 12.0;
    // Grow a window around the cursor until the room is used.
    let cursor = view.cursor.min(items.len() - 1);
    let (mut first, mut last) = (cursor, cursor);
    let mut used = height(cursor);
    loop {
        let mut grew = false;
        if last + 1 < items.len() && used + height(last + 1) <= room {
            last += 1;
            used += height(last);
            grew = true;
        }
        if first > 0 && used + height(first - 1) <= room {
            first -= 1;
            used += height(first);
            grew = true;
        }
        if !grew {
            break;
        }
    }
    if first > 0 {
        b.wrapped(
            &format!("{first} more above"),
            12.0,
            false,
            Tone::Muted,
            17.0,
        );
    }
    for (i, row_text) in rows.iter().enumerate().take(last + 1).skip(first) {
        let h = height(i);
        let rect = [0.0, b.y, b.w, h - 2.0];
        let on = i == cursor;
        b.items.push(Item::Box {
            rect,
            fill: if on { Tone::Tint } else { Tone::Inset },
            border: if on { Tone::Accent } else { Tone::Border },
            radius: 8.0,
            shadow: 0.0,
        });
        let marked = if multi { view.checked.contains(&i) } else { on };
        let mark = [14.0, b.y + (h - 2.0 - 16.0) * 0.5, 16.0, 16.0];
        b.items.push(Item::Box {
            rect: mark,
            fill: if marked { Tone::Accent } else { Tone::Inset },
            border: if marked { Tone::Accent } else { Tone::Border },
            radius: if multi { 4.0 } else { 8.0 },
            shadow: 0.0,
        });
        if marked {
            b.items.push(Item::Text {
                rect: [mark[0] + 2.0, mark[1] - 1.0, 14.0, 16.0],
                text: if multi { "x".into() } else { "o".into() },
                size: 11.0,
                bold: true,
                tone: Tone::OnAccent,
                caret: false,
            });
        }
        let top = b.y + 6.0;
        for (n, row) in row_text.iter().enumerate() {
            b.items.push(Item::Text {
                rect: [42.0, top + n as f32 * ROW, b.w - 56.0, ROW],
                text: row.clone(),
                size: approval::SIZE,
                bold: on,
                tone: Tone::Primary,
                caret: false,
            });
        }
        b.controls.push(Control {
            target: Target::Option(i),
            kind: if multi {
                ControlKind::Check
            } else {
                ControlKind::Radio
            },
            label: view.card.items[i].1.clone(),
            value: None,
            checked: marked,
            enabled: true,
        });
        b.hits.push(Hit {
            rect,
            target: Target::Option(i),
        });
        b.y += h;
    }
    if last + 1 < items.len() {
        b.wrapped(
            &format!("{} more below", items.len() - 1 - last),
            12.0,
            false,
            Tone::Muted,
            17.0,
        );
    }
}

/// The target under a point, most specific first.
pub(super) fn hit_at(laid: &Laid, point: [f32; 2]) -> Option<Target> {
    let inside = |r: Rect| {
        point[0] >= r[0] && point[0] < r[0] + r[2] && point[1] >= r[1] && point[1] < r[1] + r[3]
    };
    laid.hits
        .iter()
        .filter(|h| h.target != Target::Panel)
        .find(|h| inside(h.rect))
        .or_else(|| {
            laid.hits
                .iter()
                .find(|h| h.target == Target::Panel && inside(h.rect))
        })
        .map(|h| h.target)
}

/// Buttons in tab order for a card, so Tab and the arrows move focus without a mouse.
pub(super) fn focus_order(laid: &Laid) -> Vec<Target> {
    let mut buttons: Vec<&Hit> = laid
        .hits
        .iter()
        .filter(|h| {
            matches!(
                h.target,
                Target::OpenPane | Target::Deny | Target::Allow | Target::NotNow | Target::Send
            )
        })
        .collect();
    buttons.sort_by(|a, b| a.rect[0].total_cmp(&b.rect[0]));
    buttons.into_iter().map(|h| h.target).collect()
}

/// A plain prompt: a kicker, a title, wrapped paragraphs, a preview block, a hint and buttons.
/// Used where the content is Seyal's own wording around escaped text (the risky paste prompt).
pub(super) struct Simple<'a> {
    pub kicker: &'a str,
    pub title: &'a str,
    pub paragraphs: &'a [String],
    pub preview: &'a [String],
    pub hint: &'a str,
    /// `(label, target, primary)`, left to right; the last is the right-most.
    pub buttons: &'a [(String, Target, bool)],
    pub focus: Target,
    pub window: (f32, f32),
}

pub(super) fn lay_out_simple(s: &Simple) -> Laid {
    let (win_w, win_h) = s.window;
    let panel_w = (win_w - 2.0 * MARGIN).clamp(0.0, PANEL_W);
    let max_h = (win_h - 2.0 * MARGIN).max(0.0);
    let w = panel_w - 2.0 * PAD;
    let adv = approval::advance();
    let mut b = Builder {
        items: vec![],
        hits: vec![],
        controls: vec![],
        y: PAD,
        w,
    };
    b.text([0.0, w, 18.0], s.kicker, 11.0, true, Tone::Muted);
    b.y += 20.0;
    b.wrapped(s.title, 15.0, true, Tone::Primary, TITLE_ROW);
    for p in s.paragraphs {
        b.y += 6.0;
        b.wrapped(p, approval::SIZE, false, Tone::Muted, ROW);
    }
    if !s.preview.is_empty() {
        b.y += 10.0;
        let top = b.y;
        let rows: Vec<String> = s
            .preview
            .iter()
            .flat_map(|l| wrap(l, w - 24.0, approval::SIZE))
            .collect();
        let h = rows.len() as f32 * ROW + 16.0;
        b.items.push(Item::Box {
            rect: [0.0, top, w, h],
            fill: Tone::Inset,
            border: Tone::Border,
            radius: 8.0,
            shadow: 0.0,
        });
        b.y += 8.0;
        b.rows(&rows, approval::SIZE, false, Tone::Primary, ROW, 12.0);
        b.y = top + h;
    }
    if !s.hint.is_empty() {
        b.y += 10.0;
        let rows = wrap(s.hint, w, 12.0);
        b.rows(&rows, 12.0, false, Tone::Muted, 17.0, 0.0);
    }
    b.rule();
    let row_y = b.y;
    let mut x_right = w;
    for (label, target, primary) in s.buttons.iter().rev() {
        let bw = button_width(label);
        x_right -= bw;
        b.button(
            [x_right, row_y, bw, BUTTON_H],
            label,
            *target,
            *primary,
            s.focus == *target,
            true,
        );
        x_right -= GAP;
    }
    b.y = row_y + BUTTON_H + PAD;
    let height = b.y;
    let fits = height <= max_h && w >= adv * 12.0;
    let panel = [
        (win_w - panel_w) * 0.5,
        ((win_h - height.min(max_h)) * 0.5).max(0.0),
        panel_w,
        height.min(max_h),
    ];
    let (ox, oy) = (panel[0] + PAD, panel[1]);
    let shift = |r: Rect| [r[0] + ox, r[1] + oy, r[2], r[3]];
    let controls = std::mem::take(&mut b.controls);
    let items = b
        .items
        .into_iter()
        .map(|item| match item {
            Item::Box {
                rect,
                fill,
                border,
                radius,
                shadow,
            } => Item::Box {
                rect: shift(rect),
                fill,
                border,
                radius,
                shadow,
            },
            Item::Text {
                rect,
                text,
                size,
                bold,
                tone,
                caret,
            } => Item::Text {
                rect: shift(rect),
                text,
                size,
                bold,
                tone,
                caret,
            },
            Item::Button {
                rect,
                label,
                primary,
                focused,
                enabled,
            } => Item::Button {
                rect: shift(rect),
                label,
                primary,
                focused,
                enabled,
            },
        })
        .collect();
    let mut hits: Vec<Hit> = b
        .hits
        .into_iter()
        .map(|h| Hit {
            rect: shift(h.rect),
            target: h.target,
        })
        .collect();
    hits.push(Hit {
        rect: panel,
        target: Target::Panel,
    });
    Laid {
        panel,
        items,
        hits,
        reviewable: fits,
        allow: false,
        send: true,
        scroll_max: 0.0,
        scroll: 0.0,
        at_end: true,
        controls,
    }
}
