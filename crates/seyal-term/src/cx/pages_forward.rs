//! The Forwards page's draft. Saving and opening reuse the saved-rule actions.

use super::super::view::{self, Column};
use super::*;
use crate::app::field_editor::{Line as EditorLine, LineKey};
use crate::app::kit::{self, ButtonKind, ButtonState, Weight};
use crate::app::text_edit::TextEditState;
use crate::app::{chrome, tokens};

const PORT_SIZE: f32 = 13.0;
const OPEN: &str = "Open";
const PORT_TAKEN: &str = "This local port is already in use.";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::app::cx) enum Part {
    Port(bool),
    Host,
    Choose,
    Open,
    Direction,
}

#[derive(Default)]
pub(super) struct Draft {
    host: Option<String>,
    editing: Option<bool>,
    remote: String,
    local: String,
    remote_edit: TextEditState,
    local_edit: TextEditState,
    reverse: bool,
    check: Option<&'static str>,
    refused: Option<String>,
}

impl Draft {
    fn port(&self, local: bool) -> &str {
        if local { &self.local } else { &self.remote }
    }

    fn editor(&self, local: bool) -> &TextEditState {
        if local {
            &self.local_edit
        } else {
            &self.remote_edit
        }
    }

    fn edit(&mut self, local: bool) -> (&mut String, &mut TextEditState) {
        if local {
            (&mut self.local, &mut self.local_edit)
        } else {
            (&mut self.remote, &mut self.remote_edit)
        }
    }

    fn ports(&self) -> Option<(u16, u16)> {
        let number = |text: &str| text.trim().parse::<u16>().ok().filter(|p| *p > 0);
        if self.reverse {
            let local = number(&self.local)?;
            let remote = if self.remote.is_empty() {
                local
            } else {
                number(&self.remote)?
            };
            Some((remote, local))
        } else {
            let remote = number(&self.remote)?;
            let local = if self.local.is_empty() {
                remote
            } else {
                number(&self.local)?
            };
            Some((remote, local))
        }
    }

    fn check(&mut self) {
        self.refused = None;
        let local = if self.local.is_empty() {
            &self.remote
        } else {
            &self.local
        };
        self.check =
            if (!self.remote.is_empty() || !self.local.is_empty()) && self.ports().is_none() {
                Some(forward_form::PORT_ERROR)
            } else if self.reverse {
                None
            } else {
                local
                    .trim()
                    .parse::<u16>()
                    .ok()
                    .and_then(|port| match ports::availability(port) {
                        Some(false) => Some(PORT_TAKEN),
                        Some(true) => Some("This local port is available now."),
                        None => None,
                    })
            };
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(in crate::app::cx) struct Words {
    reverse: bool,
    note: String,
    problem: bool,
}

impl Words {
    pub(super) fn spoken(&self) -> String {
        format!("New forward. {}", self.note)
    }
}

pub(super) fn line(app: &App, data: &Data) -> Line {
    let state = app.cx.pages.0.borrow();
    let draft = &state.forward;
    let host = draft
        .host
        .as_ref()
        .and_then(|id| data.hosts.iter().find(|h| &h.id == id));
    let action = |part, label: &str| Control::new(Cmd::InlineForward(part), label, Look::Inline);
    let direction = if draft.reverse {
        "Open a server port on this computer"
    } else {
        "The other way round: let the server use a port here"
    };
    let default = if draft.reverse {
        "Only the server can use its forwarded port."
    } else if cfg!(target_os = "macos") {
        "Only this Mac can use it."
    } else {
        "Only this computer can use it."
    };
    let note = draft.refused.as_deref().or(draft.check).unwrap_or(default);
    let problem = draft.refused.is_some()
        || matches!(draft.check, Some(PORT_TAKEN | forward_form::PORT_ERROR));
    let first_local = draft.reverse;
    let field = |local| {
        let label = if local { "Local port" } else { "Remote port" };
        let value = draft.port(local);
        action(Part::Port(local), label).said(if value.is_empty() {
            label.to_owned()
        } else {
            format!("{label}: {value}")
        })
    };
    Line::new(Body::InlineForward(Words {
        reverse: draft.reverse,
        note: note.to_owned(),
        problem,
    }))
    .with(field(first_local))
    .with(
        action(Part::Host, host.map_or("Choose a server", |h| &h.label))
            .said(host.map_or_else(|| "Server".into(), |h| format!("Server: {}", h.label))),
    )
    .with(field(!first_local))
    .with(action(Part::Open, OPEN))
    .with(action(Part::Direction, direction))
}

fn focused(app: &App) -> Option<bool> {
    let state = app.cx.pages.0.borrow();
    if view::focus(app) != Column::List
        || state.shown.as_ref() != Some(&Scope::Page(Page::Forwards))
        || state.held.as_deref() != Some("new forward")
        || state.popup.is_some()
    {
        return None;
    }
    state.forward.editing
}

pub(super) fn focus(app: &App, cmd: Option<&Cmd>) {
    let mut state = app.cx.pages.0.borrow_mut();
    state.forward.editing = match cmd {
        Some(Cmd::InlineForward(Part::Port(local))) => Some(*local),
        _ => None,
    };
}

pub(super) fn text(app: &mut App, text: &str) -> bool {
    let Some(local) = focused(app) else {
        return false;
    };
    let mut state = app.cx.pages.0.borrow_mut();
    let draft = &mut state.forward;
    let (port, edit) = draft.edit(local);
    if edit.insert_chars(port, text, 5) {
        draft.check();
    } else {
        draft.refused = Some(forward_form::PORT_ERROR.to_owned());
    }
    app.force_dirty = true;
    true
}

pub(super) fn key(app: &mut App, key: &WinitKey, typed: Option<&str>) -> bool {
    let Some(local) = focused(app) else {
        return false;
    };
    if matches!(key, WinitKey::Named(NamedKey::Enter)) {
        return false;
    }
    let selected = {
        let state = app.cx.pages.0.borrow();
        editor(&state.forward, local, None).selected()
    };
    match app.line_key(key, selected) {
        Some(LineKey::Paste(value)) => {
            text(app, &value);
        }
        Some(LineKey::Edit(command)) => {
            let mut state = app.cx.pages.0.borrow_mut();
            let draft = &mut state.forward;
            let (port, edit) = draft.edit(local);
            let before = port.clone();
            edit.with_editor(port, true, 5, |editor| editor.apply(command));
            if *port != before {
                draft.check();
            }
        }
        Some(LineKey::Consumed) => {}
        None => {
            let value = match key {
                WinitKey::Character(s) => typed.or(Some(s.as_str())),
                WinitKey::Named(NamedKey::Space) => typed.or(Some(" ")),
                _ => None,
            };
            let Some(value) =
                value.filter(|_| !app.modifiers.control_key() && !app.modifiers.super_key())
            else {
                return false;
            };
            text(app, value);
        }
    }
    app.force_dirty = true;
    true
}

fn editor<'a>(draft: &'a Draft, local: bool, preedit: Option<&'a str>) -> EditorLine<'a> {
    EditorLine {
        text: draft.port(local),
        edit: draft.editor(local),
        preedit,
    }
}

fn field_area([x, y, w, h]: UiRect, prefix: bool) -> UiRect {
    let left = if prefix {
        kit::text_width("localhost:", PORT_SIZE) + 10.0
    } else {
        8.0
    };
    [x + left, y, (w - left - 7.0).max(0.0), h]
}

pub(super) fn point(app: &App, local: bool, rect: UiRect, x: f32) {
    let mut state = app.cx.pages.0.borrow_mut();
    let draft = &mut state.forward;
    let at = editor(draft, local, Some(&app.preedit)).hit(
        field_area(rect, local && !draft.reverse),
        PORT_SIZE,
        x,
    );
    let (port, edit) = draft.edit(local);
    edit.with_editor(port, true, 5, |editor| {
        editor.point(at, false, app.modifiers.shift_key())
    });
}

pub(super) fn run(app: &mut App, part: Part, host: Option<String>, from: UiRect) {
    match part {
        Part::Port(local) => {
            view::set_focus(app, Column::List);
            if focused(app) != Some(local) {
                scrolling::go(app, &Scope::Page(Page::Forwards), |c| {
                    c.cmd == Cmd::InlineForward(part)
                });
            }
            focus(app, Some(&Cmd::InlineForward(part)));
        }
        Part::Host => {
            let items = host_items(app, Cmd::InlineHost);
            open_popup(app, "Choose a server", items, from);
        }
        Part::Choose => {
            let mut state = app.cx.pages.0.borrow_mut();
            state.forward.host = host;
            state.forward.refused = None;
        }
        Part::Direction => {
            let mut state = app.cx.pages.0.borrow_mut();
            state.forward.reverse = !state.forward.reverse;
            state.forward.check();
        }
        Part::Open => save(app),
    }
}

fn problem(app: &mut App, why: String) {
    app.cx.pages.0.borrow_mut().forward.refused = Some(why.clone());
    app.announce(why);
}

fn save(app: &mut App) {
    let (host, values, reverse, taken) = {
        let mut state = app.cx.pages.0.borrow_mut();
        let draft = &mut state.forward;
        draft.check();
        (
            draft.host.clone(),
            draft.ports(),
            draft.reverse,
            draft.check == Some(PORT_TAKEN),
        )
    };
    let Some((remote, local)) = values else {
        return problem(app, forward_form::PORT_ERROR.to_owned());
    };
    let Some(host) = host.filter(|id| current(app).hosts.iter().any(|h| &h.id == id)) else {
        return problem(app, "Choose a server first.".to_owned());
    };
    if taken {
        return problem(app, PORT_TAKEN.to_owned());
    }
    let (kind, listen, target) = if reverse {
        ("reverse", remote, local)
    } else {
        ("local", local, remote)
    };
    let params =
        json!({"host_id": host, "kind": kind, "listen_port": listen, "target_port": target});
    match call(app, "forward.rule_add", params) {
        Ok(reply) => {
            let mut state = app.cx.pages.0.borrow_mut();
            state.forward = Draft {
                host: Some(host.clone()),
                ..Draft::default()
            };
            drop(state);
            changed(app);
            if let Some(rule) = reply["rule_id"].as_str() {
                turn_on(app, &host, rule);
            }
        }
        Err(error) => problem(app, panels::plain(&error.message, 200)),
    }
}

struct Layout {
    controls: [UiRect; 5],
    words: Vec<(UiRect, String)>,
    note: Vec<String>,
    height: f32,
}

fn layout(words: &Words, [x, y, w, _]: UiRect) -> Layout {
    let inside = forward_form::this_machine_inside();
    let before = if words.reverse {
        "Reach port"
    } else {
        "Open port"
    };
    let after = if words.reverse {
        "from the server on port"
    } else {
        "on this computer as"
    };
    let after = if !words.reverse && cfg!(target_os = "macos") {
        "on this Mac as"
    } else {
        after
    };
    let before_w = kit::text_width(before, PORT_SIZE);
    let of = if words.reverse {
        format!("on {inside}, through")
    } else {
        "of".to_owned()
    };
    let of_w = kit::text_width(&of, PORT_SIZE);
    let after_w = kit::text_width(after, PORT_SIZE);
    let (port, address, open) = (62.0, if words.reverse { 62.0 } else { 130.0 }, 62.0);
    let left = x + 12.0;
    let right = x + w - 12.0;
    let room = (right - left).max(1.0);
    let host_width = room - before_w - of_w - after_w - port - address - open - 48.0;
    let compact = host_width < 125.0;
    let top = y + 40.0;
    let mut controls = [[0.0; 4]; 5];
    let mut labels = Vec::new();
    let mut at = left;
    let mut row = top;
    let mut put = |width: f32| {
        let width = width.min(room);
        if at + width > right && at > left {
            at = left;
            row += 38.0;
        }
        let rect = [at, row, width, 30.0];
        at += width + 8.0;
        rect
    };
    labels.push((put(before_w + 1.0), before.to_owned()));
    controls[0] = put(port);
    labels.push((put(of_w + 1.0), of));
    controls[1] = put(if compact {
        152.0
    } else {
        host_width.min(220.0)
    });
    labels.push((put(after_w + 1.0), after.to_owned()));
    controls[2] = put(address);
    controls[3] = put(open);
    let end = controls[3][1] + 37.0;
    let note = kit::wrap_lines(&words.note, room, 12.0, 4);
    let note_h = note.len().max(1) as f32 * 17.0;
    controls[4] = [left, end + note_h, room, 26.0];
    Layout {
        controls,
        words: labels,
        note,
        height: end + note_h + 32.0 - y,
    }
}

pub(super) fn place(words: &Words, rect: UiRect, controls: &mut Vec<UiRect>) -> f32 {
    let at = layout(words, rect);
    controls.extend(at.controls);
    at.height
}

pub(super) fn draw(app: &App, scene: &mut UiScene, line: &Line, words: &Words, at: &paint::Placed) {
    let colors = app.chrome_colors();
    chrome::shape(scene, at.rect, 10.0, tokens::tray(colors.dark), [0; 4]);
    let [x, y, w, _] = at.rect;
    let say = |scene: &mut UiScene, rect, value: &str, size, color, weight| {
        paint::text(scene, rect, value, size, color, weight, false);
    };
    say(
        scene,
        [x + 12.0, y + 10.0, w - 24.0, 23.0],
        "New forward",
        15.0,
        colors.text,
        Weight::Semibold,
    );
    let layout = layout(words, at.rect);
    for ([lx, ly, lw, _], text) in layout.words {
        say(
            scene,
            [lx, ly + 6.0, lw + 3.0, 18.0],
            &text,
            PORT_SIZE,
            colors.text,
            Weight::Regular,
        );
    }
    let focused = focused(app);
    let state = app.cx.pages.0.borrow();
    let draft = &state.forward;
    for (control, rect) in line.controls.iter().zip(layout.controls) {
        match control.cmd {
            Cmd::InlineForward(Part::Port(local)) => {
                chrome::shape(scene, rect, 7.0, tokens::field(colors.dark), [0; 4]);
                let prefix = local && !draft.reverse;
                if prefix {
                    say(
                        scene,
                        [rect[0] + 8.0, rect[1] + 6.0, rect[2], 20.0],
                        "localhost:",
                        PORT_SIZE,
                        colors.text,
                        Weight::Regular,
                    );
                }
                let target = draft.port(!local);
                let hint = if local != draft.reverse && !target.is_empty() {
                    target
                } else {
                    "Port"
                };
                let active = focused == Some(local);
                editor(draft, local, active.then_some(&app.preedit)).draw(
                    scene,
                    field_area(rect, prefix),
                    PORT_SIZE,
                    hint,
                    colors,
                );
            }
            Cmd::InlineForward(Part::Host) => {
                let [x, y, w, h] = rect;
                let hot = contains(rect, app.logical_pointer());
                let fill = if hot {
                    tokens::hover(colors.dark)
                } else {
                    tokens::field(colors.dark)
                };
                chrome::shape(scene, rect, 7.0, fill, [0; 4]);
                let room = w - 36.0;
                let label = kit::fit_end(&control.label, PORT_SIZE, Weight::Medium, room);
                say(
                    scene,
                    [x + 8.0, y + 6.0, room, 20.0],
                    &label,
                    PORT_SIZE,
                    colors.text,
                    Weight::Medium,
                );
                chrome::icon(
                    scene,
                    [x + w - 15.0, y + h * 0.5],
                    chrome::Icon::ChevronDown,
                    colors.text,
                );
            }
            Cmd::InlineForward(Part::Open) => {
                kit::pill_button(
                    scene,
                    rect,
                    &control.label,
                    ButtonKind::Primary,
                    ButtonState {
                        hot: contains(rect, app.logical_pointer()),
                        ..Default::default()
                    },
                    None,
                    colors,
                );
            }
            Cmd::InlineForward(Part::Direction) => {
                let ink = tokens::accent_ink(colors.accent, colors.dark);
                let text = kit::fit_end(&control.label, 12.0, Weight::Medium, rect[2]);
                say(
                    scene,
                    [rect[0], rect[1] + 3.0, rect[2], 20.0],
                    &text,
                    12.0,
                    ink,
                    Weight::Medium,
                );
            }
            _ => {}
        }
    }
    let ink = if words.problem {
        colors.status_color(crate::app::appearance::Status::Failed)
    } else {
        tokens::text_secondary(colors.dark)
    };
    let top = layout.controls[3][1] + 37.0;
    for (i, text) in layout.note.iter().enumerate() {
        say(
            scene,
            [x + 12.0, top + i as f32 * 17.0, w - 24.0, 18.0],
            text,
            12.0,
            ink,
            Weight::Regular,
        );
    }
}
