//! Pods in plain words, the filter for the ones in trouble, and the letters that run a pod's
//! Shell, Logs and Forward.

use super::*;

const NOW: &str = "2026-12-20T10:30:00Z";

fn reply() -> Value {
    json!({"pods": [
        {"name": "api-1", "status": "Running", "ready": "2/2", "restarts": 0,
         "created": "2026-12-15T10:30:00Z"},
        {"name": "cache-0", "status": "CrashLoopBackOff", "ready": "0/1", "restarts": 14,
         "created": "2026-12-20T07:30:00Z"},
        {"name": "web-2", "status": "ContainerCreating", "ready": "0/1", "restarts": 0,
         "created": "2026-12-20T10:18:00Z"},
        {"name": "job-9", "status": "Completed", "restarts": 0,
         "created": "2026-12-18T10:30:00Z"},
        {"name": "db-0", "status": "ImagePullBackOff", "ready": "0/1", "restarts": 0,
         "created": "2026-12-20T10:00:00Z"}
    ], "as_of": "14:20"})
}

fn loaded() -> App {
    let mut app = app();
    pick_context(&mut app, "staging-eu");
    load(&mut app);
    answered(&mut app, "kube.pods", &reply());
    app
}

#[test]
fn a_pod_state_is_told_in_plain_words() {
    let now = pods::unix_of(NOW).unwrap();
    let (rows, _) = pods::page_rows(&reply(), now);
    let line = |name: &str| {
        let row = rows.iter().find(|r| r.name == name).unwrap();
        pods::state_line(row)
    };
    assert_eq!(line("api-1"), "Running 2 of 2 ready, Started 5 days ago");
    assert_eq!(
        line("cache-0"),
        "Keeps crashing 14 restarts, Started 3 hours ago"
    );
    assert_eq!(line("web-2"), "Starting, Started 12 min ago");
    assert_eq!(line("job-9"), "Finished, Started 2 days ago");
    assert_eq!(line("db-0"), "Cannot get its image, Started 30 min ago");
    // Kubernetes' own word is kept beside the plain one.
    let crashing = rows.iter().find(|r| r.name == "cache-0").unwrap();
    assert_eq!(crashing.status, "CrashLoopBackOff");
    assert!(crashing.problem);
    let fine: Vec<_> = rows
        .iter()
        .filter(|r| !r.problem)
        .map(|r| &*r.name)
        .collect();
    assert_eq!(
        fine,
        ["api-1", "web-2", "job-9"],
        "starting and finished are not trouble"
    );
}

#[test]
fn the_filter_shows_the_pods_in_trouble_alone() {
    let mut app = loaded();
    let all = said(&app);
    assert!(
        all.contains(&"All 5, button, selected".to_owned()),
        "{all:?}"
    );
    assert!(all.contains(&"Problems 2, button".to_owned()), "{all:?}");
    assert!(all.iter().any(|w| w.starts_with("api-1, ")));
    // From the keyboard: Tab to the filter, then the arrow.
    focus_on(&app, Focus::Load);
    assert!(press(&mut app, NamedKey::Tab));
    assert_eq!(app.cx.kube.0.borrow().focus, Focus::Filter);
    assert!(press(&mut app, NamedKey::ArrowRight));
    let only = said(&app);
    assert!(only.iter().any(|w| w.starts_with("cache-0, ")), "{only:?}");
    assert!(only.iter().any(|w| w.starts_with("db-0, ")), "{only:?}");
    assert!(!only.iter().any(|w| w.starts_with("api-1, ")), "{only:?}");
    assert!(only.contains(&"Problems 2, button, selected".to_owned()));
    // The counts stay those of the whole read, and Left comes back.
    assert!(only.contains(&"All 5, button".to_owned()));
    assert!(press(&mut app, NamedKey::ArrowLeft));
    assert!(said(&app).iter().any(|w| w.starts_with("api-1, ")));
}

#[test]
fn a_pod_acted_on_under_the_filter_is_the_pod_shown() {
    let mut app = loaded();
    focus_on(&app, Focus::Filter);
    assert!(press(&mut app, NamedKey::ArrowRight));
    focus_on(&app, Focus::Pods(0));
    assert!(press(&mut app, NamedKey::Enter));
    let sent = launched(&app);
    assert_eq!(sent.last().unwrap().1["pod"], "cache-0", "{sent:?}");
}

#[test]
fn a_namespace_without_trouble_says_so() {
    let mut app = app();
    pick_context(&mut app, "staging-eu");
    load(&mut app);
    answered(
        &mut app,
        "kube.pods",
        &json!({"pods": [{"name": "a", "status": "Running", "ready": "1/1", "restarts": 0}]}),
    );
    focus_on(&app, Focus::Filter);
    press(&mut app, NamedKey::ArrowRight);
    assert!(
        said(&app)
            .iter()
            .any(|w| w == "No pod has a problem in namespace payments.")
    );
}

#[test]
fn a_pod_has_a_key_for_shell_logs_and_forward() {
    let mut app = loaded();
    focus_on(&app, Focus::Pods(0));
    let letter =
        |app: &mut App, c: &str| super::key(app, Page::Kubernetes, &WinitKey::Character(c.into()));
    assert!(letter(&mut app, "s"));
    assert!(letter(&mut app, "L"));
    let sent = launched(&app);
    assert_eq!(sent[1].0, "kube.exec_pane");
    assert_eq!(sent[1].1["pod"], "api-1");
    assert_eq!(sent[2].0, "kube.logs_pane");
    assert!(letter(&mut app, "f"));
    assert!(app.form.is_some(), "the ports form");
    // Other letters are left to the search, and only a pod has these.
    assert!(!letter(&mut app, "x"));
    focus_on(&app, Focus::List);
    assert!(!letter(&mut app, "s"));
}

#[test]
fn the_selected_pods_buttons_say_their_keys() {
    let app = loaded();
    let mut scene = UiScene::default();
    draw(&app, &mut scene, Page::Kubernetes, AREA, None);
    let texts: Vec<String> = scene.texts().iter().map(|t| t.text.clone()).collect();
    for want in ["Shell S", "Logs L", "Forward\u{2026} F"] {
        assert!(texts.contains(&want.to_owned()), "{want}: {texts:?}");
    }
}

#[test]
fn a_capped_read_never_says_no_pod_has_a_problem() {
    let pods = Pods {
        context: "staging-eu".into(),
        namespace: "web".into(),
        rows: Vec::new(),
        omitted: 40,
        problem: None,
        at: "14:20".into(),
    };
    assert_eq!(empty_list(&pods, true), "No problems among the pods shown.");
    assert_eq!(empty_list(&pods, false), "No pods to show from this read.");
    let whole = Pods { omitted: 0, ..pods };
    assert_eq!(
        empty_list(&whole, true),
        "No pod has a problem in namespace web."
    );
}
