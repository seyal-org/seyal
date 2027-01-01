use serde_json::json;

use super::*;
use crate::app::connections_kube::{Context, Place};

fn context(name: &str, namespace: Option<&str>) -> Context {
    Context {
        name: name.into(),
        cluster: Some("c".into()),
        namespace: namespace.map(Into::into),
        current: false,
        unusable: None,
    }
}

fn labels() -> Vec<Label> {
    vec![
        Label {
            name: "staging".into(),
            display: "staging".into(),
            protected: false,
            contexts: vec!["web".into()],
        },
        Label {
            name: "prod".into(),
            display: "prod".into(),
            protected: true,
            contexts: vec!["prod-eu".into(), "prod-us".into()],
        },
    ]
}

fn place() -> Place {
    Place {
        context: "prod-eu".into(),
        namespace: Some("payments".into()),
    }
}

fn form() -> Form {
    let contexts = [
        context("prod-eu", Some("payments")),
        context("prod-us", Some("payments")),
        context("web", None),
        Context {
            unusable: Some("too long".into()),
            ..context("broken", None)
        },
    ];
    let recent = [
        ("prod-eu".to_owned(), Some("checkout".to_owned())),
        ("web".to_owned(), Some("web".to_owned())),
        ("prod-eu".to_owned(), Some("payments".to_owned())),
    ];
    let labels = labels();
    menu_form(
        "p1",
        &place(),
        &Data {
            contexts: &contexts,
            recent: &recent,
            labels: &labels,
        },
    )
}

#[test]
fn the_menu_lists_namespace_other_clusters_and_this_clusters_label_in_the_pictures_order() {
    let form = form();
    assert_eq!(form.action, APPLY);
    assert_eq!(form.description.as_deref(), Some(NOTE));
    let keys: Vec<&str> = form.fields.iter().map(|f| f.key.as_str()).collect();
    assert_eq!(keys, ["namespace", "context", "label"]);
    assert_eq!(form.fields[0].text, "payments", "the namespace it is on");
    assert!(
        form.fields[0]
            .help
            .as_deref()
            .unwrap()
            .contains("payments, checkout"),
        "used here: {:?}",
        form.fields[0].help
    );
    let Control::Pick(clusters) = &form.fields[1].control else {
        panic!("clusters are a pick");
    };
    let words: Vec<(&str, Option<&str>, Option<&str>)> = clusters
        .iter()
        .map(|c| (c.label.as_str(), c.detail.as_deref(), c.badge.as_deref()))
        .collect();
    assert_eq!(
        words,
        [
            (
                "Stay on this cluster",
                Some("Keep the cluster, change the namespace"),
                None
            ),
            ("prod-us", Some("payments"), Some("prod")),
            ("web", None, Some("staging")),
        ],
        "the cluster it is on and unusable ones are not offered to move to"
    );
    let Control::Choice(options) = &form.fields[2].control else {
        panic!("the label is a choice");
    };
    let names: Vec<&str> = options.iter().map(|c| c.label.as_str()).collect();
    assert_eq!(names, ["staging", "prod", "No label"]);
    assert_eq!(form.fields[2].index, 1, "this cluster is prod");
}

#[test]
fn a_cluster_with_no_label_starts_on_no_label() {
    let mut place = place();
    place.context = "other".into();
    let labels = labels();
    let form = menu_form(
        "p1",
        &place,
        &Data {
            contexts: &[],
            recent: &[],
            labels: &labels,
        },
    );
    assert_eq!(form.fields[2].index, 2);
}

fn submitted(edit: impl FnOnce(&mut serde_json::Map<String, Value>)) -> Value {
    let mut values = form().values();
    edit(&mut values);
    Value::Object(values)
}

#[test]
fn nothing_changed_asks_nothing() {
    let plan = plan(&submitted(|_| {}));
    assert_eq!(
        plan,
        Plan {
            move_pane: None,
            label: None,
            lowers: None
        }
    );
}

#[test]
fn a_namespace_or_a_cluster_moves_this_pane_only() {
    let ns = plan(&submitted(|v| {
        v.insert("namespace".into(), json!("checkout"));
    }));
    assert_eq!(
        ns.move_pane,
        Some(json!({"pane": "p1", "namespace": "checkout"}))
    );
    let cluster = plan(&submitted(|v| {
        v.insert("context".into(), json!("prod-us"));
    }));
    assert_eq!(
        cluster.move_pane,
        Some(json!({"pane": "p1", "context": "prod-us"})),
        "an unchanged namespace is not sent: the new cluster has its own"
    );
    assert_eq!(cluster.label, None);
}

#[test]
fn labelling_the_cluster_is_one_call_and_removing_protection_asks() {
    let set = plan(&submitted(|v| {
        v.insert("label".into(), json!("staging"));
    }));
    assert_eq!(
        set.label,
        Some(json!({"context": "prod-eu", "environment": "staging"}))
    );
    assert_eq!(
        set.lowers.as_deref(),
        Some("prod"),
        "prod protects, staging does not"
    );
    let none = plan(&submitted(|v| {
        v.insert("label".into(), json!(""));
    }));
    assert_eq!(
        none.label,
        Some(json!({"context": "prod-eu", "environment": null}))
    );
    assert_eq!(none.lowers.as_deref(), Some("prod"));
    // Raising is not a question.
    let mut other = form();
    other.preset.insert("from_label".into(), json!(null));
    let mut values = other.values();
    values.insert("label".into(), json!("prod"));
    let raise = plan(&Value::Object(values));
    assert_eq!(raise.lowers, None);
    assert_eq!(
        raise.label,
        Some(json!({"context": "prod-eu", "environment": "prod"}))
    );
}

#[test]
fn the_labels_core_lists_are_read_with_whether_the_label_itself_protects() {
    let labels = parse_labels(&json!({"protection": false, "labels": [
        {"name": "prod", "display": "Production", "protected": false, "label_protected": true,
         "contexts": ["live"]},
        {"name": "dev", "protected": false, "contexts": []}]}));
    assert_eq!(labels.len(), 2);
    assert!(
        labels[0].protected,
        "the label's own setting, not the window's switch"
    );
    assert_eq!(labels[1].display, "dev");
}

// ---- the window --------------------------------------------------------------------------

use crate::app::panels::pane_rows;
use crate::app::tabstrip::title_with_pane;

fn app() -> App {
    let mut app = App::with_runtime(None, crate::app::Runtime::new());
    app.reduced_motion = true;
    app
}

/// Three clusters and two servers open at once, as `panel.state` reports them.
fn five_places() -> Vec<crate::app::panels::PaneRow> {
    pane_rows(&json!({"rows": [
        {"pane": "a", "kube": {"context": "prod-eu", "namespace": "payments"},
         "environment": {"name": "prod", "display": "prod", "color": "#C8463D", "protected": true}},
        {"pane": "b", "kube": {"context": "staging", "namespace": "web"},
         "environment": {"name": "staging", "display": "staging", "color": "#B8892A", "protected": false}},
        {"pane": "c", "kube": {"context": "dev", "namespace": "team-a"}},
        {"pane": "d", "host": "ops@db.example.com", "saved_host": {"id": "h1", "label": "orders-db"},
         "environment": {"name": "prod", "display": "prod", "protected": true}},
        {"pane": "e", "host": "deploy@build.example.com"},
    ]}))
}

#[test]
fn three_clusters_and_two_servers_are_named_after_the_place_with_their_label() {
    let rows = five_places();
    let auto = json!({});
    let titles: Vec<String> = rows
        .iter()
        .map(|row| title_with_pane(&auto, 0, Some("/home/me"), Some(row)))
        .collect();
    assert_eq!(
        titles,
        [
            "prod-eu",
            "staging",
            "dev",
            "orders-db",
            "deploy@build.example.com"
        ],
        "no tab is called Home or ssh"
    );
    let tags: Vec<Option<(String, bool)>> = rows
        .iter()
        .map(|r| {
            r.environment
                .as_ref()
                .map(|t| (t.display.clone(), t.protected))
        })
        .collect();
    assert_eq!(
        tags,
        [
            Some(("prod".into(), true)),
            Some(("staging".into(), false)),
            None,
            Some(("prod".into(), true)),
            None
        ]
    );
    // A name the person typed always wins; an agent's title keeps its own rule.
    let typed = json!({"name": "My tab", "name_is_custom": true});
    assert!(
        rows.iter()
            .all(|r| title_with_pane(&typed, 0, None, Some(r)) == "My tab")
    );
    let agent = pane_rows(&json!({"rows": [
        {"pane": "a", "agent_title": "Add refunds", "kube": {"context": "prod-eu", "namespace": null}}]}));
    assert_eq!(
        title_with_pane(&auto, 0, None, Some(&agent[0])),
        "Add refunds"
    );
}

#[test]
fn a_switch_in_the_shell_renames_the_tab_and_an_unknown_place_is_protected() {
    let moved = pane_rows(&json!({"rows": [
        {"pane": "a", "kube": {"changed": true}, "place": {"context": "prod-us", "namespace": "ledger"},
         "environment": {"name": "prod", "display": "prod", "protected": true}}]}));
    assert_eq!(
        title_with_pane(&json!({}), 0, None, Some(&moved[0])),
        "prod-us",
        "the tab follows the switch, not the context the pane opened on"
    );
    assert_eq!(
        moved[0]
            .kube
            .as_ref()
            .unwrap()
            .as_ref()
            .unwrap()
            .namespace
            .as_deref(),
        Some("ledger")
    );
    let left = pane_rows(&json!({"rows": [
        {"pane": "a", "kube": {"changed": true}, "protected_until_known": true}]}));
    assert_eq!(
        title_with_pane(&json!({}), 0, None, Some(&left[0])),
        "Location unknown"
    );
    let tag = left[0].environment.as_ref().expect("protected until known");
    assert!(tag.protected);
    assert_eq!(tag.words(), "unknown, protected");
    // A row Core did not mark stays unlabelled.
    let plain = pane_rows(&json!({"rows": [{"pane": "a", "kube": {"changed": true}}]}));
    assert_eq!(plain[0].environment, None);
}

fn listed(app: &mut App) {
    app.conn.kube.listed(&json!({"contexts": [
        {"name": "prod-eu", "cluster": "c", "namespace": "payments"},
        {"name": "staging", "cluster": "c", "namespace": "web"}],
        "recent": [{"context": "prod-eu", "namespace": "checkout", "last_ms": 1}]}));
}

#[test]
fn the_place_opens_a_menu_only_for_a_pane_on_a_known_context() {
    let mut app = app();
    let rows = five_places();
    app.panels.replace_pane_rows(rows);
    assert!(app.place_menu_on("a") && app.place_menu_on("c"));
    assert!(!app.place_menu_on("d"), "a server has the host menu");
    assert!(!app.place_menu_on("nope"));
    // The contexts arrive, then the form opens, on the pane that was asked about.
    app.conn.kube.place_pane = Some("a".into());
    listed(&mut app);
    app.place_menu_ready();
    let form = app.form.as_ref().expect("the menu is a form");
    assert_eq!(form.action, APPLY);
    assert_eq!(form.preset["pane"], "a");
    assert_eq!(form.preset["from_context"], "prod-eu");
    assert_eq!(app.overlay, Overlay::Palette);
    assert!(form.fields[0].help.as_deref().unwrap().contains("checkout"));
    // No pending ask: nothing opens by itself.
    app.form = None;
    app.place_menu_ready();
    assert!(app.form.is_none());
}

#[test]
fn applying_is_intercepted_and_removing_a_protection_keeps_its_question() {
    let mut app = app();
    let mut values = form().values();
    values.insert("label".into(), json!(""));
    assert!(app.place_action(APPLY, &Value::Object(values)));
    let card = app
        .confirm
        .as_ref()
        .expect("the question of a removed protection");
    assert_eq!(card.title, "Remove the prod label from prod-eu?");
    assert_eq!(card.detail, "It will no longer be protected.");
    assert_eq!(card.action, "kube.label_context");
    assert_eq!(
        card.params,
        json!({"context": "prod-eu", "environment": null})
    );
    assert!(
        !app.place_action("kube.pods", &json!({})),
        "other actions pass"
    );
}

#[test]
fn a_program_in_front_is_said_and_a_new_pane_is_offered() {
    let mut app = app();
    app.conn.kube.place_wanted =
        Some(json!({"context": "staging", "namespace": "web", "tab": true}));
    let refused = json!({"error": {"code": "invalid_state",
        "message": "a program is running in this pane and keeps the cluster it started with; open a new pane"}});
    assert!(app.connection_read_answered("kube.pane_set", &refused));
    let card = app.confirm.as_ref().expect("a card");
    assert_eq!(card.title, "A program is running in this pane");
    assert_eq!(card.action, "kube.open_pane");
    assert_eq!(card.params["context"], "staging");
    assert_eq!(card.label, "Open New Pane");
    // Another refusal is the ordinary failure notice's.
    app.confirm = None;
    app.conn.kube.place_wanted = Some(json!({"context": "x"}));
    let other = json!({"error": {"code": "not_found", "message": "no context x"}});
    assert!(!app.connection_read_answered("kube.pane_set", &other));
    assert!(app.confirm.is_none());
}

#[test]
fn the_first_open_of_an_unlabelled_context_asks_once_and_not_now_is_remembered() {
    let opened = |context: &str, environment: Value| json!({"pane": "p9", "context": context, "environment": environment});
    let mut app = app();
    // A labelled context, a failed open and a pane that is not on a context ask nothing.
    app.place_first_open(&opened("prod-eu", json!("prod")));
    app.place_first_open(&json!({"error": {"code": "not_found", "message": "no context"}}));
    app.place_first_open(&json!({"pane": "p9"}));
    assert!(app.form.is_none());
    assert!(app.conn.kube.asked.is_empty());
    // An unlabelled one asks, in the words of the picture, with the protecting label first.
    app.place_first_open(&opened("scratch", Value::Null));
    let card = app.form.take().expect("the question");
    assert_eq!(card.action, ASK);
    assert_eq!(card.title, "Is scratch a prod cluster?");
    assert!(
        card.description
            .as_deref()
            .unwrap()
            .contains("big pastes ask first, and agents need your OK")
    );
    assert_eq!(card.preset["context"], "scratch");
    assert_eq!(app.overlay, Overlay::Palette);
    let Control::Choice(choices) = &card.fields[0].control else {
        panic!("a choice")
    };
    let words: Vec<&str> = choices.iter().map(|c| c.label.as_str()).collect();
    assert_eq!(words, ["Not now", "Yes, it's prod", "dev", "staging"]);
    assert_eq!(
        card.fields[0].index, 0,
        "it opens by itself over a pane being typed in: Enter alone sets nothing"
    );
    // Not now: the window asks nothing more about that context, whatever happens next.
    app.overlay = Overlay::None;
    assert!(app.place_action(ASK, &json!({"context": "scratch", "label": ""})));
    app.place_first_open(&opened("scratch", Value::Null));
    assert!(app.form.is_none(), "asked once");
    // Another context asks; but never over another question.
    app.overlay = Overlay::Confirm;
    app.place_first_open(&opened("other", Value::Null));
    assert!(app.form.is_none());
    assert!(
        !app.conn.kube.asked.contains("other"),
        "asked when it can be"
    );
}

#[test]
fn the_first_open_answer_is_a_label_call_or_nothing() {
    assert_eq!(
        ask_call(&json!({"context": "scratch", "label": "prod"})),
        Some(json!({"context": "scratch", "environment": "prod"}))
    );
    assert_eq!(ask_call(&json!({"context": "scratch", "label": ""})), None);
    assert_eq!(ask_call(&json!({"label": "prod"})), None);
}

#[test]
fn the_palette_opens_the_place_menu_of_a_pane_on_a_context_from_the_keyboard() {
    let mut app = app();
    app.panels.replace_pane_rows(five_places());
    app.focused = "a".into();
    let row = json!({"id": "kube.pane_set"});
    assert_eq!(app.place_menu_pane(&row).as_deref(), Some("a"));
    // A pane menu that names its own pane wins over the focused one; a pane that is not on a
    // context (or a server) keeps the generic form.
    assert_eq!(
        app.place_menu_pane(&json!({"preset": {"pane": "c"}}))
            .as_deref(),
        Some("c")
    );
    app.focused = "d".into();
    assert_eq!(app.place_menu_pane(&row), None);
    assert!(!app.place_menu_from_palette(&row));
    assert_eq!(app.conn.kube.place_pane, None, "nothing was asked");
    app.focused = String::new();
    assert_eq!(app.place_menu_pane(&row), None);
}
