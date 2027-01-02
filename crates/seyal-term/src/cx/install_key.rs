//! `Install Key…`: a key is picked if the host has none, Core's preview shows the exact command
//! and the fingerprint without running anything, and only `Run in a Pane` runs it.

use serde_json::{Value, json};

use super::super::panel::fields::leaf;
use super::super::{panel, view};
use super::{App, Ctl, Pen, UiRect, UiScene, card_layout, words};
use crate::app::gpu::UiText;
use crate::app::kit::{self, ButtonKind, Weight};
use crate::app::tokens;

const ACTION: &str = "host.install_key";
pub(super) const ADDS_LINE: &str = "Adds one line to ~/.ssh/authorized_keys there. This runs in a \
                                    new pane, where the host asks for your password:";
pub(super) const FINGERPRINT: &str = "Key fingerprint";
pub(super) const CANCEL: &str = "Cancel";
pub(super) const RUN: &str = "Run in a Pane";
pub(super) const NO_KEY: &str = "There is no key in your key folder.";
const READING_KEYS: &str = "Reading your keys\u{2026}";
const READING: &str = "Reading the public key\u{2026}";
/// The width of one character of the command, in the pane's face at 12 pt.
const MONO_W: f32 = 7.25;
/// The most keys offered at once.
const KEYS_SHOWN: usize = 8;

#[derive(Clone, Debug)]
struct Preview {
    command: String,
    fingerprint: String,
}

pub(in crate::app) struct Install {
    host_id: String,
    label: String,
    /// The public key file, once a key is chosen.
    file: Option<String>,
    preview: Option<Result<Preview, String>>,
    /// Which preview this card waits for.
    n: u64,
    /// Why the run did not start.
    error: Option<String>,
    /// The command's first shown line and the first key listed.
    scroll: f32,
}

fn public_of(key: &str) -> String {
    if key.ends_with(".pub") {
        key.to_owned()
    } else {
        format!("{key}.pub")
    }
}

pub(super) fn start(app: &mut App, host_id: String, key: Option<String>) {
    let label = view::hosts(app)
        .into_iter()
        .find(|h| h.id == host_id)
        .map_or_else(|| host_id.clone(), |h| h.label);
    let key = key.or_else(|| view::record(app, &host_id).and_then(|r| r.identity_file.clone()));
    app.cx.sheets.test = None;
    app.cx.sheets.install = Some(Install {
        host_id,
        label,
        file: None,
        preview: None,
        n: 0,
        error: None,
        scroll: 0.0,
    });
    match key {
        Some(key) => choose_key(app, &key),
        None => {
            app.cx.sheets.focus = Some(Ctl::KeyRow(0));
            view::need_keys(app);
        }
    }
}

/// Asks Core for the preview: it reads the public key and runs nothing on any host.
fn choose_key(app: &mut App, key: &str) {
    let Some(install) = app.cx.sheets.install.as_mut() else {
        return;
    };
    let file = public_of(key);
    let params = json!({"host_id": install.host_id, "public_key_file": file});
    install.file = Some(file);
    install.preview = None;
    install.scroll = 0.0;
    install.n = super::super::requests::next();
    let asked = super::super::requests::tag("key", install.n);
    app.cx.sheets.focus = Some(Ctl::Cancel);
    view::panel_launch_asked(app, ACTION, params, asked);
}

pub(super) fn answered(app: &mut App, name: &str, value: &Value) -> bool {
    if name != ACTION {
        return false;
    }
    let Some(install) = app.cx.sheets.install.as_mut() else {
        return false;
    };
    let other = value["host_id"]
        .as_str()
        .is_some_and(|h| h != install.host_id);
    let mine = super::super::requests::answers(value, "key", install.n);
    if install.preview.is_some() || install.file.is_none() || other || !mine {
        return false;
    }
    let preview = match value.get("error") {
        Some(error) => Err(words(&error["message"], 300)),
        None => Ok(Preview {
            command: words(&value["command"], 4096),
            fingerprint: words(&value["fingerprint"], 128),
        }),
    };
    if let Err(why) = &preview {
        let why = why.clone();
        app.announce(why);
    }
    if let Some(install) = app.cx.sheets.install.as_mut() {
        install.preview = Some(preview);
    }
    true
}

fn ready(install: &Install) -> Option<&Preview> {
    install
        .preview
        .as_ref()
        .and_then(|p| p.as_ref().ok())
        .filter(|p| !p.command.is_empty() && !p.fingerprint.is_empty())
}

fn keys(app: &App) -> Vec<String> {
    panel::keys(app).iter().map(|k| k.path.clone()).collect()
}

pub(super) fn key_path(app: &App, at: usize) -> Option<&str> {
    panel::keys(app).get(at).map(|key| key.path.as_str())
}

/// Preserve the chooser's focus by path when the refreshed list adds, removes, or moves a row.
pub(in crate::app::cx) fn update_keys(app: &mut App, value: &Value) {
    let focused_key = match app.cx.sheets.focus {
        Some(Ctl::KeyRow(at)) => key_path(app, at).map(str::to_owned),
        _ => None,
    };
    panel::replace_keys(app, value);
    let count = panel::keys(app).len();
    let Some(install) = app.cx.sheets.install.as_mut().filter(|i| i.file.is_none()) else {
        return;
    };
    install.error = value.get("error").map(|error| {
        format!(
            "Could not read your keys: {}",
            crate::app::connections_keys::list_failed(error)
        )
    });
    install.scroll = install
        .scroll
        .min(count.saturating_sub(KEYS_SHOWN) as f32 * 40.0);
    if let Some(path) = focused_key {
        if let Some(at) = panel::keys(app).iter().position(|key| key.path == path) {
            let ctl = Ctl::KeyRow(at);
            app.cx.sheets.focus = Some(ctl);
            reveal(app, ctl);
        } else {
            app.cx.sheets.focus = None;
            app.cx.sheets.moved.by_itself(Some(path), None);
        }
    }
}

pub(super) fn stops(app: &App) -> Vec<Ctl> {
    let Some(install) = app.cx.sheets.install.as_ref() else {
        return Vec::new();
    };
    let mut out = Vec::new();
    if install.file.is_none() {
        out.extend((0..keys(app).len()).map(Ctl::KeyRow));
    }
    out.push(Ctl::Cancel);
    if ready(install).is_some() {
        out.push(Ctl::Run);
    }
    out
}

pub(super) fn close(app: &mut App) {
    app.cx.sheets.install = None;
    app.cx.sheets.focus = None;
    app.force_dirty = true;
}

/// The one run that changes something on the host, by the person's press.
fn run(app: &mut App) {
    let Some(install) = app.cx.sheets.install.as_ref() else {
        return;
    };
    let (Some(preview), Some(file)) = (ready(install), install.file.clone()) else {
        return;
    };
    let host = install.host_id.clone();
    let fingerprint = preview.fingerprint.clone();
    // Saved first, or the key goes nowhere: the address on screen may be half changed.
    if !crate::app::cx::panel::settle(app, &host) {
        return;
    }
    let params = json!({
        "host_id": host,
        "public_key_file": file,
        "confirm": true,
        "fingerprint": fingerprint,
        "pane": app.focused,
        "placement": "split",
        "dir": "down",
    });
    match view::panel_call(app, ACTION, params) {
        Ok(value) => {
            close(app);
            app.result = None;
            app.leave_window_tab();
            app.after_action(ACTION, &value);
            app.refresh_layout();
        }
        Err(e) => {
            let why = super::panels::plain(&e.message, 300);
            app.announce(why.clone());
            if let Some(install) = app.cx.sheets.install.as_mut() {
                install.error = Some(why);
            }
        }
    }
}

pub(super) fn activate(app: &mut App, ctl: Ctl) {
    match ctl {
        Ctl::Cancel => close(app),
        Ctl::Run => run(app),
        Ctl::KeyRow(at) => {
            if let Some(key) = key_path(app, at).map(str::to_owned) {
                choose_key(app, &key);
            }
        }
        _ => {}
    }
}

fn title_of(app: &App) -> String {
    let Some(install) = app.cx.sheets.install.as_ref() else {
        return String::new();
    };
    match &install.file {
        Some(file) => format!(
            "Put {} on {}?",
            leaf(file).trim_end_matches(".pub"),
            install.label
        ),
        None => format!("Choose a key for {}", install.label),
    }
}

/// The command cut into lines of at most `room` characters, at spaces where it can.
fn command_lines(command: &str, room: usize) -> Vec<String> {
    let room = room.max(8);
    let mut lines = vec![String::new()];
    for word in command.split_inclusive(' ') {
        let mut chars: Vec<char> = word.chars().collect();
        while !chars.is_empty() {
            let Some(line) = lines.last_mut() else { break };
            let used = line.chars().count();
            if used + chars.len() <= room {
                line.extend(chars.drain(..));
            } else if used == 0 {
                line.extend(chars.drain(..room));
                lines.push(String::new());
            } else {
                lines.push(String::new());
            }
        }
    }
    lines.retain(|l| !l.is_empty());
    lines
}

/// `SHA256:CNJR…7uXo` in `room` characters.
fn middle(text: &str, room: usize) -> String {
    let chars: Vec<char> = text.chars().collect();
    if chars.len() <= room || room < 5 {
        return text.to_owned();
    }
    let head = (room - 1).div_ceil(2);
    let tail = room - 1 - head;
    chars[..head]
        .iter()
        .chain(&['\u{2026}'])
        .chain(&chars[chars.len() - tail..])
        .collect()
}

/// What stands where the keys would be.
fn no_keys(app: &App) -> &'static str {
    if view::keys_known(app) {
        NO_KEY
    } else {
        READING_KEYS
    }
}

const SIDE: f32 = 18.0;
const LINE: f32 = 19.0;
/// The most lines of the command shown at once; the wheel reaches the rest.
const COMMAND_SHOWN: usize = 14;

pub(super) fn place(app: &App, pen: &mut Pen<'_>, [x, y, w, _]: UiRect) -> f32 {
    let Some(install) = app.cx.sheets.install.as_ref() else {
        return 0.0;
    };
    let ink = pen.colors.text;
    let second = pen.second();
    let inner = w - 2.0 * SIDE;
    let mut at = y + 18.0;
    for line in super::wrap(&title_of(app), inner, 16.0, Weight::Semibold) {
        pen.text(
            [x + SIDE, at, inner + 8.0, 22.0],
            &line,
            16.0,
            ink,
            Weight::Semibold,
        );
        at += 22.0;
    }
    at += 8.0;
    if install.file.is_none() {
        let all = keys(app);
        if all.is_empty() && install.error.is_none() {
            at += pen.para([x + SIDE, at, inner], no_keys(app), 13.0, second);
        }
        let first = (install.scroll / 40.0) as usize;
        for (i, key) in all.iter().enumerate().skip(first).take(KEYS_SHOWN) {
            let rect = [x + SIDE, at, inner, 32.0];
            pen.button(
                Ctl::KeyRow(i),
                rect,
                leaf(key),
                ButtonKind::Secondary,
                false,
            );
            at += 38.0;
        }
    } else {
        at += pen.para([x + SIDE, at, inner], ADDS_LINE, 13.0, second) + 10.0;
        match &install.preview {
            None => at += pen.para([x + SIDE, at, inner], READING, 12.0, second),
            Some(Err(why)) => at += pen.warning([x + SIDE, at, inner], why),
            Some(Ok(preview)) => {
                let room = ((inner - 24.0) / MONO_W) as usize;
                let lines = command_lines(&preview.command, room);
                let first = ((install.scroll / LINE) as usize)
                    .min(lines.len().saturating_sub(COMMAND_SHOWN));
                let shown = lines.len().min(COMMAND_SHOWN);
                let tall = shown as f32 * LINE + 20.0;
                pen.fill(
                    [x + SIDE, at, inner, tall],
                    9.0,
                    tokens::field(pen.colors.dark),
                );
                for (i, line) in lines.iter().skip(first).take(shown).enumerate() {
                    if let Some(scene) = pen.scene.as_deref_mut() {
                        scene.text(UiText {
                            rect: [
                                x + SIDE + 12.0,
                                at + 10.0 + i as f32 * LINE,
                                inner - 16.0,
                                LINE,
                            ],
                            text: line.clone(),
                            color: ink,
                            size: 12.0,
                            mono: true,
                            ..UiText::default()
                        });
                    }
                }
                at += tall + 10.0;
                let caption = kit::text_width(FINGERPRINT, 12.0) + 6.0;
                pen.text(
                    [x + SIDE, at, caption, 17.0],
                    FINGERPRINT,
                    12.0,
                    second,
                    Weight::Regular,
                );
                let print = middle(&preview.fingerprint, ((inner - caption) / MONO_W) as usize);
                if let Some(scene) = pen.scene.as_deref_mut() {
                    scene.text(UiText {
                        rect: [x + SIDE + caption, at, inner - caption, 17.0],
                        text: print,
                        color: second,
                        size: 12.0,
                        mono: true,
                        ..UiText::default()
                    });
                }
                at += 17.0;
            }
        }
    }
    if let Some(why) = &install.error {
        at += 8.0;
        at += pen.warning([x + SIDE, at, inner], why);
    }
    at += 16.0;
    pen.hline(x, at, w);
    at += 13.0;
    let right = x + w - SIDE;
    let mut cancel_right = right;
    if install.file.is_some() {
        let wide = kit::button_width(RUN, None, false);
        let rect = [right - wide, at, wide, 32.0];
        pen.button(
            Ctl::Run,
            rect,
            RUN,
            ButtonKind::Primary,
            ready(install).is_none(),
        );
        cancel_right = rect[0] - 10.0;
    }
    let wide = kit::button_width(CANCEL, None, false);
    pen.button(
        Ctl::Cancel,
        [cancel_right - wide, at, wide, 32.0],
        CANCEL,
        ButtonKind::Secondary,
        false,
    );
    at + 32.0 + 13.0 - y
}

/// Brings the row of a key that has the keyboard into sight.
pub(super) fn reveal(app: &mut App, ctl: Ctl) {
    let Ctl::KeyRow(at) = ctl else {
        return;
    };
    let count = keys(app).len();
    if let Some(install) = app.cx.sheets.install.as_mut() {
        let first = (install.scroll / 40.0) as usize;
        install.scroll = kit::keep_in_view(first, at, count, KEYS_SHOWN) as f32 * 40.0;
    }
}

/// After the wheel the key with the keyboard is one that shows: Return chooses it.
pub(super) fn keep_row_in_view(app: &mut App) {
    let Some(Ctl::KeyRow(at)) = app.cx.sheets.focus else {
        return;
    };
    let Some(install) = app.cx.sheets.install.as_ref().filter(|i| i.file.is_none()) else {
        return;
    };
    let first = (install.scroll / 40.0) as usize;
    let lit = kit::lit_after_wheel(at, first, KEYS_SHOWN, None);
    app.cx.sheets.focus = Some(Ctl::KeyRow(lit));
    app.cx.sheets.moved.by_person();
}

pub(super) fn scroll(app: &mut App, by: f32) {
    let keys = keys(app).len().saturating_sub(KEYS_SHOWN) as f32 * 40.0;
    if let Some(install) = app.cx.sheets.install.as_mut() {
        let far = if install.file.is_none() {
            keys
        } else {
            200.0 * LINE
        };
        install.scroll = (install.scroll + by).clamp(0.0, far);
    }
    app.force_dirty = true;
}

pub(super) fn layout(app: &App, scene: Option<&mut UiScene>) -> Vec<(UiRect, Ctl)> {
    card_layout(app, scene, place)
}

pub(super) fn hits(app: &App) -> Vec<(UiRect, Ctl)> {
    layout(app, None)
}

pub(super) fn lines(app: &App) -> Vec<(Option<Ctl>, String)> {
    let Some(install) = app.cx.sheets.install.as_ref() else {
        return Vec::new();
    };
    let mut out = vec![(None, format!("{}, heading", title_of(app)))];
    if install.file.is_none() {
        let all = keys(app);
        if all.is_empty() && install.error.is_none() {
            out.push((None, no_keys(app).to_owned()));
        }
        for (i, key) in all.iter().enumerate() {
            out.push((Some(Ctl::KeyRow(i)), format!("{}, button", leaf(key))));
        }
    } else {
        out.push((None, ADDS_LINE.to_owned()));
        match &install.preview {
            None => out.push((None, READING.to_owned())),
            Some(Err(why)) => out.push((None, why.clone())),
            Some(Ok(preview)) => {
                out.push((None, preview.command.clone()));
                out.push((None, format!("{FINGERPRINT} {}", preview.fingerprint)));
            }
        }
    }
    if let Some(why) = &install.error {
        out.push((None, why.clone()));
    }
    out.push((Some(Ctl::Cancel), format!("{CANCEL}, button")));
    if ready(install).is_some() {
        out.push((Some(Ctl::Run), format!("{RUN}, button")));
    }
    out
}
