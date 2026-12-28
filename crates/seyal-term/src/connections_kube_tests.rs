use super::*;
use crate::app::panels::pane_rows;

fn app() -> App {
    let mut app = App::with_runtime(None, crate::app::Runtime::new());
    app.reduced_motion = true;
    app
}

/// A `kube.contexts` answer: two contexts, one current, one with no namespace.
fn answer() -> Value {
    json!({"current_context": "dev", "contexts": [
        {"name": "dev", "cluster": "c-dev", "user": "u-dev", "namespace": "team-a", "current": true},
        {"name": "prod", "cluster": "c-prod", "user": "u-prod", "namespace": null, "current": false},
    ], "omitted": 0})
}

#[test]
fn a_missing_kubectl_lists_nothing_and_an_unreadable_kubeconfig_says_so() {
    let mut state = State::default();
    state.listed(&answer());
    let names: Vec<&str> = state.contexts.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(names, ["dev", "prod"], "in Core's order");
    assert!(state.contexts[0].current && !state.contexts[1].current);
    state.listed(&json!({"error": {"code": "unavailable", "message": "could not run kubectl"}}));
    assert!(state.contexts.is_empty() && state.problem.is_none());
    state.listed(&json!({"error": {"code": "invalid_state",
        "message": "kubectl could not read the kubeconfig: yaml: line 3\u{1b}[31m"}}));
    let problem = state.problem.clone().expect("said");
    assert!(problem.starts_with("kubectl could not read the kubeconfig"));
    assert!(!problem.contains('\u{1b}'), "Core's words, made plain");
    // Contexts beyond Core's bound are counted, not dropped silently.
    let mut many = answer();
    many["omitted"] = json!(12);
    state.listed(&many);
    assert_eq!(state.omitted, 12);
}

#[test]
fn a_quiet_read_that_fails_is_not_reported_and_only_this_windows_reads_are_taken() {
    let mut app = app();
    let failed = json!({"error": {"code": "unavailable", "message": "could not run kubectl"}});
    assert!(
        !app.connection_read_answered("kube.pane_context", &failed),
        "an answer nobody here asked for is the caller's to report"
    );
    app.conn.quiet.push("kube.pane_context".into());
    assert!(app.connection_read_answered("kube.pane_context", &failed));
    assert!(app.conn.quiet.is_empty());
    assert_eq!(app.notices.recent().count(), 0);
    assert!(!app.connection_read_answered("host.list", &json!([])));
}

#[test]
fn reads_that_never_answer_do_not_pile_up() {
    let mut app = app();
    for _ in 0..200 {
        app.conn.quiet.push("kube.pane_context".into());
        app.ask_quietly("kube.pane_context", json!({"pane": "nope"}));
    }
    assert!(app.conn.quiet.len() <= 65, "{}", app.conn.quiet.len());
}

fn state(rows: Value) -> Vec<PaneRow> {
    pane_rows(&json!({"rows": rows}))
}

#[test]
fn a_pane_opened_on_a_context_wears_it_and_two_panes_differ() {
    let mut app = app();
    let rows = state(json!([
        {"pane": "p1", "title": "one", "kube": {"context": "dev", "namespace": "team-a"}},
        {"pane": "p2", "title": "two", "kube": {"context": "prod", "namespace": null}},
        {"pane": "p3", "title": "three"},
        {"pane": "p4", "title": "four", "kube": {"changed": true}},
    ]));
    app.panels.replace_pane_rows(rows.clone());
    app.kube_rows_changed();
    let chip = app.header_location(Some(&rows[0])).unwrap();
    assert_eq!(chip.label, "dev \u{b7} team-a");
    assert!(chip.context && chip.link.is_none() && !chip.historical);
    assert_eq!(chip.spoken(), "Kubernetes context dev \u{b7} team-a");
    assert_eq!(app.header_location(Some(&rows[1])).unwrap().label, "prod");
    assert_eq!(
        app.header_location(Some(&rows[2])),
        None,
        "no badge, no guess"
    );
    assert!(
        app.conn.kube.seen.is_empty(),
        "nothing is asked with no tool in front"
    );
    // The sidebar's host chip stays about the machine.
    assert_eq!(app.pane_location(Some(&rows[0])), None);
}

#[test]
fn a_tool_in_front_is_asked_about_once_and_unknown_is_said_not_guessed() {
    let mut app = app();
    let with_tool = state(json!([
        {"pane": "p1", "title": "one", "process": "k9s", "kube_tool": true,
         "kube": {"context": "dev", "namespace": "team-a"}},
        {"pane": "p2", "title": "two", "process": "kubectl", "kube_tool": true},
    ]));
    app.panels.replace_pane_rows(with_tool.clone());
    app.kube_rows_changed();
    // Core has no such panes here, so nothing is known yet: no badge, not even the launch record
    // (the tool may be using another kubeconfig).
    assert_eq!(app.conn.kube.seen.len(), 2);
    assert_eq!(app.header_location(Some(&with_tool[0])), None);
    assert!(app.conn.quiet.is_empty());
    assert_eq!(app.notices.recent().count(), 0, "a failed ask is silent");
    app.conn.kube.resolved(
        &json!({"pane": "p1", "context": "prod", "namespace": "payments",
        "source": "process_environment", "program": "k9s"}),
    );
    app.conn
        .kube
        .resolved(&json!({"pane": "p2", "context": null, "namespace": null,
        "source": "unknown", "reason": "the program's environment cannot be read"}));
    app.conn
        .kube
        .resolved(&json!({"pane": "gone", "context": "x", "source": "open_pane"}));
    assert_eq!(
        app.header_location(Some(&with_tool[0])).unwrap().label,
        "prod \u{b7} payments",
        "what the tool uses, not what the pane was opened on"
    );
    let unknown = app.header_location(Some(&with_tool[1])).unwrap();
    assert_eq!(unknown.label, UNKNOWN);
    assert_eq!(unknown.spoken(), "Kubernetes context unknown");
    // The same rows again ask nothing more and keep the answers.
    app.kube_rows_changed();
    assert_eq!(
        app.header_location(Some(&with_tool[0])).unwrap().label,
        "prod \u{b7} payments"
    );
    // Another tool in the same pane is a new question; a tool that left takes its answer along.
    let after = state(json!([
        {"pane": "p1", "title": "one", "process": "helm", "kube_tool": true,
         "kube": {"context": "dev", "namespace": "team-a"}},
        {"pane": "p2", "title": "two", "process": "zsh"},
    ]));
    app.panels.replace_pane_rows(after.clone());
    app.kube_rows_changed();
    assert_eq!(app.header_location(Some(&after[0])), None);
    assert_eq!(app.header_location(Some(&after[1])), None);
    assert_eq!(app.conn.kube.seen.len(), 1);
    // With the tool gone, a pane opened on a context shows that again.
    let rest = state(json!([
        {"pane": "p1", "title": "one", "process": "zsh",
         "kube": {"context": "dev", "namespace": "team-a"}},
    ]));
    app.panels.replace_pane_rows(rest.clone());
    app.kube_rows_changed();
    assert_eq!(
        app.header_location(Some(&rest[0])).unwrap().label,
        "dev \u{b7} team-a"
    );
    assert!(app.conn.kube.seen.is_empty());
}

#[test]
fn a_host_location_comes_before_a_context_and_hostile_names_are_made_plain() {
    let app = app();
    let rows = state(json!([
        {"pane": "p1", "title": "one", "host": "me@alpha.example",
         "kube": {"context": "dev", "namespace": "team-a"}},
        {"pane": "p2", "title": "two",
         "kube": {"context": "dev\u{1b}[2J\u{202e}", "namespace": ""}},
    ]));
    let chip = app.header_location(Some(&rows[0])).unwrap();
    assert!(!chip.context);
    assert_eq!(chip.label, "me@alpha.example");
    let chip = app.header_location(Some(&rows[1])).unwrap();
    assert!(!chip.label.contains('\u{1b}') && !chip.label.contains('\u{202e}'));
    assert!(chip.label.starts_with("dev"));
    assert!(!chip.label.contains('\u{b7}'), "an empty namespace is none");
}
