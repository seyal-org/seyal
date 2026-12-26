//! The Pods view of the Connections popover (CONN-009): the pods of one namespace on a Kubernetes
//! context, and the three things a person can open on one of them.
//!
//! The list is `kube.pods`, the one call here that reaches a cluster (Core runs the person's
//! kubectl once). It is asked only when the view opens, when the person chooses Refresh and when
//! the person changes the namespace: no timer, no background refresh, nothing on a redraw. The
//! read goes off the UI thread as a quiet read ([`App::ask_quietly`]), one at a time; a failure
//! shows one line with Core's words and no rows. The actions are typed Core actions the person
//! chooses: `kube.exec_pane` (Shell), `kube.logs_pane` (Logs, following) and `kube.port_forward`
//! (Forward, ports typed in a form). Each names the context and namespace shown, never what is
//! "current". A port forward lives as long as its pane and listens on this machine only.

use serde_json::{Map, Value, json};

use super::App;
use super::appearance::{ChromeColors, Status};
use super::chrome::Icon;
use super::form::{Control, Field, Form, Kind as FormKind};
use super::gpu::{UiRect, UiScene};
use super::kit::{self, Leading, RowSpec, RowState};
use super::panels::plain;
use super::process_tile::TileKind;
use super::tokens;

const WIDTH: f32 = 560.0;
const PAD: f32 = kit::SURFACE_PADDING;
const ROW: f32 = kit::ROW_TWO_LINE;
const MENU: f32 = kit::ROW_MENU;
const EMPTY: f32 = 110.0;
const NOTE: f32 = 26.0;
/// The most pods shown (Core keeps at most 300).
const MAX_ROWS: usize = 300;
/// The form actions this view owns: never sent to Core, handled by [`App::pods_form_run`].
const NAMESPACE_FORM: &str = "pods.namespace";
const FORWARD_FORM: &str = "kube.port_forward";

/// What a pod row offers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Act {
    Shell,
    Logs,
    Forward,
}

/// The actions every pod row offers, the first being what Enter runs.
pub(super) const ACTS: [Act; 3] = [Act::Shell, Act::Logs, Act::Forward];

impl Act {
    pub(super) fn label(self) -> &'static str {
        match self {
            Act::Shell => "Shell",
            Act::Logs => "Logs",
            Act::Forward => "Forward\u{2026}",
        }
    }
}

/// One pod as `kube.pods` reports it: names and counts only.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct Row {
    pub name: String,
    pub status: String,
    pub detail: String,
}

/// The pods view of one context, kept while it is shown.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct View {
    pub context: String,
    pub namespace: String,
    pub rows: Vec<Row>,
    pub omitted: u64,
    /// Why the pods cannot be listed, in Core's words.
    pub problem: Option<String>,
    /// An answer is awaited (or about to be).
    pub loading: bool,
    /// The namespace the read on its way was asked for.
    pub asked: Option<String>,
    /// Rows, then Namespace, Refresh and All Contexts.
    pub selected: usize,
    pub action: usize,
    pub first: usize,
}

/// What a press or Enter runs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Target {
    Run { index: usize, act: Act, tab: bool },
    Namespace,
    Refresh,
    Back,
}

// ---------------------------------------------------------------- reading the answer

/// A Kubernetes namespace: a DNS label (RFC 1123), as Core checks it. Lowercase letters, digits
/// and `-`, at most 63, not starting or ending with `-`.
pub(super) fn namespace_ok(ns: &str) -> bool {
    let b = ns.as_bytes();
    !b.is_empty()
        && b.len() <= 63
        && b.iter()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'-')
        && b[0] != b'-'
        && b[b.len() - 1] != b'-'
}

/// Days since 1970-01-01 of a civil date (proleptic Gregorian).
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// Seconds since the epoch of an RFC 3339 UTC timestamp (`2026-12-20T10:30:00Z`, as kubectl
/// prints `creationTimestamp`). `None` for anything else.
pub(super) fn unix_of(stamp: &str) -> Option<i64> {
    let b = stamp.as_bytes();
    if b.len() < 20 || !stamp.ends_with('Z') || !stamp.is_ascii() {
        return None;
    }
    let num = |from: usize, to: usize| stamp.get(from..to)?.parse::<i64>().ok();
    if b[4] != b'-' || b[7] != b'-' || b[10] != b'T' || b[13] != b':' || b[16] != b':' {
        return None;
    }
    let (m, d, h, min, s) = (
        num(5, 7)?,
        num(8, 10)?,
        num(11, 13)?,
        num(14, 16)?,
        num(17, 19)?,
    );
    if !(1..=12).contains(&m) || !(1..=31).contains(&d) || h > 23 || min > 59 || s > 60 {
        return None;
    }
    Some(days_from_civil(num(0, 4)?, m, d) * 86_400 + h * 3600 + min * 60 + s)
}

/// How old a pod created at `created` is at `now` (Unix seconds), in kubectl's short form: the
/// largest whole unit of `s`, `m`, `h` and `d`. A time in the future is `0s`.
pub(super) fn age(created: &str, now: i64) -> Option<String> {
    let secs = (now - unix_of(created)?).max(0);
    Some(match secs {
        0..=59 => format!("{secs}s"),
        60..=3599 => format!("{}m", secs / 60),
        3600..=86_399 => format!("{}h", secs / 3600),
        _ => format!("{}d", secs / 86_400),
    })
}

/// How a pod's status is told in the status colours: Running, Succeeded and Completed are calm,
/// a pod still on its way (Pending, ContainerCreating, PodInitializing, `Init:` steps,
/// Terminating) needs a look, everything else is an error. The word is always shown too.
pub(super) fn status_of(word: &str) -> Status {
    match word {
        "Running" | "Succeeded" | "Completed" => Status::Succeeded,
        "Pending" | "ContainerCreating" | "PodInitializing" | "Terminating" => {
            Status::AwaitingInput
        }
        w if w.starts_with("Init:") && !w.contains("Error") && !w.contains("BackOff") => {
            Status::AwaitingInput
        }
        _ => Status::Failed,
    }
}

/// The rows of a `kube.pods` answer and how many pods Core left out. `now` is Unix seconds.
pub(super) fn parse_rows(value: &Value, now: i64) -> (Vec<Row>, u64) {
    let rows = value["pods"]
        .as_array()
        .into_iter()
        .flatten()
        .take(MAX_ROWS)
        .filter_map(|pod| {
            let name = plain(pod["name"].as_str()?, 253);
            if name.is_empty() {
                return None;
            }
            let status = plain(pod["status"].as_str().unwrap_or("Unknown"), 48);
            let restarts = pod["restarts"].as_u64().unwrap_or(0);
            let mut parts = vec![status.clone()];
            if let Some(ready) = pod["ready"].as_str() {
                parts.push(format!("{} ready", plain(ready, 16)));
            }
            parts.push(match restarts {
                1 => "1 restart".to_owned(),
                n => format!("{n} restarts"),
            });
            if let Some(age) = pod["created"].as_str().and_then(|c| age(c, now)) {
                parts.push(age);
            }
            if let Some(node) = pod["node"].as_str().map(|n| plain(n, 253))
                && !node.is_empty()
            {
                parts.push(node);
            }
            Some(Row {
                name,
                status,
                detail: parts.join(" \u{b7} "),
            })
        })
        .collect();
    (rows, value["omitted"].as_u64().unwrap_or(0))
}

fn now_unix() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

impl View {
    /// Takes a `kube.pods` answer for the namespace now shown: the rows, or one line saying why
    /// there are none.
    fn listed(&mut self, value: &Value, now: i64) {
        self.loading = false;
        self.rows.clear();
        self.omitted = 0;
        self.problem = None;
        if let Some(error) = value.get("error") {
            let said = plain(error["message"].as_str().unwrap_or(""), 240);
            self.problem = Some(if said.is_empty() {
                "The pods could not be listed".to_owned()
            } else {
                said
            });
        } else {
            (self.rows, self.omitted) = parse_rows(value, now);
        }
        self.selected = self.selected.min(self.rows.len() + 2);
        self.first = self.first.min(self.rows.len().saturating_sub(1));
    }

    /// The one line under the list, when there is something to say.
    fn note(&self) -> Option<String> {
        if let Some(problem) = &self.problem {
            return Some(problem.clone());
        }
        match self.omitted {
            0 => None,
            n => Some(format!(
                "{n} more pods; narrow with a selector from the CLI"
            )),
        }
    }

    /// How many rows can be selected: the pods, then Namespace, Refresh and All Contexts.
    fn count(&self) -> usize {
        self.rows.len() + 3
    }
}

// ---------------------------------------------------------------- the page's words

/// One pod as the Kubernetes page shows it: the status, and the rest of its line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct PageRow {
    pub name: String,
    pub status: String,
    pub rest: String,
}

/// An age in the page's words: `5 days`, `3 hours`, `12 min`.
fn age_words(short: &str) -> String {
    let (n, unit) = short.split_at(short.len().saturating_sub(1));
    let one = n == "1";
    match unit {
        "d" => format!("{n} day{}", if one { "" } else { "s" }),
        "h" => format!("{n} hour{}", if one { "" } else { "s" }),
        "m" => format!("{n} min"),
        _ => format!("{n} sec"),
    }
}

/// The rows of a `kube.pods` answer for the page, and how many Core left out.
pub(super) fn page_rows(value: &Value, now: i64) -> (Vec<PageRow>, u64) {
    let rows = value["pods"]
        .as_array()
        .into_iter()
        .flatten()
        .take(MAX_ROWS)
        .filter_map(|pod| {
            let name = plain(pod["name"].as_str()?, 253);
            if name.is_empty() {
                return None;
            }
            let status = plain(pod["status"].as_str().unwrap_or("Unknown"), 48);
            let restarts = pod["restarts"].as_u64().unwrap_or(0);
            let failed = status_of(&status) == Status::Failed;
            let done = matches!(status.as_str(), "Completed" | "Succeeded");
            let mut parts = Vec::new();
            // A pod that keeps failing says how often; a finished one is not "ready".
            if !done
                && !(failed && restarts > 0)
                && let Some(ready) = pod["ready"].as_str()
            {
                parts.push(format!("{} ready", plain(ready, 16).replace('/', " of ")));
            }
            match restarts {
                0 => {}
                1 => parts.push("1 restart".to_owned()),
                n => parts.push(format!("{n} restarts")),
            }
            if let Some(age) = pod["created"].as_str().and_then(|c| age(c, now)) {
                parts.push(age_words(&age));
            }
            Some(PageRow {
                name,
                status,
                rest: parts.join(" \u{b7} "),
            })
        })
        .collect();
    (rows, value["omitted"].as_u64().unwrap_or(0))
}

// ---------------------------------------------------------------- layout and drawing

/// Where each action's word sits in a row.
type Slots = Vec<(UiRect, Act)>;

pub(super) struct Layout {
    pub panel: UiRect,
    pub header: UiRect,
    /// (row rect, row index, action slots)
    pub rows: Vec<(UiRect, usize, Slots)>,
    pub empty: Option<UiRect>,
    pub note: Option<UiRect>,
    pub rule: f32,
    /// Namespace, Refresh, All Contexts.
    pub footer: [UiRect; 3],
    pub first: usize,
}

fn words() -> String {
    ACTS.iter()
        .map(|a| a.label())
        .collect::<Vec<_>>()
        .join("   ")
}

/// Where each action's word sits at the right end of `row`.
fn slots(row: UiRect) -> Slots {
    let span = (kit::text_width(&words(), 12.0) + 10.0).min(row[2] * 0.4);
    let weights: Vec<f32> = ACTS
        .iter()
        .map(|a| kit::text_width(a.label(), 12.0) + 9.0)
        .collect();
    let total: f32 = weights.iter().sum();
    let mut x = row[0] + row[2] - 12.0 - span;
    ACTS.iter()
        .zip(weights)
        .map(|(a, weight)| {
            let w = span * weight / total.max(1.0);
            let slot = [x, row[1], w, row[3]];
            x += w;
            (slot, *a)
        })
        .collect()
}

/// The room the popover has: from under the title bar down to the host chip it hangs from.
pub(super) fn popover_area(app: &App, width: f32, height: f32) -> UiRect {
    let anchor = app.host_anchor();
    let x = anchor[0].min((width - WIDTH - 8.0).max(8.0)).max(8.0);
    let bottom = (anchor[1] - 6.0).min(height - 8.0);
    let top_limit = super::scene::TITLE_HEIGHT + 8.0;
    [x, top_limit, WIDTH, bottom - top_limit]
}

pub(super) fn layout(app: &App, view: &View, width: f32, height: f32) -> Layout {
    layout_in(app, view, popover_area(app, width, height))
}

/// The same, hung from the bottom of `area`.
pub(super) fn layout_in(_app: &App, view: &View, area: UiRect) -> Layout {
    let [x, top_limit, wide, tall] = area;
    let bottom = top_limit + tall;
    let note = view.note();
    let fixed = PAD * 2.0
        + kit::CAPTION_HEIGHT
        + kit::RULE_HEIGHT
        + 3.0 * MENU
        + if note.is_some() { NOTE } else { 0.0 };
    let room = (bottom - top_limit - fixed).max(ROW);
    let capacity = ((room / ROW).floor() as usize).max(1);
    let total = view.rows.len();
    let selected = view.selected.min(total.saturating_sub(1));
    let first = kit::keep_in_view(view.first, selected, total, capacity);
    let shown = total.saturating_sub(first).min(capacity);
    // An answer that failed says so in its one line; an empty answer or a wait is a block.
    let blank = total == 0 && view.problem.is_none();
    let body = if blank { EMPTY } else { shown as f32 * ROW };
    let panel_h = fixed + body;
    let y = (bottom - panel_h).max(top_limit);
    let inner = wide - 2.0 * PAD;
    let mut top = y + PAD;
    let header = [x + PAD, top, inner, kit::CAPTION_HEIGHT];
    top += kit::CAPTION_HEIGHT;
    let mut empty = None;
    if blank {
        empty = Some([x + PAD, top, inner, EMPTY]);
        top += EMPTY;
    }
    let mut rows = Vec::new();
    for index in first..first + shown {
        let rect = [x + PAD, top, inner, ROW];
        rows.push((rect, index, slots(rect)));
        top += ROW;
    }
    let mut note_rect = None;
    if note.is_some() {
        note_rect = Some([x + PAD + 12.0, top, inner - 24.0, NOTE]);
        top += NOTE;
    }
    let rule = top;
    top += kit::RULE_HEIGHT;
    let mut footer = [[0.0; 4]; 3];
    for rect in &mut footer {
        *rect = [x + PAD, top, inner, MENU];
        top += MENU;
    }
    top += PAD;
    Layout {
        panel: [x, y, wide, top - y],
        header,
        rows,
        empty,
        note: note_rect,
        rule,
        footer,
        first,
    }
}

impl Layout {
    /// The selectable index under `point`: a row, then `rows.len()` + 0, 1, 2 for the footer.
    pub(super) fn index_at(&self, view: &View, point: [f32; 2]) -> Option<usize> {
        if let Some(i) = self
            .footer
            .iter()
            .position(|r| super::scene::contains(*r, point))
        {
            return Some(view.rows.len() + i);
        }
        self.rows
            .iter()
            .find(|(rect, _, _)| super::scene::contains(*rect, point))
            .map(|(_, index, _)| *index)
    }

    pub(super) fn hit(&self, point: [f32; 2], tab: bool) -> Option<Target> {
        for (rect, target) in
            self.footer
                .iter()
                .zip([Target::Namespace, Target::Refresh, Target::Back])
        {
            if super::scene::contains(*rect, point) {
                return Some(target);
            }
        }
        for (rect, index, acts) in &self.rows {
            if super::scene::contains(*rect, point) {
                let act = acts
                    .iter()
                    .find(|(r, _)| super::scene::contains(*r, point))
                    .or_else(|| acts.first())
                    .map(|(_, a)| *a)?;
                return Some(Target::Run {
                    index: *index,
                    act,
                    tab,
                });
            }
        }
        None
    }
}

fn dot(status: &str, colors: ChromeColors) -> Leading<'static> {
    Leading::Dot {
        color: colors.status_color(status_of(status)),
        hollow: false,
    }
}

pub(super) fn draw(app: &App, view: &View, scene: &mut UiScene, width: f32, height: f32) {
    draw_in(app, view, scene, popover_area(app, width, height));
}

pub(super) fn draw_in(app: &App, view: &View, scene: &mut UiScene, area: UiRect) {
    let colors = app.chrome_colors();
    let lay = layout_in(app, view, area);
    kit::popover_surface(scene, lay.panel, kit::Radius::Popover, colors);
    let place = format!("Pods \u{b7} {} \u{b7} {}", view.context, view.namespace);
    kit::section_header(
        scene,
        lay.header,
        &kit::fit_end(&place, 11.0, kit::Weight::Semibold, lay.header[2] - 8.0),
        None,
        None,
        kit::HeaderStyle::Caption(None),
        colors,
    );
    let pointer = app.logical_pointer();
    let on_footer = lay
        .footer
        .iter()
        .any(|r| super::scene::contains(*r, pointer));
    if let Some(rect) = lay.empty {
        let (title, detail) = if view.loading {
            (
                "Reading pods",
                format!(
                    "Asking the cluster for the pods in namespace {}.",
                    view.namespace
                ),
            )
        } else {
            (
                "No pods",
                format!(
                    "There are no pods in namespace {} on this context.",
                    view.namespace
                ),
            )
        };
        kit::empty_state(scene, rect, TileKind::Host, title, &detail, None, colors);
    }
    for (rect, index, acts) in &lay.rows {
        let row = &view.rows[*index];
        let lens = *index == view.selected && !on_footer;
        let under = acts
            .iter()
            .find(|(r, _)| super::scene::contains(*r, pointer))
            .map(|(_, a)| *a);
        let hint = if lens {
            words()
        } else {
            under.unwrap_or(Act::Shell).label().to_owned()
        };
        let text_w = rect[2] - 34.0 - 170.0;
        let title = kit::fit_end(&row.name, 13.0, kit::Weight::Medium, text_w);
        let detail = kit::fit_end(&row.detail, 11.0, kit::Weight::Regular, text_w);
        kit::menu_row(
            scene,
            *rect,
            &RowSpec {
                leading: dot(&row.status, colors),
                detail: Some(&detail),
                hint: Some(&hint),
                ..RowSpec::new(&title)
            },
            if lens {
                RowState::Selected
            } else {
                RowState::Normal
            },
            colors,
        );
    }
    if let (Some(rect), Some(text)) = (lay.note, view.note()) {
        super::chrome::label(
            scene,
            rect,
            &kit::fit_end(&text, 11.0, kit::Weight::Regular, rect[2]),
            11.0,
            tokens::text_secondary(colors.dark),
            false,
        );
    }
    kit::menu_rule(scene, lay.panel[0], lay.rule, lay.panel[2], colors);
    let n = view.rows.len();
    for (i, (title, icon)) in [
        ("Namespace\u{2026}", Icon::Add),
        ("Refresh", Icon::Remote),
        ("All Contexts", Icon::Remote),
    ]
    .into_iter()
    .enumerate()
    {
        let rect = lay.footer[i];
        let hot = super::scene::contains(rect, pointer);
        kit::menu_row(
            scene,
            rect,
            &RowSpec {
                leading: Leading::Icon(icon),
                hint: (i == 2).then_some("Esc"),
                ..RowSpec::new(title)
            },
            if view.selected == n + i || hot {
                RowState::Selected
            } else {
                RowState::Normal
            },
            colors,
        );
    }
    if let (Some(first), Some(last)) = (lay.rows.first(), lay.rows.last()) {
        let list = [
            first.0[0],
            first.0[1],
            first.0[2],
            last.0[1] + last.0[3] - first.0[1],
        ];
        kit::scroll_affordance(
            scene,
            list,
            lay.first,
            lay.rows.len(),
            n,
            kit::surface_fill(colors),
            colors,
        );
    }
}

// ---------------------------------------------------------------- forms

fn ports_ok(ports: &[&str]) -> bool {
    let port = |p: &str| {
        p.bytes().all(|c| c.is_ascii_digit())
            && p.parse::<u32>().is_ok_and(|n| (1..=65_535).contains(&n))
    };
    !ports.is_empty()
        && ports.len() <= 8
        && ports.iter().all(|p| match p.split_once(':') {
            Some((local, remote)) => port(local) && port(remote),
            None => port(p),
        })
}

/// The Namespace form: one name, checked as Core checks it before anything is asked.
pub(super) fn namespace_form(current: &str) -> Form {
    let mut name = Field::new("namespace", "Namespace", Control::Text);
    name.text = current.to_owned();
    name.help = Some("Lowercase letters, digits and -, at most 63.".into());
    let mut form = Form::new(NAMESPACE_FORM, "Namespace", "Show Pods", vec![name]);
    form.description = Some("Lists the pods of this namespace. Asks the cluster once.".into());
    form.kind = FormKind::Pods;
    form
}

/// The Forward form of one pod: `kube.port_forward` with the view's context and namespace.
pub(super) fn forward_form(view: &View, pod: &str) -> Form {
    let mut ports = Field::new("ports", "Ports", Control::Text);
    ports.placeholder = Some("8080:80".into());
    ports.help = Some(
        "local:remote, or one port for both. Separate several with spaces. Listens on this machine only."
            .into(),
    );
    let mut form = Form::new(
        FORWARD_FORM,
        &format!("Forward {pod}"),
        "Forward",
        vec![ports],
    );
    form.description = Some(
        "Opens a pane running kubectl port-forward. The forward ends when the pane closes.".into(),
    );
    form.kind = FormKind::Pods;
    form.preset = Map::from_iter([
        ("context".to_owned(), json!(view.context)),
        ("namespace".to_owned(), json!(view.namespace)),
        ("target".to_owned(), json!(format!("pod/{pod}"))),
    ]);
    form
}

/// What `kube.exec_pane`, `kube.logs_pane` and `kube.port_forward`'s Shell and Logs are asked
/// for a pod: the view's context and namespace, in a new tab or beside the focused pane.
pub(super) fn pane_call(
    view: &View,
    row: &Row,
    act: Act,
    tab: bool,
) -> Option<(&'static str, Value)> {
    let mut params = json!({
        "context": view.context, "namespace": view.namespace, "pod": row.name,
    });
    let name = match act {
        Act::Shell => "kube.exec_pane",
        Act::Logs => {
            params["follow"] = json!(true);
            "kube.logs_pane"
        }
        Act::Forward => return None,
    };
    if tab {
        params["tab"] = json!(true);
    }
    Some((name, params))
}

// ---------------------------------------------------------------- the app side

impl App {
    /// Shows the Pods view of a context inside the Connections popover and asks for its pods.
    pub(super) fn open_pods(&mut self, context: &str) {
        let namespace = self
            .conn
            .kube
            .contexts
            .iter()
            .find(|c| c.name == context)
            .and_then(|c| c.namespace.clone())
            .filter(|n| namespace_ok(n))
            .unwrap_or_else(|| "default".to_owned());
        self.conn.pods = Some(View {
            context: context.to_owned(),
            namespace,
            ..View::default()
        });
        self.ask_pods();
    }

    /// Asks for the shown namespace's pods, unless an answer is already on its way.
    fn ask_pods(&mut self) {
        let Some(view) = self.conn.pods.as_mut() else {
            return;
        };
        view.loading = true;
        let params = json!({"context": view.context, "namespace": view.namespace});
        let namespace = view.namespace.clone();
        self.force_dirty = true;
        if !self.awaiting("kube.pods") {
            if let Some(view) = self.conn.pods.as_mut() {
                view.asked = Some(namespace);
            }
            self.ask_quietly("kube.pods", params);
        }
    }

    /// A `kube.pods` answer. One for a namespace no longer shown is dropped and the shown one
    /// asked for.
    pub(super) fn pods_answered(&mut self, value: &Value) {
        let Some(view) = self.conn.pods.as_mut() else {
            return;
        };
        let stale = view.asked.take().as_deref() != Some(view.namespace.as_str());
        if stale {
            return self.ask_pods();
        }
        view.listed(value, now_unix());
        self.force_dirty = true;
    }

    /// Opens a pane on a pod, or the form that asks for ports.
    pub(super) fn run_pods_target(&mut self, target: Target) {
        let Some(view) = self.conn.pods.clone() else {
            return;
        };
        match target {
            Target::Back => self.conn.pods = None,
            Target::Refresh => self.ask_pods(),
            Target::Namespace => {
                self.form = Some(namespace_form(&view.namespace));
                self.set_overlay(super::Overlay::Palette);
            }
            Target::Run { index, act, tab } => {
                let Some(row) = view.rows.get(index) else {
                    return;
                };
                if act == Act::Forward {
                    self.form = Some(forward_form(&view, &row.name));
                    self.set_overlay(super::Overlay::Palette);
                } else if let Some((name, params)) = pane_call(&view, row, act, tab) {
                    self.set_overlay(super::Overlay::None);
                    if self.proxy.is_some() {
                        self.launch_action(name.to_owned(), params);
                    } else {
                        self.action(name, params);
                    }
                }
            }
        }
        self.force_dirty = true;
    }

    /// Runs a submitted form of this view. A bad value stays on its field; nothing is asked.
    pub(super) fn pods_form_run(&mut self, form: Form) {
        let asked = |key: &str| {
            let value = form.preset.get(key).and_then(Value::as_str);
            value.unwrap_or("").to_owned()
        };
        // The Kubernetes page asks with this form too: its pod is in the preset.
        let from_page = self.conn.pods.is_none() && form.action == FORWARD_FORM;
        let shown = self.conn.pods.clone().or_else(|| {
            from_page.then(|| View {
                context: asked("context"),
                namespace: asked("namespace"),
                ..View::default()
            })
        });
        let Some(view) = shown else {
            self.form = None;
            return;
        };
        let value = |key: &str| {
            form.fields
                .iter()
                .find(|f| f.key == key)
                .map(|f| f.text.trim().to_owned())
                .unwrap_or_default()
        };
        let error = if form.action == NAMESPACE_FORM {
            let ns = value("namespace");
            (!namespace_ok(&ns)).then_some("Use lowercase letters, digits and -, at most 63.")
        } else {
            let text = value("ports");
            let ports: Vec<&str> = text.split_whitespace().collect();
            (!ports_ok(&ports)).then_some("Use local:remote or one port, 1 to 65535.")
        };
        if let Some(message) = error {
            if let Some(open) = self.form.as_mut() {
                if let Some(field) = open.fields.first_mut() {
                    field.error = Some(message.to_owned());
                }
                open.focus = 0;
            }
            self.force_dirty = true;
            return;
        }
        self.form = None;
        if form.action == NAMESPACE_FORM {
            if let Some(shown) = self.conn.pods.as_mut() {
                shown.namespace = value("namespace");
                shown.rows.clear();
                shown.omitted = 0;
                shown.problem = None;
                shown.selected = 0;
                shown.first = 0;
            }
            self.set_overlay(super::Overlay::Connections);
            self.ask_pods();
        } else {
            let ports: Vec<String> = value("ports")
                .split_whitespace()
                .map(str::to_owned)
                .collect();
            let mut params = Value::Object(form.preset.clone());
            params["ports"] = json!(ports);
            params["context"] = json!(view.context);
            params["namespace"] = json!(view.namespace);
            self.set_overlay(super::Overlay::None);
            if self.proxy.is_some() {
                self.launch_action(FORWARD_FORM.to_owned(), params);
            } else {
                self.action(FORWARD_FORM, params);
            }
        }
        self.force_dirty = true;
    }

    /// Cancelling or going back from one of this view's forms returns to the view. True when it
    /// was one.
    pub(super) fn leave_pods_form(&mut self) -> bool {
        if self.form.as_ref().is_none_or(|f| f.kind != FormKind::Pods) {
            return false;
        }
        self.form = None;
        // Over the Kubernetes page there is no popover to go back to.
        let back = if self.conn.pods.is_some() {
            super::Overlay::Connections
        } else {
            super::Overlay::None
        };
        self.set_overlay(back);
        true
    }

    fn pods_target(&self, view: &View, tab: bool) -> Option<Target> {
        let n = view.rows.len();
        match view.selected {
            i if i == n => Some(Target::Namespace),
            i if i == n + 1 => Some(Target::Refresh),
            i if i == n + 2 => Some(Target::Back),
            i => {
                view.rows.get(i)?;
                let act = ACTS[view.action.min(ACTS.len() - 1)];
                Some(Target::Run { index: i, act, tab })
            }
        }
    }

    /// Keys while the Pods view is shown. Always consumes the key.
    pub(super) fn pods_key(&mut self, key: &winit::keyboard::Key) {
        use winit::keyboard::{Key as WinitKey, NamedKey};
        let Some(mut view) = self.conn.pods.clone() else {
            return;
        };
        let count = view.count();
        // ⌘ on macOS, Ctrl elsewhere: Enter opens the pane in a new tab, as Open Pane does.
        let primary = if cfg!(target_os = "macos") {
            self.modifiers.super_key()
        } else {
            self.modifiers.control_key()
        };
        match key {
            WinitKey::Named(NamedKey::Escape | NamedKey::Backspace) => {
                self.conn.pods = None;
                self.force_dirty = true;
                return;
            }
            WinitKey::Named(NamedKey::ArrowDown) => {
                view.selected = (view.selected + 1).min(count - 1);
                view.action = 0;
            }
            WinitKey::Named(NamedKey::ArrowUp) => {
                view.selected = view.selected.saturating_sub(1);
                view.action = 0;
            }
            WinitKey::Named(NamedKey::ArrowRight) if view.selected < view.rows.len() => {
                view.action = (view.action + 1).min(ACTS.len() - 1);
            }
            WinitKey::Named(NamedKey::ArrowLeft) if view.selected < view.rows.len() => {
                view.action = view.action.saturating_sub(1);
            }
            WinitKey::Named(NamedKey::Enter) => {
                if let Some(target) = self.pods_target(&view, primary) {
                    self.run_pods_target(target);
                }
                return;
            }
            _ => return,
        }
        let [_, _, width, height] = self.geometry().viewport;
        view.first = layout(self, &view, width, height).first;
        self.conn.pods = Some(view);
        self.force_dirty = true;
    }

    /// A press while the Pods view is shown. True when it took the press.
    pub(super) fn pods_click(&mut self) -> bool {
        let Some(view) = self.conn.pods.clone() else {
            return false;
        };
        let point = self.logical_pointer();
        let [_, _, width, height] = self.geometry().viewport;
        let lay = layout(self, &view, width, height);
        let primary = if cfg!(target_os = "macos") {
            self.modifiers.super_key()
        } else {
            self.modifiers.control_key()
        };
        if let Some(target) = lay.hit(point, primary) {
            self.run_pods_target(target);
            return true;
        }
        if super::scene::contains(lay.panel, point) {
            return true;
        }
        self.conn.pods = None;
        self.set_overlay(super::Overlay::None);
        true
    }

    /// Hovering a row moves the lens there.
    pub(super) fn pods_hover(&mut self) {
        let Some(view) = self.conn.pods.as_ref() else {
            return;
        };
        let [_, _, width, height] = self.geometry().viewport;
        let picked = layout(self, view, width, height).index_at(view, self.logical_pointer());
        if let Some(index) = picked
            && let Some(view) = self.conn.pods.as_mut()
            && view.selected != index
        {
            view.selected = index;
            view.action = 0;
            self.force_dirty = true;
        }
    }

    /// The accessibility rows of the Pods view: each pod, then each of its actions, then
    /// Namespace, Refresh and All Contexts.
    pub(super) fn accessible_pods(&self, view: &View) -> super::panels::AccessiblePanel {
        let mut rows = Vec::new();
        for (i, row) in view.rows.iter().enumerate() {
            let base = A11Y_PODS + 1 + (i as u64) * STRIDE;
            rows.push((
                base,
                format!("{}, {}", row.name, row.detail),
                i == view.selected,
            ));
            for (k, act) in ACTS.iter().enumerate() {
                rows.push((
                    base + 1 + k as u64,
                    format!("{}: {}", act.label().trim_end_matches('\u{2026}'), row.name),
                    false,
                ));
            }
        }
        let n = view.rows.len();
        if let Some(note) = view.note() {
            rows.push((A11Y_PODS_NOTE, note, false));
        }
        for (id, name, at) in [
            (
                A11Y_PODS_NAMESPACE,
                format!("Change Namespace, now {}", view.namespace),
                n,
            ),
            (A11Y_PODS_REFRESH, "Refresh".to_owned(), n + 1),
            (A11Y_PODS_BACK, "All Contexts".to_owned(), n + 2),
        ] {
            rows.push((id, name, view.selected == at));
        }
        super::panels::AccessiblePanel {
            id: super::connections::A11Y_CONNECTIONS,
            label: format!("Pods on {}, namespace {}", view.context, view.namespace),
            rows,
        }
    }

    /// A screen reader's press in the Pods view. True when it was one of ours.
    pub(super) fn accessible_pods_click(&mut self, node: accesskit::NodeId) -> bool {
        let Some(view) = self.conn.pods.clone() else {
            return false;
        };
        let target = match node.0 {
            A11Y_PODS_NAMESPACE => Target::Namespace,
            A11Y_PODS_REFRESH => Target::Refresh,
            A11Y_PODS_BACK => Target::Back,
            A11Y_PODS_NOTE => return true,
            id => {
                let Some(slot) = id.checked_sub(A11Y_PODS + 1) else {
                    return false;
                };
                let index = (slot / STRIDE) as usize;
                if view.rows.get(index).is_none() {
                    return false;
                }
                let k = (slot % STRIDE) as usize;
                let act = ACTS[k.saturating_sub(1).min(ACTS.len() - 1)];
                Target::Run {
                    index,
                    act,
                    tab: false,
                }
            }
        };
        self.run_pods_target(target);
        true
    }
}

const STRIDE: u64 = 4;
const A11Y_PODS: u64 = 0x7804_0000;
const A11Y_PODS_NAMESPACE: u64 = A11Y_PODS + 0x1000;
const A11Y_PODS_REFRESH: u64 = A11Y_PODS + 0x1001;
const A11Y_PODS_BACK: u64 = A11Y_PODS + 0x1002;
const A11Y_PODS_NOTE: u64 = A11Y_PODS + 0x1003;

#[cfg(test)]
#[path = "connections_pods_tests.rs"]
mod tests;
