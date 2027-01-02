//! Windows of the Kubernetes page for the tables of other modules' tests.

use super::*;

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

/// A window whose Kubernetes page has read the pods of a namespace, for the table of row menu
/// entries (`palette_input/row_entries_tests.rs`).
pub(in crate::app) fn pods_app() -> App {
    let mut app = app();
    pick_context(&mut app, "staging-eu");
    load(&mut app);
    answered(&mut app, "kube.pods", &pods_reply());
    app
}

/// The actions the page launched, by name.
pub(in crate::app) fn launched_names(app: &App) -> Vec<String> {
    launched(app).into_iter().map(|(name, _)| name).collect()
}
