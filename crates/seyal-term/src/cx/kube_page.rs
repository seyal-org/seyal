//! The Kubernetes page of the Connections view: the contexts of the person's kubeconfig, and for
//! the selected one a shell on it and, when asked, its pods.
//!
//! The contexts are the `kube.contexts` the view asks when it opens (Core reads the kubeconfig
//! through the person's kubectl; no cluster is called). A cluster is asked only by a press of
//! Show Pods or Refresh (`kube.pods`), or by opening the namespace picker (`kube.namespaces`).
//! Nothing polls. Shell, Logs and Forward… are Core's typed actions on the selected pod.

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
use crate::app::field_editor::{Line, LineKey};
use crate::app::gpu::{UiShape, UiText};
use crate::app::kit::{self, ButtonKind, ButtonState, Weight};
use crate::app::text_edit::{EditCommand, Face, TextEditState};
use crate::app::tokens;

#[path = "kube_a11y.rs"]
mod a11y;
#[path = "kube_choice.rs"]
mod choice;
#[path = "kube_labels.rs"]
mod env_labels;
#[path = "kube_places.rs"]
mod layout;
#[path = "kube_namespaces.rs"]
mod namespaces;
#[path = "kube_draw.rs"]
mod paint;
pub(super) use a11y::keys as a11y_keys;
pub(super) use a11y::{accessible, accessible_click};
use choice::{chosen_is_gone, own_namespace, selected, shown};
use env_labels::{labels, take_labels};
pub(super) use env_labels::{refresh, tick};
use layout::{Places, places};
#[cfg(test)]
use namespaces::suggestions;
use namespaces::{open_suggestions, suggest_key};
use paint::{draw_list, draw_panel};
#[cfg(test)]
#[path = "kube_page_tests.rs"]
pub(in crate::app) mod tests;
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
const POD: f32 = 52.0;
const PANEL: f32 = 508.0;
const PANEL_SHARE: f32 = 0.52;
/// Under this width the page shows the list or the panel, not both.
const ONE_COLUMN: f32 = 640.0;
const INPUT: f32 = 34.0;
const SMALL: f32 = 28.0;

/// The part of the page that has the keyboard.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Focus {
    #[default]
    List,
    Namespace,
    Open,
    Load,
    /// The choice between all the pods and the ones in trouble.
    Filter,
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
    namespace_edit: Option<(String, TextEditState)>,
    namespace_read: Option<(String, namespaces::Read)>,
    error: Option<&'static str>,
    /// The lit namespace of the open suggestions, by name.
    suggesting: Option<namespaces::Choice>,
    pods: Option<Pods>,
    /// The context, namespace and request number a read is on its way for.
    loading: Option<(String, String, u64)>,
    /// The lit pod's row; [`NO_POD`] when the one chosen is gone.
    pod: usize,
    /// Only the pods in trouble are listed.
    problems_only: bool,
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

pub(super) fn reset(app: &mut App) {
    let mut state = app.cx.kube.0.borrow_mut();
    let fresh = Inner {
        #[cfg(test)]
        stub: state.stub.take(),
        ..Inner::default()
    };
    *state = fresh;
}

// ---------------------------------------------------------------- what Core says

pub(super) fn take_contexts(app: &App, value: &Value) {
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
        state.namespace_read = None;
    }
    state.problem = problem;
    state.recent = recent;
}

/// An action answered. True when it was this page's own read, which says its failure itself.
pub(super) fn answered(app: &mut App, name: &str, value: &Value) -> bool {
    if name == "connections.environments" {
        return take_labels(app, value);
    }
    if name == namespaces::ACTION {
        return namespaces::answered(app, value);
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

/// The rows that are listed: all of them, or only the pods in trouble.
fn visible(rows: &[PageRow], problems_only: bool) -> impl Iterator<Item = &PageRow> {
    rows.iter().filter(move |r| !problems_only || r.problem)
}

/// The selection stays with its pod, not with its row number: one that is gone leaves nothing
/// chosen.
fn keep_pod(state: &mut Inner, read: &Pods) {
    let before = state
        .pods
        .as_ref()
        .filter(|p| p.context == read.context && p.namespace == read.namespace);
    let same = before.is_some();
    let only = state.problems_only;
    let lit = before.and_then(|p| visible(&p.rows, only).nth(state.pod));
    let was = lit.map(|r| r.name.clone()).or(state.kept_pod.take());
    if read.problem.is_some() {
        state.kept_pod = was.filter(|_| same);
        return;
    }
    state.pod = match was.filter(|_| same) {
        Some(name) => visible(&read.rows, only)
            .position(|r| r.name == name)
            .unwrap_or(NO_POD),
        None if same && state.pod == NO_POD => NO_POD,
        None if state.pod == NO_POD => 0,
        None => state
            .pod
            .min(visible(&read.rows, only).count().saturating_sub(1)),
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
        Some(mut read) => {
            let only = app.cx.kube.0.borrow().problems_only;
            if only {
                read.rows = visible(&read.rows, true).cloned().collect();
            }
            Shown::Listed(read)
        }
    }
}

/// How many pods were read, and how many of them are in trouble; none before a read.
fn pod_counts(app: &App, context: &Context) -> Option<(usize, usize)> {
    let read = last_read(app, context).filter(|p| p.problem.is_none())?;
    Some((
        read.rows.len(),
        read.rows.iter().filter(|r| r.problem).count(),
    ))
}

/// The words of the two choices of the filter.
fn filter_words(all: usize, problems: usize) -> [String; 2] {
    [format!("All {all}"), format!("Problems {problems}")]
}

/// What is said when the filter leaves no pod.
fn empty_list(pods: &Pods, problems_only: bool) -> String {
    match (problems_only, pods.omitted > 0) {
        (true, true) => "No problems among the pods shown.".to_owned(),
        (true, false) => format!("No pod has a problem in namespace {}.", pods.namespace),
        (false, true) => "No pods to show from this read.".to_owned(),
        (false, false) => no_pods(&pods.namespace),
    }
}

/// Shows all the pods, or only those in trouble. The pod chosen stays chosen when it is still
/// listed.
fn set_filter(app: &App, problems_only: bool) {
    let mut state = app.cx.kube.0.borrow_mut();
    if state.problems_only == problems_only {
        return;
    }
    let was = state
        .pods
        .as_ref()
        .and_then(|p| visible(&p.rows, state.problems_only).nth(state.pod))
        .map(|r| r.name.clone());
    state.problems_only = problems_only;
    state.scroll = 0.0;
    state.pod = match (&state.pods, was) {
        (Some(p), Some(name)) => visible(&p.rows, problems_only)
            .position(|r| r.name == name)
            .unwrap_or(0),
        _ => 0,
    };
    state.kept_pod = None;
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
    pods::state_line(row)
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
    state.suggesting = None;
    state.namespace_read = None;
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
        state.namespace_edit = None;
        state.namespace_read = None;
        state.error = None;
        state.pod = 0;
        state.kept_pod = None;
        state.scroll = 0.0;
    }
    state.suggesting = None;
}

const NAMESPACE_LIMIT: usize = 63;
const NAMESPACE_LENGTH: &str = "A namespace can have at most 63 characters.";
const NAMESPACE_FACE: Face = Face {
    size: 13.0,
    mono: true,
};

fn namespace_area([x, y, w, h]: UiRect) -> UiRect {
    [x + 11.0, y, (w - namespaces::CHEVRON - 11.0).max(0.0), h]
}

fn namespace_editor<'a>(
    state: &'a mut Inner,
    context: &Context,
    value: &mut String,
) -> &'a mut TextEditState {
    let (name, edit) = state.namespace_edit.get_or_insert_with(Default::default);
    if *name != context.name {
        name.clone_from(&context.name);
        *edit = TextEditState::default();
        edit.apply(value, EditCommand::SelectAll, 4 * NAMESPACE_LIMIT);
    }
    edit
}

pub(super) fn namespace_focused(app: &App) -> bool {
    app.cx.kube.0.borrow().focus == Focus::Namespace
}

pub(super) fn focus_search(app: &App) {
    focus_on(app, Focus::List);
}

fn focus_on(app: &App, focus: Focus) {
    if focus == Focus::Namespace
        && let Some(context) = selected(app)
    {
        let mut value = namespace(app, &context);
        namespace_editor(&mut app.cx.kube.0.borrow_mut(), &context, &mut value);
    }
    let mut state = app.cx.kube.0.borrow_mut();
    state.focus = focus;
    state.suggesting = None;
}

/// The namespace to use, when the field holds one; else the rule shows and is said, the field
/// has the keyboard and nothing is asked.
fn checked_namespace(app: &mut App, context: &Context) -> Option<String> {
    let value = namespace(app, context);
    let error = if value.chars().count() > NAMESPACE_LIMIT {
        Some(NAMESPACE_LENGTH)
    } else {
        (!pods::namespace_ok(&value)).then_some(NAMESPACE_RULE)
    };
    app.cx.kube.0.borrow_mut().error = error;
    if let Some(why) = error {
        focus_on(app, Focus::Namespace);
        app.announce(why.to_owned());
    }
    error.is_none().then_some(value)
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
    if pod_counts(app, &context).is_some_and(|(all, _)| all > 0) {
        out.push(Focus::Filter);
    }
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

fn activate(app: &mut App, focus: Focus, split: bool) {
    match focus {
        Focus::Load => load(app),
        Focus::Filter => {
            let only = !app.cx.kube.0.borrow().problems_only;
            set_filter(app, only);
        }
        Focus::Pods(k) => run(app, pods::ACTS[k.min(2)], split),
        Focus::List | Focus::Namespace | Focus::Open => open_shell(app, split),
    }
}

fn namespace_key(app: &mut App, key: &WinitKey) -> bool {
    let Some(context) = selected(app) else {
        return false;
    };
    let mut value = namespace(app, &context);
    let selected = namespace_editor(&mut app.cx.kube.0.borrow_mut(), &context, &mut value)
        .selection(&value)
        .map(|range| value[range].to_owned());
    let Some(edit) = app.line_key(key, selected) else {
        return false;
    };
    match edit {
        LineKey::Edit(command) => {
            let before = value.clone();
            let mut state = app.cx.kube.0.borrow_mut();
            namespace_editor(&mut state, &context, &mut value).apply(
                &mut value,
                command,
                4 * NAMESPACE_LIMIT,
            );
            if value != before {
                state.typed = Some((context.name, value));
                state.error = None;
                state.suggesting = None;
            }
        }
        LineKey::Paste(text) => app.cx_text(&text),
        LineKey::Consumed => {}
    }
    redraw(app);
    true
}

/// ⌘K and a right press on pod `index`: its menu, the same list for both (`row_menu.rs`).
fn open_pod_menu(app: &mut App, index: usize) -> bool {
    let Some(context) = selected(app) else {
        return false;
    };
    let Some(read) = listed(app, &context) else {
        return false;
    };
    let Some(row) = read.rows.get(index).filter(|row| row.usable) else {
        return false;
    };
    let menu = crate::app::panel_ctl::row_menu::pod_menu(&row.name, index);
    app.cx.kube.0.borrow_mut().pod = index;
    app.cx_keep_under();
    app.open_window_menu(menu);
    true
}

/// Runs a pod menu's item (`pod.shell`, `pod.logs`, `pod.forward`) on pod `index`.
pub(in crate::app) fn run_pod_action(app: &mut App, index: usize, pod: &str, item: &str) {
    // The pod the menu was about, by name: the list may have been read again since.
    let at = selected(app)
        .and_then(|context| listed(app, &context))
        .and_then(|read| {
            read.rows
                .get(index)
                .filter(|row| row.name == pod)
                .map(|_| index)
                .or_else(|| read.rows.iter().position(|row| row.name == pod))
        });
    let Some(index) = at else {
        app.failed(
            "Couldn\u{2019}t use that pod",
            "The list changed. Choose the pod again.",
        );
        return;
    };
    app.cx.kube.0.borrow_mut().pod = index;
    let act = match item {
        "pod.shell" => Act::Shell,
        "pod.logs" => Act::Logs,
        _ => Act::Forward,
    };
    run(app, act, false);
}

/// A right press at `point`: on a pod row, its menu.
pub(super) fn right_click(app: &mut App, point: [f32; 2]) -> bool {
    let area = app.cx.kube.0.borrow().area;
    let at = places(app, area);
    match at.pod_at(point) {
        Some(index) => {
            focus_on(app, Focus::Pods(0));
            open_pod_menu(app, index)
        }
        None => false,
    }
}

pub(super) fn key(app: &mut App, _page: Page, key: &WinitKey) -> bool {
    follow_search(app);
    if suggest_key(app, key) {
        return true;
    }
    let focus = app.cx.kube.0.borrow().focus;
    if focus == Focus::Namespace && namespace_key(app, key) {
        return true;
    }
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
                Focus::Open | Focus::Load | Focus::Filter
                    if app.cx.kube.0.borrow().pod == NO_POD =>
                {
                    app.cx.kube.0.borrow_mut().pod = 0;
                    focus_on(app, Focus::Pods(0));
                }
                _ => {}
            }
        }
        WinitKey::Named(NamedKey::Enter) => activate(app, focus, split),
        // Space presses the button that has the keyboard; elsewhere it is typed.
        WinitKey::Named(NamedKey::Space)
            if matches!(
                focus,
                Focus::Open | Focus::Load | Focus::Filter | Focus::Pods(_)
            ) =>
        {
            activate(app, focus, split);
        }
        // The choice of the filter: left is all, right is the pods in trouble.
        WinitKey::Named(side @ (NamedKey::ArrowLeft | NamedKey::ArrowRight))
            if focus == Focus::Filter =>
        {
            set_filter(app, *side == NamedKey::ArrowRight);
        }
        // The pod's own actions, by letter, on the pod that has the keyboard.
        WinitKey::Character(letter)
            if matches!(focus, Focus::Pods(_))
                && !app.modifiers.control_key()
                && !app.modifiers.super_key()
                && !app.modifiers.alt_key() =>
        {
            match letter.to_lowercase().as_str() {
                "s" => run(app, Act::Shell, false),
                "l" => run(app, Act::Logs, false),
                "f" => run(app, Act::Forward, false),
                _ => return false,
            }
        }
        _ if app.is_actions_key(key) && matches!(focus, Focus::Pods(_)) => {
            let pod = app.cx.kube.0.borrow().pod;
            return pod != NO_POD && open_pod_menu(app, pod);
        }
        WinitKey::Named(NamedKey::Escape) if focus != Focus::List => {
            focus_on(app, Focus::List);
        }
        _ => return false,
    }
    redraw(app);
    true
}

fn replace_namespace(app: &App, context: &Context, mut value: String, line: &str) {
    if line.is_empty() {
        return;
    }
    let before = value.clone();
    let mut state = app.cx.kube.0.borrow_mut();
    let fits = namespace_editor(&mut state, context, &mut value).insert_chars(
        &mut value,
        line,
        NAMESPACE_LIMIT,
    );
    state.error = (!fits).then_some(NAMESPACE_LENGTH);
    if fits && value != before {
        state.typed = Some((context.name.clone(), value));
    }
    state.suggesting = None;
}

/// Typed or pasted text, for the namespace field. False leaves it to the header's search.
pub(super) fn text(app: &mut App, line: &str) -> bool {
    if !namespace_focused(app) {
        return false;
    }
    let Some(context) = selected(app) else {
        return false;
    };
    replace_namespace(app, &context, namespace(app, &context), line);
    redraw(app);
    true
}

fn point_namespace(app: &mut App, rect: UiRect, x: f32) {
    let Some(context) = selected(app) else {
        return;
    };
    let mut value = namespace(app, &context);
    let mut state = app.cx.kube.0.borrow_mut();
    let edit = namespace_editor(&mut state, &context, &mut value);
    let at = Line {
        text: &value,
        edit,
        preedit: Some(&app.preedit),
    }
    .hit_face(namespace_area(rect), NAMESPACE_FACE, x);
    edit.with_editor(&mut value, false, 4 * NAMESPACE_LIMIT, |editor| {
        editor.point(at, false, app.modifiers.shift_key());
    });
}

pub(super) fn click(app: &mut App, _page: Page, point: [f32; 2]) -> bool {
    follow_search(app);
    let area = app.cx.kube.0.borrow().area;
    let at = places(app, area);
    app.cx.kube.0.borrow_mut().ring = false;
    let chevron = namespaces::chevron_area(at.field);
    if chevron[2] > 0.0 && contains(chevron, point) {
        namespaces::toggle(app);
        redraw(app);
        return true;
    }
    let suggesting = app.cx.kube.0.borrow().suggesting.is_some();
    if suggesting {
        let picked = at.suggest.iter().find(|(_, r)| contains(*r, point));
        let choice = picked.and_then(|(i, _)| {
            let context = selected(app)?;
            namespaces::choices(app, &context)
                .get(*i)
                .map(|s| s.0.clone())
        });
        let used = choice.is_some();
        namespaces::activate(app, choice);
        if used {
            return true;
        }
    }
    let inside = |r: UiRect| r[2] > 0.0 && contains(r, point);
    if let Some(i) = at.context_at(point) {
        if let Some(context) = shown(app).get(i).filter(|c| c.unusable.is_none()) {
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
        point_namespace(app, at.field, point[0]);
        open_suggestions(app);
    } else if inside(at.open) {
        focus_on(app, Focus::Open);
        open_shell(app, app.modifiers.alt_key());
    } else if inside(at.load) {
        focus_on(app, Focus::Load);
        load(app);
    } else if let Some(k) = at.filter_at(point) {
        focus_on(app, Focus::Filter);
        set_filter(app, k == 1);
    } else if let Some(k) = at.pod_button_at(point) {
        focus_on(app, Focus::Pods(k));
        run(app, pods::ACTS[k], app.modifiers.alt_key());
    } else if let Some(i) = at.pod_at(point) {
        app.cx.kube.0.borrow_mut().pod = i;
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
    if at.suggest.iter().any(|(_, row)| contains(*row, pointer)) {
        if let Some(context) = selected(app) {
            namespaces::move_selection(
                app,
                &namespaces::choices(app, &context),
                (travel.abs() / namespaces::ROW_HEIGHT)
                    .ceil()
                    .copysign(travel) as isize,
            );
            redraw(app);
        }
        return true;
    }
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
