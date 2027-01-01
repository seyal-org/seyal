//! D2.2, D2.3, D2.4: the short task title of an agent shows in its tab and pane header, a typed
//! name always wins, a folder-named tab takes the task while the agent runs, and a long title is
//! cut only at the end of a whole word.

use super::*;
use serde_json::json;

fn app_with_agent_title(pane: &str, title: Option<&str>) -> App {
    let mut app = App::with_runtime(None, Runtime::new());
    let mut row = json!({"pane": pane, "cwd": "/work/api"});
    if let Some(title) = title {
        row["agent_title"] = json!(title);
    }
    app.panels
        .replace_pane_rows(super::panels::pane_rows(&json!({ "rows": [row] })));
    app
}

#[test]
fn the_pane_header_shows_the_task_then_the_folder_when_the_agent_ends_and_a_typed_name_wins() {
    let app = app_with_agent_title("p1", Some("Add refund endpoint"));
    assert_eq!(
        app.header_words("p1", Some("/work/api")).0,
        "Add refund endpoint"
    );
    // The agent ended: its title is gone and the folder is back.
    let app = app_with_agent_title("p1", None);
    assert_eq!(app.header_words("p1", Some("/work/api")).0, "api");
    // A typed name (Core keeps it as the pane's title override) beats the agent's task.
    let mut app = app_with_agent_title("p1", Some("Add refund endpoint"));
    app.last_layout = json!({"model": {"panes": [{"id": "p1", "title_override": "my pane"}]}});
    assert_eq!(app.header_words("p1", Some("/work/api")).0, "my pane");
}

#[test]
fn a_tab_named_after_its_folder_shows_the_task_and_a_typed_tab_name_wins() {
    let rows = super::panels::pane_rows(&json!({"rows":[
        {"pane":"a", "agent_title":"Add refund endpoint", "cwd":"/work/api"}]}));
    let auto = json!({"name": "api"});
    let typed = json!({"name": "api", "name_is_custom": true});
    assert_eq!(
        super::tabstrip::title_with_pane(&auto, 0, Some("/work/api"), Some(&rows[0])),
        "Add refund endpoint"
    );
    assert_eq!(
        super::tabstrip::title_with_pane(&typed, 0, Some("/work/api"), Some(&rows[0])),
        "api"
    );
    // Without the agent the tab is named after its folder again.
    assert_eq!(
        super::tabstrip::title_with_pane(&auto, 0, Some("/work/api"), None),
        "api"
    );
}

#[test]
fn a_long_title_is_cut_at_the_end_of_a_whole_word_with_an_ellipsis() {
    use super::kit::{Weight, fit_title, text_width_w};
    let title = "Rewrite the payment retry loop so failures back off";
    // From a width that holds the first word and the ellipsis.
    for width in [110.0, 130.0, 180.0, 240.0] {
        let shown = fit_title(title, 13.0, Weight::Medium, width);
        assert!(
            text_width_w(&shown, 13.0, Weight::Medium) <= width,
            "{width}: {shown}"
        );
        if shown != title {
            let body = shown.strip_suffix('\u{2026}').expect("ends in an ellipsis");
            // The cut is between words: what is left is a whole-word prefix of the title.
            assert!(
                title.starts_with(body)
                    && title[body.len()..].starts_with(' ')
                    && !body.ends_with(' '),
                "{width}: {shown:?}"
            );
        }
    }
}

/// Core names the pane after an unnamed agent at launch. When the agent works on a task, the
/// header and the agent row say so; with no task flag (a typed name) the name stays.
#[test]
fn an_agent_pane_named_after_its_kind_shows_the_task_and_a_typed_name_stays() {
    let mut app = App::with_runtime(None, Runtime::new());
    app.panels
        .replace_pane_rows(super::panels::pane_rows(&json!({"rows":[
        {"pane":"p1", "agent_title":"Add refund endpoint", "agent_title_task": true,
         "cwd":"/work/api"},
        {"pane":"p2", "agent_title":"codex in api", "agent_title_task": false,
         "cwd":"/work/api"}]})));
    app.last_layout = json!({"model": {"panes": [
        {"id": "p1", "title_override": "codex"},
        {"id": "p2", "title_override": "codex"}]}});
    assert_eq!(
        app.header_words("p1", Some("/work/api")).0,
        "Add refund endpoint"
    );
    // No task yet: the launch name stays.
    assert_eq!(app.header_words("p2", Some("/work/api")).0, "codex");
}
