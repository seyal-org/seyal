//! The pages of the Connections view that are not a list of hosts (Forwards, SSH Keys, Activity,
//! Agent Access) and the same lists for one host, as a tab of its panel. Kubernetes is
//! `kube_page.rs`'s.
//!
//! What is listed comes from local records (`host.list`, `forward.rule_list`, `forward.list`,
//! `token.list`, `activity.remote_list`), read when first shown and again after an event; the keys
//! come from the `sshkey.list` the view asks for when it opens. Opening a page or a tab contacts
//! no machine: only a person's press opens a forward, a pane or a card. The rows and controls are
//! built here, laid out and drawn in `pages_draw.rs`, and worded by the four sub-views.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};
use winit::{event::MouseScrollDelta, keyboard::Key as WinitKey, keyboard::NamedKey};

use super::view::Page;
use super::{App, Overlay, UiRect, UiScene, contains, forward_form, hosts, kube_page, panels};
use crate::app::confirm::{Confirm, Rich};
use crate::app::connections::{Link, parse_hosts};
use crate::app::connections_activity::{self as activity, Line as Record};
use crate::app::connections_agents as agents;
use crate::app::connections_forwards::{self as forwards, Row as Forward};
use crate::app::connections_keys::{self as keys, KeyList, KeyRow};

#[path = "pages_lines.rs"]
mod listed;
#[path = "pages_draw.rs"]
mod paint;
#[path = "pages_popup.rs"]
mod popup;
#[path = "pages_read.rs"]
mod reads;
#[path = "pages_wait.rs"]
mod wait;
pub(super) use popup::{close_popup, popup_wheel};
use popup::{open_popup, popup_key};
use reads::{Activity, Round, current};
use wait::{Wait, read_again};

#[cfg(test)]
#[path = "pages_tests.rs"]
mod tests;
#[cfg(test)]
pub(in crate::app::cx) fn wheel_probe() -> (String, Vec<String>) {
    tests::wheel_probe()
}

pub(in crate::app) const FOOTER_NOTE: &str = "Off means the port is closed";
pub(in crate::app) const NEW_FORWARD: &str = "New Forward\u{2026}";
pub(in crate::app) const NO_FORWARDS: &str = "No forwards yet";
pub(in crate::app) const CREATE_KEY: &str = "Create Key\u{2026}";
pub(in crate::app) const INSTALL: &str = "Install on Host\u{2026}";
pub(in crate::app) const LOAD: &str = "Load Key\u{2026}";
pub(in crate::app) const READING_KEYS: &str = "Reading your keys\u{2026}";
pub(in crate::app) const KEYS_NOTE: &str = "Seyal shows your keys and runs your own ssh tools. It never opens a private key or sees a passphrase.";
pub(in crate::app) const FIND: &str = "Find a host or command";
pub(in crate::app) const PRIVATE: &str = if cfg!(target_os = "macos") {
    "Kept on this Mac only. Never what you type in a pane, never output."
} else {
    "Kept on this computer only. Never what you type in a pane, never output."
};
pub(in crate::app) const READING: &str = "Reading\u{2026}";
pub(in crate::app) const UPDATING: &str = "Updating\u{2026}";
pub(in crate::app) const EXPORT: &str = "Copy as JSON Lines";
pub(in crate::app) const NOTHING_RAN: &str = "Nothing has run on your hosts yet.";
/// How the line that says no grant reaches starts; the rest names this computer and what.
pub(in crate::app) const NO_AGENT: &str = "No agent grant";
pub(in crate::app) const PANES_TOO: &str = "An agent that can type in a pane can also type in an \
                                           ssh open there, unless the pane is protected.";
pub(in crate::app) const ELSEWHERE: &str = "Access given on another computer is not listed here.";
pub(in crate::app) const STOP: &str = "Stop Access";
pub(in crate::app) const CALLERS: [&str; 3] = ["Everyone", "Me", "Agents"];

/// The most records the page loads.
const RECORDS: usize = 100;
/// The most pages of `activity.remote_export` one press copies.
const EXPORT_PAGES: usize = 64;
/// The blocks of accessibility ids: the page's rows follow the view's own ids.
pub(super) const PAGE_ID: u64 = super::A11Y_VIEW + 0x3000;

fn name(page: &Page) -> &'static str {
    match page {
        Page::Kubernetes => "Kubernetes",
        Page::Forwards => "Forwards",
        Page::Keys => "SSH Keys",
        Page::Activity => "Activity",
        Page::Agents => "Agent Access",
        _ => "",
    }
}

// ---------------------------------------------------------------- what is shown

/// A tab of the host panel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Tab {
    Forwards,
    Activity,
    Agents,
}

#[derive(Clone, Debug, PartialEq)]
pub(super) enum Scope {
    Page(Page),
    Tab(String, Tab),
}

impl Scope {
    fn host(&self) -> Option<&str> {
        match self {
            Scope::Tab(host, _) => Some(host),
            Scope::Page(_) => None,
        }
    }

    fn section(&self) -> Option<Tab> {
        Some(match self {
            Scope::Tab(_, tab) => *tab,
            Scope::Page(Page::Forwards) => Tab::Forwards,
            Scope::Page(Page::Activity) => Tab::Activity,
            Scope::Page(Page::Agents) => Tab::Agents,
            Scope::Page(_) => return None,
        })
    }
}

/// What a control does.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Cmd {
    Open {
        host: String,
        rule: String,
    },
    Close(String),
    ForwardMenu {
        host: String,
        row: Box<Forward>,
    },
    /// New Forward; without a host, it is picked first.
    NewForward(Option<String>),
    Edit {
        host: String,
        row: Box<Forward>,
        /// Put the keyboard on the port that would not open.
        port: bool,
    },
    RemoveRule {
        host: String,
        rule: String,
    },
    Browser(u16),
    CreateKey,
    Load(String),
    PickInstall(String),
    Install {
        host: String,
        key: String,
    },
    KeyMenu(String),
    Stop {
        token: String,
        label: String,
        /// The group of the row: one grant may have rows in several.
        at: String,
    },
    Search,
    Caller(u8),
    Export,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Look {
    Switch(bool),
    Button,
    Danger,
    Dots,
    Link,
    Search,
    Segment(bool),
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Control {
    pub cmd: Cmd,
    pub label: String,
    pub look: Look,
    /// What a screen reader is told.
    pub spoken: String,
}

impl Control {
    fn new(cmd: Cmd, label: impl Into<String>, look: Look) -> Self {
        let label = label.into();
        Self {
            cmd,
            spoken: label.clone(),
            label,
            look,
        }
    }

    fn said(mut self, spoken: String) -> Self {
        self.spoken = spoken;
        self
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Tone {
    Plain,
    Ok,
    Bad,
}

#[derive(Clone, Debug, PartialEq)]
pub(super) enum Body {
    /// A page's name, with the key folder beside it on the keys page.
    Head(String, String),
    Group(String),
    Forward {
        title: String,
        sentence: String,
        word: String,
        tone: Tone,
    },
    /// Why a port did not open; its control is the words `use another port`.
    Note {
        before: String,
        bold: String,
        after: String,
    },
    Key {
        name: String,
        state: String,
        detail: String,
    },
    Agent {
        label: String,
        detail: String,
    },
    Tools,
    Record(Box<Record>, String),
    /// A quiet line.
    Quiet(String),
    Footer(String),
    Empty(String, String),
    Problem(String),
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Line {
    pub body: Body,
    pub controls: Vec<Control>,
}

impl Line {
    fn new(body: Body) -> Self {
        Self {
            body,
            controls: Vec::new(),
        }
    }

    fn with(mut self, control: Control) -> Self {
        self.controls.push(control);
        self
    }

    /// What a screen reader is told of the line itself.
    pub(super) fn words(&self) -> String {
        match &self.body {
            Body::Head(title, sub) if sub.is_empty() => format!("{title}, heading"),
            Body::Head(title, sub) => format!("{title} {sub}, heading"),
            Body::Group(name) => format!("{name}, heading"),
            Body::Forward {
                title,
                sentence,
                word,
                ..
            } => format!("{title}, {sentence}, {word}"),
            Body::Note {
                before,
                bold,
                after,
            } => format!("{before}{bold}{after}"),
            Body::Key {
                name,
                state,
                detail,
            } => format!("{name}, {state}, {detail}"),
            Body::Agent { label, detail } => format!("{label}, {detail}"),
            Body::Tools => PRIVATE.to_owned(),
            Body::Record(r, age) => {
                format!("{}, {}, {}, {}, {age}", r.who, r.host, r.what, r.outcome)
            }
            Body::Quiet(words) | Body::Problem(words) | Body::Footer(words) => words.clone(),
            Body::Empty(title, detail) => format!("{title}. {detail}"),
        }
    }
}

// ---------------------------------------------------------------- what is kept

#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Host {
    pub id: String,
    pub label: String,
    pub user: String,
    pub address: String,
    pub connected: bool,
    /// The last connect failed.
    pub failed: bool,
    /// Its environment label is protected.
    pub protected: bool,
}

/// What the records say about hosts, forwards and grants.
#[derive(Clone, Default)]
pub(super) struct Data {
    pub hosts: Vec<Host>,
    pub forwards: Vec<(String, Vec<Forward>)>,
    pub grants: Value,
    /// The protected targets, once the labels were read.
    pub protection: Option<agents::Protection>,
    /// `token.list` answered at least once; until then nothing is said about who has access.
    pub grants_known: bool,
    /// Why the hosts or forwards, and the grants, shown are not what Core holds now.
    pub hosts_problem: Option<String>,
    pub grants_problem: Option<String>,
    /// The saved hosts themselves could not be read; else only something of theirs.
    pub hosts_unread: bool,
    /// The last read of the labels had no answer.
    pub labels_unread: bool,
}

/// A small list over the page: what a `···` offers, or the hosts to pick one from.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Popup {
    pub title: String,
    pub items: Vec<(String, Cmd)>,
    pub at: usize,
    pub first: usize,
    /// Where it was asked for.
    pub from: UiRect,
    /// The page or host tab it opened on: it takes the wheel only there.
    scope: Option<Scope>,
}

#[derive(Default)]
struct Inner {
    data: Option<Rc<Data>>,
    activity: Option<Rc<Activity>>,
    /// The read of the records that is out.
    activity_out: Option<(u64, u8, Option<String>)>,
    /// The read of hosts, forwards and grants that is out.
    round: Option<Round>,
    /// This service lists rules and forwards only host by host.
    per_host: bool,
    /// What is kept is to be read again; it stays shown until that read answers.
    stale: bool,
    activity_stale: bool,
    /// When a read that failed is tried again.
    retry: Option<Instant>,
    keys: Option<Result<KeyList, String>>,
    shown: Option<Scope>,
    area: UiRect,
    /// The line with the keyboard, among those with controls, and the control on it.
    row: usize,
    /// The rule, forward or grant that line is about: the keyboard stays with it.
    held: Option<String>,
    column: usize,
    ring: bool,
    scroll: f32,
    query: String,
    caller: u8,
    popup: Option<Popup>,
    error: Option<String>,
    /// Rules to open once their host has signed in.
    pending: Vec<(String, String)>,
    /// By host, rules whose connect answered before the host showed as up.
    waiting: std::collections::HashMap<String, Wait>,
    /// The request number of each host's latest connect from here.
    attempts: std::collections::HashMap<String, u64>,
    #[cfg(test)]
    stub: Option<tests::Stub>,
    #[cfg(test)]
    copied: Option<String>,
}

#[derive(Default)]
pub(in crate::app) struct State(RefCell<Inner>);

// ---------------------------------------------------------------- asking Core

/// A read or local change that answers at once.
fn call(app: &App, name: &str, params: Value) -> crate::app::backend::CallResult {
    #[cfg(test)]
    if let Some(stub) = app.cx.pages.0.borrow_mut().stub.as_mut() {
        return stub.call(name, params);
    }
    app.rt.call(name, params)
}

fn launch(app: &mut App, name: &str, params: Value) {
    launch_asked(app, name, params, Value::Null);
}

fn launch_asked(app: &mut App, name: &str, params: Value, asked: Value) {
    #[cfg(test)]
    if let Some(stub) = app.cx.pages.0.borrow_mut().stub.as_mut() {
        stub.launched.push((name.to_owned(), params));
        return;
    }
    app.launch_asked(name.to_owned(), params, asked);
}

/// Forgets what was read, so the next look reads it again.
pub(super) fn changed(app: &mut App) {
    let mut state = app.cx.pages.0.borrow_mut();
    state.stale = true;
    state.activity_stale = true;
    drop(state);
    app.force_dirty = true;
}

/// The view closed: everything goes but what a sign-in still waits for.
pub(super) fn closed(app: &mut App) {
    let mut state = app.cx.pages.0.borrow_mut();
    let fresh = Inner {
        pending: std::mem::take(&mut state.pending),
        attempts: std::mem::take(&mut state.attempts),
        waiting: std::mem::take(&mut state.waiting),
        #[cfg(test)]
        stub: state.stub.take(),
        #[cfg(test)]
        copied: state.copied.take(),
        ..Inner::default()
    };
    *state = fresh;
}

/// A Core event that says what is listed may have changed.
pub(super) fn core_event(app: &mut App, event: &Value) {
    wait::connection_ended(app, event);
    let kind = event["kind"].as_str().unwrap_or("");
    // What is protected may have changed with the settings.
    let data = &event["data"];
    let switched = |key: &Value| key == "connections.protection";
    let labels = kind == "config.reloaded"
        || kind == "settings.changed"
            && (switched(&data["key"])
                || data["keys"]
                    .as_array()
                    .is_some_and(|k| k.iter().any(switched)));
    if labels
        || ["host.", "forward.", "token."]
            .iter()
            .any(|prefix| kind.starts_with(prefix))
    {
        changed(app);
    }
}

/// A connect to `host` was cancelled: it is no longer running, and nothing follows it.
pub(super) fn forget_connect(app: &mut App, host: &str) {
    app.conn.connecting.remove(host);
    release(app, "host.connect", host);
    {
        let mut state = app.cx.pages.0.borrow_mut();
        state.pending.retain(|(h, _)| h != host);
        state.waiting.remove(host);
    }
    app.force_dirty = true;
}

/// An action answered. True when it was one of the pages' own reads, which goes no further.
pub(super) fn answered(app: &mut App, name: &str, value: &Value) -> bool {
    if reads::answered(app, name, value) {
        return true;
    }
    if name == "sshkey.list" {
        let reply = match value.get("error") {
            Some(error) => Err(panels::plain(error["message"].as_str().unwrap_or(""), 200)),
            None => Ok(keys::parse_list(value)),
        };
        app.cx.pages.0.borrow_mut().keys = Some(reply);
        app.force_dirty = true;
    } else if name == "host.connect" {
        connected(app, value);
    } else if name == "host.status" {
        read_again(app, value);
    } else if name.starts_with("forward.") || name == "token.revoke" {
        changed(app);
        if name == "token.revoke" {
            said_kept(app, value);
        }
    }
    false
}

/// A `host.connect` answered: for the host it was launched for, and only when nothing newer was
/// launched for that host since. The reply itself names no host; what went with the launch does.
fn connected(app: &mut App, value: &Value) {
    let asked = super::requests::asked(value);
    let hosts: Vec<String> = {
        let mut state = app.cx.pages.0.borrow_mut();
        match asked["host"].as_str() {
            Some(host) => {
                if state.attempts.get(host).copied() != asked["n"].as_u64() {
                    return;
                }
                state.attempts.remove(host);
                vec![host.to_owned()]
            }
            // Only a test's hand-made reply has no tag: it stands for whatever is waiting.
            None if cfg!(test) => state.pending.iter().map(|(h, _)| h.clone()).collect(),
            None => Vec::new(),
        }
    };
    let pending = {
        let mut state = app.cx.pages.0.borrow_mut();
        let (mine, others): (Vec<_>, Vec<_>) = std::mem::take(&mut state.pending)
            .into_iter()
            .partition(|(h, _)| hosts.contains(h));
        state.pending = others;
        mine
    };
    for host in &hosts {
        app.conn.connecting.remove(host);
        release(app, "host.connect", host);
    }
    changed(app);
    if value.get("error").is_some() || pending.is_empty() {
        return;
    }
    let data = current(app);
    for (host, rule) in pending {
        let up = data.hosts.iter().any(|h| h.id == host && h.connected);
        let open = data.forwards.iter().any(|(id, rows)| {
            *id == host
                && rows.iter().any(|r| {
                    r.rule_id.as_deref() == Some(rule.as_str()) && r.state == forwards::State::Open
                })
        });
        if !up {
            let mut state = app.cx.pages.0.borrow_mut();
            let wait = state.waiting.entry(host).or_insert_with(|| Wait {
                rules: Vec::new(),
                reads: 0,
                next: Instant::now() + wait::WAIT_EVERY,
                asked: None,
            });
            wait.rules.push(rule);
        } else if !open {
            open_forward(app, &host, &rule);
        }
    }
}

/// Opens a saved rule, signing in to its host first when it is not connected. The press is the
/// person asking again, so a host whose sign-in failed is tried again (`force`; it trusts
/// nothing).
pub(super) fn turn_on(app: &mut App, host: &str, rule: &str) {
    if !super::panel::settle(app, host) {
        return;
    }
    if current(app)
        .hosts
        .iter()
        .any(|h| h.id == host && h.connected)
    {
        open_forward(app, host, rule);
    } else {
        {
            let mut state = app.cx.pages.0.borrow_mut();
            state.pending.retain(|(h, r)| h != host || r != rule);
            state.pending.push((host.to_owned(), rule.to_owned()));
            // This press is this rule's request now; the others' stand.
            if let Some(wait) = state.waiting.get_mut(host) {
                wait.rules.retain(|r| r != rule);
                if wait.rules.is_empty() {
                    state.waiting.remove(host);
                }
            }
        }
        let failed = current(app).hosts.iter().any(|h| h.id == host && h.failed);
        let params = if failed {
            json!({"host_id": host, "force": true})
        } else {
            json!({"host_id": host})
        };
        let n = super::requests::next();
        let mut asked = super::requests::tag("connect", n);
        asked["host"] = json!(host);
        // A sign-in that is out serves this rule too.
        if let Some(asked) = app.cx.once.begin("host.connect", host, asked) {
            app.conn.connecting.insert(host.to_owned());
            app.cx
                .pages
                .0
                .borrow_mut()
                .attempts
                .insert(host.to_owned(), n);
            launch_asked(app, "host.connect", params, asked);
        }
    }
    app.force_dirty = true;
}

/// `action` on `target` may be asked again: it was answered, or cancelled.
fn release(app: &mut App, action: &str, target: &str) {
    app.cx
        .once
        .end(&json!({"once": format!("{action} {target}")}));
}

/// Asks for `action` on `target` unless that is out already.
pub(super) fn launch_once(app: &mut App, action: &str, target: &str, params: Value) {
    if let Some(asked) = app.cx.once.begin(action, target, Value::Null) {
        launch_asked(app, action, params, asked);
    }
}

pub(super) fn open_forward(app: &mut App, host: &str, rule: &str) {
    // A rule's id is its host's own.
    let target = format!("{host} {rule}");
    let params = json!({"host_id": host, "rule_id": rule});
    launch_once(app, "forward.open", &target, params);
}

/// Closes the forward `id`: the same target as its switch opens.
fn close_forward(app: &mut App, id: &str) {
    let of = current(app).forwards.iter().find_map(|(host, rows)| {
        let row = rows.iter().find(|r| r.forward_id.as_deref() == Some(id))?;
        Some(format!("{host} {}", row.rule_id.as_deref()?))
    });
    let target = of.unwrap_or_else(|| id.to_owned());
    launch_once(app, "forward.close", &target, json!({"forward_id": id}));
}

/// A read that failed is due again: the next look makes it.
pub(super) fn tick(app: &mut App, now: Instant) -> Option<Instant> {
    let wake = wait::tick(app, now);
    let labels = kube_page::tick(app, now);
    [wake, labels, retry(app, now)].into_iter().flatten().min()
}

fn retry(app: &mut App, now: Instant) -> Option<Instant> {
    let due = app.cx.pages.0.borrow().retry;
    if due.is_some_and(|due| due <= now) {
        app.cx.pages.0.borrow_mut().retry = None;
        changed(app);
        return None;
    }
    due
}

fn caller_param(caller: u8, host: Option<&str>) -> Value {
    let mut params = json!({});
    match caller {
        1 => params["caller"] = json!("person"),
        2 => params["caller"] = json!("agent"),
        _ => {}
    }
    if let Some(host) = host {
        params["host_id"] = json!(host);
    }
    params
}

fn labels(grants: &Value) -> Vec<(String, String)> {
    grants
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|g| {
            Some((
                g["token_id"].as_str()?.to_owned(),
                panels::plain(g["label"].as_str().filter(|l| !l.is_empty())?, 48),
            ))
        })
        .collect()
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

use listed::lines;

// ---------------------------------------------------------------- what the view calls

/// Takes `scope` as the one on screen: another one starts at its top.
fn show(app: &App, scope: &Scope) {
    let mut state = app.cx.pages.0.borrow_mut();
    if state.shown.as_ref() != Some(scope) {
        state.shown = Some(scope.clone());
        // The first line with a control below a page's head is where Return acts.
        state.row = usize::from(matches!(scope, Scope::Page(Page::Keys)));
        state.held = None;
        state.column = 0;
        state.scroll = 0.0;
        state.popup = None;
        state.query.clear();
        state.error = None;
        state.ring = false;
    }
}

fn draw_scope(app: &App, scene: &mut UiScene, scope: Scope, area: UiRect) {
    show(app, &scope);
    app.cx.pages.0.borrow_mut().area = area;
    let lines = lines(app, &scope);
    // A tab shows its focus ring only while the panel's keyboard is in it.
    let ring = keep_focus(app, &focusable(&lines))
        && (matches!(scope, Scope::Page(_)) || super::panel::in_tab(app));
    paint::draw(app, scene, &lines, area, ring);
}

pub(super) fn draw(app: &App, scene: &mut UiScene, page: Page, area: UiRect) {
    if page == Page::Kubernetes {
        let context = app
            .cx
            .request
            .as_ref()
            .and_then(|show| show.group.as_deref());
        kube_page::draw(app, scene, page, area, context);
    } else {
        draw_scope(app, scene, Scope::Page(page), area);
    }
}

pub(super) fn key(app: &mut App, page: Page, key: &WinitKey) -> bool {
    if page == Page::Kubernetes {
        return kube_page::key(app, page, key);
    }
    let scope = Scope::Page(page);
    show(app, &scope);
    key_in(app, &scope, key)
}

pub(super) fn click(app: &mut App, page: Page, point: [f32; 2]) -> bool {
    if page == Page::Kubernetes {
        return kube_page::click(app, page, point);
    }
    let scope = Scope::Page(page);
    show(app, &scope);
    click_in(app, &scope, point)
}

pub(super) fn wheel(app: &mut App, page: Page, delta: MouseScrollDelta) -> bool {
    if page == Page::Kubernetes {
        return kube_page::wheel(app, page, delta);
    }
    scroll(app, delta);
    true
}

/// What a screen reader is told of the page: `(id offset kept by the view, words, selected)`.
pub(super) fn accessible(app: &App, page: Page) -> Vec<(u64, String, bool)> {
    if page == Page::Kubernetes {
        return kube_page::accessible(app, page);
    }
    let mut rows = vec![(0, format!("{}, heading", name(&page)), false)];
    let scope = Scope::Page(page);
    show(app, &scope);
    rows.extend(spoken(app, &scope).into_iter().map(|(t, _, on)| (0, t, on)));
    rows
}

/// What each line of [`accessible`] acts on; `None` for one that does nothing.
pub(super) fn a11y_keys(app: &App, page: Page) -> Vec<Option<String>> {
    if page == Page::Kubernetes {
        return kube_page::a11y_keys(app);
    }
    let scope = Scope::Page(page);
    let mut keys = vec![None];
    keys.extend(scope_keys(app, &scope));
    keys
}

fn scope_keys(app: &App, scope: &Scope) -> Vec<Option<String>> {
    let keys = spoken(app, scope).into_iter().map(|(_, cmd, _)| {
        let what = match cmd? {
            Cmd::ForwardMenu { host, row } => {
                format!("menu {host} {:?} {:?}", row.rule_id, row.forward_id)
            }
            Cmd::Edit { host, row, port } => {
                format!("edit {host} {:?} {:?} {port}", row.rule_id, row.forward_id)
            }
            cmd => format!("{cmd:?}"),
        };
        Some(format!("{scope:?} {what}"))
    });
    keys.collect()
}

/// The same, for [`host_tab_accessible`].
pub(super) fn host_tab_keys(app: &App, host_id: &str, tab: &str) -> Vec<Option<String>> {
    entered_tab(app, host_id, tab).map_or_else(Vec::new, |scope| scope_keys(app, &scope))
}

/// A screen reader's press on a node of a page. False when it is not one.
pub(super) fn accessible_click(app: &mut App, page: Page, node: u64) -> bool {
    // Up to the next range of ids that a records page has: no row is past reach.
    let Some(at) = node
        .checked_sub(PAGE_ID)
        .filter(|at| *at < super::view::SHEET_ID - PAGE_ID)
    else {
        return false;
    };
    if page == Page::Kubernetes {
        return kube_page::accessible_click(app, at as usize);
    }
    let scope = Scope::Page(page);
    let found = at
        .checked_sub(1)
        .and_then(|at| spoken(app, &scope).into_iter().nth(at as usize));
    if let Some((_, Some(cmd), _)) = found {
        let area = app.cx.pages.0.borrow().area;
        run(app, cmd, area);
    }
    true
}

/// What the line with these controls is about, when it is one thing that stays itself while rows
/// around it change.
fn about(controls: &[Control]) -> Option<String> {
    let rule = |kind: &str, host: &str, row: &Forward| {
        let id = row.rule_id.as_ref().or(row.forward_id.as_ref())?;
        Some(format!("{kind} {host} {id}"))
    };
    let menu = controls.iter().find_map(|c| match &c.cmd {
        Cmd::ForwardMenu { host, row } => rule("rule", host, row),
        _ => None,
    });
    menu.or_else(|| match &controls.first()?.cmd {
        Cmd::Close(id) => Some(format!("forward {id}")),
        Cmd::Edit { host, row, .. } => rule("note", host, row),
        Cmd::Stop { token, at, .. } => Some(format!("grant {at} {token}")),
        _ => None,
    })
}

/// The controls of each line that has any.
fn focusable(lines: &[Line]) -> Vec<Vec<Control>> {
    lines
        .iter()
        .filter(|l| !l.controls.is_empty())
        .map(|l| l.controls.clone())
        .collect()
}

/// Moves the keyboard's row to the line it was on. False when that line is gone: nothing is
/// acted on or ringed until the person moves.
fn keep_focus(app: &App, rows: &[Vec<Control>]) -> bool {
    let mut state = app.cx.pages.0.borrow_mut();
    match state.held.clone() {
        Some(held) => {
            let at = rows.iter().position(|r| about(r).as_ref() == Some(&held));
            if let Some(at) = at {
                state.row = at;
            }
            at.is_some()
        }
        None => {
            state.held = rows.get(state.row).and_then(|r| about(r));
            true
        }
    }
}

/// The person moved the keyboard: it now stays with the line it is on.
fn hold(app: &App, rows: &[Vec<Control>]) {
    app.cx.pages.0.borrow_mut().held = None;
    keep_focus(app, rows);
}

/// Each line and each of its controls, with what a press on it does.
fn spoken(app: &App, scope: &Scope) -> Vec<(String, Option<Cmd>, bool)> {
    let lines = lines(app, scope);
    let kept = keep_focus(app, &focusable(&lines));
    let state = app.cx.pages.0.borrow();
    let mut out = Vec::new();
    if let Some(popup) = &state.popup {
        out.push((format!("{}, menu", popup.title), None, false));
        for (i, (label, cmd)) in popup.items.iter().enumerate() {
            out.push((label.clone(), Some(cmd.clone()), i == popup.at));
        }
    }
    let mut focus = 0;
    for line in &lines {
        let here = kept && !line.controls.is_empty() && focus == state.row;
        let words = line.words();
        if !words.is_empty() {
            out.push((words, None, here && state.column == 0));
        }
        for (i, control) in line.controls.iter().enumerate() {
            let on = here && i == state.column;
            out.push((control.spoken.clone(), Some(control.cmd.clone()), on));
        }
        focus += usize::from(!line.controls.is_empty());
    }
    out
}

/// A tab of the host panel that lists what a page does, for one host.
pub(super) fn host_tab(app: &App, scene: &mut UiScene, host_id: &str, tab: &str, area: UiRect) {
    let Some(scope) = tab_scope(host_id, tab) else {
        return;
    };
    let start = scene.len();
    draw_scope(app, scene, scope, area);
    scene.clip_from(start, area);
}

fn tab_scope(host_id: &str, tab: &str) -> Option<Scope> {
    let tab = match tab.to_ascii_lowercase().as_str() {
        "forwards" => Tab::Forwards,
        "activity" => Tab::Activity,
        "agents" => Tab::Agents,
        _ => return None,
    };
    Some(Scope::Tab(host_id.to_owned(), tab))
}

/// Makes the tab the one input goes to.
fn entered_tab(app: &App, host_id: &str, tab: &str) -> Option<Scope> {
    let scope = tab_scope(host_id, tab)?;
    show(app, &scope);
    Some(scope)
}

/// The controls of each line that has any.
fn controls(app: &App, scope: &Scope) -> Vec<Vec<Control>> {
    focusable(&lines(app, scope))
}

/// How many controls the tab has, for the panel's Tab order.
pub(super) fn host_tab_controls(app: &App, host_id: &str, tab: &str) -> usize {
    tab_scope(host_id, tab).map_or(0, |scope| controls(app, &scope).iter().map(Vec::len).sum())
}

/// Tab came into the tab's controls: to the first, or (going back) the last.
pub(super) fn host_tab_enter(app: &mut App, host_id: &str, tab: &str, back: bool) {
    let Some(scope) = entered_tab(app, host_id, tab) else {
        return;
    };
    let rows = controls(app, &scope);
    let row = if back {
        rows.len().saturating_sub(1)
    } else {
        0
    };
    let column = if back {
        rows.get(row).map_or(0, |r| r.len().saturating_sub(1))
    } else {
        0
    };
    {
        let mut state = app.cx.pages.0.borrow_mut();
        (state.row, state.column) = (row, column);
        state.ring = true;
    }
    hold(app, &rows);
    reveal(app, &scope);
    redraw(app);
}

/// Tab among a tab's controls, one at a time. False past either end.
fn walk(app: &mut App, scope: &Scope, back: bool) -> bool {
    let rows = controls(app, scope);
    keep_focus(app, &rows);
    let all: Vec<(usize, usize)> = rows
        .iter()
        .enumerate()
        .flat_map(|(row, r)| (0..r.len()).map(move |column| (row, column)))
        .collect();
    let here = {
        let state = app.cx.pages.0.borrow();
        (state.row, state.column)
    };
    let at = all.iter().position(|c| *c == here).unwrap_or(0);
    let next = if back {
        at.checked_sub(1)
    } else {
        Some(at + 1)
    };
    let Some(&to) = next.and_then(|n| all.get(n)) else {
        return false;
    };
    {
        let mut state = app.cx.pages.0.borrow_mut();
        (state.row, state.column) = to;
        state.ring = true;
    }
    hold(app, &rows);
    reveal(app, scope);
    redraw(app);
    true
}

/// A key while the tab's controls have the keyboard. False leaves it to the panel.
pub(super) fn host_tab_key(app: &mut App, host_id: &str, tab: &str, key: &WinitKey) -> bool {
    let Some(scope) = entered_tab(app, host_id, tab) else {
        return false;
    };
    let menu = app.cx.pages.0.borrow().popup.is_some();
    if !menu && *key == WinitKey::Named(NamedKey::Tab) {
        let back = app.modifiers.shift_key();
        return walk(app, &scope, back);
    }
    key_in(app, &scope, key)
}

/// A press inside the area the tab draws in. False when it hit nothing of the tab.
pub(super) fn host_tab_click(app: &mut App, host_id: &str, tab: &str, point: [f32; 2]) -> bool {
    entered_tab(app, host_id, tab).is_some_and(|scope| click_in(app, &scope, point))
}

pub(super) fn host_tab_wheel(app: &mut App, delta: MouseScrollDelta) {
    scroll(app, delta);
}

/// What a screen reader is told of the tab: `(words, selected)`.
pub(super) fn host_tab_accessible(app: &App, host_id: &str, tab: &str) -> Vec<(String, bool)> {
    entered_tab(app, host_id, tab).map_or_else(Vec::new, |scope| {
        let all = spoken(app, &scope);
        all.into_iter().map(|(words, _, on)| (words, on)).collect()
    })
}

/// A screen reader's press on the `at`th of [`host_tab_accessible`].
pub(super) fn host_tab_accessible_click(app: &mut App, host_id: &str, tab: &str, at: usize) {
    let found =
        entered_tab(app, host_id, tab).and_then(|scope| spoken(app, &scope).into_iter().nth(at));
    if let Some((_, Some(cmd), _)) = found {
        let area = app.cx.pages.0.borrow().area;
        run(app, cmd, area);
    }
}

/// The host of the tab input last went to, when it was a tab.
fn tab_host(app: &App) -> Option<String> {
    let shown = app.cx.pages.0.borrow().shown.clone();
    shown.and_then(|s| s.host().map(str::to_owned))
}

// ---------------------------------------------------------------- input

fn redraw(app: &mut App) {
    app.force_dirty = true;
    if let Some(window) = &app.window {
        window.request_redraw();
    }
}

/// After the wheel the keyboard is on a line that shows, so Return acts on nothing out of sight.
fn keep_row_in_view(app: &mut App) {
    let Some(scope) = app.cx.pages.0.borrow().shown.clone() else {
        return;
    };
    let rows = controls(app, &scope);
    let lines = lines(app, &scope);
    let (area, row, column, scroll) = {
        let state = app.cx.pages.0.borrow();
        (state.area, state.row, state.column, state.scroll)
    };
    let placed = paint::place(&lines, area, 0.0);
    let end = placed.last().map_or(area[1], |p| p.rect[1] + p.rect[3]);
    // As the draw bounds it.
    let scroll = scroll.min((end - area[1] - area[3] + 8.0).max(0.0));
    let shows: Vec<bool> = placed
        .iter()
        .zip(&lines)
        .filter(|(_, l)| !l.controls.is_empty())
        .map(|(at, _)| {
            let top = at.rect[1] - area[1] - scroll;
            top >= -0.5 && top + at.rect[3] <= area[3] + 0.5
        })
        .collect();
    if shows.get(row).copied().unwrap_or(false) {
        return;
    }
    let near = shows
        .iter()
        .enumerate()
        .filter(|(_, shown)| **shown)
        .map(|(i, _)| i)
        .min_by_key(|i| i.abs_diff(row));
    let Some(near) = near else {
        return;
    };
    {
        let mut state = app.cx.pages.0.borrow_mut();
        state.row = near;
        state.column = column.min(rows.get(near).map_or(0, |r| r.len().saturating_sub(1)));
    }
    hold(app, &rows);
}

fn scroll(app: &mut App, delta: MouseScrollDelta) {
    let travel = match delta {
        MouseScrollDelta::LineDelta(_, y) => -y * 40.0,
        MouseScrollDelta::PixelDelta(p) => -(p.y as f32) / app.scale,
    };
    if travel.is_finite() {
        let mut state = app.cx.pages.0.borrow_mut();
        state.scroll = (state.scroll + travel).max(0.0);
    }
    keep_row_in_view(app);
    redraw(app);
}

/// The activity page searches as it is typed into; nothing is asked.
fn searching(scope: &Scope) -> bool {
    matches!(scope, Scope::Page(Page::Activity))
}

/// Typed, committed or pasted text. True when a page took it.
pub(super) fn text(app: &mut App, page: Page, line: &str) -> bool {
    let scope = Scope::Page(page);
    if !searching(&scope) {
        return false;
    }
    show(app, &scope);
    let held = app.cx.pages.0.borrow().query.chars().count();
    if held + line.chars().count() > super::TEXT_MAX {
        app.failed("Not added", super::NOT_ADDED);
        return true;
    }
    {
        let mut state = app.cx.pages.0.borrow_mut();
        state.query.push_str(line);
        (state.row, state.held) = (0, None);
        state.column = 0;
        state.scroll = 0.0;
    }
    redraw(app);
    true
}

fn key_in(app: &mut App, scope: &Scope, key: &WinitKey) -> bool {
    if app.cx.pages.0.borrow().popup.is_some() {
        popup_key(app, key);
        return true;
    }
    let chorded = app.modifiers.control_key() || app.modifiers.super_key();
    if searching(scope) && !chorded {
        match key {
            WinitKey::Character(c) => return text(app, Page::Activity, c),
            WinitKey::Named(NamedKey::Space) => return text(app, Page::Activity, " "),
            _ => {}
        }
    }
    let rows = controls(app, scope);
    let kept = keep_focus(app, &rows);
    let last = |row: usize| rows.get(row).map_or(0, |r| r.len().saturating_sub(1));
    let (row, column) = {
        let state = app.cx.pages.0.borrow();
        let row = state.row.min(rows.len().saturating_sub(1));
        (row, state.column.min(last(row)))
    };
    let mut to = (row, column);
    match key {
        WinitKey::Named(NamedKey::ArrowDown) => {
            to = ((row + 1).min(rows.len().saturating_sub(1)), 0);
        }
        WinitKey::Named(NamedKey::ArrowUp) => to = (row.saturating_sub(1), 0),
        WinitKey::Named(NamedKey::ArrowRight) => to.1 = (column + 1).min(last(row)),
        WinitKey::Named(NamedKey::ArrowLeft) => to.1 = column.saturating_sub(1),
        WinitKey::Named(NamedKey::Enter | NamedKey::Space) => {
            // What had the keyboard is gone: its neighbour is not acted on in its place.
            let cmd = rows.get(row).filter(|_| kept).and_then(|r| r.get(column));
            if let Some(cmd) = cmd.map(|c| c.cmd.clone()) {
                let area = app.cx.pages.0.borrow().area;
                run(app, cmd, area);
            }
        }
        WinitKey::Named(NamedKey::Backspace) if searching(scope) => {
            {
                let mut state = app.cx.pages.0.borrow_mut();
                state.query.pop();
                (state.row, state.held) = (0, None);
                state.column = 0;
            }
            redraw(app);
            return true;
        }
        WinitKey::Named(NamedKey::Escape) => {
            if app.cx.pages.0.borrow().query.is_empty() {
                return false;
            }
            app.cx.pages.0.borrow_mut().query.clear();
            redraw(app);
            return true;
        }
        _ => return false,
    }
    {
        let mut state = app.cx.pages.0.borrow_mut();
        (state.row, state.column) = to;
        state.ring = true;
    }
    if !matches!(key, WinitKey::Named(NamedKey::Enter | NamedKey::Space)) {
        hold(app, &rows);
    }
    if to.0 != row {
        reveal(app, scope);
    }
    redraw(app);
    true
}

/// Scrolls so the line with the keyboard is in view.
fn reveal(app: &mut App, scope: &Scope) {
    let lines = lines(app, scope);
    let (area, row, scroll) = {
        let state = app.cx.pages.0.borrow();
        (state.area, state.row, state.scroll)
    };
    let placed = paint::place(&lines, area, 0.0);
    let found = placed
        .iter()
        .zip(&lines)
        .filter(|(_, l)| !l.controls.is_empty())
        .nth(row);
    if let Some((at, _)) = found {
        let top = at.rect[1] - area[1];
        let bottom = top + at.rect[3];
        let next = if row == 0 {
            0.0
        } else if top < scroll {
            top
        } else if bottom > scroll + area[3] {
            bottom - area[3]
        } else {
            scroll
        };
        app.cx.pages.0.borrow_mut().scroll = next.max(0.0);
    }
}

fn click_in(app: &mut App, scope: &Scope, point: [f32; 2]) -> bool {
    let (popup, area) = {
        let state = app.cx.pages.0.borrow();
        (state.popup.clone(), state.area)
    };
    if let Some(popup) = popup {
        let cmd = paint::popup_hit(&popup, area, point);
        app.cx.pages.0.borrow_mut().popup = None;
        if let Some(cmd) = cmd {
            run(app, cmd, popup.from);
        }
        redraw(app);
        return true;
    }
    if !contains(area, point) {
        return false;
    }
    let lines = lines(app, scope);
    let scroll = app.cx.pages.0.borrow().scroll;
    let placed = paint::place(&lines, area, scroll);
    let mut focus = 0;
    for (at, line) in placed.iter().zip(&lines) {
        for (i, (rect, control)) in at.controls.iter().zip(&line.controls).enumerate() {
            if contains(*rect, point) {
                {
                    let mut state = app.cx.pages.0.borrow_mut();
                    state.row = focus;
                    state.column = i;
                    state.ring = false;
                }
                hold(app, &focusable(&lines));
                run(app, control.cmd.clone(), *rect);
                redraw(app);
                return true;
            }
        }
        focus += usize::from(!line.controls.is_empty());
    }
    false
}

fn host_items(app: &App, make: impl Fn(String) -> Cmd) -> Vec<(String, Cmd)> {
    current(app)
        .hosts
        .iter()
        .map(|h| (h.label.clone(), make(h.id.clone())))
        .collect()
}

fn label_of(app: &App, host: &str) -> String {
    current(app)
        .hosts
        .iter()
        .find(|h| h.id == host)
        .map(|h| h.label.clone())
        .unwrap_or_default()
}

/// Puts a forward form up over the view.
fn ask_form(app: &mut App, form: crate::app::form::Form) {
    app.cx_keep_under();
    app.form = Some(form);
    app.set_overlay(Overlay::Palette);
}

/// A call that opens a pane: the view closes when it did, and keeps Core's words when not.
fn open_pane(app: &mut App, (name, params): (&'static str, Value)) {
    match call(app, name, params) {
        Ok(_) => {
            app.cx_close();
            app.refresh_layout();
        }
        Err(e) => {
            app.cx.pages.0.borrow_mut().error = Some(panels::plain(&e.message, 200));
        }
    }
}

const CLOSE_PANES: &str = "connections.revoke_close_panes";

/// Says which panes the revoked grant's end left open, when the reply names any.
fn said_kept(app: &mut App, reply: &Value) {
    let kept = reply["panes_kept"].as_array().map_or(0, Vec::len);
    if kept == 0 {
        return;
    }
    let words = if kept == 1 {
        "Access stopped. 1 pane it opened on a host is still open.".to_owned()
    } else {
        format!("Access stopped. {kept} panes it opened on hosts are still open.")
    };
    app.announce(words.clone());
    app.confirm(&words);
}

/// Asks before a grant is revoked: the person's press on the card is what revokes.
fn ask_stop(app: &mut App, token: &str, label: &str) {
    // CONN-012: panes on hosts stay unless this setting closes them; its forwards close either way.
    let close = call(app, "settings.get", json!({"key": CLOSE_PANES}))
        .is_ok_and(|reply| reply["value"] == true);
    let panes = if close {
        "Panes it opened on hosts close too."
    } else {
        "Panes it opened on hosts stay open."
    };
    // The lead is one line of the card; what follows it goes below, a line each.
    let lead = "Its token stops working at once and its forwards close.".to_owned();
    let note = format!("{panes}\nA command already running on a host is not stopped.");
    let detail = format!("{lead} {}", note.replace('\n', " "));
    app.cx_keep_under();
    app.confirm = Some(Confirm {
        title: format!("Stop access for {label}?"),
        subject: String::new(),
        detail,
        agents: None,
        action: "token.revoke".to_owned(),
        params: json!({"token_id": token}),
        label: STOP.to_owned(),
        focus: 0,
        remember: None,
        dont_ask: false,
        confirm_value: None,
        rich: Some(Rich {
            lead,
            rows: Vec::new(),
            note: Some(note),
            typed: None,
        }),
    });
    app.set_overlay(Overlay::Confirm);
}

/// Copies the record, oldest first, one page of `activity.remote_export` at a time.
fn export(app: &mut App, host: Option<&str>) {
    let caller = app.cx.pages.0.borrow().caller;
    let mut text = String::new();
    let mut count = 0;
    let mut after: Option<u64> = None;
    for _ in 0..EXPORT_PAGES {
        let mut params = caller_param(caller, host);
        if let Some(after) = after {
            params["after"] = json!(after);
        }
        let reply = match call(app, "activity.remote_export", params) {
            Ok(reply) => reply,
            Err(e) => {
                app.failed("Couldn\u{2019}t copy the record", e.message);
                return;
            }
        };
        text.push_str(reply["jsonl"].as_str().unwrap_or(""));
        count += reply["count"].as_u64().unwrap_or(0);
        after = reply["next"].as_u64();
        if after.is_none() {
            break;
        }
    }
    let said = if after.is_some() {
        format!("Copied the oldest {count} records")
    } else {
        format!("Copied {count} records")
    };
    #[cfg(test)]
    {
        app.cx.pages.0.borrow_mut().copied = Some(text);
        app.confirm(said);
    }
    #[cfg(not(test))]
    if app.copy_text(&mut crate::clipboard::RealClipboard, "The record", &text) {
        app.confirm(said);
    }
}

fn run(app: &mut App, cmd: Cmd, from: UiRect) {
    app.cx.pages.0.borrow_mut().error = None;
    match cmd {
        Cmd::Open { host, rule } => turn_on(app, &host, &rule),
        Cmd::Close(id) => close_forward(app, &id),
        Cmd::ForwardMenu { host, row } => {
            let edit = Cmd::Edit {
                host: host.clone(),
                row: row.clone(),
                port: false,
            };
            let mut items = vec![("Edit".to_owned(), edit)];
            if row.state == forwards::State::Open
                && row.kind == "local"
                && let Some(port) = row.listen_port
            {
                items.push(("Open in Browser".to_owned(), Cmd::Browser(port)));
            }
            if let Some(rule) = &row.rule_id {
                let remove = Cmd::RemoveRule {
                    host,
                    rule: rule.clone(),
                };
                items.push(("Remove Rule".to_owned(), remove));
            }
            open_popup(app, &row.title, items, from);
        }
        Cmd::NewForward(Some(host)) => {
            let label = label_of(app, &host);
            ask_form(app, forward_form::new_form(&host, &label));
        }
        Cmd::NewForward(None) => {
            let items = host_items(app, |id| Cmd::NewForward(Some(id)));
            open_popup(app, "New Forward on", items, from);
        }
        Cmd::Edit { host, row, port } => {
            let label = label_of(app, &host);
            if let Some(mut form) = forward_form::edit(&host, &label, &row) {
                if port && let Some(at) = form.fields.iter().position(|f| f.key == "listen_port") {
                    form.focus = at;
                    form.selected = true;
                }
                ask_form(app, form);
            } else if !forward_form::editable(&row) {
                app.failed(
                    "Couldn\u{2019}t edit the forward",
                    crate::app::panels::UNSHOWN,
                );
            }
        }
        Cmd::RemoveRule { host, rule } => launch_once(
            app,
            "forward.rule_remove",
            &format!("{host} {rule}"),
            json!({"host_id": host, "rule_id": rule}),
        ),
        Cmd::Browser(port) => {
            if let Err(e) = crate::app::links::open_web(&format!("http://127.0.0.1:{port}/")) {
                app.failed("Couldn\u{2019}t open the browser", e);
            }
        }
        Cmd::CreateKey => {
            let call = keys::generate_call(&app.focused);
            open_pane(app, call);
        }
        Cmd::Load(file) => {
            let call = keys::add_to_agent_call(&file, &app.focused, cfg!(target_os = "macos"));
            open_pane(app, call);
        }
        Cmd::KeyMenu(file) => {
            let items = vec![
                (LOAD.to_owned(), Cmd::Load(file.clone())),
                (INSTALL.to_owned(), Cmd::PickInstall(file)),
            ];
            open_popup(app, "Key actions", items, from);
        }
        Cmd::PickInstall(key) => {
            let items = host_items(app, |host| Cmd::Install {
                host,
                key: key.clone(),
            });
            open_popup(app, "Install on", items, from);
        }
        Cmd::Install { host, key } => app.cx_card(super::cards::Card::InstallKey {
            host_id: host,
            key: Some(key),
        }),
        Cmd::Stop { token, label, .. } => ask_stop(app, &token, &label),
        Cmd::Search => {}
        Cmd::Caller(caller) => {
            let mut state = app.cx.pages.0.borrow_mut();
            state.caller = caller;
            state.activity = None;
            state.scroll = 0.0;
        }
        Cmd::Export => {
            let host = tab_host(app);
            export(app, host.as_deref());
        }
    }
}
