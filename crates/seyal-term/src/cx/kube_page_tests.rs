//! The Kubernetes page against a stand-in for Core: every call asked is recorded, so no test
//! runs kubectl.

use std::collections::HashMap;

use serde_json::{Value, json};
use winit::keyboard::{Key as WinitKey, ModifiersState, NamedKey};

use super::*;
use crate::app::backend::CallResult;
use crate::app::ui_tests::app_with_real_tabs;

#[derive(Default)]
pub(super) struct Stub {
    pub replies: HashMap<String, CallResult>,
    pub sent: Vec<(String, Value)>,
    pub launched: Vec<(String, Value)>,
}

impl Stub {
    pub(super) fn call(&mut self, name: &str, params: Value) -> CallResult {
        self.sent.push((name.to_owned(), params));
        self.replies.get(name).cloned().unwrap_or(Ok(Value::Null))
    }
}

/// Pods in plain words, the filter, the letters.
#[path = "kube_states_tests.rs"]
mod states;

const AREA: UiRect = [300.0, 90.0, 1000.0, 700.0];

fn contexts() -> Value {
    let day = 86_400_000;
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64);
    json!({"contexts": [
        {"name": "prod-eu", "cluster": "prod-eu-1", "namespace": "payments", "current": false},
        {"name": "staging-eu", "cluster": "staging-eu-1", "namespace": "payments",
         "current": false},
        {"name": "dev-local", "cluster": "kind", "namespace": null, "current": true}
    ], "omitted": 0, "recent": [
        {"context": "staging-eu", "namespace": "ledger", "last_ms": now - 5 * day},
        {"context": "staging-eu", "namespace": "web", "last_ms": now - 2 * day},
        {"context": "prod-eu", "namespace": "other", "last_ms": now}
    ]})
}

fn pods_reply() -> Value {
    let created = "2026-12-01T10:00:00Z";
    json!({"pods": [
        {"name": "api-x7k2p", "status": "Running", "ready": "2/2", "restarts": 0,
         "created": created},
        {"name": "cache-0", "status": "CrashLoopBackOff", "ready": "0/1", "restarts": 14,
         "created": created}
    ], "omitted": 120, "as_of": "14:20"})
}

fn app_with(contexts: Value) -> App {
    let (mut app, _) = app_with_real_tabs(1);
    app.viewport_size = (1488, 846);
    app.cell = (8.0, 16.0);
    app.reduced_motion = true;
    app.animations = false;
    let mut stub = Stub::default();
    stub.replies.insert(
        "connections.environments".to_owned(),
        Ok(json!({"labels": [
            {"name": "staging", "display": "staging", "protected": false,
             "contexts": ["staging-eu"]},
            {"name": "prod", "display": "prod", "protected": true, "contexts": ["prod-eu"]}
        ]})),
    );
    app.cx.kube.0.borrow_mut().stub = Some(stub);
    take_contexts(&app, &contexts);
    app.cx.kube.0.borrow_mut().area = AREA;
    look(&mut app);
    app
}

/// What a frame asks for while the page is up.
fn look(app: &mut App) {
    app.overlay = Overlay::ConnectionsView;
    app.cx.view.page = Page::Kubernetes;
    super::refresh(app);
    app.overlay = Overlay::None;
}

fn app() -> App {
    app_with(contexts())
}

fn said(app: &App) -> Vec<String> {
    accessible(app, Page::Kubernetes)
        .into_iter()
        .map(|r| r.1)
        .collect()
}

fn launched(app: &App) -> Vec<(String, Value)> {
    let state = app.cx.kube.0.borrow();
    state.stub.as_ref().unwrap().launched.clone()
}

fn press(app: &mut App, key: NamedKey) -> bool {
    super::key(app, Page::Kubernetes, &WinitKey::Named(key))
}

fn pick_context(app: &mut App, name: &str) {
    choose(app, name);
}

/// The panel is drawn, then `words` pressed where the layout put it.
fn click_at(app: &mut App, rect: UiRect) {
    let [x, y, w, h] = rect;
    assert!(super::click(
        app,
        Page::Kubernetes,
        [x + w * 0.5, y + h * 0.5]
    ));
}

#[test]
fn contexts_list_with_namespace_default_and_label() {
    let app = app();
    let all = said(&app);
    assert!(
        all.contains(&"prod-eu, namespace payments, prod, protected".to_owned()),
        "{all:?}"
    );
    assert!(all.contains(&"staging-eu, namespace payments, staging".to_owned()));
    assert!(all.contains(&"dev-local, namespace default, your default".to_owned()));
    // The current context is the one shown first.
    assert_eq!(selected(&app).unwrap().name, "dev-local");
}

#[test]
fn opening_the_page_asks_no_cluster() {
    let mut app = app();
    let mut scene = UiScene::default();
    draw(&app, &mut scene, Page::Kubernetes, AREA, None);
    said(&app);
    press(&mut app, NamedKey::ArrowDown);
    press(&mut app, NamedKey::ArrowUp);
    assert!(launched(&app).is_empty());
    let state = app.cx.kube.0.borrow();
    for (name, _) in &state.stub.as_ref().unwrap().sent {
        assert_eq!(name, "connections.environments");
    }
}

#[test]
fn show_pods_asks_once_and_refresh_asks_again() {
    let mut app = app();
    pick_context(&mut app, "staging-eu");
    let load = places(&app, AREA).load;
    click_at(&mut app, load);
    click_at(&mut app, load);
    let ask = (
        "kube.pods".to_owned(),
        json!({"context": "staging-eu", "namespace": "payments"}),
    );
    assert_eq!(
        launched(&app),
        std::slice::from_ref(&ask),
        "one read on its way"
    );
    assert!(answered(&mut app, "kube.pods", &pods_reply()));
    let refresh = places(&app, AREA).load;
    click_at(&mut app, refresh);
    assert_eq!(launched(&app), [ask.clone(), ask]);
}

#[test]
fn the_heading_says_when_it_was_asked() {
    let mut app = app();
    pick_context(&mut app, "staging-eu");
    assert!(said(&app).contains(&"Pods, heading".to_owned()));
    load(&mut app);
    answered(&mut app, "kube.pods", &pods_reply());
    let all = said(&app);
    let head = all
        .iter()
        .find(|w| w.starts_with("Pods, as of "))
        .expect("heading");
    assert_eq!(head, "Pods, as of 14:20, heading", "Core's local time");
    assert!(all.contains(&"and 120 more pods are not shown".to_owned()));
    // Another namespace has not been asked about.
    text_in_namespace(&mut app, "web");
    assert!(said(&app).contains(&"Pods, heading".to_owned()));
}

fn text_in_namespace(app: &mut App, value: &str) {
    focus_on(app, Focus::Namespace);
    app.modifiers = super::super::view::tests::primary_mod();
    assert!(key(app, Page::Kubernetes, &WinitKey::Character("a".into())));
    app.modifiers = ModifiersState::empty();
    assert!(text(app, value));
}

#[test]
fn namespace_click_selection_preedit_history_and_length_use_the_shared_editor() {
    let mut app = app();
    pick_context(&mut app, "staging-eu");
    let context = selected(&app).unwrap();
    app.overlay = Overlay::ConnectionsView;
    focus_on(&app, Focus::Namespace);
    assert!(text(&mut app, "staging-blue"));
    let field = places(&app, AREA).field;
    let [x, y, _, h] = namespace_area(field);
    assert!(click(&mut app, Page::Kubernetes, [x, y + h / 2.0]));
    // Clicking opens suggestions. Escape dismisses them without losing the point.
    assert!(press(&mut app, NamedKey::Escape));
    app.modifiers = ModifiersState::SHIFT;
    assert!(press(&mut app, NamedKey::ArrowRight));
    app.modifiers = ModifiersState::empty();
    app.preedit = "p".into();
    let mut scene = UiScene::default();
    draw(&app, &mut scene, Page::Kubernetes, AREA, None);
    assert!(scene.texts().iter().any(|text| text.text == "ptaging-blue"));
    assert!(scene.field_caret.unwrap()[0] > x);
    app.ime_commit("p".into());
    assert_eq!(namespace(&app, &context), "ptaging-blue");
    let primary = if cfg!(target_os = "macos") {
        ModifiersState::SUPER
    } else {
        ModifiersState::CONTROL
    };
    app.modifiers = primary;
    assert!(key(
        &mut app,
        Page::Kubernetes,
        &WinitKey::Character("z".into())
    ));
    assert_eq!(namespace(&app, &context), "staging-blue");
    app.modifiers |= ModifiersState::SHIFT;
    assert!(key(
        &mut app,
        Page::Kubernetes,
        &WinitKey::Character("z".into())
    ));
    assert_eq!(namespace(&app, &context), "ptaging-blue");
    app.modifiers = primary;
    assert!(key(
        &mut app,
        Page::Kubernetes,
        &WinitKey::Character("a".into())
    ));
    app.modifiers = ModifiersState::empty();
    assert!(text(&mut app, &"a".repeat(80)));
    assert_eq!(namespace(&app, &context), "ptaging-blue");
    assert_eq!(app.cx.kube.0.borrow().error, Some(NAMESPACE_LENGTH));
    assert!(
        said(&app)
            .iter()
            .any(|words| words.contains("at most 63 characters"))
    );
    assert!(text(&mut app, &"b".repeat(63)));
    assert_eq!(namespace(&app, &context), "b".repeat(63));
    assert!(app.cx.kube.0.borrow().error.is_none());
    assert!(launched(&app).is_empty());
}

#[test]
fn open_shell_uses_the_typed_namespace_and_rejects_a_bad_one() {
    let mut app = app();
    pick_context(&mut app, "staging-eu");
    assert!(press(&mut app, NamedKey::Enter));
    text_in_namespace(&mut app, "Web_1");
    press(&mut app, NamedKey::Enter);
    assert!(said(&app).contains(&format!("Namespace, invalid. {NAMESPACE_RULE}")));
    text_in_namespace(&mut app, "web");
    app.modifiers = ModifiersState::ALT;
    press(&mut app, NamedKey::Enter);
    app.modifiers = ModifiersState::empty();
    // Unset and untouched, the namespace is left to the context.
    pick_context(&mut app, "dev-local");
    focus_on(&app, Focus::List);
    press(&mut app, NamedKey::Enter);
    assert_eq!(
        launched(&app),
        [
            (
                "kube.open_pane".to_owned(),
                json!({"context": "staging-eu", "tab": true})
            ),
            (
                "kube.open_pane".to_owned(),
                json!({"context": "staging-eu", "namespace": "web", "dir": "right"})
            ),
            (
                "kube.open_pane".to_owned(),
                json!({"context": "dev-local", "tab": true})
            ),
        ]
    );
}

#[test]
fn recent_namespaces_are_suggested_newest_first() {
    let mut app = app();
    pick_context(&mut app, "staging-eu");
    let context = selected(&app).unwrap();
    let all = suggestions(&app, &context);
    let names: Vec<&str> = all.iter().map(|s| s.0.as_str()).collect();
    assert_eq!(names, ["payments", "web", "ledger"]);
    assert_eq!(all[1].1, "Used 2 days ago");
    focus_on(&app, Focus::Namespace);
    press(&mut app, NamedKey::ArrowDown);
    press(&mut app, NamedKey::ArrowDown);
    press(&mut app, NamedKey::Enter);
    assert_eq!(namespace(&app, &context), "web");
    assert!(launched(&app).is_empty(), "local choices run no command");
}

#[test]
fn shell_logs_and_forward_call_their_actions_for_the_selected_pod() {
    let mut app = app();
    pick_context(&mut app, "staging-eu");
    load(&mut app);
    answered(&mut app, "kube.pods", &pods_reply());
    focus_on(&app, Focus::Pods(0));
    press(&mut app, NamedKey::ArrowDown);
    press(&mut app, NamedKey::Enter);
    focus_on(&app, Focus::Pods(1));
    press(&mut app, NamedKey::Enter);
    let pod = json!({"context": "staging-eu", "namespace": "payments", "pod": "cache-0",
        "tab": true});
    let mut logs = pod.clone();
    logs["follow"] = json!(true);
    assert_eq!(
        launched(&app)[1..],
        [
            ("kube.exec_pane".to_owned(), pod),
            ("kube.logs_pane".to_owned(), logs)
        ]
    );
    focus_on(&app, Focus::Pods(2));
    press(&mut app, NamedKey::Enter);
    let form = app.form.as_ref().expect("the ports form");
    assert_eq!(form.description.as_deref(), Some(FORWARD_HELP));
    assert_eq!(form.preset["target"], "pod/cache-0");
    assert_eq!(form.preset["context"], "staging-eu");
}

#[test]
fn tab_goes_round_the_panel_and_then_leaves() {
    let mut app = app();
    pick_context(&mut app, "staging-eu");
    for want in [Focus::Namespace, Focus::Open, Focus::Load] {
        assert!(press(&mut app, NamedKey::Tab));
        assert_eq!(app.cx.kube.0.borrow().focus, want);
    }
    assert!(!press(&mut app, NamedKey::Tab));
}

#[test]
fn a_missing_kubectl_says_so() {
    let app = app_with(json!({"error": {"code": "invalid_state",
        "message": "kubectl was not found"}}));
    let all = said(&app);
    assert_eq!(all[1], format!("{NONE_TITLE}. {NONE_DETAIL}"));
    let none = app_with(json!({"contexts": []}));
    assert_eq!(said(&none)[1], format!("{NONE_TITLE}. {NONE_DETAIL}"));
}

#[test]
fn hostile_pod_and_context_names_are_cleaned() {
    // The hostile one is listed, cleaned, and unusable; the pods are read for the other.
    let mut app = app_with(json!({"contexts": [
        {"name": "ev\u{202e}il\u{7}", "cluster": "c\nx", "namespace": "ok", "current": true},
        {"name": "fine", "cluster": "c"}]}));
    assert_eq!(selected(&app).unwrap().name, "fine");
    let name = shown(&app)[0].name.clone();
    assert!(
        !name.chars().any(|c| c.is_control() || c == '\u{202e}'),
        "{name:?}"
    );
    load(&mut app);
    answered(
        &mut app,
        "kube.pods",
        &json!({"pods": [{"name": "p\u{202e}od\u{1b}[2J", "status": "Run\u{7}ning"}]}),
    );
    for words in said(&app) {
        assert!(
            !words.chars().any(|c| c.is_control() || c == '\u{202e}'),
            "{words:?}"
        );
    }
}

#[test]
fn rows_are_announced() {
    let mut app = app();
    pick_context(&mut app, "staging-eu");
    load(&mut app);
    answered(&mut app, "kube.pods", &pods_reply());
    let all = said(&app);
    let pod = all
        .iter()
        .find(|w| w.starts_with("api-x7k2p, "))
        .expect("pod");
    assert!(
        pod.starts_with("api-x7k2p, Running 2 of 2 ready, "),
        "{pod}"
    );
    let cache = all
        .iter()
        .find(|w| w.starts_with("cache-0, "))
        .expect("pod");
    assert!(
        cache.starts_with("cache-0, Keeps crashing 14 restarts, Started "),
        "{cache}"
    );
    for button in ["Shell: api-x7k2p", "Logs: api-x7k2p", "Forward: api-x7k2p"] {
        assert!(all.contains(&button.to_owned()), "{button}: {all:?}");
    }
    let at = all.iter().position(|w| w == "Refresh").unwrap();
    accessible_click(&mut app, at);
    assert_eq!(launched(&app).len(), 2);
}

#[test]
fn a_typed_namespace_stays_with_its_context_and_the_search_reads_cluster_and_namespace() {
    let mut app = app();
    pick_context(&mut app, "prod-eu");
    app.cx.kube.0.borrow_mut().focus = Focus::Namespace;
    assert!(text(&mut app, "ledger"));
    let prod = selected(&app).expect("selected");
    assert_eq!(namespace(&app, &prod), "ledger");
    // The search moves the panel to another context: it keeps its own namespace.
    app.cx.view.query = "kind".into();
    let names: Vec<String> = shown(&app).into_iter().map(|c| c.name).collect();
    assert_eq!(names, ["dev-local"]);
    let dev = selected(&app).expect("selected");
    assert_eq!(namespace(&app, &dev), "default");
    app.cx.view.query = "payments".into();
    assert_eq!(shown(&app).len(), 2);
}

#[test]
fn a_missing_kubectl_is_not_reported_as_having_no_contexts() {
    let app = app_with(json!({"error": {"code": "unavailable",
        "message": "could not run kubectl (set kube.kubectl_path): No such file or directory (os error 2)"}}));
    let words = said(&app);
    assert!(words.iter().any(|w| w.starts_with(NO_KUBECTL)), "{words:?}");
    assert!(
        !words.iter().any(|w| w.starts_with(NONE_TITLE)),
        "{words:?}"
    );
    let app = app_with(json!({"contexts": []}));
    assert!(said(&app).iter().any(|w| w.starts_with(NONE_TITLE)));
}

/// A reply is shown only for the very request it answers: not for another context's, and not
/// for one made before the view was closed.
#[test]
fn a_late_pod_reply_is_never_shown_as_another_requests() {
    let reply = |n: u64, pod: &str| {
        json!({"pods": [{"name": pod, "status": "Running", "ready": "1/1", "restarts": 0}],
            "omitted": 0, "as_of": "14:20",
            "cx_asked": crate::app::cx::requests::tag("pods", n)})
    };
    let waiting = |app: &App| app.cx.kube.0.borrow().loading.as_ref().map(|l| l.2);
    let mut app = app();
    pick_context(&mut app, "prod-eu");
    load(&mut app);
    let first = waiting(&app).expect("asked");
    // Closed and opened again, on another context.
    reset(&mut app);
    let mut stub = Stub::default();
    stub.replies.insert(
        "connections.environments".to_owned(),
        Ok(json!({"labels": []})),
    );
    app.cx.kube.0.borrow_mut().stub = Some(stub);
    take_contexts(&app, &contexts());
    pick_context(&mut app, "staging-eu");
    load(&mut app);
    let second = waiting(&app).expect("asked");
    assert_ne!(first, second);
    assert!(app.cx_answered("kube.pods", &reply(first, "from-prod")));
    assert_eq!(waiting(&app), Some(second), "still waiting for its own");
    let staging = selected(&app).expect("context");
    assert!(listed(&app, &staging).is_none());
    assert!(app.cx_answered("kube.pods", &reply(second, "from-staging")));
    let shown = listed(&app, &staging).expect("listed");
    assert_eq!(shown.rows[0].name, "from-staging");
}

#[test]
fn contexts_that_differ_only_in_case_are_each_selectable() {
    let twins = json!({"contexts": [
        {"name": "Prod", "cluster": "a"}, {"name": "prod", "cluster": "b"},
        {"name": "Solo", "cluster": "c"}]});
    let mut app = app_with(twins);
    for name in ["prod", "Prod"] {
        pick_context(&mut app, name);
        assert_eq!(selected(&app).expect("selected").name, name);
    }
    // A name `connections.show` passes may differ in case when only one context matches.
    for (asked, want) in [
        ("solo", Some("Solo")),
        ("prod", Some("prod")),
        ("PROD", None),
        ("gone", None),
    ] {
        let mut app = app_with(json!({"contexts": [
            {"name": "Other", "cluster": "o", "current": true},
            {"name": "Prod", "cluster": "a"}, {"name": "prod", "cluster": "b"},
            {"name": "Solo", "cluster": "c"}]}));
        let mut show = super::super::view::tests::manage();
        show.page = Some("kubernetes".into());
        show.text = Some(asked.to_owned());
        app.cx.request = Some(show);
        assert_eq!(
            selected(&app).as_ref().map(|c| c.name.as_str()),
            want,
            "{asked}"
        );
        if want.is_none() {
            assert!(!said(&app).contains(&OPEN_SHELL.to_owned()));
            press(&mut app, NamedKey::Enter);
            assert!(launched(&app).is_empty());
            app.cx.view.query = "Solo".into();
            assert_eq!(
                selected(&app).unwrap().name,
                "Solo",
                "a new search can choose"
            );
            app.cx.view.query.clear();
            press(&mut app, NamedKey::ArrowDown);
            assert_eq!(
                selected(&app).unwrap().name,
                "Other",
                "a row choice can choose"
            );
        }
    }
}

fn manage_contexts_reply(app: &mut App, index: usize, mut value: Value) {
    let asked = &app.cx.view.stub.as_ref().unwrap().context_requests[index];
    super::super::requests::attach(&mut value, asked);
    assert!(app.cx_answered("kube.contexts", &value));
}

fn show_manage_contexts(app: &mut App) {
    app.cx_event(&json!({"kind": "connections.show", "data": {
        "view": "manage", "page": "kubernetes"
    }}));
    assert_eq!(app.overlay, Overlay::ConnectionsView);
}

fn opened_manage_contexts() -> App {
    use super::super::view::tests::{app_at, manage, stub_with};
    let mut show = manage();
    show.page = Some("kubernetes".into());
    let mut app = app_at(1488, stub_with(Vec::new()), show);
    app.cx.kube.0.borrow_mut().stub = Some(Stub::default());
    manage_contexts_reply(&mut app, 0, contexts());
    app.cx.kube.0.borrow_mut().area = AREA;
    app
}

#[test]
fn showing_manage_again_takes_old_context_actions_away_even_if_the_read_fails() {
    let mut app = opened_manage_contexts();
    pick_context(&mut app, "staging-eu");
    assert!(said(&app).contains(&OPEN_SHELL.to_owned()));
    show_manage_contexts(&mut app);
    assert!(said(&app).contains(&READING.to_owned()));
    assert!(selected(&app).is_none());
    assert!(!said(&app).contains(&OPEN_SHELL.to_owned()));
    press(&mut app, NamedKey::Enter);
    assert!(launched(&app).is_empty());

    manage_contexts_reply(
        &mut app,
        1,
        json!({"error": {
            "code": "unavailable", "message": "kubectl could not start (os error 2)"
        }}),
    );
    let words = said(&app);
    assert!(words.iter().any(|word| word.starts_with(NO_KUBECTL)));
    assert!(selected(&app).is_none());
    assert!(!words.contains(&OPEN_SHELL.to_owned()));
    press(&mut app, NamedKey::Enter);
    assert!(launched(&app).is_empty());
}

#[test]
fn showing_manage_again_takes_old_pod_reads_and_selection_away() {
    let mut app = opened_manage_contexts();
    pick_context(&mut app, "staging-eu");
    load(&mut app);
    let asked = app.cx.kube.0.borrow().loading.as_ref().unwrap().2;
    show_manage_contexts(&mut app);
    assert!(app.cx.kube.0.borrow().loading.is_none());

    manage_contexts_reply(&mut app, 1, contexts());
    assert_eq!(selected(&app).unwrap().name, "dev-local");
    pick_context(&mut app, "staging-eu");
    let mut reply = pods_reply();
    let tag = super::super::requests::tag("pods", asked);
    super::super::requests::attach(&mut reply, &tag);
    assert!(app.cx_answered("kube.pods", &reply));
    assert!(!said(&app).iter().any(|word| word.contains("api-x7k2p")));
    assert!(places(&app, AREA).pods.is_empty());
    assert!(places(&app, AREA).buttons.is_empty());
    assert!(said(&app).contains(&SHOW_PODS.to_owned()));
}

#[test]
fn opening_a_host_group_does_not_choose_a_context_when_entering_the_kubernetes_page() {
    use super::super::view::{
        Hit,
        tests::{app_at, click_on, manage, stub_with},
    };
    let mut show = manage();
    show.group = Some("staging-eu".into());
    let mut app = app_at(1488, stub_with(Vec::new()), show);
    manage_contexts_reply(&mut app, 0, contexts());

    click_on(
        &mut app,
        &Hit::Tab(Page::Kubernetes),
        ModifiersState::empty(),
    );
    assert_eq!(app.cx.view.page, Page::Kubernetes);
    assert_eq!(selected(&app).unwrap().name, "dev-local");
}

/// A context Core cannot use as written is listed with why, and is never chosen, opened or read.
#[test]
fn an_unusable_context_is_listed_with_its_reason_and_never_used() {
    let why = "its cluster name is over 253 bytes";
    let mut app = app_with(json!({"contexts": [
        {"name": "broken", "cluster": null, "current": true, "unusable": why},
        {"name": "fine", "cluster": "c"}], "unusable": 1}));
    assert_eq!(selected(&app).expect("selected").name, "fine");
    let words = said(&app);
    assert!(
        words
            .iter()
            .any(|w| w.starts_with("broken") && w.contains(why)),
        "{words:?}"
    );
    pick_context(&mut app, "broken");
    assert_eq!(selected(&app).expect("selected").name, "fine");
    press(&mut app, NamedKey::ArrowUp);
    assert_eq!(selected(&app).expect("selected").name, "fine");
    let only = app_with(json!({"contexts": [
        {"name": "broken", "current": true, "unusable": why}], "unusable": 1}));
    assert!(selected(&only).is_none());
}

#[test]
fn a_context_whose_name_cannot_be_shown_is_listed_as_unusable() {
    let app = app_with(json!({"contexts": [
        {"name": "pr\u{200b}od", "cluster": "c", "current": true},
        {"name": "fine", "cluster": "c"}]}));
    assert_eq!(selected(&app).expect("selected").name, "fine");
    let words = said(&app);
    assert!(
        words
            .iter()
            .any(|w| w.contains("characters that cannot be shown")),
        "{words:?}"
    );
}

/// An unusable context whose cleaned name reads like the selected one is not drawn as it.
#[test]
fn only_the_usable_row_of_a_name_is_marked_selected() {
    let app = app_with(json!({"contexts": [
        {"name": "prod", "cluster": "real"},
        {"name": "pr\u{200b}od", "cluster": "other"}]}));
    let here = selected(&app).map(|c| c.name);
    let marked: Vec<bool> = shown(&app)
        .iter()
        .map(|c| is_here(c, here.as_deref()))
        .collect();
    assert_eq!(marked, [true, false]);
}

/// Listed pods, the selected one with its buttons where they are drawn.
fn with_pods() -> (App, Vec<UiRect>) {
    let mut app = app();
    pick_context(&mut app, "staging-eu");
    load(&mut app);
    answered(&mut app, "kube.pods", &pods_reply());
    let buttons = places(&app, AREA).buttons;
    assert_eq!(buttons.len(), 3);
    (app, buttons)
}

/// Nothing on the page offers, names or runs a pod.
fn no_pod_can_be_acted_on(app: &mut App, old_buttons: &[UiRect]) {
    let asked = launched(app).len();
    let words = said(app);
    assert!(!words.iter().any(|w| w.contains("api-x7k2p")), "{words:?}");
    let at = places(app, AREA);
    assert!(at.pods.is_empty(), "rows can be hit");
    assert!(at.buttons.is_empty(), "buttons can be hit");
    assert!(!stops(app).iter().any(|f| matches!(f, Focus::Pods(_))));
    for [x, y, w, h] in old_buttons.iter().copied() {
        super::click(app, Page::Kubernetes, [x + w * 0.5, y + h * 0.5]);
    }
    for (k, act) in pods::ACTS.into_iter().enumerate() {
        run(app, act, false);
        focus_on(app, Focus::Pods(k));
        press(app, NamedKey::Enter);
    }
    assert_eq!(launched(app).len(), asked, "{:?}", launched(app));
    assert!(app.form.is_none(), "no forward form");
}

#[test]
fn while_a_refresh_is_out_no_old_pod_can_be_acted_on() {
    let (mut app, buttons) = with_pods();
    focus_on(&app, Focus::Pods(0));
    load(&mut app);
    assert_eq!(app.cx.kube.0.borrow().focus, Focus::Load);
    assert!(said(&app).iter().any(|w| w.starts_with("Reading pods")));
    no_pod_can_be_acted_on(&mut app, &buttons);
}

#[test]
fn after_a_refresh_failed_no_old_pod_can_be_acted_on() {
    let (mut app, buttons) = with_pods();
    load(&mut app);
    answered(
        &mut app,
        "kube.pods",
        &json!({"error": {"code": "remote_failed", "message": "the cluster said no"}}),
    );
    assert!(said(&app).contains(&"the cluster said no".to_owned()));
    no_pod_can_be_acted_on(&mut app, &buttons);
}

/// A namespace is sent only when it is not the one the context uses by itself; Core refuses any
/// override for a context that names no cluster or user.
#[test]
fn open_shell_sends_a_namespace_only_when_it_differs_from_the_contexts_own() {
    let mut app = app();
    let open = |app: &mut App, context: &str, typed: Option<&str>| {
        pick_context(app, context);
        if let Some(typed) = typed {
            text_in_namespace(app, typed);
        }
        focus_on(app, Focus::Open);
        press(app, NamedKey::Enter);
        launched(app).pop().expect("asked").1["namespace"].clone()
    };
    for (context, typed, sent) in [
        ("prod-eu", None, Value::Null),
        ("prod-eu", Some("payments"), Value::Null),
        ("prod-eu", Some("default"), json!("default")),
        ("prod-eu", Some("web"), json!("web")),
        ("dev-local", None, Value::Null),
        ("dev-local", Some("default"), Value::Null),
        ("dev-local", Some("web"), json!("web")),
    ] {
        assert_eq!(open(&mut app, context, typed), sent, "{context} {typed:?}");
    }
}

#[test]
fn drawing_the_page_asks_the_service_nothing() {
    let app = app();
    app.cx.kube.0.borrow_mut().labels = None;
    app.cx
        .kube
        .0
        .borrow_mut()
        .stub
        .as_mut()
        .unwrap()
        .sent
        .clear();
    let mut scene = UiScene::default();
    draw(&app, &mut scene, Page::Kubernetes, AREA, None);
    said(&app);
    let state = app.cx.kube.0.borrow();
    let sent = &state.stub.as_ref().unwrap().sent;
    assert!(sent.is_empty(), "{sent:?}");
}

#[test]
fn a_context_is_listed_whatever_the_case_and_a_look_alike_is_not_chosen_for_it() {
    let mut app = app_with(json!({"contexts": [
        {"name": "Other", "cluster": "o", "current": true},
        {"name": "\u{41c}\u{43e}\u{441}\u{43a}\u{432}\u{430}", "cluster": "a"},
        {"name": "\u{212a}iosk", "cluster": "b"}]}));
    app.cx.view.query = "\u{43c}\u{43e}\u{441}\u{43a}\u{432}\u{430}".into();
    assert_eq!(
        selected(&app).expect("selected").cluster.as_deref(),
        Some("a")
    );
    app.cx.view.query = "kiosk".into();
    assert!(!said(&app).iter().any(|r| r.starts_with("\u{212a}iosk")));
    assert!(selected(&app).is_none());
    // And a Kelvin sign typed is not the `k` of a name.
    let mut app = app_with(json!({"contexts": [{"name": "kiosk", "cluster": "a"}]}));
    app.cx.view.query = "\u{212a}iosk".into();
    assert!(selected(&app).is_none());
}

fn drawn(app: &App) -> Vec<(String, UiRect)> {
    let mut scene = crate::app::gpu::UiScene::default();
    draw(app, &mut scene, Page::Kubernetes, AREA, None);
    scene
        .texts()
        .iter()
        .map(|t| (t.text.clone(), t.rect))
        .collect()
}

#[test]
fn the_cut_line_scrolls_into_sight_under_the_pods() {
    let mut app = app();
    pick_context(&mut app, "staging-eu");
    load(&mut app);
    let pods: Vec<Value> = (0..60)
        .map(|i| json!({"name": format!("api-{i:02}"), "status": "Running"}))
        .collect();
    let reply = json!({"pods": pods, "omitted": 7, "as_of": "14:20"});
    answered(&mut app, "kube.pods", &reply);
    let panel = places(&app, AREA).panel.unwrap();
    app.pointer = (
        f64::from((panel[0] + 100.0) * app.scale),
        f64::from((panel[1] + 400.0) * app.scale),
    );
    wheel(
        &mut app,
        Page::Kubernetes,
        MouseScrollDelta::LineDelta(0.0, -900.0),
    );
    let at = drawn(&app)
        .into_iter()
        .find(|(t, _)| t == "and 7 more pods are not shown")
        .expect("the line")
        .1;
    assert!(at[1] + at[3] <= AREA[1] + AREA[3], "{at:?}");
}

#[test]
fn space_presses_the_focused_button() {
    let mut app = app();
    pick_context(&mut app, "staging-eu");
    focus_on(&app, Focus::Load);
    assert!(press(&mut app, NamedKey::Space));
    assert_eq!(launched(&app)[0].0, "kube.pods");
    focus_on(&app, Focus::Open);
    assert!(press(&mut app, NamedKey::Space));
    assert_eq!(launched(&app)[1].0, "kube.open_pane");
    answered(&mut app, "kube.pods", &pods_reply());
    focus_on(&app, Focus::Pods(0));
    assert!(press(&mut app, NamedKey::Space));
    assert_eq!(launched(&app).len(), 3);
}

#[test]
fn the_filter_leaves_out_plain_spaces_around_it() {
    let mut app = app();
    app.cx.view.query = " dev-local ".to_owned();
    assert_eq!(shown(&app).len(), 1);
}

#[test]
fn a_failed_read_is_said_above_a_list_that_is_there() {
    let mut app = app();
    let failed = json!({"error": {"code": "timeout", "message": "kubectl took too long"}});
    take_contexts(&app, &failed);
    assert!(said(&app).iter().any(|w| w == "kubectl took too long"));
    let all = drawn(&app);
    let at = |word: &str| all.iter().find(|(t, _)| t == word).expect("drawn").1;
    assert!(at("kubectl took too long")[1] < at("prod-eu")[1]);
    // A read of the labels that failed is said too, and no more once they are read.
    take_contexts(&app, &contexts());
    app.cx.kube.0.borrow_mut().labels = None;
    let refused = seyal_protocol::ErrorBody::new("unavailable", "not now");
    let stub = |app: &mut App, reply: CallResult| {
        let mut state = app.cx.kube.0.borrow_mut();
        state.labels_retry = None;
        let stub = state.stub.as_mut().unwrap();
        stub.replies
            .insert("connections.environments".to_owned(), reply);
    };
    stub(&mut app, Err(refused));
    look(&mut app);
    let why = "Could not read the environment labels: not now";
    assert!(said(&app).iter().any(|w| w == why));
    stub(&mut app, Ok(json!({"labels": []})));
    look(&mut app);
    assert!(!said(&app).iter().any(|w| w == why));
}

#[test]
fn contexts_left_out_are_said() {
    let mut listed = contexts();
    listed["omitted"] = json!(40);
    let app = app_with(listed);
    let line = "40 more contexts are not listed";
    assert!(said(&app).iter().any(|w| w == line));
    assert!(drawn(&app).iter().any(|(t, _)| t == line));
}

#[test]
fn refresh_keeps_the_selected_pod_by_its_name() {
    let mut app = app();
    pick_context(&mut app, "staging-eu");
    load(&mut app);
    answered(&mut app, "kube.pods", &pods_reply());
    focus_on(&app, Focus::Pods(0));
    press(&mut app, NamedKey::ArrowDown);
    load(&mut app);
    let mut reply = pods_reply();
    reply["pods"].as_array_mut().unwrap().reverse();
    answered(&mut app, "kube.pods", &reply);
    let at = app.cx.kube.0.borrow().pod;
    let context = selected(&app).unwrap();
    assert_eq!(listed(&app, &context).unwrap().rows[at].name, "cache-0");
}

#[test]
fn the_panels_sentences_are_spoken() {
    let mut app = app();
    pick_context(&mut app, "staging-eu");
    let all = said(&app).join("\n");
    assert!(
        all.contains("Opens a pane set to staging-eu and payments."),
        "{all}"
    );
    assert!(all.contains(LOOK), "{all}");
    app.cx.view.query = "nothing".to_owned();
    assert!(said(&app).iter().any(|w| w == "No context matches."));
}

/// The wheel table's Kubernetes rows: 40 contexts scrolled to the end, then Return. What it
/// opened, and the context names the list drew.
pub(super) fn wheel_probe() -> (String, Vec<String>) {
    let many: Vec<Value> = (0..40)
        .map(|i| json!({"name": format!("row-{i:02}"), "current": i == 0}))
        .collect();
    let mut app = app_with(json!({"contexts": many, "omitted": 0, "recent": []}));
    focus_on(&app, Focus::List);
    let list = places(&app, AREA).list.expect("a list");
    app.pointer = (
        f64::from((list[0] + 20.0) * app.scale),
        f64::from((list[1] + 60.0) * app.scale),
    );
    wheel(
        &mut app,
        Page::Kubernetes,
        winit::event::MouseScrollDelta::LineDelta(0.0, -1000.0),
    );
    let mut scene = UiScene::default();
    draw(&app, &mut scene, Page::Kubernetes, AREA, None);
    let drawn = scene
        .texts()
        .iter()
        .filter(|t| t.rect[0] < list[0] + list[2] && t.rect[1] >= list[1])
        .map(|t| t.text.clone())
        .collect();
    press(&mut app, NamedKey::Enter);
    let opened = launched(&app)
        .into_iter()
        .find(|(n, _)| n == "kube.open_pane")
        .map(|(_, p)| p["context"].as_str().unwrap_or("").to_owned());
    (opened.unwrap_or_default(), drawn)
}

/// The wheel table's pods row: 40 pods scrolled to the end with the keyboard on their actions,
/// then Return. The pod it acted on, and whether the list drew it.
pub(super) fn pods_probe() -> (String, bool) {
    let mut app = app();
    pick_context(&mut app, "staging-eu");
    load(&mut app);
    let many: Vec<Value> = (0..40)
        .map(|i| {
            json!({"name": format!("row-{i:02}"), "status": "Running", "ready": "1/1",
                "restarts": 0, "created": "2026-12-01T10:00:00Z"})
        })
        .collect();
    answered(
        &mut app,
        "kube.pods",
        &json!({"pods": many, "as_of": "14:20"}),
    );
    focus_on(&app, Focus::Pods(0));
    let panel = places(&app, AREA).panel.expect("a panel");
    app.pointer = (
        f64::from((panel[0] + 40.0) * app.scale),
        f64::from((panel[1] + panel[3] - 60.0) * app.scale),
    );
    let down = winit::event::MouseScrollDelta::LineDelta(0.0, -1000.0);
    wheel(&mut app, Page::Kubernetes, down);
    let mut scene = UiScene::default();
    draw(&app, &mut scene, Page::Kubernetes, AREA, None);
    let shown: Vec<String> = scene.texts().iter().map(|t| t.text.clone()).collect();
    let before = launched(&app).len();
    press(&mut app, NamedKey::Enter);
    let acted = launched(&app)[before..]
        .iter()
        .find_map(|(_, p)| p["pod"].as_str().map(str::to_owned))
        .unwrap_or_default();
    let seen = !acted.is_empty() && shown.iter().any(|t| t.contains(&acted));
    (acted, seen)
}

/// `prod-eu` is the default and listed first; `prod` is typed exactly.
#[test]
fn a_context_typed_exactly_leads_and_is_the_one_opened() {
    for default_first in [true, false] {
        let list = json!({"contexts": [
            {"name": "prod-eu", "cluster": "a", "namespace": "x", "current": default_first},
            {"name": "prod", "cluster": "b", "namespace": "y", "current": false}],
            "omitted": 0, "recent": []});
        let mut app = app_with(list);
        // Chosen before the search: the exact name typed is a newer choice.
        choose(&app, "prod-eu");
        app.cx.view.query = "prod".into();
        follow_search(&app);
        assert_eq!(selected(&app).unwrap().name, "prod", "{default_first}");
        assert_eq!(shown(&app)[0].name, "prod", "an exact name is listed first");
        press(&mut app, NamedKey::Enter);
        assert_eq!(launched(&app)[0].1["context"], "prod");
    }
}

#[test]
fn a_chosen_context_that_is_gone_is_not_replaced() {
    let mut app = app();
    pick_context(&mut app, "staging-eu");
    focus_on(&app, Focus::Namespace);
    let mut left = contexts();
    left["contexts"].as_array_mut().unwrap().remove(1);
    take_contexts(&app, &left);
    assert_eq!(selected(&app).map(|c| c.name), None);
    text(&mut app, "web");
    press(&mut app, NamedKey::Enter);
    assert!(launched(&app).is_empty(), "{:?}", launched(&app));
}

#[test]
fn the_context_in_the_panel_stays_when_the_default_changes() {
    let app = app();
    assert_eq!(selected(&app).unwrap().name, "dev-local");
    focus_on(&app, Focus::Namespace);
    let mut list = contexts();
    list["contexts"][2]["current"] = json!(false);
    list["contexts"][0]["current"] = json!(true);
    take_contexts(&app, &list);
    assert_eq!(selected(&app).unwrap().name, "dev-local");
}

#[test]
fn open_shell_is_asked_once_until_it_is_answered() {
    let mut app = app();
    pick_context(&mut app, "staging-eu");
    for _ in 0..4 {
        press(&mut app, NamedKey::Enter);
    }
    assert_eq!(launched(&app).len(), 1, "{:?}", launched(&app));
    let target = launched(&app)[0].1.to_string();
    let mut reply = json!({});
    let asked = json!({"once": format!("kube.open_pane {target}")});
    crate::app::cx::requests::attach(&mut reply, &asked);
    app.cx_answered("kube.open_pane", &reply);
    press(&mut app, NamedKey::Enter);
    assert_eq!(launched(&app).len(), 2);
}

#[test]
fn a_refused_namespace_takes_the_keyboard_to_the_field_and_is_said() {
    let mut app = app();
    pick_context(&mut app, "staging-eu");
    text_in_namespace(&mut app, "Web_1");
    focus_on(&app, Focus::Open);
    press(&mut app, NamedKey::Enter);
    assert!(launched(&app).is_empty());
    assert_eq!(app.cx.kube.0.borrow().focus, Focus::Namespace);
    assert_eq!(app.announcement_now(), NAMESPACE_RULE);
}

#[test]
fn part_of_a_name_is_a_search_whose_first_match_is_lit() {
    let mut app = app();
    // `dev-local` is the default and `staging-eu` was chosen: a search is a newer choice.
    pick_context(&mut app, "staging-eu");
    app.cx.view.query = "eu".into();
    follow_search(&app);
    assert_eq!(selected(&app).unwrap().name, "prod-eu");
    press(&mut app, NamedKey::Enter);
    assert_eq!(launched(&app)[0].1["context"], "prod-eu");
}

fn pod_list(names: &[&str]) -> Value {
    let pods: Vec<Value> = names
        .iter()
        .map(|n| json!({"name": n, "status": "Running"}))
        .collect();
    json!({"pods": pods, "omitted": 0, "as_of": "14:20"})
}

#[test]
fn a_selected_pod_that_vanishes_leaves_nothing_chosen() {
    for failed_first in [false, true] {
        let mut app = app();
        pick_context(&mut app, "staging-eu");
        load(&mut app);
        answered(&mut app, "kube.pods", &pod_list(&["a", "b", "c"]));
        focus_on(&app, Focus::Pods(0));
        press(&mut app, NamedKey::ArrowDown);
        load(&mut app);
        if failed_first {
            let failed = json!({"error": {"code": "timeout", "message": "slow"}});
            answered(&mut app, "kube.pods", &failed);
            load(&mut app);
        }
        answered(&mut app, "kube.pods", &pod_list(&["a", "c"]));
        let context = selected(&app).unwrap();
        let rows = listed(&app, &context).unwrap().rows;
        assert!(
            rows.get(app.cx.kube.0.borrow().pod).is_none(),
            "{failed_first}"
        );
        assert!(places(&app, AREA).buttons.is_empty());
        assert!(!said(&app).iter().any(|w| w.starts_with("Shell: ")));
        // Nothing acts, and Tab does not land on a pod's button.
        for _ in 0..6 {
            press(&mut app, NamedKey::Tab);
            assert!(!matches!(app.cx.kube.0.borrow().focus, Focus::Pods(_)));
        }
        // An arrow from Refresh chooses.
        focus_on(&app, Focus::Load);
        press(&mut app, NamedKey::ArrowDown);
        assert_eq!(app.cx.kube.0.borrow().focus, Focus::Pods(0));
        assert_eq!(app.cx.kube.0.borrow().pod, 0);
    }
}

#[test]
fn a_namespace_suggestion_stays_the_one_lit_when_the_list_moves() {
    let mut app = app();
    pick_context(&mut app, "staging-eu");
    focus_on(&app, Focus::Namespace);
    press(&mut app, NamedKey::ArrowDown);
    press(&mut app, NamedKey::ArrowDown);
    let context = selected(&app).unwrap();
    // The context's own, then `web`, then `ledger`: `web` is lit.
    assert_eq!(suggestions(&app, &context)[1].0, "web");
    let mut list = contexts();
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64);
    list["recent"] = json!([
        {"context": "staging-eu", "namespace": "ledger", "last_ms": now},
        {"context": "staging-eu", "namespace": "web", "last_ms": now - 1000}
    ]);
    take_contexts(&app, &list);
    press(&mut app, NamedKey::Enter);
    assert_eq!(namespace(&app, &context), "web");
}

#[test]
fn scrolling_a_compact_kubernetes_list_keeps_context_rows_out_of_its_heading() {
    let area = [8.0, 70.0, 480.0, 290.0];
    let contexts: Vec<_> = (0..12)
        .map(|i| json!({"name": format!("context-{i:02}"), "cluster": "example"}))
        .collect();
    let mut app = app_with(json!({"contexts": contexts}));
    let mut scene = UiScene::default();
    draw(&app, &mut scene, Page::Kubernetes, area, None);
    let top = area[1] + rows_top(&app, area[2]);
    app.pointer = (30.0 * f64::from(app.scale), 160.0 * f64::from(app.scale));
    let delta = -22.0 * f64::from(app.scale);
    wheel(
        &mut app,
        Page::Kubernetes,
        MouseScrollDelta::PixelDelta(winit::dpi::PhysicalPosition::new(0.0, delta)),
    );
    let mut scene = UiScene::default();
    draw(&app, &mut scene, Page::Kubernetes, area, None);
    let row = scene
        .texts()
        .into_iter()
        .find(|t| t.text == "context-00")
        .expect("a partial row");
    assert!(row.rect[1] < top);
    let clip = row.clip.expect("the row is clipped");
    let click_hits = super::click(&mut app, Page::Kubernetes, [55.0, top - 8.0]);
    assert!(
        clip[1] >= top && !click_hits,
        "clip {clip:?}, top {top}, heading click {click_hits}"
    );
    assert!(super::click(&mut app, Page::Kubernetes, [55.0, top + 8.0]));
}

#[test]
fn scrolling_a_compact_kubernetes_panel_keeps_pod_rows_out_of_its_heading() {
    let area = [8.0, 70.0, 480.0, 290.0];
    let mut app = app();
    pick_context(&mut app, "staging-eu");
    load(&mut app);
    let pods: Vec<_> = (0..12)
        .map(|i| json!({"name": format!("pod-{i:02}"), "status": "Running"}))
        .collect();
    answered(
        &mut app,
        "kube.pods",
        &json!({"pods": pods, "as_of": "14:20"}),
    );
    focus_on(&app, Focus::Open);
    let mut scene = UiScene::default();
    draw(&app, &mut scene, Page::Kubernetes, area, None);
    let top = places(&app, area).below;
    app.pointer = (30.0 * f64::from(app.scale), 340.0 * f64::from(app.scale));
    let delta = -22.0 * f64::from(app.scale);
    wheel(
        &mut app,
        Page::Kubernetes,
        MouseScrollDelta::PixelDelta(winit::dpi::PhysicalPosition::new(0.0, delta)),
    );
    let mut scene = UiScene::default();
    draw(&app, &mut scene, Page::Kubernetes, area, None);
    let row = scene
        .texts()
        .into_iter()
        .find(|t| t.text == "pod-00")
        .expect("a partial row");
    assert!(row.rect[1] < top);
    let clip = row.clip.expect("the row is clipped");
    let click_hits = super::click(&mut app, Page::Kubernetes, [55.0, top - 8.0]);
    assert!(
        clip[1] >= top && !click_hits,
        "clip {clip:?}, top {top}, heading click {click_hits}"
    );
    assert!(super::click(&mut app, Page::Kubernetes, [55.0, top + 8.0]));
}

#[test]
fn the_namespace_picker_lists_and_selects_a_namespace_from_core() {
    let mut app = app();
    pick_context(&mut app, "staging-eu");
    focus_on(&app, Focus::Namespace);
    assert!(press(&mut app, NamedKey::ArrowDown));
    assert!(launched(&app).is_empty());
    look_up_with_keys(&mut app);
    assert_eq!(
        launched(&app),
        [(
            "kube.namespaces".to_owned(),
            json!({"context": "staging-eu"})
        )]
    );
    assert!(said(&app).iter().any(|s| s.contains("Reading namespaces")));

    assert!(answered(
        &mut app,
        "kube.namespaces",
        &json!({"context": "staging-eu", "namespaces": ["from-core", "payments"], "omitted": 0}),
    ));
    assert!(said(&app).iter().any(|s| s.contains("from-core")));
    let at = places(&app, AREA);
    let rows = suggestions(&app, &selected(&app).unwrap());
    let row = at.suggest.iter().find(|(i, _)| rows[*i].0 == "from-core");
    click_at(&mut app, row.expect("new namespace has a clickable row").1);
    assert_eq!(namespace(&app, &selected(&app).unwrap()), "from-core");
    assert_eq!(
        launched(&app).len(),
        1,
        "picking launches no pane or pod read"
    );
}

fn look_up_with_keys(app: &mut App) {
    let local = suggestions(app, &selected(app).unwrap()).len();
    let before = launched(app).len();
    for _ in 0..local {
        assert!(press(app, NamedKey::ArrowDown));
    }
    assert_eq!(launched(app).len(), before);
    assert!(said(app).iter().any(|s| s == "Look Up Namespaces, button"));
    assert!(press(app, NamedKey::Enter));
}

#[test]
fn a_namespace_list_refusal_leaves_the_typed_field_usable() {
    let mut app = app();
    pick_context(&mut app, "staging-eu");
    text_in_namespace(&mut app, "manual");
    assert!(press(&mut app, NamedKey::ArrowDown));
    look_up_with_keys(&mut app);
    assert!(answered(
        &mut app,
        "kube.namespaces",
        &json!({"error": {
            "code": "namespaces_forbidden",
            "message": "Not allowed to list namespaces."
        }}),
    ));
    let why = "Not allowed to list namespaces. You can type a namespace.";
    assert!(said(&app).iter().any(|s| s == why));
    assert_eq!(namespace(&app, &selected(&app).unwrap()), "manual");
    assert!(namespace_focused(&app));
    text_in_namespace(&mut app, "other-team");
    load(&mut app);
    assert_eq!(
        launched(&app).pop(),
        Some((
            "kube.pods".to_owned(),
            json!({"context": "staging-eu", "namespace": "other-team"})
        ))
    );
}

#[test]
fn a_late_namespace_reply_does_not_replace_the_current_contexts_list() {
    let mut app = app();
    let pending = |app: &App| match app.cx.kube.0.borrow().namespace_read.as_ref() {
        Some((_, namespaces::Read::Waiting(n))) => *n,
        _ => panic!("a namespace list is waiting"),
    };
    let reply = |n: u64, context: &str, namespace: &str| {
        json!({"context": context, "namespaces": [namespace], "omitted": 0,
            "cx_asked": crate::app::cx::requests::tag("namespaces", n)})
    };
    pick_context(&mut app, "prod-eu");
    focus_on(&app, Focus::Namespace);
    press(&mut app, NamedKey::ArrowDown);
    look_up_with_keys(&mut app);
    let previous = pending(&app);
    pick_context(&mut app, "staging-eu");
    focus_on(&app, Focus::Namespace);
    let field = places(&app, AREA).field;
    // A click on the text editor offers local choices without asking the cluster.
    click_at(&mut app, namespace_area(field));
    assert_eq!(launched(&app).len(), 1);
    click_at(&mut app, namespaces::chevron_area(field));
    click_at(&mut app, namespaces::chevron_area(field));
    assert_eq!(launched(&app).len(), 1);
    let lookup = suggestions(&app, &selected(&app).unwrap()).len();
    let row = places(&app, AREA)
        .suggest
        .into_iter()
        .find(|(i, _)| *i == lookup)
        .unwrap();
    click_at(&mut app, row.1);
    let current = pending(&app);
    assert_ne!(previous, current);
    assert!(app.cx_answered("kube.namespaces", &reply(previous, "prod-eu", "prod-only")));
    assert_eq!(pending(&app), current);
    assert!(app.cx_answered(
        "kube.namespaces",
        &reply(current, "staging-eu", "staging-only")
    ));
    let words = said(&app);
    assert!(!words.iter().any(|s| s.contains("prod-only")));
    assert!(words.iter().any(|s| s.contains("staging-only")));
}

#[test]
fn the_namespace_picker_reaches_the_last_option_in_a_compact_panel() {
    let mut app = app();
    pick_context(&mut app, "staging-eu");
    focus_on(&app, Focus::Namespace);
    let compact = [8.0, 70.0, 480.0, 290.0];
    app.cx.kube.0.borrow_mut().area = compact;
    press(&mut app, NamedKey::ArrowDown);
    look_up_with_keys(&mut app);
    let names: Vec<_> = (0..16).map(|i| format!("team-{i:02}")).collect();
    assert!(answered(
        &mut app,
        "kube.namespaces",
        &json!({"context": "staging-eu", "namespaces": names, "omitted": 0}),
    ));
    for _ in 0..20 {
        assert!(press(&mut app, NamedKey::ArrowDown));
    }
    let at = places(&app, compact);
    let options = suggestions(&app, &selected(&app).unwrap());
    let &(i, [_, y, _, h]) = at.suggest.last().expect("last choice is visible");
    assert!(y + h <= compact[1] + compact[3]);
    assert_eq!(options[i].0, "team-15");
    assert!(press(&mut app, NamedKey::Enter));
    assert_eq!(namespace(&app, &selected(&app).unwrap()), "team-15");
}

#[test]
fn a_refused_context_name_selects_nothing_and_says_why() {
    let mut app = app_with(json!({"contexts": [
        {"name": "Other", "cluster": "o", "current": true},
        {"name": "prod", "cluster": "a"}]}));
    app.cx_event(&json!({"kind": "connections.show", "data": {
        "view": "manage", "page": "kubernetes", "text": "pr\u{1b}[31mod"
    }}));
    assert!(
        selected(&app).is_none(),
        "the default context is not chosen instead"
    );
    let said: Vec<String> = app
        .notices
        .latest()
        .map(|n| n.text.clone())
        .into_iter()
        .collect();
    assert!(
        said.iter().any(|w| w.starts_with("No context chosen")),
        "{said:?}"
    );
}

/// The selected pod's buttons sit below its name, so a narrow panel never cuts the name.
#[test]
fn the_selected_pod_keeps_its_whole_name_and_its_buttons_sit_below_it() {
    let (app, _) = with_pods();
    let area = AREA;
    let at = places(&app, area);
    assert_eq!(at.buttons.len(), 3);
    let (_, row) = at
        .pods
        .iter()
        .find(|(i, _)| *i == 0)
        .expect("the first pod shows");
    for button in &at.buttons {
        assert!(
            button[1] >= row[1] + 24.0,
            "{button:?} is on the name line of {row:?}"
        );
        assert!(
            button[1] + button[3] <= row[1] + row[3],
            "{button:?} leaves {row:?}"
        );
    }
    let mut scene = UiScene::default();
    draw(&app, &mut scene, Page::Kubernetes, area, None);
    assert!(
        scene.texts().iter().any(|text| text.text == "api-x7k2p"),
        "the name is drawn whole"
    );
}

#[test]
fn cmd_k_on_a_pod_lists_its_actions_and_a_choice_runs_on_that_pod() {
    use winit::keyboard::ModifiersState;
    let mut app = app();
    pick_context(&mut app, "staging-eu");
    load(&mut app);
    answered(&mut app, "kube.pods", &pods_reply());
    focus_on(&app, Focus::Pods(0));
    press(&mut app, NamedKey::ArrowDown);
    app.palette_actions_key = "cmd+k".into();
    app.modifiers = ModifiersState::SUPER;
    assert!(super::key(
        &mut app,
        Page::Kubernetes,
        &WinitKey::Character("k".into())
    ));
    app.modifiers = ModifiersState::empty();
    let menu = app
        .pick
        .as_ref()
        .and_then(|p| p.menu.clone())
        .expect("a menu");
    let titles: Vec<&str> = menu.items.iter().map(|i| i.title.as_str()).collect();
    assert_eq!(titles, ["Open Shell", "Show Logs", "Forward Port\u{2026}"]);
    assert_eq!(menu.subject.id, "cache-0");
    app.run_row_item(&menu, 1);
    assert_eq!(launched(&app).last().unwrap().0, "kube.logs_pane");
    assert_eq!(launched(&app).last().unwrap().1["pod"], "cache-0");
}

/// What the Kubernetes page says for the pods of a namespace that has none, and for one with
/// no pod in trouble, for the table of list states (`palette_input/list_states_tests.rs`).
pub(in crate::app) fn pods_words(problems_only: bool) -> Vec<String> {
    let mut app = app();
    pick_context(&mut app, "staging-eu");
    load(&mut app);
    let pods = if problems_only {
        json!({"pods": [{"name": "a", "status": "Running", "ready": "1/1", "restarts": 0}]})
    } else {
        json!({"pods": []})
    };
    answered(&mut app, "kube.pods", &pods);
    if problems_only {
        focus_on(&app, Focus::Filter);
        press(&mut app, NamedKey::ArrowRight);
    }
    said(&app)
}
