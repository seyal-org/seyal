use super::*;
use crate::agents::{task_model::RequestReceipt, team::Task};
use serde_json::json;

#[test]
fn keyed_replay_precedes_missing_dependency_but_conflicting_input_does_not_replay() {
    let rt = Arc::new(Runtime::new());
    let original = json!({
        "new":{"kind":"standin","name":"never-launched","argv":["/bin/sh","-c","exit 0"]},
        "task":"original intent",
        "after":["t-evicted"],
        "request_id":"replay-after-eviction"
    });
    let request_id = original["request_id"].as_str().unwrap();
    let scope = super::super::task_scope::task_request_scope("client", "");
    let fingerprint = super::super::task_scope::task_request_fingerprint(&original);
    rt.x_team(|team| {
        team.tasks.insert(
            "t1".into(),
            Task {
                parent: "client".into(),
                child: "archived-child".into(),
                parent_session: String::new(),
                child_session: String::new(),
                depth: 1,
                status: "done".into(),
                result: None,
                created_ms: 1,
                summary: "prior task".into(),
                delivery: "delivered".into(),
                kind: "task",
                ext: Some(Box::default()),
            },
        );
        team.request_receipts.insert(
            super::super::task_scope::task_request_key(&scope, request_id),
            RequestReceipt {
                fingerprint,
                task_id: "t1".into(),
                outcome: "done".into(),
                erased: false,
            },
        );
    });

    let replay = rt
        .start_task(&original, super::super::task_shape::Shape::Task)
        .unwrap();
    assert_eq!(replay["task"], "t1");
    assert_eq!(replay["replayed"], true);

    let mut conflicting = original;
    conflicting["task"] = json!("different intent");
    let error = rt
        .start_task(&conflicting, super::super::task_shape::Shape::Task)
        .unwrap_err();
    assert_eq!(error.code, "request_conflict", "{}", error.message);
}

#[test]
fn p04_task_title_is_optional_and_bounded() {
    let rt = Runtime::new();
    // The dependency keeps the task observable without sending anything to the PTY.
    let assign = |title: Option<&str>| {
        let mut request = json!({"task":"Review the refund endpoint", "after":["t1"], "access":"read",
            "new":{"kind":"generic","argv":["/bin/cat"],"placement":"tab"}});
        if let Some(title) = title {
            request["title"] = json!(title);
        }
        rt.call("agent.task", request)
    };
    let setup = |child| {
        rt.call(
            "agent.start",
            json!({"name":child,"kind":"generic","argv":["/bin/cat"]}),
        )
        .unwrap()
    };
    let root = setup("root");
    rt.x_team(|team| {
        team.next_task = 1;
        team.tasks.insert(
            "t1".into(),
            Task {
                parent: "client".into(),
                child: "root".into(),
                parent_session: String::new(),
                child_session: root["session"].as_str().unwrap().into(),
                depth: 1,
                status: "running".into(),
                result: None,
                created_ms: 1,
                summary: String::new(),
                delivery: "delivered".into(),
                kind: "task",
                ext: Some(Box::default()),
            },
        );
    });
    assert_eq!(assign(None).unwrap()["status"], "waiting");
    assert_eq!(assign(Some(&"é".repeat(40))).unwrap()["status"], "waiting");
    assert_eq!(
        assign(Some(&"é".repeat(41))).unwrap_err().code,
        "invalid_params"
    );
    assert_eq!(assign(Some(" \n ")).unwrap_err().code, "invalid_params");
    let _ = rt.shutdown(Duration::from_secs(2));
}

#[test]
fn p04_tabs_started_for_agents_in_the_same_folder_have_different_names() {
    let rt = Runtime::new();
    let dir = crate::test_support::unique_dir("p04-agent-tabs");
    std::fs::create_dir_all(&dir).unwrap();
    for _ in 0..2 {
        rt.call(
            "agent.start",
            json!({"kind":"generic","argv":["/bin/cat"],"placement":"tab","cwd":dir}),
        )
        .unwrap();
    }
    let tabs = rt.call("tab.list", json!({})).unwrap();
    let names: Vec<_> = tabs
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|tab| tab["name"].as_str())
        .collect();
    assert!(
        names.contains(&"generic") && names.contains(&"generic-2"),
        "{tabs}"
    );
    let _ = rt.shutdown(Duration::from_secs(2));
    crate::test_support::remove_own(&dir).unwrap();
}

#[test]
fn d2_4_two_unnamed_agents_of_one_kind_in_one_folder_are_told_apart_in_the_panel_rows() {
    let rt = Runtime::new();
    let dir = crate::test_support::unique_dir("d24-agent-tabs");
    std::fs::create_dir_all(&dir).unwrap();
    let mut panes = Vec::new();
    for _ in 0..2 {
        let started = rt
            .call(
                "agent.start",
                json!({"kind":"generic","argv":["/bin/cat"],"placement":"tab","cwd":dir}),
            )
            .unwrap();
        panes.push(started["pane"].clone());
    }
    let rows = rt.panel_titles().unwrap();
    let titles: Vec<_> = panes
        .iter()
        .map(|pane| {
            rows.iter().find(|row| &row["pane"] == pane).unwrap()["agent_title"]
                .as_str()
                .unwrap()
                .to_owned()
        })
        .collect();
    assert_ne!(titles[0], titles[1], "{titles:?}");
    assert!(titles[0].starts_with("generic") && titles[1].starts_with("generic-2"), "{titles:?}");
    let _ = rt.shutdown(Duration::from_secs(2));
    crate::test_support::remove_own(&dir).unwrap();
}

#[test]
fn p04_window_uses_task_title_then_task_words_for_unnamed_agents() {
    let rt = Runtime::new();
    rt.call(
        "privacy.config",
        json!({"redact":["synthetic private blueberry lighthouse password"]}),
    )
    .unwrap();
    for (title, text, expected) in [
        (
            Some("Add refund endpoint"),
            "Implement the refund endpoint",
            "Add refund endpoint",
        ),
        (
            None,
            "Implement the refund endpoint with validation, idempotency keys and error handling for partial refunds in the checkout service.",
            "Implement the refund endpoint with…",
        ),
        (
            None,
            "Compare synthetic private blueberry lighthouse password for refunds",
            "Compare *** for refunds",
        ),
    ] {
        let task = rt
            .call(
                "agent.task",
                json!({"title":title,"task":text,"access":"read",
            "new":{"kind":"generic","argv":["/bin/cat"],"placement":"tab"}}),
            )
            .unwrap();
        let titles = rt.panel_titles().unwrap();
        let pane = titles
            .iter()
            .find(|t| t["pane"] == task["placement"]["pane"])
            .unwrap();
        assert_eq!(pane["agent_title"], expected, "{pane}");
        // A manual pane name still takes precedence over the task text.
        rt.call(
            "pane.title",
            json!({"pane":pane["pane"],"title":"Refund API"}),
        )
        .unwrap();
        let titles = rt.panel_titles().unwrap();
        let pane = titles
            .iter()
            .find(|t| t["pane"] == task["placement"]["pane"])
            .unwrap();
        assert_eq!(pane["title"], "Refund API");
        assert_eq!(pane["agent_title"], "Refund API", "{pane}");
        assert_eq!(pane["agent_title_source"], "manual", "{pane}");
    }
    let _ = rt.shutdown(Duration::from_secs(2));
}

#[test]
fn p04b_panel_reports_who_chose_the_agent_title() {
    let rt = Runtime::new();
    let start = |name: Option<&str>| {
        let mut request = json!({"kind":"generic","argv":["/bin/cat"],"placement":"tab"});
        if let Some(name) = name {
            request["name"] = json!(name);
        }
        rt.call("agent.start", request).unwrap()
    };
    let automatic = start(None);
    let named = start(Some("refunds"));
    let row = |started: &Value| {
        rt.call("panel.state", json!({"processes":false})).unwrap()["rows"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["pane"] == started["pane"])
            .unwrap()
            .clone()
    };
    assert_eq!(row(&automatic)["agent_title_source"], "generated");
    assert_eq!(row(&named)["agent_title_source"], "manual");
    assert_eq!(row(&named)["agent_title"], "refunds");

    rt.call("agent.rename", json!({"agent":"refunds","to":"payments"}))
        .unwrap();
    assert_eq!(row(&named)["agent_title_source"], "manual");
    assert_eq!(row(&named)["agent_title"], "payments");
    rt.call(
        "pane.title",
        json!({"pane":named["pane"],"title":"Payment Review"}),
    )
    .unwrap();
    rt.call("agent.rename", json!({"agent":"payments","to":"billing"}))
        .unwrap();
    assert_eq!(row(&named)["agent_title"], "Payment Review");

    // Reusing the exact same spelling is still a deliberate title override.
    rt.call(
        "pane.title",
        json!({"pane":automatic["pane"],"title":automatic["agent"]}),
    )
    .unwrap();
    assert_eq!(row(&automatic)["agent_title_source"], "manual");
    assert_eq!(row(&automatic)["agent_title"], automatic["agent"]);

    rt.call("pane.title", json!({"pane":automatic["pane"],"title":null}))
        .unwrap();
    rt.call(
        "agent.rename",
        json!({"agent":automatic["agent"],"to":"reconciliation"}),
    )
    .unwrap();
    assert_eq!(row(&automatic)["agent_title_source"], "manual");
    assert_eq!(row(&automatic)["agent_title"], "reconciliation");
    let _ = rt.shutdown(Duration::from_secs(2));
}

#[test]
fn p17_a_workers_run_carries_the_task_title_only_while_run_text_is_kept() {
    for keep in [true, false] {
        let rt = Runtime::new();
        rt.call("settings.set", json!({"key":"runs.save_text","value":keep}))
            .unwrap();
        rt.call(
            "agent.task",
            json!({"title":"Add refund endpoint","task":"Implement the refund endpoint","access":"read",
                "new":{"kind":"generic","argv":["/bin/cat"],"placement":"tab"}}),
        )
        .unwrap();
        let list = rt.call("run.list", json!({"limit":20})).unwrap();
        let titles: Vec<_> = list["items"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|run| run["title"].as_str())
            .collect();
        assert_eq!(
            titles,
            if keep {
                vec!["Add refund endpoint"]
            } else {
                vec![]
            },
            "{list}"
        );
        let _ = rt.shutdown(Duration::from_secs(2));
    }
}

/// A tab that only carries its agent's automatic name is not "renamed": the window may show the
/// task title on it. A name the caller gave stays a typed name.
#[test]
fn p04_tab_of_an_unnamed_agent_is_not_a_renamed_tab() {
    let rt = Runtime::new();
    let custom = |rt: &std::sync::Arc<Runtime>, name: &str| {
        let layout = rt.call("layout.get", json!({})).unwrap();
        layout["model"]["workspaces"]
            .as_array()
            .unwrap()
            .iter()
            .flat_map(|ws| ws["tabs"].as_array().unwrap())
            .find(|tab| tab["name"] == name)
            .map(|tab| tab["name_is_custom"] == true)
    };
    rt.call(
        "agent.task",
        json!({"title":"Add refund endpoint","task":"Implement the refund endpoint","access":"read",
            "new":{"kind":"generic","argv":["/bin/cat"],"placement":"tab"}}),
    )
    .unwrap();
    assert_eq!(custom(&rt, "generic"), Some(false));
    rt.call(
        "agent.start",
        json!({"name":"reviewer","kind":"generic","argv":["/bin/cat"],"placement":"tab"}),
    )
    .unwrap();
    assert_eq!(custom(&rt, "reviewer"), Some(true));
    let _ = rt.shutdown(Duration::from_secs(2));
}
