//! The Kubernetes page of the Connections view: the contexts of the person's kubeconfig, and for
//! the selected one a shell on it and, when asked, its pods.
//!
//! The contexts are the `kube.contexts` the view asks when it opens (Core reads the kubeconfig
//! through the person's kubectl; no cluster is called). A cluster is asked only by a press of
//! Show Pods or Refresh, once (`kube.pods`); nothing polls. Shell, Logs and Forward… are Core's
//! typed actions on the selected pod.

use std::cell::RefCell;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};
use winit::{event::MouseScrollDelta, keyboard::Key as WinitKey, keyboard::NamedKey};

use super::view::Page;
use super::{App, Overlay, UiRect, UiScene, contains, hosts, panels};
use crate::app::appearance::ChromeColors;
use crate::app::chrome;
use crate::app::connections_kube::{Context, State as Listing};
use crate::app::connections_pods::{self as pods, Act, PageRow};
use crate::app::environment_tag::{self, EnvTag};
use crate::app::gpu::{UiShape, UiText};
use crate::app::kit::{self, ButtonKind, ButtonState, Weight};
use crate::app::tokens;

#[path = "kube_a11y.rs"]
mod a11y;
#[path = "kube_choice.rs"]
mod choice;
#[path = "kube_labels.rs"]
mod env_labels;
#[path = "kube_places.rs"]
mod layout;
pub(super) use a11y::keys as a11y_keys;
pub(super) use a11y::{accessible, accessible_click};
use choice::{chosen_is_gone, own_namespace, selected, shown};
use env_labels::{labels, take_labels};
pub(super) use env_labels::{refresh, tick};
use layout::{Places, places};
#[cfg(test)]
#[path = "kube_page_tests.rs"]
mod tests;
#[cfg(test)]
pub(in crate::app) fn wheel_probe() -> (String, Vec<String>) {
    tests::wheel_probe()
}
#[cfg(test)]
pub(in crate::app) fn pods_probe() -> (String, bool) {
    tests::pods_probe()
}

pub(in crate::app) const CAPTION: &str = "Contexts in your kubeconfig";
pub(in crate::app) const READING: &str = "Reading your kubeconfig\u{2026}";
pub(in crate::app) const NONE_TITLE: &str = "No Kubernetes contexts";
/// With no kubectl to read them, nothing is known about the contexts.
pub(in crate::app) const NO_KUBECTL: &str = "kubectl was not found";
pub(in crate::app) const NONE_DETAIL: &str = "Seyal reads the contexts in your kubeconfig with your own kubectl. Nothing is called until you ask.";
pub(in crate::app) const NAMESPACE_RULE: &str = "A namespace is lowercase letters, digits and -.";
pub(in crate::app) const OPEN_SHELL: &str = "Open Shell";
pub(in crate::app) const SHOW_PODS: &str = "Show Pods";
pub(in crate::app) const REFRESH: &str = "Refresh";
pub(in crate::app) const READING_PODS: &str = "Reading pods\u{2026}";
pub(in crate::app) const LOOK: &str = "Pods load only when you look.";
pub(in crate::app) const FORWARD_HELP: &str =
    "Opens a pane that holds the port. Close the pane and the port closes.";

const DEFAULT: &str = "Your default";
/// No pod is chosen.
const NO_POD: usize = usize::MAX;
const NO_MATCH: &str = "No context matches.";
const ROW: f32 = 52.0;
const POD: f32 = 48.0;
const PANEL: f32 = 508.0;
const PANEL_SHARE: f32 = 0.52;
/// Under this width the page shows the list or the panel, not both.
const ONE_COLUMN: f32 = 640.0;
const INPUT: f32 = 34.0;
const SMALL: f32 = 28.0;
/// The most namespaces suggested.
const SUGGESTED: usize = 8;

/// The part of the page that has the keyboard.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Focus {
    #[default]
    List,
    Namespace,
    Open,
    Load,
    /// A pod row, on one of its three buttons.
    Pods(usize),
}

#[derive(Clone, Debug, Default, PartialEq)]
struct Pods {
    context: String,
    namespace: String,
    rows: Vec<PageRow>,
    omitted: u64,
    problem: Option<String>,
    /// When the answer came (`14:20`).
    at: String,
}

#[derive(Clone, Debug, PartialEq)]
struct Recent {
    context: String,
    namespace: String,
    last_ms: u64,
}

#[derive(Default)]
struct Inner {
    contexts: Option<Vec<Context>>,
    problem: Option<String>,
    /// Why the environment labels are not shown.
    labels_problem: Option<String>,
    /// The contexts Core left out of its bounded listing.
    omitted: u64,
    /// The last read failed because there is no kubectl to run.
    missing: bool,
    recent: Vec<Recent>,
    labels: Option<Vec<(String, EnvTag)>>,
    /// The read of the labels that is out, and when one that failed is tried again.
    labels_out: Option<u64>,
    labels_retry: Option<Instant>,
    selected: Option<String>,
    /// What is typed in the namespace field, when it is not the context's own, with the
    /// context it was typed for: it is never used for another one.
    typed: Option<(String, String)>,
    error: Option<&'static str>,
    /// The lit namespace of the open suggestions, by name.
    suggesting: Option<String>,
    pods: Option<Pods>,
    /// The context, namespace and request number a read is on its way for.
    loading: Option<(String, String, u64)>,
    /// The lit pod's row; [`NO_POD`] when the one chosen is gone.
    pod: usize,
    /// The lit pod's name, kept over a read that failed.
    kept_pod: Option<String>,
    focus: Focus,
    ring: bool,
    list_first: f32,
    scroll: f32,
    area: UiRect,
    /// The view's search when last looked at.
    query: String,
    #[cfg(test)]
    stub: Option<tests::Stub>,
}

#[derive(Default)]
pub(in crate::app) struct State(RefCell<Inner>);

fn launch_asked(app: &mut App, name: &str, params: Value, asked: Value) {
    #[cfg(test)]
    if let Some(stub) = app.cx.kube.0.borrow_mut().stub.as_mut() {
        stub.launched.push((name.to_owned(), params));
        return;
    }
    app.launch_asked(name.to_owned(), params, asked);
}

pub(super) fn closed(app: &mut App) {
    let mut state = app.cx.kube.0.borrow_mut();
    let fresh = Inner {
        #[cfg(test)]
        stub: state.stub.take(),
        ..Inner::default()
    };
    *state = fresh;
}

// ---------------------------------------------------------------- what Core says

fn take_contexts(app: &App, value: &Value) {
    let mut listing = Listing::default();
    listing.listed(value);
    let text = |v: &Value| {
        v.as_str()
            .map(crate::app::panels::name)
            .filter(|s| !s.is_empty())
    };
    let mut recent: Vec<Recent> = value["recent"]
        .as_array()
        .into_iter()
        .flatten()
        .take(32)
        .filter_map(|r| {
            Some(Recent {
                context: text(&r["context"])?,
                namespace: text(&r["namespace"]).filter(|n| pods::namespace_ok(n))?,
                last_ms: r["last_ms"].as_u64().unwrap_or(0),
            })
        })
        .collect();
    recent.sort_by_key(|r| std::cmp::Reverse(r.last_ms));
    let problem = listing.problem.clone().or_else(|| {
        let said = value["error"]["message"].as_str()?;
        Some(panels::plain(said, 200))
    });
    // What the panel was about stays what it is about, by name.
    let here = selected(app).map(|c| c.name);
    let mut state = app.cx.kube.0.borrow_mut();
    if state.selected.is_none() {
        state.selected = here;
    }
    // Core's words for a program the system does not have.
    state.missing = value["error"]["code"] == "unavailable"
        && value["error"]["message"]
            .as_str()
            .is_some_and(|m| m.contains("(os error 2)"));
    // A read that failed replaces nothing that was read before.
    if value.get("error").is_some() && state.contexts.as_ref().is_some_and(|c| !c.is_empty()) {
        state.problem = problem;
        return;
    }
    state.contexts = Some(listing.contexts);
    state.omitted = listing.omitted;
    if chosen_is_gone(&state) {
        state.focus = Focus::List;
        state.suggesting = None;
    }
    state.problem = problem;
    state.recent = recent;
}

/// An action answered. True when it was this page's own read, which says its failure itself.
pub(super) fn answered(app: &mut App, name: &str, value: &Value) -> bool {
    let open = app.overlay == Overlay::ConnectionsView || app.cx_is_under();
    if name == "kube.contexts" && open {
        take_contexts(app, value);
        app.force_dirty = true;
        return false;
    }
    if name == "connections.environments" {
        return take_labels(app, value);
    }
    if name != "kube.pods" {
        return false;
    }
    // A reply to anything but the read on its way (an earlier context's, or one made before the
    // view was closed) is dropped.
    let waited = {
        let mut state = app.cx.kube.0.borrow_mut();
        let answers = state
            .loading
            .as_ref()
            .is_some_and(|(.., n)| super::requests::answers(value, "pods", *n));
        state.loading.take_if(|_| answers)
    };
    let Some((context, namespace, _)) = waited else {
        return true;
    };
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64);
    let mut read = Pods {
        context,
        namespace,
        at: panels::plain(value["as_of"].as_str().unwrap_or(""), 5),
        ..Pods::default()
    };
    match value.get("error") {
        Some(error) => {
            let said = panels::plain(error["message"].as_str().unwrap_or(""), 240);
            read.problem = Some(if said.is_empty() {
                "The pods could not be listed".to_owned()
            } else {
                said
            });
        }
        None => (read.rows, read.omitted) = pods::page_rows(value, now),
    }
    {
        let mut state = app.cx.kube.0.borrow_mut();
        keep_pod(&mut state, &read);
        state.pods = Some(read);
    }
    app.force_dirty = true;
    if let Some(window) = &app.window {
        window.request_redraw();
    }
    true
}

/// The selection stays with its pod, not with its row number: one that is gone leaves nothing
/// chosen.
fn keep_pod(state: &mut Inner, read: &Pods) {
    let before = state
        .pods
        .as_ref()
        .filter(|p| p.context == read.context && p.namespace == read.namespace);
    let same = before.is_some();
    let lit = before.and_then(|p| p.rows.get(state.pod));
    let was = lit.map(|r| r.name.clone()).or(state.kept_pod.take());
    if read.problem.is_some() {
        state.kept_pod = was.filter(|_| same);
        return;
    }
    state.pod = match was.filter(|_| same) {
        Some(name) => read
            .rows
            .iter()
            .position(|r| r.name == name)
            .unwrap_or(NO_POD),
        None if same && state.pod == NO_POD => NO_POD,
        None if state.pod == NO_POD => 0,
        None => state.pod.min(read.rows.len().saturating_sub(1)),
    };
    if state.pod == NO_POD && matches!(state.focus, Focus::Pods(_)) {
        state.focus = Focus::Load;
    }
}

fn none_title(app: &App) -> &'static str {
    if app.cx.kube.0.borrow().missing {
        NO_KUBECTL
    } else {
        NONE_TITLE
    }
}

fn tag_of<'a>(labels: &'a [(String, EnvTag)], context: &str) -> Option<&'a EnvTag> {
    labels.iter().find(|(c, _)| c == context).map(|(_, t)| t)
}

/// Whether `context` is the selected one: never an unusable row that only reads like it.
fn is_here(context: &Context, here: Option<&str>) -> bool {
    context.unusable.is_none() && here == Some(context.name.as_str())
}

fn namespace(app: &App, context: &Context) -> String {
    app.cx
        .kube
        .0
        .borrow()
        .typed
        .as_ref()
        .filter(|(of, _)| *of == context.name)
        .map(|(_, value)| value.clone())
        .unwrap_or_else(|| own_namespace(context).to_owned())
}

/// The namespaces to offer: the context's own, then those opened before, newest first.
fn suggestions(app: &App, context: &Context) -> Vec<(String, String)> {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64);
    let own = own_namespace(context).to_owned();
    let mut out = vec![(own, "Default".to_owned())];
    for recent in &app.cx.kube.0.borrow().recent {
        if recent.context == context.name {
            let used = format!("Used {}", hosts::ago(recent.last_ms, now));
            match out.iter_mut().find(|(n, _)| *n == recent.namespace) {
                Some(there) if there.1 == "Default" => there.1 = used,
                Some(_) => {}
                None => out.push((recent.namespace.clone(), used)),
            }
        }
    }
    out.truncate(SUGGESTED);
    out
}

/// The last read of `context` and what the namespace field says now.
fn last_read(app: &App, context: &Context) -> Option<Pods> {
    let namespace = namespace(app, context);
    let state = app.cx.kube.0.borrow();
    state
        .pods
        .clone()
        .filter(|p| p.context == context.name && p.namespace == namespace)
}

fn loading(app: &App, context: &Context) -> bool {
    let namespace = namespace(app, context);
    app.cx
        .kube
        .0
        .borrow()
        .loading
        .as_ref()
        .is_some_and(|(c, n, _)| *c == context.name && *n == namespace)
}

/// What stands under the Pods heading. Drawing, hit testing, focus, keys, accessibility and
/// [`run`] all go by this: only `Listed` has pods, so no other state offers one to act on.
enum Shown {
    NotAsked,
    Reading,
    Failed(String),
    Listed(Pods),
}

fn shown_pods(app: &App, context: &Context) -> Shown {
    if loading(app, context) {
        return Shown::Reading;
    }
    match last_read(app, context) {
        None => Shown::NotAsked,
        Some(Pods {
            problem: Some(why), ..
        }) => Shown::Failed(why),
        Some(read) => Shown::Listed(read),
    }
}

/// The pods that can be seen and acted on.
fn listed(app: &App, context: &Context) -> Option<Pods> {
    match shown_pods(app, context) {
        Shown::Listed(read) => Some(read),
        _ => None,
    }
}

/// What Open Shell does, in the panel's words.
fn open_words(app: &App, context: &Context) -> String {
    format!(
        "Opens a pane set to {} and {}. Your other panes and kubeconfig stay as they are.",
        context.name,
        namespace(app, context)
    )
}

fn no_pods(namespace: &str) -> String {
    format!("There are no pods in namespace {namespace}.")
}

fn heading(pods: Option<&Pods>) -> String {
    match pods {
        Some(pods) if !pods.at.is_empty() => format!("Pods, as of {}", pods.at),
        _ => "Pods".to_owned(),
    }
}

fn pod_line(row: &PageRow) -> String {
    if row.rest.is_empty() {
        row.status.clone()
    } else {
        format!("{} \u{b7} {}", row.status, row.rest)
    }
}

fn omitted_words(n: u64) -> String {
    format!("and {n} more pods are not shown")
}

/// What is said above a list of contexts: why something was not read, and what was left out.
/// The flag marks a failure.
fn notices(app: &App) -> Vec<(String, bool)> {
    let state = app.cx.kube.0.borrow();
    let failed = state.problem.iter().chain(&state.labels_problem);
    let mut out: Vec<(String, bool)> = failed.map(|why| (why.clone(), true)).collect();
    match state.omitted {
        0 => {}
        1 => out.push(("1 more context is not listed".to_owned(), false)),
        n => out.push((format!("{n} more contexts are not listed"), false)),
    }
    out
}

/// The lines of the notices in a list `width` wide.
fn notice_lines(app: &App, width: f32) -> Vec<(String, bool)> {
    notices(app)
        .into_iter()
        .flat_map(|(words, bad)| {
            let lines = kit::wrap_lines(&words, (width - 36.0).max(0.0), 12.0, 3);
            lines.into_iter().map(move |line| (line, bad))
        })
        .collect()
}

/// How far under the list's top its rows start: the caption, then any notices.
fn rows_top(app: &App, width: f32) -> f32 {
    34.0 + notice_lines(app, width).len() as f32 * 18.0
}

fn words(
    scene: &mut UiScene,
    rect: UiRect,
    value: &str,
    size: f32,
    color: [u8; 4],
    weight: Weight,
) {
    if rect[2] > 0.0 && !value.is_empty() {
        scene.text(UiText {
            rect,
            text: value.to_owned(),
            color,
            size,
            weight: weight == Weight::Semibold,
            medium: weight == Weight::Medium,
            ..UiText::default()
        });
    }
}

/// The context tile: a seven-sided mark on the cluster's hue.
fn tile(scene: &mut UiScene, [x, y]: [f32; 2], size: f32) {
    scene.shape(UiShape {
        rect: [x, y, size, size],
        fill: [0x7d, 0x87, 0xea, 255],
        fill_end: Some([0x4c, 0x57, 0xc4, 255]),
        radii: [size * 0.28; 4],
        ..UiShape::default()
    });
    let k = size * 0.62 / 16.0;
    let o = [x + size * 0.19, y + size * 0.19];
    let p = |a: f32, b: f32| [o[0] + a * k, o[1] + b * k];
    let ring = [
        p(8.0, 1.5),
        p(13.2, 4.1),
        p(14.3, 9.5),
        p(10.7, 14.0),
        p(5.3, 14.0),
        p(1.7, 9.5),
        p(2.8, 4.1),
    ];
    for i in 0..ring.len() {
        let next = ring[(i + 1) % ring.len()];
        scene.shape(UiShape::stroke(ring[i], next, 1.3, tokens::ON_LENS));
    }
    let centre = p(8.0, 8.2);
    scene.shape(UiShape {
        rect: [centre[0] - 2.0 * k, centre[1] - 2.0 * k, 4.0 * k, 4.0 * k],
        border: tokens::ON_LENS,
        border_width: Some(1.3),
        radii: [2.0 * k; 4],
        ..UiShape::default()
    });
}

fn button(
    app: &App,
    scene: &mut UiScene,
    rect: UiRect,
    label: &str,
    kind: ButtonKind,
    colors: ChromeColors,
) {
    let state = ButtonState {
        hot: contains(rect, app.logical_pointer()),
        ..ButtonState::default()
    };
    kit::pill_button(scene, rect, label, kind, state, None, colors);
}

fn draw_list(
    app: &App,
    scene: &mut UiScene,
    at: &Places,
    list: UiRect,
    labels: &[(String, EnvTag)],
    colors: ChromeColors,
) {
    let [x, y, w, _] = list;
    let second = tokens::text_secondary(colors.dark);
    words(
        scene,
        [x + 18.0, y + 10.0, w - 36.0, 18.0],
        CAPTION,
        12.0,
        second,
        Weight::Semibold,
    );
    for (i, (line, bad)) in notice_lines(app, w).into_iter().enumerate() {
        let rect = [x + 18.0, y + 32.0 + i as f32 * 18.0, w - 36.0, 18.0];
        let color = if bad { colors.danger } else { second };
        words(scene, rect, &line, 12.0, color, Weight::Regular);
    }
    let top = rows_top(app, w);
    let contexts = shown(app);
    let here = selected(app).map(|c| c.name);
    let (focus, ring) = {
        let s = app.cx.kube.0.borrow();
        (s.focus, s.ring)
    };
    if contexts.is_empty() {
        words(
            scene,
            [x + 18.0, y + rows_top(app, w) + 6.0, w - 36.0, 18.0],
            NO_MATCH,
            12.0,
            second,
            Weight::Regular,
        );
    }
    let start = scene.len();
    for (i, rect) in &at.rows {
        let context = &contexts[*i];
        let [rx, ry, rw, rh] = *rect;
        let on = is_here(context, here.as_deref());
        if on {
            scene.shape(super::view::raised_row(*rect, 10.0, colors.dark));
            if ring && focus == Focus::List {
                kit::focus_ring(scene, *rect, colors);
            }
        } else if contains(*rect, app.logical_pointer()) {
            chrome::shape(scene, *rect, 10.0, tokens::hover(colors.dark), [0; 4]);
        }
        let mid = ry + rh * 0.5;
        tile(scene, [rx + 10.0, mid - 12.0], 24.0);
        let mut right = rx + rw - 10.0;
        if let Some(tag) = tag_of(labels, &context.name) {
            let wide = environment_tag::compact_width(tag);
            right -= wide;
            environment_tag::draw(scene, [right, mid - 10.0, wide, 20.0], tag, colors);
            right -= 10.0;
        }
        if context.current {
            let wide = kit::text_width(DEFAULT, 12.0) + 4.0;
            right -= wide;
            words(
                scene,
                [right, mid - 9.0, wide, 18.0],
                DEFAULT,
                12.0,
                second,
                Weight::Regular,
            );
            right -= 10.0;
        }
        let left = rx + 44.0;
        let room = (right - left).max(0.0);
        words(
            scene,
            [left, ry + 9.0, room, 18.0],
            &kit::fit_end(&context.name, 13.0, Weight::Medium, room),
            13.0,
            colors.text,
            Weight::Medium,
        );
        let namespace = match &context.unusable {
            Some(why) => format!("Cannot be used: {why}"),
            None => format!("Namespace {}", own_namespace(context)),
        };
        words(
            scene,
            [left, ry + 28.0, room, 16.0],
            &kit::fit_end(&namespace, 12.0, Weight::Regular, room),
            12.0,
            second,
            Weight::Regular,
        );
    }
    scene.clip_from(start, [list[0], list[1] + top, list[2], list[3] - top]);
}

fn draw_field(app: &App, scene: &mut UiScene, at: &Places, value: &str, colors: ChromeColors) {
    let (focus, bad) = {
        let s = app.cx.kube.0.borrow();
        (s.focus, s.error.is_some())
    };
    let focused = focus == Focus::Namespace;
    let border = if bad {
        colors.danger
    } else if focused {
        colors.accent
    } else {
        [0; 4]
    };
    let [x, y, w, h] = at.field;
    scene.shape(UiShape {
        rect: at.field,
        fill: tokens::field(colors.dark),
        border,
        border_width: Some(if border == [0; 4] { 0.0 } else { 1.5 }),
        radii: [9.0; 4],
        ..UiShape::default()
    });
    let text = UiText {
        rect: [x + 11.0, y, (w - 18.0).max(0.0), h],
        text: if focused {
            format!("{value}{}", app.preedit)
        } else {
            value.to_owned()
        },
        color: colors.text,
        size: 13.0,
        mono: true,
        caret: focused,
        ..UiText::default()
    };
    scene.text(text);
}

fn draw_panel(
    app: &App,
    scene: &mut UiScene,
    at: &Places,
    panel: UiRect,
    labels: &[(String, EnvTag)],
    colors: ChromeColors,
) {
    let Some(context) = selected(app) else {
        return;
    };
    let second = tokens::text_secondary(colors.dark);
    let [px, py, pw, _] = panel;
    let left = px + 14.0;
    let mut right = px + pw - 14.0;
    tile(scene, [left, py + 16.0], 32.0);
    if let Some(tag) = tag_of(labels, &context.name) {
        let wide = environment_tag::compact_width(tag);
        right -= wide;
        environment_tag::draw(scene, [right, py + 22.0, wide, 20.0], tag, colors);
        right -= 10.0;
    }
    let room = (right - left - 42.0).max(0.0);
    words(
        scene,
        [left + 42.0, py + 14.0, room, 20.0],
        &kit::fit_end(&context.name, 16.0, Weight::Semibold, room),
        16.0,
        colors.text,
        Weight::Semibold,
    );
    let cluster = context
        .cluster
        .as_ref()
        .map_or_else(|| "No cluster named".to_owned(), |c| format!("Cluster {c}"));
    words(
        scene,
        [left + 42.0, py + 35.0, room, 16.0],
        &kit::fit_end(&cluster, 12.0, Weight::Regular, room),
        12.0,
        second,
        Weight::Regular,
    );
    words(
        scene,
        [left, at.field[1] - 20.0, at.field[2], 16.0],
        "Namespace",
        12.0,
        second,
        Weight::Semibold,
    );
    let value = namespace(app, &context);
    draw_field(app, scene, at, &value, colors);
    button(app, scene, at.open, OPEN_SHELL, ButtonKind::Primary, colors);
    let error = app.cx.kube.0.borrow().error;
    for (rect, line) in &at.help {
        let color = if Some(line.as_str()) == error {
            colors.danger
        } else {
            second
        };
        words(scene, *rect, line, 12.0, color, Weight::Regular);
    }
    scene.shape(UiShape {
        rect: [left, at.rule, pw - 28.0, 1.0],
        fill: tokens::line(colors.dark),
        ..UiShape::default()
    });
    let pods = shown_pods(app, &context);
    let read = match &pods {
        Shown::Listed(read) => Some(read),
        _ => None,
    };
    let [hx, hy, hw, hh] = at.heading;
    words(
        scene,
        [hx, hy, hw, hh],
        &heading(read),
        12.0,
        second,
        Weight::Semibold,
    );
    let label = if last_read(app, &context).is_some() {
        REFRESH
    } else {
        SHOW_PODS
    };
    button(app, scene, at.load, label, ButtonKind::Secondary, colors);
    let (focus, ring, pod) = {
        let s = app.cx.kube.0.borrow();
        (s.focus, s.ring, s.pod)
    };
    let line_at = |scene: &mut UiScene, top: f32, value: &str, color| {
        for (i, row) in kit::wrap_lines(value, pw - 28.0, 12.0, 6)
            .iter()
            .enumerate()
        {
            let rect = [left, top + i as f32 * 18.0, pw - 28.0, 18.0];
            words(scene, rect, row, 12.0, color, Weight::Regular);
        }
    };
    match &pods {
        Shown::Reading => line_at(scene, at.below, READING_PODS, second),
        Shown::NotAsked => line_at(scene, at.below, LOOK, second),
        Shown::Failed(why) => line_at(scene, at.below, why, colors.danger),
        Shown::Listed(p) if p.rows.is_empty() => {
            line_at(scene, at.below, &no_pods(&p.namespace), second);
        }
        Shown::Listed(p) => {
            let start = scene.len();
            for (i, rect) in &at.pods {
                let Some(row) = p.rows.get(*i) else { continue };
                let [rx, ry, rw, rh] = *rect;
                let on = *i == pod;
                if on {
                    scene.shape(super::view::raised_row(*rect, 10.0, colors.dark));
                }
                let tone = colors.status_color(pods::status_of(&row.status));
                let mid = ry + rh * 0.5;
                chrome::shape(scene, [rx + 10.0, mid - 4.0, 8.0, 8.0], 4.0, tone, [0; 4]);
                let end = match at.buttons.first().filter(|_| on) {
                    Some(first) => first[0] - 8.0,
                    None => rx + rw - 10.0,
                };
                let text_left = rx + 28.0;
                let room = (end - text_left).max(0.0);
                words(
                    scene,
                    [text_left, ry + 7.0, room, 18.0],
                    &kit::fit_end(&row.name, 13.0, Weight::Medium, room),
                    13.0,
                    colors.text,
                    Weight::Medium,
                );
                let status_w = kit::text_width(&row.status, 12.0) + 2.0;
                words(
                    scene,
                    [text_left, ry + 26.0, status_w.min(room), 16.0],
                    &row.status,
                    12.0,
                    tone,
                    Weight::Regular,
                );
                if !row.rest.is_empty() && room > status_w {
                    let rest = format!(" \u{b7} {}", row.rest);
                    let left = room - status_w;
                    words(
                        scene,
                        [text_left + status_w, ry + 26.0, left, 16.0],
                        &kit::fit_end(&rest, 12.0, Weight::Regular, left),
                        12.0,
                        second,
                        Weight::Regular,
                    );
                }
                if on {
                    for (k, (rect, act)) in at.buttons.iter().zip(pods::ACTS).enumerate() {
                        let kind = if act == Act::Shell {
                            ButtonKind::Primary
                        } else {
                            ButtonKind::Secondary
                        };
                        button(app, scene, *rect, act.label(), kind, colors);
                        if ring && focus == Focus::Pods(k) {
                            kit::focus_ring(scene, *rect, colors);
                        }
                    }
                }
            }
            if p.omitted > 0 {
                let end = at.below + p.rows.len() as f32 * POD - app.cx.kube.0.borrow().scroll;
                line_at(scene, end + 4.0, &omitted_words(p.omitted), second);
            }
            let below = [panel[0], at.below, panel[2], panel[1] + panel[3] - at.below];
            scene.clip_from(start, below);
        }
    }
    if ring {
        match focus {
            Focus::Open => kit::focus_ring(scene, at.open, colors),
            Focus::Load => kit::focus_ring(scene, at.load, colors),
            _ => {}
        }
    }
    let suggesting = app.cx.kube.0.borrow().suggesting.clone();
    if let (Some(lit), Some(first), Some(last)) =
        (suggesting, at.suggest.first(), at.suggest.last())
    {
        let surface = [
            first.1[0],
            first.1[1] - 4.0,
            first.1[2],
            last.1[1] + last.1[3] - first.1[1] + 8.0,
        ];
        kit::popover_surface(scene, surface, kit::Radius::Popover, colors);
        for ((_, rect), (name, note)) in at.suggest.iter().zip(suggestions(app, &context)) {
            let row = [rect[0] + 4.0, rect[1], rect[2] - 8.0, rect[3]];
            let spec = kit::RowSpec {
                hint: Some(&note),
                ..kit::RowSpec::new(&name)
            };
            let state = if name == lit || contains(row, app.logical_pointer()) {
                kit::RowState::Selected
            } else {
                kit::RowState::Normal
            };
            kit::menu_row(scene, row, &spec, state, colors);
        }
    }
}

/// `context` is the one `connections.show` named; [`selected`] reads it from the request.
pub(super) fn draw(
    app: &App,
    scene: &mut UiScene,
    _page: Page,
    area: UiRect,
    _context: Option<&str>,
) {
    let colors = app.chrome_colors();
    follow_search(app);
    app.cx.kube.0.borrow_mut().area = area;
    let [x, y, w, h] = area;
    let second = tokens::text_secondary(colors.dark);
    let (listed, problem) = {
        let s = app.cx.kube.0.borrow();
        (s.contexts.clone(), s.problem.clone())
    };
    let Some(listed) = listed else {
        words(
            scene,
            [x + 18.0, y + 12.0, w - 36.0, 18.0],
            READING,
            12.0,
            second,
            Weight::Regular,
        );
        return;
    };
    if listed.is_empty() {
        let wide = (w - 32.0).min(440.0);
        let centred = |scene: &mut UiScene, top: f32, value: &str, size, color, weight| {
            let width = kit::text_width_w(value, size, weight) + 4.0;
            let rect = [x + (w - width) * 0.5, top, width, 20.0];
            words(scene, rect, value, size, color, weight);
        };
        let top = y + (h * 0.3).min(160.0);
        centred(
            scene,
            top,
            none_title(app),
            14.0,
            colors.text,
            Weight::Semibold,
        );
        let mut lines = kit::wrap_lines(NONE_DETAIL, wide, 12.0, 4);
        lines.extend(
            problem
                .iter()
                .flat_map(|p| kit::wrap_lines(p, wide, 12.0, 4)),
        );
        for (i, line) in lines.iter().enumerate() {
            let top = top + 26.0 + i as f32 * 18.0;
            centred(scene, top, line, 12.0, second, Weight::Regular);
        }
        return;
    }
    let labels = labels(app);
    let at = places(app, area);
    if let Some(list) = at.list {
        draw_list(app, scene, &at, list, &labels, colors);
    }
    if let Some(panel) = at.panel {
        if at.list.is_some() {
            scene.shape(UiShape {
                rect: [panel[0], panel[1], 0.5, panel[3]],
                fill: tokens::line(colors.dark),
                ..UiShape::default()
            });
        }
        draw_panel(app, scene, &at, panel, &labels, colors);
    }
}

// ---------------------------------------------------------------- input

fn redraw(app: &mut App) {
    app.force_dirty = true;
    if let Some(window) = &app.window {
        window.request_redraw();
    }
}

/// A search moves the list to its top and lets the first match be chosen.
fn follow_search(app: &App) {
    let query = app.cx_view_query().to_owned();
    let mut state = app.cx.kube.0.borrow_mut();
    if state.query == query {
        return;
    }
    // A search is a newer choice than the context chosen before it.
    if !crate::app::form::trim_spaces(&query).is_empty() || chosen_is_gone(&state) {
        state.selected = None;
    }
    state.query = query;
    state.list_first = 0.0;
    state.focus = Focus::List;
}

fn choose(app: &App, name: &str) {
    let mut state = app.cx.kube.0.borrow_mut();
    // An unusable context is listed and nothing more.
    let usable = state.contexts.iter().flatten();
    if !usable
        .filter(|c| c.unusable.is_none())
        .any(|c| c.name == name)
    {
        return;
    }
    if state.selected.as_deref() != Some(name) {
        state.selected = Some(name.to_owned());
        state.typed = None;
        state.error = None;
        state.pod = 0;
        state.kept_pod = None;
        state.scroll = 0.0;
    }
    state.suggesting = None;
}

fn focus_on(app: &App, focus: Focus) {
    let mut state = app.cx.kube.0.borrow_mut();
    state.focus = focus;
    state.suggesting = None;
}

/// The namespace to use, when the field holds one; else the rule shows and is said, the field
/// has the keyboard and nothing is asked.
fn checked_namespace(app: &mut App, context: &Context) -> Option<String> {
    let value = namespace(app, context);
    let ok = pods::namespace_ok(&value);
    app.cx.kube.0.borrow_mut().error = (!ok).then_some(NAMESPACE_RULE);
    if !ok {
        focus_on(app, Focus::Namespace);
        app.announce(NAMESPACE_RULE.to_owned());
    }
    ok.then_some(value)
}

/// Whether `value` is another namespace than the one the context uses by itself (its own, or
/// `default` when it sets none). Only then is it sent: Core takes an override only for a context
/// that names its cluster and user.
fn chosen_namespace(context: &Context, value: &str) -> bool {
    context.namespace.as_deref().unwrap_or("default") != value
}

fn open_shell(app: &mut App, split: bool) {
    let Some(context) = selected(app) else {
        return;
    };
    let Some(namespace) = checked_namespace(app, &context) else {
        redraw(app);
        return;
    };
    let mut params = json!({"context": context.name});
    if chosen_namespace(&context, &namespace) {
        params["namespace"] = json!(namespace);
    }
    if split {
        params["dir"] = json!("right");
    } else {
        params["tab"] = json!(true);
    }
    launch_once(app, "kube.open_pane", params);
}

/// Asks for `action` unless the very same is out already.
fn launch_once(app: &mut App, action: &str, params: Value) {
    if let Some(asked) = app.cx.once.begin(action, &params.to_string(), Value::Null) {
        launch_asked(app, action, params, asked);
    }
}

/// One read of the selected namespace's pods, unless one is on its way.
fn load(app: &mut App) {
    let Some(context) = selected(app) else {
        return;
    };
    let Some(namespace) = checked_namespace(app, &context) else {
        redraw(app);
        return;
    };
    let n = super::requests::next();
    {
        let mut state = app.cx.kube.0.borrow_mut();
        if state.loading.is_some() {
            return;
        }
        state.loading = Some((context.name.clone(), namespace.clone(), n));
        if matches!(state.focus, Focus::Pods(_)) {
            state.focus = Focus::Load;
        }
    }
    launch_asked(
        app,
        "kube.pods",
        json!({"context": context.name, "namespace": namespace}),
        super::requests::tag("pods", n),
    );
    redraw(app);
}

fn run(app: &mut App, act: Act, split: bool) {
    let Some(context) = selected(app) else {
        return;
    };
    let Some(read) = listed(app, &context) else {
        return;
    };
    let pod = app.cx.kube.0.borrow().pod;
    let Some(row) = read.rows.get(pod) else {
        return;
    };
    if !row.usable {
        app.failed("Couldn\u{2019}t use that pod", crate::app::panels::UNSHOWN);
        return;
    }
    let shown = pods::View {
        context: read.context.clone(),
        namespace: read.namespace.clone(),
    };
    if act == Act::Forward {
        let mut form = pods::forward_form(&shown, &row.name);
        form.description = Some(FORWARD_HELP.to_owned());
        app.cx_keep_under();
        app.form = Some(form);
        app.set_overlay(Overlay::Palette);
        return;
    }
    let named = pods::Row {
        name: row.name.clone(),
    };
    if let Some((name, params)) = pods::pane_call(&shown, &named, act, !split) {
        // The new pane would be hidden under the view.
        app.cx_close();
        launch_once(app, name, params);
    }
}

/// The focus stops Tab goes through in the panel.
fn stops(app: &App) -> Vec<Focus> {
    let mut out = vec![Focus::List];
    let Some(context) = selected(app) else {
        return out;
    };
    out.extend([Focus::Namespace, Focus::Open, Focus::Load]);
    let chosen = app.cx.kube.0.borrow().pod != NO_POD;
    if chosen && listed(app, &context).is_some_and(|p| !p.rows.is_empty()) {
        out.extend((0..pods::ACTS.len()).map(Focus::Pods));
    }
    out
}

fn move_context(app: &App, down: bool) {
    let contexts: Vec<Context> = shown(app)
        .into_iter()
        .filter(|c| c.unusable.is_none())
        .collect();
    if contexts.is_empty() {
        return;
    }
    let at = selected(app).and_then(|c| contexts.iter().position(|o| o.name == c.name));
    // With nothing chosen an arrow chooses.
    let next = match at {
        Some(at) if down => (at + 1).min(contexts.len() - 1),
        Some(at) => at.saturating_sub(1),
        None => 0,
    };
    choose(app, &contexts[next].name);
    // The list's own place of it, unusable rows included.
    let next = shown(app)
        .iter()
        .position(|c| c.name == contexts[next].name && c.unusable.is_none())
        .unwrap_or(next);
    let area = app.cx.kube.0.borrow().area;
    let under = places(app, area)
        .list
        .map_or(34.0, |list| rows_top(app, list[2]));
    let mut state = app.cx.kube.0.borrow_mut();
    let room = (state.area[3] - under).max(ROW);
    let top = next as f32 * ROW;
    state.list_first = state.list_first.clamp((top + ROW - room).max(0.0), top);
}

fn move_pod(app: &App, down: bool) {
    let Some(context) = selected(app) else {
        return;
    };
    let count = listed(app, &context).map_or(0, |p| p.rows.len());
    if count == 0 {
        return;
    }
    let area = app.cx.kube.0.borrow().area;
    let below = places(app, area).below;
    let mut state = app.cx.kube.0.borrow_mut();
    state.pod = match state.pod {
        NO_POD => 0,
        at if down => (at + 1).min(count - 1),
        at => at.saturating_sub(1),
    };
    let room = (area[1] + area[3] - below).max(POD);
    let top = state.pod as f32 * POD;
    state.scroll = state.scroll.clamp((top + POD - room).max(0.0), top);
}

/// Opens the suggestions with the first lit.
fn open_suggestions(app: &App) {
    let first = selected(app).and_then(|c| suggestions(app, &c).into_iter().next());
    app.cx.kube.0.borrow_mut().suggesting = first.map(|s| s.0);
}

fn suggest_key(app: &mut App, key: &WinitKey) -> bool {
    let Some(lit) = app.cx.kube.0.borrow().suggesting.clone() else {
        return false;
    };
    let Some(context) = selected(app) else {
        return false;
    };
    let all = suggestions(app, &context);
    // A lit name that is no longer offered: nothing is lit until an arrow lights one.
    let at = all.iter().position(|s| s.0 == lit);
    let name = |at: usize| all.get(at).map(|s| s.0.clone());
    let last = all.len().saturating_sub(1);
    let next = match key {
        WinitKey::Named(NamedKey::ArrowDown) => name(at.map_or(0, |at| (at + 1).min(last))),
        WinitKey::Named(NamedKey::ArrowUp) => name(at.map_or(last, |at| at.saturating_sub(1))),
        WinitKey::Named(NamedKey::Enter) => {
            pick(app, at.and_then(name));
            return true;
        }
        WinitKey::Named(NamedKey::Escape) => None,
        _ => return false,
    };
    app.cx.kube.0.borrow_mut().suggesting = next;
    redraw(app);
    true
}

fn pick(app: &mut App, name: Option<String>) {
    let context = selected(app).map(|c| c.name);
    {
        let mut state = app.cx.kube.0.borrow_mut();
        state.suggesting = None;
        state.error = None;
        if let Some(picked) = context.zip(name) {
            state.typed = Some(picked);
        }
    }
    redraw(app);
}

fn activate(app: &mut App, focus: Focus, split: bool) {
    match focus {
        Focus::Load => load(app),
        Focus::Pods(k) => run(app, pods::ACTS[k.min(2)], split),
        Focus::List | Focus::Namespace | Focus::Open => open_shell(app, split),
    }
}

pub(super) fn key(app: &mut App, _page: Page, key: &WinitKey) -> bool {
    follow_search(app);
    if suggest_key(app, key) {
        return true;
    }
    let focus = app.cx.kube.0.borrow().focus;
    let shift = app.modifiers.shift_key();
    let split = app.modifiers.alt_key();
    match key {
        WinitKey::Named(NamedKey::Tab) => {
            let all = stops(app);
            let at = all.iter().position(|f| *f == focus).unwrap_or(0);
            let next = if shift {
                at.checked_sub(1)
            } else {
                Some(at + 1).filter(|n| *n < all.len())
            };
            app.cx.kube.0.borrow_mut().ring = true;
            // Past either end the view's own columns are next.
            let Some(next) = next else {
                focus_on(app, Focus::List);
                return false;
            };
            focus_on(app, all[next]);
        }
        WinitKey::Named(side @ (NamedKey::ArrowDown | NamedKey::ArrowUp)) => {
            let down = *side == NamedKey::ArrowDown;
            app.cx.kube.0.borrow_mut().ring = true;
            match focus {
                Focus::List => move_context(app, down),
                Focus::Pods(_) => move_pod(app, down),
                Focus::Namespace if down => open_suggestions(app),
                // With no pod chosen, an arrow from the buttons above the list chooses one.
                Focus::Open | Focus::Load if app.cx.kube.0.borrow().pod == NO_POD => {
                    app.cx.kube.0.borrow_mut().pod = 0;
                    focus_on(app, Focus::Pods(0));
                }
                _ => {}
            }
        }
        WinitKey::Named(NamedKey::Enter) => activate(app, focus, split),
        // Space presses the button that has the keyboard; elsewhere it is typed.
        WinitKey::Named(NamedKey::Space)
            if matches!(focus, Focus::Open | Focus::Load | Focus::Pods(_)) =>
        {
            activate(app, focus, split);
        }
        WinitKey::Named(NamedKey::Backspace) if focus == Focus::Namespace => {
            let Some(context) = selected(app) else {
                return true;
            };
            let mut value = namespace(app, &context);
            value.pop();
            let mut state = app.cx.kube.0.borrow_mut();
            state.typed = Some((context.name, value));
            state.error = None;
        }
        WinitKey::Named(NamedKey::Escape) if focus != Focus::List => {
            focus_on(app, Focus::List);
        }
        _ => return false,
    }
    redraw(app);
    true
}

/// Typed or pasted text, for the namespace field. False leaves it to the header's search.
pub(super) fn text(app: &mut App, line: &str) -> bool {
    if app.cx.kube.0.borrow().focus != Focus::Namespace {
        return false;
    }
    let Some(context) = selected(app) else {
        return false;
    };
    // The first key replaces the value the field started with.
    let typed_here = app
        .cx
        .kube
        .0
        .borrow()
        .typed
        .as_ref()
        .is_some_and(|t| t.0 == context.name);
    let fresh = !typed_here;
    let mut value = if fresh {
        String::new()
    } else {
        namespace(app, &context)
    };
    // All of an insert or none of it: a cut namespace would name another one.
    let fits = value.chars().count() + line.chars().count() <= 63;
    if fits {
        value.push_str(line);
    }
    let mut state = app.cx.kube.0.borrow_mut();
    state.typed = Some((context.name, value));
    state.error = (!fits).then_some(NAMESPACE_RULE);
    state.suggesting = None;
    drop(state);
    redraw(app);
    true
}

pub(super) fn click(app: &mut App, _page: Page, point: [f32; 2]) -> bool {
    follow_search(app);
    let area = app.cx.kube.0.borrow().area;
    let at = places(app, area);
    app.cx.kube.0.borrow_mut().ring = false;
    let suggesting = app.cx.kube.0.borrow().suggesting.is_some();
    if suggesting {
        let picked = at.suggest.iter().find(|(_, r)| contains(*r, point));
        let name = picked.and_then(|(i, _)| {
            let context = selected(app)?;
            suggestions(app, &context).get(*i).map(|s| s.0.clone())
        });
        let used = name.is_some();
        pick(app, name);
        if used {
            return true;
        }
    }
    let inside = |r: UiRect| r[2] > 0.0 && contains(r, point);
    if let Some((i, _)) = at.rows.iter().find(|(_, r)| inside(*r)) {
        if let Some(context) = shown(app).get(*i).filter(|c| c.unusable.is_none()) {
            choose(app, &context.name);
            // A narrow page slides to the panel.
            focus_on(
                app,
                if at.panel.is_none() {
                    Focus::Open
                } else {
                    Focus::List
                },
            );
        }
    } else if inside(at.field) {
        focus_on(app, Focus::Namespace);
        open_suggestions(app);
    } else if inside(at.open) {
        focus_on(app, Focus::Open);
        open_shell(app, app.modifiers.alt_key());
    } else if inside(at.load) {
        focus_on(app, Focus::Load);
        load(app);
    } else if let Some(k) = at.buttons.iter().position(|r| inside(*r)) {
        focus_on(app, Focus::Pods(k));
        run(app, pods::ACTS[k], app.modifiers.alt_key());
    } else if let Some((i, _)) = at.pods.iter().find(|(_, r)| inside(*r)) {
        app.cx.kube.0.borrow_mut().pod = *i;
        focus_on(app, Focus::Pods(0));
    } else {
        return false;
    }
    redraw(app);
    true
}

/// After the wheel the selected context and pod are ones that show: Return opens a shell in the
/// context and acts on the pod.
fn keep_lit_in_view(app: &App) {
    let area = app.cx.kube.0.borrow().area;
    let at = places(app, area);
    let contexts = shown(app);
    let under = at.list.map_or(34.0, |list| rows_top(app, list[2]));
    let (list_first, scroll, pod) = {
        let state = app.cx.kube.0.borrow();
        (state.list_first, state.scroll, state.pod)
    };
    // The whole rows of `height` that show in `room` after scrolling `by`.
    let window = |by: f32, room: f32, height: f32| {
        let first = (by / height - 0.01).ceil().max(0.0) as usize;
        let past = ((by + room) / height + 0.01).floor().max(0.0) as usize;
        (first, past.max(first + 1))
    };
    if at.list.is_some() {
        let here = selected(app).map(|c| c.name);
        let lit = contexts.iter().position(|c| is_here(c, here.as_deref()));
        let (first, past) = window(list_first, (area[3] - under).max(ROW), ROW);
        let next = lit.filter(|i| !(first..past).contains(i)).and_then(|i| {
            contexts
                .iter()
                .enumerate()
                .filter(|(n, c)| (first..past).contains(n) && c.unusable.is_none())
                .min_by_key(|(n, _)| n.abs_diff(i))
        });
        if let Some((_, context)) = next {
            choose(app, &context.name);
        }
    }
    let (first, past) = window(scroll, (area[1] + area[3] - at.below).max(POD), POD);
    let count = selected(app)
        .and_then(|c| listed(app, &c))
        .map_or(0, |p| p.rows.len());
    if count > 0 && pod != NO_POD {
        app.cx.kube.0.borrow_mut().pod = pod.clamp(first, past - 1).min(count - 1);
    }
}

pub(super) fn wheel(app: &mut App, _page: Page, delta: MouseScrollDelta) -> bool {
    let travel = match delta {
        MouseScrollDelta::LineDelta(_, y) => -y * 40.0,
        MouseScrollDelta::PixelDelta(p) => -(p.y as f32) / app.scale,
    };
    if !travel.is_finite() {
        return true;
    }
    let area = app.cx.kube.0.borrow().area;
    let at = places(app, area);
    let pointer = app.logical_pointer();
    let count = shown(app).len();
    let pods = selected(app)
        .and_then(|c| listed(app, &c))
        .map_or(0, |p| p.rows.len() + 1);
    // Before the state is borrowed to write: it reads the state too.
    let under = at.list.map_or(34.0, |list| rows_top(app, list[2]));
    {
        let mut state = app.cx.kube.0.borrow_mut();
        if at.panel.is_some_and(|r| contains(r, pointer)) {
            let most = (pods as f32 * POD - (area[1] + area[3] - at.below)).max(0.0);
            state.scroll = (state.scroll + travel).clamp(0.0, most);
        } else {
            let most = (count as f32 * ROW - (area[3] - under)).max(0.0);
            state.list_first = (state.list_first + travel).clamp(0.0, most);
        }
    }
    redraw(app);
    keep_lit_in_view(app);
    true
}
