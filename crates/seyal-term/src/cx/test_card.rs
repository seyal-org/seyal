//! `Test Connection`: one `host.check` for the person's press, shown as four steps with the fix
//! beside the one that failed. Nothing here accepts a host key.

use serde_json::{Value, json};

use super::super::view::{self, How};
use super::{App, Card, Ctl, Pen, UiRect, UiScene, card_layout, words};
use crate::app::appearance::Status;
use crate::app::gpu::UiColor;
use crate::app::kit::{self, ButtonKind, Weight};
use crate::app::menu_glyphs::{self, Glyph};

const CHECK: &str = "host.check";
pub(super) const NEVER_ACCEPTS: &str = "Seyal never accepts a host key for you.";
pub(super) const RAN: &str =
    "Ran one read-only command there: uname, and whether Seyal is installed.";
pub(super) const RECORDED: &str = "Recorded in Activity";
pub(super) const ASKS_PASSWORD: &str = "Uses a password?";
pub(super) const CONNECT_PANE: &str = "Connect in a Pane";
pub(super) const WILL_ASK: &str = "and ssh will ask you there.";
pub(super) const INSTALL_HELPS: &str =
    "Install Key\u{2026} puts your key on the host once and ssh stops asking.";
pub(super) const INSTALL_THIS: &str = "Install This Key\u{2026}";
pub(super) const INSTALL_KEY: &str = "Install Key\u{2026}";
pub(super) const USE_ANOTHER: &str = "Use Another Key\u{2026}";
pub(super) const CONNECT: &str = "Connect";
pub(super) const DONE: &str = "Done";
/// One turn of the spinner.
const TURN_MS: u128 = 900;

/// The steps, in the order they are tried.
const STEPS: [&str; 4] = ["link", "host_trust", "authentication", "platform"];
const RUNNING: [&str; 4] = ["Reaching the host", "Host key", "Sign-in", "System check"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mark {
    Ok,
    Failed,
    NotRun,
    Running,
    Waiting,
}

/// One row of the card.
#[derive(Clone, Debug)]
struct Step {
    mark: Mark,
    title: String,
    detail: Option<String>,
}

pub(in crate::app) struct Test {
    pub(super) host_id: String,
    label: String,
    started: std::time::Instant,
    /// Which run this card waits for.
    pub(super) n: u64,
    /// `host.check`'s reply; `None` while it runs.
    reply: Option<Value>,
}

/// The press: the card opens and the one run starts.
pub(super) fn start(app: &mut App, host_id: String) {
    // One test of a host at a time: its answer is the one to wait for.
    let same = app
        .cx
        .sheets
        .test
        .as_ref()
        .is_some_and(|t| t.host_id == host_id);
    if same && running(app) {
        app.cx.sheets.focus = Some(Ctl::Done);
        return;
    }
    let label = view::hosts(app)
        .into_iter()
        .find(|h| h.id == host_id)
        .map_or_else(|| host_id.clone(), |h| h.label);
    let n = super::super::requests::next();
    app.cx.sheets.test = Some(Test {
        host_id: host_id.clone(),
        label,
        started: std::time::Instant::now(),
        n,
        reply: None,
    });
    app.cx.sheets.install = None;
    app.cx.sheets.focus = Some(Ctl::Done);
    // A person's explicit test is a fresh run, past a block an earlier failure left.
    let params = json!({"host_id": host_id, "force": true});
    let asked = super::super::requests::tag("check", n);
    #[cfg(test)]
    if app.cx.recovery.stub.is_some() {
        app.hook_launch_asked(CHECK, params, asked);
        return;
    }
    view::panel_launch_asked(app, CHECK, params, asked);
}

pub(super) fn running(app: &App) -> bool {
    app.cx
        .sheets
        .test
        .as_ref()
        .is_some_and(|t| t.reply.is_none())
}

pub(super) fn answered(app: &mut App, name: &str, value: &Value) -> bool {
    if name != CHECK {
        return false;
    }
    let Some(test) = app.cx.sheets.test.as_mut() else {
        return false;
    };
    // The answer of a test of another host, asked before this one.
    let other = value["host_id"].as_str().is_some_and(|h| h != test.host_id);
    if test.reply.is_some() || other || !super::super::requests::answers(value, "check", test.n) {
        return false;
    }
    test.reply = Some(value.clone());
    let (steps, failed) = steps(app);
    let said = match failed {
        None if passed(&steps) => "Test passed.".to_owned(),
        None => error_of(app).unwrap_or_else(|| "Test failed.".to_owned()),
        Some(at) => format!(
            "Test failed at {}.",
            [
                "reaching the host",
                "the host key",
                "sign-in",
                "the system check"
            ][at]
        ),
    };
    app.announce(said);
    let next = if passed(&steps) {
        Ctl::Connect
    } else {
        Ctl::Done
    };
    // The button the keyboard is on changes as the answer arrives: it waits (`rules`).
    let before = app.cx.sheets.focus;
    app.cx.sheets.moved.by_itself(before, Some(next));
    app.cx.sheets.focus = Some(next);
    app.force_dirty = true;
    true
}

fn error_of(app: &App) -> Option<String> {
    let reply = app.cx.sheets.test.as_ref()?.reply.as_ref()?;
    reply.get("error").map(|e| words(&e["message"], 300))
}

fn passed(steps: &[Step]) -> bool {
    steps.len() == STEPS.len() && steps.iter().all(|s| s.mark == Mark::Ok)
}

/// The saved host's name for a jump hop, else the hop.
fn hop_name(app: &App, hop: &str) -> String {
    hop.split(',')
        .map(|hop| {
            view::hosts(app)
                .iter()
                .find(|h| view::hop_of(app, h) == hop)
                .map_or_else(|| hop.to_owned(), |h| h.label.clone())
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// The rows of the card and which step failed.
fn steps(app: &App) -> (Vec<Step>, Option<usize>) {
    let Some(test) = app.cx.sheets.test.as_ref() else {
        return (Vec::new(), None);
    };
    let Some(reply) = &test.reply else {
        let rows = RUNNING
            .iter()
            .enumerate()
            .map(|(i, title)| Step {
                mark: if i == 0 { Mark::Running } else { Mark::Waiting },
                title: (*title).to_owned(),
                detail: None,
            })
            .collect();
        return (rows, None);
    };
    if reply.get("error").is_some() {
        return (Vec::new(), None);
    }
    let record = view::record(app, &test.host_id);
    let host = match words(&reply["reached"]["host"], 255) {
        h if h.is_empty() => record.map(|r| r.host.clone()).unwrap_or_default(),
        h => h,
    };
    let via = words(&reply["reached"]["via"], 512);
    let user = words(&reply["user"], 255);
    let key = words(&reply["identity_file"], 1024);
    let check = |name: &str| {
        reply["checks"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|c| c["check"] == name)
    };
    // What this run established: a reused connection checked neither key nor sign-in, and
    // ssh's success alone does not say the key was one already known.
    let reused = reply["reused"] == true;
    let known_key = !reused && reply["verified"]["host_key"] == true;
    let mut failed = None;
    let rows = STEPS
        .iter()
        .enumerate()
        .map(|(i, name)| {
            let found = check(name);
            let mark = match found.and_then(|c| c["state"].as_str()) {
                Some("ok") => Mark::Ok,
                Some("failed") => Mark::Failed,
                Some(_) => Mark::NotRun,
                None => match found.and_then(|c| c["ok"].as_bool()) {
                    Some(true) => Mark::Ok,
                    Some(false) => Mark::Failed,
                    None => Mark::NotRun,
                },
            };
            if mark == Mark::Failed && failed.is_none() {
                failed = Some(i);
            }
            let detail = found
                .map(|c| words(&c["detail"], 300))
                .filter(|d| !d.is_empty());
            let (title, detail) = match (i, mark) {
                (0, Mark::Ok) if via.is_empty() => (format!("Reached {host}"), None),
                (0, Mark::Ok) => (
                    format!("Reached {host} through {}", hop_name(app, &via)),
                    None,
                ),
                (0, _) => (format!("Could not reach {host}"), detail),
                (1, Mark::Ok) if known_key => {
                    ("Host key matches your known_hosts".to_owned(), None)
                }
                (1, Mark::Ok) if reused => ("Host key not checked again".to_owned(), None),
                (1, Mark::Ok) => ("ssh accepted the host key".to_owned(), None),
                (1, Mark::Failed) => (
                    "Host key did not match".to_owned(),
                    Some(detail.map_or_else(
                        || NEVER_ACCEPTS.to_owned(),
                        |d| format!("{d}\n{NEVER_ACCEPTS}"),
                    )),
                ),
                (1, _) => ("Host key not checked".to_owned(), None),
                (2, Mark::Ok) if reused => (
                    if user.is_empty() {
                        "Already signed in".to_owned()
                    } else {
                        format!("Already signed in as {user}")
                    },
                    Some("This test reused an open connection.".to_owned()),
                ),
                (2, Mark::Ok) if user.is_empty() => ("Signed in".to_owned(), None),
                (2, Mark::Ok) => (format!("Signed in as {user}"), None),
                (2, Mark::Failed) => (
                    "Sign-in refused".to_owned(),
                    Some(if key.is_empty() {
                        "The host answered but did not accept your keys.".to_owned()
                    } else {
                        format!(
                            "The host answered but did not accept {}, the key this host is set \
                             to use.",
                            super::super::panel::fields::leaf(&key)
                        )
                    }),
                ),
                (2, _) => ("Sign-in not tried".to_owned(), None),
                (_, Mark::Ok) => (ready(&detail.unwrap_or_default()), Some(RAN.to_owned())),
                (_, Mark::Failed) => ("System check failed".to_owned(), detail),
                _ => ("System check not run".to_owned(), None),
            };
            Step {
                mark,
                title,
                detail,
            }
        })
        .collect();
    (rows, failed)
}

/// What the test found, in one sentence: good, the wrong key, no answer. `None` while it runs
/// and when Core itself failed (that has its own line). The flag is true for a good result.
pub(super) fn verdict(app: &App) -> Option<(String, bool)> {
    let test = app.cx.sheets.test.as_ref()?;
    let reply = test.reply.as_ref().filter(|r| r.get("error").is_none())?;
    let (steps, failed) = steps(app);
    if steps.is_empty() {
        return None;
    }
    let host = match words(&reply["reached"]["host"], 255) {
        h if h.is_empty() => test.label.clone(),
        h => h,
    };
    let key = words(&reply["identity_file"], 1024);
    let said = match failed {
        None if passed(&steps) => "Good. Seyal signed in and the host is ready.".to_owned(),
        None => return None,
        Some(0) => format!("No answer from {host}."),
        Some(1) => {
            "The host key is not the one you know. Seyal never accepts it for you.".to_owned()
        }
        Some(2) if key.is_empty() => "Wrong key: the host did not accept your keys.".to_owned(),
        Some(2) => format!(
            "Wrong key: the host did not accept {}.",
            super::super::panel::fields::leaf(&key)
        ),
        Some(_) => "Signed in, but the system check did not pass.".to_owned(),
    };
    Some((said, failed.is_none()))
}

/// `uname -sm` as words: `Ready: Linux on x86_64`.
fn ready(platform: &str) -> String {
    match platform.trim().rsplit_once(' ') {
        Some((system, machine)) => format!("Ready: {system} on {machine}"),
        None => format!("Ready: {}", platform.trim()),
    }
}

/// `Uses a password? Connect in a Pane and ssh will ask you there.` as one sentence with its
/// link inside: what does not fit after the link goes on to the next line, word by word. Returns
/// the height used.
fn password_line(pen: &mut Pen<'_>, [left, top, width]: [f32; 3], ink: UiColor) -> f32 {
    const LINE: f32 = 18.0;
    let say = |pen: &mut Pen<'_>, at: [f32; 2], words: &str| {
        let w = kit::text_width(words, 12.0);
        pen.text(
            [at[0], at[1], w + 4.0, 17.0],
            words,
            12.0,
            ink,
            Weight::Regular,
        );
    };
    say(pen, [left, top + 5.0], ASKS_PASSWORD);
    let asks = kit::text_width(ASKS_PASSWORD, 12.0);
    // The link keeps a word's space and a little room for its hover ground on each side.
    let link = kit::text_width_w(CONNECT_PANE, 12.5, Weight::Medium) + 8.0;
    let mut row = 0.0;
    let mut x = asks;
    if x + link > width {
        (row, x) = (LINE + 8.0, 0.0);
    }
    pen.button(
        Ctl::ConnectPane,
        [left + x, top + row, link, 28.0],
        CONNECT_PANE,
        ButtonKind::Plain,
        false,
    );
    x += link;
    let mut first = String::new();
    let mut words = WILL_ASK.split_whitespace().peekable();
    while let Some(word) = words.peek() {
        let longer = format!("{first} {word}");
        if x + kit::text_width(&longer, 12.0) > width {
            break;
        }
        first = longer;
        words.next();
    }
    say(pen, [left + x, top + row + 5.0], &first);
    let rest = words.collect::<Vec<_>>().join(" ");
    let below = if rest.is_empty() {
        0.0
    } else {
        pen.para([left, top + row + 5.0 + LINE, width], &rest, 12.0, ink)
    };
    row + below + 28.0
}

/// Whether the failure can be got round by signing in by hand (never past a host key).
fn password_offered(failed: Option<usize>) -> bool {
    matches!(failed, Some(i) if i != 1)
}

fn has_key(app: &App) -> bool {
    let reply = app.cx.sheets.test.as_ref().and_then(|t| t.reply.as_ref());
    reply.is_some_and(|r| r["identity_file"].as_str().is_some_and(|k| !k.is_empty()))
}

pub(super) fn stops(app: &App) -> Vec<Ctl> {
    let (steps, failed) = steps(app);
    let mut out = Vec::new();
    if failed == Some(2) {
        out.extend([Ctl::InstallThis, Ctl::UseAnother]);
    }
    if password_offered(failed) {
        out.push(Ctl::ConnectPane);
    }
    out.push(Ctl::Done);
    if passed(&steps) {
        out.push(Ctl::Connect);
    }
    out
}

pub(super) fn close(app: &mut App) {
    app.cx.sheets.test = None;
    app.cx.sheets.focus = None;
    app.force_dirty = true;
}

pub(super) fn activate(app: &mut App, ctl: Ctl) {
    let Some(host_id) = app.cx.sheets.test.as_ref().map(|t| t.host_id.clone()) else {
        return;
    };
    match ctl {
        Ctl::Done => close(app),
        Ctl::Connect | Ctl::ConnectPane => {
            close(app);
            view::connect_host(app, &host_id, How::NewTab);
        }
        Ctl::InstallThis => {
            close(app);
            app.cx_card(Card::InstallKey { host_id, key: None });
        }
        Ctl::UseAnother => {
            close(app);
            view::select_host(app, &host_id);
            super::super::panel::focus_key(app);
        }
        _ => {}
    }
}

fn title_of(app: &App) -> String {
    let label = app.cx.sheets.test.as_ref().map_or("", |t| t.label.as_str());
    format!("Test Connection: {label}")
}

const SIDE: f32 = 18.0;
const TEXT_AT: f32 = 46.0;

pub(super) fn place(app: &App, pen: &mut Pen<'_>, [x, y, w, _]: UiRect) -> f32 {
    let (steps, failed) = steps(app);
    let ink = pen.colors.text;
    let second = pen.second();
    let title = title_of(app);
    pen.cut(
        [x + SIDE, y + 18.0, w - 2.0 * SIDE, 20.0],
        &title,
        16.0,
        ink,
        Weight::Semibold,
    );
    let mut at = y + 50.0;
    if let Some((said, good)) = verdict(app) {
        let ink = if good {
            pen.colors.status_color(Status::Succeeded)
        } else {
            pen.colors.danger
        };
        at += pen.para([x + SIDE, at, w - 2.0 * SIDE], &said, 13.0, ink) + 4.0;
    }
    let room = w - TEXT_AT - SIDE;
    for (i, step) in steps.iter().enumerate() {
        at += 6.0;
        let centre = [x + SIDE + 8.0, at + 9.0];
        match step.mark {
            Mark::Ok => {
                let ok = pen.colors.status_color(Status::Succeeded);
                pen.check(centre, ok);
            }
            Mark::Failed => {
                let bad = pen.colors.danger;
                pen.cross(centre, bad);
            }
            Mark::NotRun | Mark::Waiting => pen.dots(centre, second),
            Mark::Running => spinner(app, pen, centre),
        }
        let color = if matches!(step.mark, Mark::NotRun | Mark::Waiting) {
            second
        } else {
            ink
        };
        for line in super::wrap(&step.title, room, 13.0, Weight::Medium) {
            pen.text(
                [x + TEXT_AT, at, room + 6.0, 18.0],
                &line,
                13.0,
                color,
                Weight::Medium,
            );
            at += 18.0;
        }
        for part in step.detail.iter().flat_map(|d| d.split('\n')) {
            at += 1.0;
            at += pen.para([x + TEXT_AT, at, room], part, 12.0, second);
        }
        if i == 2 && step.mark == Mark::Failed {
            at += 9.0;
            let install = if has_key(app) {
                INSTALL_THIS
            } else {
                INSTALL_KEY
            };
            let wide = kit::button_width(install, None, true) + 20.0;
            let first = [x + TEXT_AT, at, wide, 28.0];
            pen.button(Ctl::InstallThis, first, "", ButtonKind::Secondary, false);
            if let Some(scene) = pen.scene.as_deref_mut() {
                menu_glyphs::draw(scene, [first[0] + 17.0, at + 14.0], Glyph::Key, ink);
            }
            pen.text(
                [first[0] + 29.0, at + 6.0, wide - 28.0, 18.0],
                install,
                12.0,
                ink,
                Weight::Medium,
            );
            let other = kit::button_width(USE_ANOTHER, None, true);
            let next = first[0] + first[2] + 8.0;
            let second_at = if next + other > x + w - SIDE {
                at += 34.0;
                [x + TEXT_AT, at, other, 28.0]
            } else {
                [next, at, other, 28.0]
            };
            pen.button(
                Ctl::UseAnother,
                second_at,
                USE_ANOTHER,
                ButtonKind::Secondary,
                false,
            );
            at += 28.0;
        }
        at += 6.0;
    }
    if let Some(why) = error_of(app) {
        at += pen.warning([x + SIDE, at, w - 2.0 * SIDE], &why) + 8.0;
    }
    at += 8.0;
    pen.hline(x, at, w);
    at += 13.0;
    let inner = w - 2.0 * SIDE;
    if password_offered(failed) {
        at += password_line(pen, [x + SIDE, at, inner], second);
        at += pen.para([x + SIDE, at, inner], INSTALL_HELPS, 12.0, second) + 10.0;
    }
    let right = x + w - SIDE;
    if passed(&steps) {
        pen.text(
            [x + SIDE, at + 8.0, inner * 0.5, 17.0],
            RECORDED,
            12.0,
            second,
            Weight::Regular,
        );
        let wide = kit::button_width(CONNECT, None, false);
        let connect = [right - wide, at, wide, 32.0];
        pen.button(Ctl::Connect, connect, CONNECT, ButtonKind::Primary, false);
        let done = kit::button_width(DONE, None, false);
        pen.button(
            Ctl::Done,
            [connect[0] - 8.0 - done, at, done, 32.0],
            DONE,
            ButtonKind::Plain,
            false,
        );
    } else {
        let done = kit::button_width(DONE, None, false);
        pen.button(
            Ctl::Done,
            [right - done, at, done, 32.0],
            DONE,
            ButtonKind::Secondary,
            false,
        );
    }
    at + 32.0 + 13.0 - y
}

fn spinner(app: &App, pen: &mut Pen<'_>, [x, y]: [f32; 2]) {
    let turn = app.cx.sheets.test.as_ref().map_or(0.0, |t| {
        if app.motion_allowed() {
            (t.started.elapsed().as_millis() % TURN_MS) as f32 / TURN_MS as f32
        } else {
            0.0
        }
    });
    for i in 0..8u8 {
        let angle = (turn + f32::from(i) / 8.0) * std::f32::consts::TAU;
        let (sin, cos) = angle.sin_cos();
        let mut color = pen.colors.text;
        color[3] = 40 + i * 30;
        pen.stroke(
            [x + cos * 3.5, y + sin * 3.5],
            [x + cos * 6.0, y + sin * 6.0],
            color,
        );
    }
}

pub(super) fn layout(app: &App, scene: Option<&mut UiScene>) -> Vec<(UiRect, Ctl)> {
    card_layout(app, scene, place)
}

pub(super) fn hits(app: &App) -> Vec<(UiRect, Ctl)> {
    layout(app, None)
}

pub(super) fn lines(app: &App) -> Vec<(Option<Ctl>, String)> {
    let (steps, failed) = steps(app);
    let mut out = vec![(None, format!("{}, heading", title_of(app)))];
    out.extend(verdict(app).map(|(said, _)| (None, said)));
    for step in &steps {
        let state = match step.mark {
            Mark::Ok => "passed",
            Mark::Failed => "failed",
            Mark::NotRun => "not run",
            Mark::Running => "running",
            Mark::Waiting => "waiting",
        };
        let mut said = format!("{}, {state}", step.title);
        if let Some(detail) = &step.detail {
            said = format!("{said}. {}", detail.replace('\n', " "));
        }
        out.push((None, said));
    }
    if let Some(why) = error_of(app) {
        out.push((None, why));
    }
    if passed(&steps) {
        out.push((None, RECORDED.to_owned()));
    }
    if password_offered(failed) {
        out.push((None, format!("{ASKS_PASSWORD} {WILL_ASK} {INSTALL_HELPS}")));
    }
    for ctl in stops(app) {
        let words = match ctl {
            Ctl::InstallThis if has_key(app) => INSTALL_THIS,
            Ctl::InstallThis => INSTALL_KEY,
            Ctl::UseAnother => USE_ANOTHER,
            Ctl::ConnectPane => CONNECT_PANE,
            Ctl::Connect => CONNECT,
            _ => DONE,
        };
        out.push((Some(ctl), format!("{words}, button")));
    }
    out
}
