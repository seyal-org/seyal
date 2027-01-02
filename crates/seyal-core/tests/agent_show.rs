mod common;

use std::sync::Arc;

use serde_json::{Value, json};
use seyal_core::{
    access::{self, Caller},
    runtime::Runtime,
};

const ARGV: [&str; 3] = ["/bin/sh", "-c", "echo up; exec sleep 60"];

fn ok(rt: &Arc<Runtime>, action: &str, params: Value) -> Value {
    rt.call(action, params)
        .unwrap_or_else(|e| panic!("{action}: {e}"))
}

/// A lead in its own tab with one agent beside it and four more without a pane.
fn request() -> (Arc<Runtime>, Value, Vec<String>) {
    let rt = Runtime::new();
    let ws = ok(&rt, "workspace.create", json!({"name":"request"}));
    let lead = ok(
        &rt,
        "agent.start",
        json!({"name":"lead","kind":"fixture","argv":ARGV,"workspace":ws["workspace"],"placement":"tab"}),
    );
    let mut names = Vec::new();
    for i in 1..=5 {
        let name = format!("w{i}");
        let mut args = json!({"name":name,"kind":"fixture","argv":ARGV,"parent":"lead"});
        if i == 1 {
            args["placement"] = json!("split");
            args["anchor"] = lead["pane"].clone();
            args["focus"] = json!(false);
        }
        let started = ok(&rt, "agent.start", args);
        if i > 1 {
            // No room for it: it runs on without a pane.
            ok(&rt, "pane.detach", json!({"pane":started["pane"]}));
        }
        names.push(name);
    }
    (rt, lead, names)
}

fn panes(rt: &Arc<Runtime>) -> Vec<(String, String)> {
    let layout = ok(rt, "layout.get", json!({}));
    layout["model"]["panes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| {
            (
                p["id"].as_str().unwrap().into(),
                p["session"].as_str().unwrap().into(),
            )
        })
        .collect()
}

/// The focused pane of the tab in front.
fn front_focus(rt: &Arc<Runtime>) -> Value {
    let tabs = ok(rt, "tab.list", json!({}));
    tabs.as_array()
        .unwrap()
        .iter()
        .find(|t| t["active"] == true)
        .map(|t| t["focus"].clone())
        .unwrap()
}

/// An agent of the request without a pane that nobody closed.
fn start_hidden(rt: &Arc<Runtime>, name: &str) {
    let out = ok(
        rt,
        "agent.start",
        json!({"name":name,"kind":"fixture","argv":ARGV,"parent":"lead"}),
    );
    // Taken from its pane by a tool, not by the person: nothing is remembered as closed.
    if let Some(pane) = out["pane"].as_str() {
        as_tool(rt, |rt| ok(rt, "pane.detach", json!({"pane":pane})));
    }
}

/// A tool with a layout grant, which is not the person.
fn as_tool<T>(rt: &Arc<Runtime>, f: impl FnOnce(&Arc<Runtime>) -> T) -> T {
    let grant = ok(
        rt,
        "token.issue",
        json!({"label":"show","kind":"agent","subject":"show","scopes":["read","control"],"ttl_secs":300}),
    );
    let tool = Caller {
        token: Some(grant["token_id"].as_str().unwrap().to_owned()),
        scopes: ["read", "control"].map(str::to_owned).into(),
        ..Caller::full()
    };
    access::with_caller(Some(tool), || f(rt))
}

fn session_of(rt: &Arc<Runtime>, name: &str) -> String {
    let list = ok(rt, "agent.list", json!({}));
    list.as_array()
        .unwrap()
        .iter()
        .find(|a| a["agent"] == name)
        .unwrap_or_else(|| panic!("no agent {name}: {list}"))["session"]
        .as_str()
        .unwrap()
        .into()
}

#[test]
fn a_request_keeps_one_tab_with_the_lead_and_one_agent_beside_it() {
    let (rt, _, _) = request();
    let shown = panes(&rt);
    assert_eq!(shown.len(), 2, "{shown:?}");
    assert_eq!(shown[0].1, session_of(&rt, "lead"));
    assert_eq!(shown[1].1, session_of(&rt, "w1"));
}

#[test]
fn picking_a_hidden_agent_swaps_the_right_pane_and_nothing_restarts() {
    let (rt, _, _) = request();
    let hidden = session_of(&rt, "w3");
    let old = session_of(&rt, "w1");
    let before = ok(&rt, "session.read", json!({"session":hidden}));
    let out = ok(&rt, "agent.show", json!({"agent":"w3"}));
    assert_eq!(out["shown"], true, "{out}");
    let now = panes(&rt);
    assert_eq!(now.len(), 2);
    assert_eq!(now[1].1, hidden);
    // The agent that made room is alive and keeps its text.
    let kept = ok(&rt, "session.read", json!({"session":old}));
    assert_eq!(kept["exited"], false);
    assert!(kept["text"].as_str().unwrap().contains("up"));
    assert_eq!(
        ok(&rt, "session.read", json!({"session":hidden}))["text"],
        before["text"]
    );
    // And it comes back the same way, with its own pane id.
    ok(&rt, "agent.show", json!({"agent":"w1"}));
    assert_eq!(panes(&rt)[1].1, old);
}

#[test]
fn a_tool_cannot_open_what_the_person_closed_or_moved() {
    let (rt, _, _) = request();
    let pane = panes(&rt)[1].0.clone();
    ok(&rt, "pane.detach", json!({"pane":pane}));
    let grant = ok(
        &rt,
        "token.issue",
        json!({"label":"show","kind":"agent","subject":"show","scopes":["read","control"],"ttl_secs":300}),
    );
    let tool = Caller {
        token: Some(grant["token_id"].as_str().unwrap().to_owned()),
        scopes: ["read", "control"].map(str::to_owned).into(),
        ..Caller::full()
    };
    let by_tool = access::with_caller(Some(tool.clone()), || {
        ok(&rt, "agent.show", json!({"agent":"w1"}))
    });
    assert_eq!(by_tool["reason"], "closed_by_person", "{by_tool}");
    assert_eq!(panes(&rt).len(), 1);
    // A tool limited to other actions is refused outright.
    let mut narrow = tool;
    narrow.actions = Some(vec!["pane.focus".into()]);
    assert!(
        access::with_caller(Some(narrow), || rt
            .call("agent.show", json!({"agent":"w2"})))
        .is_err()
    );
    // The person's own pick opens it again.
    assert_eq!(ok(&rt, "agent.show", json!({"agent":"w1"}))["shown"], true);
    assert_eq!(panes(&rt).len(), 2);
}

#[test]
fn undoing_the_move_of_an_agents_pane_takes_the_closed_by_person_mark_back() {
    let (rt, _, _) = request();
    let pane = panes(&rt)[1].0.clone();
    let ws = ok(&rt, "workspace.list", json!({}))[0]["workspace"].clone();
    let other = ok(&rt, "tab.create", json!({"workspace":ws,"argv":ARGV}));
    // Creating the tab brought it to the front; the person's move is what is undone.
    access::with_caller(Some(Caller::full()), || {
        ok(&rt, "pane.move", json!({"pane":pane,"tab":other["tab"]}))
    });
    let grant = ok(
        &rt,
        "token.issue",
        json!({"label":"show","kind":"agent","subject":"show","scopes":["read","control"],"ttl_secs":300}),
    );
    let tool = Caller {
        token: Some(grant["token_id"].as_str().unwrap().to_owned()),
        scopes: ["read", "control"].map(str::to_owned).into(),
        ..Caller::full()
    };
    let by_tool = access::with_caller(Some(tool.clone()), || {
        ok(&rt, "agent.show", json!({"agent":"w1"}))
    });
    assert_eq!(by_tool["reason"], "closed_by_person", "{by_tool}");
    access::with_caller(Some(Caller::full()), || ok(&rt, "edit.undo", json!({})));
    let again = access::with_caller(Some(tool), || rt.call("agent.show", json!({"agent":"w1"})));
    assert!(
        again
            .as_ref()
            .map_or(true, |v| v["reason"] != "closed_by_person"),
        "{again:?}"
    );
}

#[test]
fn a_tab_the_person_arranged_is_left_alone() {
    let (rt, _, _) = request();
    let pane = panes(&rt)[0].0.clone();
    ok(
        &rt,
        "pane.split",
        json!({"pane":pane,"dir":"down","argv":ARGV}),
    );
    let before = panes(&rt);
    // A tool is told so (an agent the person did not close).
    start_hidden(&rt, "w6");
    let out = as_tool(&rt, |rt| ok(rt, "agent.show", json!({"agent":"w6"})));
    assert_eq!(out["reason"], "arranged_by_hand");
    assert_eq!(panes(&rt).len(), 3);
    // The person's pick opens it in a tab of its own, with its held id, in front.
    let out = ok(&rt, "agent.show", json!({"agent":"w6"}));
    assert_eq!(out["shown"], true, "{out}");
    let now = panes(&rt);
    assert_eq!(now.len(), 4, "{now:?}");
    assert!(now.iter().any(|p| p.1 == session_of(&rt, "w6")));
    assert_eq!(panes(&rt)[..3], before[..]);
    assert_eq!(front_focus(&rt), out["pane"]);
}

#[test]
fn a_stale_run_or_the_lead_is_refused() {
    let (rt, _, _) = request();
    assert!(rt.call("agent.show", json!({"agent":"lead"})).is_err());
    assert!(
        rt.call("agent.show", json!({"agent":"w2","run":"0".repeat(32)}))
            .is_err()
    );
}

#[test]
fn every_agent_of_the_request_can_get_a_pane_for_the_person() {
    let (rt, _, _) = request();
    ok(&rt, "agent.show", json!({"agent":"w4","all":true}));
    assert_eq!(panes(&rt).len(), 6);
}

#[test]
fn the_window_reports_a_grid_and_only_the_person_may() {
    let rt = Runtime::new();
    let ws = ok(&rt, "workspace.create", json!({"name":"grid"}));
    let first = ok(
        &rt,
        "tab.create",
        json!({"workspace":ws["workspace"],"argv":ARGV}),
    );
    let tab = first["tab"].clone();
    ok(
        &rt,
        "layout.report_grid",
        json!({"tab":tab,"columns":160,"rows":40}),
    );
    let grant = ok(
        &rt,
        "token.issue",
        json!({"label":"grid","kind":"agent","subject":"grid","scopes":["read","control","input","task"],"ttl_secs":300}),
    );
    let tool = Caller {
        token: Some(grant["token_id"].as_str().unwrap().to_owned()),
        scopes: ["read", "control", "input", "task"]
            .map(str::to_owned)
            .into(),
        ..Caller::full()
    };
    // Two readable side by side panes fit 160 columns; a tool's split is placed, not guessed.
    let split = access::with_caller(Some(tool.clone()), || {
        ok(
            &rt,
            "pane.split",
            json!({"pane":first["pane"],"dir":"right","argv":ARGV}),
        )
    });
    assert_eq!(split["placement"]["reason"], "placed", "{split}");
    assert!(
        access::with_caller(Some(tool), || rt.call(
            "layout.report_grid",
            json!({"tab":tab,"columns":400,"rows":100})
        ))
        .is_err()
    );
}

#[test]
fn lead_and_all_agents_is_two_scrolling_columns_of_readable_width() {
    for columns in [130u16, 200] {
        let (rt, lead, _) = request();
        // The chooser shows the hidden agents itself; nothing is asked of agent.show first.
        assert_eq!(panes(&rt).len(), 2);
        let _ = lead;
        let tab = ok(&rt, "agent.list", json!({}))[0]["tab"]["id"].clone();
        ok(
            &rt,
            "layout.report_grid",
            json!({"tab":tab,"columns":columns,"rows":40}),
        );
        let open = ok(
            &rt,
            "layout.choose",
            json!({"operation":"open","tab":tab,"columns":columns}),
        );
        ok(
            &rt,
            "layout.choose",
            json!({"operation":"apply","lease":open["lease"],"preset":"lead_and_all_agents"}),
        );
        let layout = ok(&rt, "layout.get", json!({}));
        let rects = layout["rects"][tab.as_str().unwrap()].as_array().unwrap();
        assert_eq!(rects.len(), 6, "{rects:?}");
        let visible: Vec<_> = rects
            .iter()
            .filter(|r| r["rect"][0].as_f64().unwrap() < 0.99)
            .collect();
        assert_eq!(visible.len(), 2, "{rects:?}");
        for r in visible {
            let cells = r["rect"][2].as_f64().unwrap() * f64::from(columns);
            assert!(cells >= 50.0, "{cells} columns at {columns}");
        }
    }
}

#[test]
fn undo_of_lead_and_all_agents_hides_the_agents_it_showed_and_keeps_them_running() {
    let (rt, _, _) = request();
    let before = panes(&rt);
    assert_eq!(before.len(), 2);
    let tab = ok(&rt, "agent.list", json!({}))[0]["tab"]["id"].clone();
    ok(
        &rt,
        "layout.report_grid",
        json!({"tab":tab,"columns":200,"rows":40}),
    );
    let open = access::with_caller(Some(Caller::full()), || {
        ok(
            &rt,
            "layout.choose",
            json!({"operation":"open","tab":tab,"columns":200}),
        )
    });
    access::with_caller(Some(Caller::full()), || {
        ok(
            &rt,
            "layout.choose",
            json!({"operation":"apply","lease":open["lease"],"preset":"lead_and_all_agents"}),
        )
    });
    assert_eq!(panes(&rt).len(), 6);
    access::with_caller(Some(Caller::full()), || ok(&rt, "edit.undo", json!({})));
    assert_eq!(panes(&rt), before, "undo gives the arrangement from before");
    let listed = ok(&rt, "agent.list", json!({}));
    assert_eq!(
        listed.as_array().unwrap().len(),
        6,
        "every agent still runs"
    );
}

#[test]
fn undo_of_lead_and_all_agents_is_refused_when_a_shown_agent_ended_but_its_terminal_stays() {
    let (rt, _, _) = request();
    let tab = ok(&rt, "agent.list", json!({}))[0]["tab"]["id"].clone();
    ok(
        &rt,
        "layout.report_grid",
        json!({"tab":tab,"columns":200,"rows":40}),
    );
    let open = access::with_caller(Some(Caller::full()), || {
        ok(
            &rt,
            "layout.choose",
            json!({"operation":"open","tab":tab,"columns":200}),
        )
    });
    access::with_caller(Some(Caller::full()), || {
        ok(
            &rt,
            "layout.choose",
            json!({"operation":"apply","lease":open["lease"],"preset":"lead_and_all_agents"}),
        )
    });
    let shown = panes(&rt);
    assert_eq!(shown.len(), 6);
    ok(
        &rt,
        "agent.close",
        json!({"agent":"w3","detach":true,"confirm":true}),
    );
    let undo = access::with_caller(Some(Caller::full()), || rt.call("edit.undo", json!({})));
    assert!(undo.is_err(), "undo is refused");
    assert_eq!(panes(&rt).len(), 6, "the terminal's pane stays");
}

#[test]
fn an_old_lease_cannot_show_agents_after_the_tab_changed() {
    let (rt, _, _) = request();
    let tab = ok(&rt, "agent.list", json!({}))[0]["tab"]["id"].clone();
    ok(
        &rt,
        "layout.report_grid",
        json!({"tab":tab,"columns":200,"rows":40}),
    );
    let open = ok(
        &rt,
        "layout.choose",
        json!({"operation":"open","tab":tab,"columns":200}),
    );
    let lead_pane = panes(&rt)[0].0.clone();
    ok(
        &rt,
        "pane.split",
        json!({"pane":lead_pane,"dir":"down","argv":ARGV}),
    );
    let before = panes(&rt).len();
    let refused = rt.call(
        "layout.choose",
        json!({"operation":"apply","lease":open["lease"],"preset":"lead_and_all_agents"}),
    );
    assert!(refused.is_err());
    assert_eq!(panes(&rt).len(), before, "nothing was shown");
}

#[test]
fn six_agents_in_one_window_make_two_readable_panes_and_four_without() {
    for columns in [130u16, 200] {
        let rt = Runtime::new();
        let ws = ok(&rt, "workspace.create", json!({"name":"six"}));
        let lead = ok(
            &rt,
            "agent.start",
            json!({"name":"lead","kind":"fixture","argv":ARGV,"workspace":ws["workspace"],"placement":"tab"}),
        );
        let tab = ok(&rt, "agent.list", json!({}))[0]["tab"]["id"].clone();
        ok(
            &rt,
            "layout.report_grid",
            json!({"tab":tab,"columns":columns,"rows":40}),
        );
        let grant = ok(
            &rt,
            "token.issue",
            json!({"label":"six","kind":"agent","subject":"six","scopes":["read","control","input","task"],"ttl_secs":300}),
        );
        let tool = Caller {
            token: Some(grant["token_id"].as_str().unwrap().to_owned()),
            scopes: ["read", "control", "input", "task"]
                .map(str::to_owned)
                .into(),
            ..Caller::full()
        };
        for i in 1..=5 {
            access::with_caller(Some(tool.clone()), || {
                ok(
                    &rt,
                    "agent.start",
                    json!({"name":format!("w{i}"),"kind":"fixture","argv":ARGV,"parent":"lead",
                           "placement":"auto","anchor":lead["pane"],"focus":false}),
                )
            });
        }
        let layout = ok(&rt, "layout.get", json!({}));
        let rects = layout["rects"][tab.as_str().unwrap()].as_array().unwrap();
        assert_eq!(rects.len(), 2, "{columns}: {rects:?}");
        for r in rects {
            assert!(r["rect"][2].as_f64().unwrap() * f64::from(columns) >= 50.0);
        }
    }
}

#[test]
fn a_window_too_narrow_for_two_readable_panes_shows_one_pane_and_pages_through_the_request() {
    let (rt, _, _) = request();
    let tab = ok(&rt, "agent.list", json!({}))[0]["tab"]["id"].clone();
    ok(
        &rt,
        "layout.report_grid",
        json!({"tab":tab,"columns":76,"rows":40}),
    );
    // The person picks an agent: one pane, not two of 38 columns.
    let out = ok(&rt, "agent.show", json!({"agent":"w3"}));
    assert_eq!(out["shown"], true, "{out}");
    let now = panes(&rt);
    assert_eq!(now.len(), 1, "{now:?}");
    assert_eq!(now[0].1, session_of(&rt, "w3"));
    // The lead pages in like any other, and nothing restarted.
    let out = ok(&rt, "agent.show", json!({"agent":"lead"}));
    assert_eq!(out["shown"], true, "{out}");
    let now = panes(&rt);
    assert_eq!(
        (now.len(), now[0].1.as_str()),
        (1, session_of(&rt, "lead").as_str())
    );
    let kept = ok(
        &rt,
        "session.read",
        json!({"session":session_of(&rt, "w3")}),
    );
    assert_eq!(kept["exited"], false);
    // A wide window again: the lead with one agent beside it.
    ok(
        &rt,
        "layout.report_grid",
        json!({"tab":tab,"columns":200,"rows":40}),
    );
    ok(&rt, "agent.show", json!({"agent":"w2"}));
    assert_eq!(panes(&rt).len(), 2);
}

/// What the person sees after a pick: the pane and whether it is in a tab of its own.
fn picked(rt: &Arc<Runtime>, agent: &str) -> Value {
    let out = ok(rt, "agent.show", json!({"agent":agent}));
    assert_eq!(out["shown"], true, "{out}");
    let session = session_of(rt, agent);
    let pane = panes(rt)
        .into_iter()
        .find(|p| p.1 == session)
        .unwrap_or_else(|| panic!("{agent} has no pane: {out}"));
    assert_eq!(out["pane"], pane.0.as_str(), "{out}");
    assert_eq!(front_focus(rt), out["pane"], "in front and focused");
    out
}

#[test]
fn an_agent_whose_lead_lost_its_pane_opens_in_a_tab_of_its_own_for_the_person() {
    let (rt, _, _) = request();
    let lead_pane = panes(&rt)[0].0.clone();
    ok(&rt, "pane.detach", json!({"pane":lead_pane}));
    // A tool is refused, the person is not.
    start_hidden(&rt, "w6");
    let by_tool = as_tool(&rt, |rt| rt.call("agent.show", json!({"agent":"w6"})));
    assert!(by_tool.is_err(), "{by_tool:?}");
    let out = picked(&rt, "w3");
    assert_eq!(out["own_tab"], true, "{out}");
    // The next hidden agent gets its own tab as well, and w3 keeps its pane.
    picked(&rt, "w4");
    assert!(panes(&rt).iter().any(|p| p.1 == session_of(&rt, "w3")));
}

#[test]
fn an_agent_whose_lead_and_tab_were_closed_is_still_shown_to_the_person() {
    let (rt, _, _) = request();
    let tab = ok(&rt, "agent.list", json!({}))[0]["tab"]["id"].clone();
    ok(&rt, "tab.close", json!({"tab":tab,"confirm":true}));
    // Whatever is left of the request, a running agent can be picked.
    let mut shown = 0;
    for name in ["w3", "w4"] {
        let alive = ok(&rt, "agent.list", json!({}))
            .as_array()
            .unwrap()
            .iter()
            .any(|a| a["agent"] == name);
        if alive {
            picked(&rt, name);
            shown += 1;
        }
    }
    assert!(shown > 0, "no agent was left to show");
}

#[test]
fn a_narrow_tab_never_closes_a_pane_the_chosen_agent_does_not_replace() {
    let (rt, _, _) = request();
    let tab = ok(&rt, "agent.list", json!({}))[0]["tab"]["id"].clone();
    ok(
        &rt,
        "layout.report_grid",
        json!({"tab":tab,"columns":76,"rows":40}),
    );
    // w1 has a pane already: the pick only goes there, in both tabs.
    let before = panes(&rt);
    let out = ok(&rt, "agent.show", json!({"agent":"w1"}));
    assert_eq!(out["changed"], false, "{out}");
    assert_eq!(panes(&rt), before);
    // w1 in a tab of its own: picking it leaves the lead where it is.
    let w1 = panes(&rt)[1].0.clone();
    let ws = ok(&rt, "agent.list", json!({}))[0]["workspace"].clone();
    let own = ok(&rt, "tab.create", json!({"workspace":ws,"argv":ARGV}));
    ok(&rt, "pane.move", json!({"pane":w1,"tab":own["tab"]}));
    let before = panes(&rt);
    let out = ok(&rt, "agent.show", json!({"agent":"w1"}));
    assert_eq!(out["changed"], false, "{out}");
    assert_eq!(panes(&rt), before, "no pane of the person was closed");
}

#[test]
fn a_narrow_tab_arranged_as_the_lead_and_two_agents_is_left_as_arranged() {
    let (rt, _, _) = request();
    let tab = ok(&rt, "agent.list", json!({}))[0]["tab"]["id"].clone();
    ok(&rt, "agent.show", json!({"agent":"w2","all":true}));
    ok(
        &rt,
        "layout.report_grid",
        json!({"tab":tab,"columns":76,"rows":40}),
    );
    let before = panes(&rt);
    assert!(before.len() > 2);
    let out = ok(&rt, "agent.show", json!({"agent":"lead"}));
    assert_eq!(out["changed"], false, "{out}");
    assert_eq!(panes(&rt), before);
    // A hidden agent (after one is taken away by a tool) opens in a tab of its own.
    let extra = panes(&rt).len();
    start_hidden(&rt, "w7");
    let out = picked(&rt, "w7");
    assert_eq!(out["own_tab"], true, "{out}");
    assert_eq!(panes(&rt).len(), extra + 1);
    assert_eq!(panes(&rt)[..extra], before[..]);
}

#[test]
fn after_a_cold_restart_a_hidden_agent_the_person_reopens_has_a_pane() {
    let path = common::unique_dir("show-restart").join("layout.json");
    {
        let rt = Runtime::try_with_state(Some(path.clone())).unwrap();
        let ws = ok(&rt, "workspace.create", json!({"name":"request"}));
        let lead = ok(
            &rt,
            "agent.start",
            json!({"name":"lead","kind":"fixture","argv":ARGV,"workspace":ws["workspace"],"placement":"tab"}),
        );
        ok(
            &rt,
            "agent.start",
            json!({"name":"w1","kind":"fixture","argv":ARGV,"parent":"lead","placement":"split","anchor":lead["pane"],"focus":false}),
        );
        // w2 runs hidden: the tab is full with the lead and w1.
        let out = as_tool(&rt, |rt| {
            ok(
                rt,
                "agent.start",
                json!({"name":"w2","kind":"fixture","argv":ARGV,"parent":"lead","placement":"split","anchor":lead["pane"]}),
            )
        });
        let _ = out;
        rt.shutdown(std::time::Duration::from_secs(5));
    }
    let rt = Runtime::try_with_state(Some(path)).unwrap();
    rt.cold_restore();
    // Every pane of the saved layout is back; the hidden agent has no pane and no session.
    let before = panes(&rt).len();
    // The person reopens it as the app does (a tab of its own): it has a pane.
    let out = ok(
        &rt,
        "agent.start",
        json!({"name":"w2","kind":"fixture","argv":ARGV,"placement":"tab"}),
    );
    assert!(out["pane"].is_string(), "{out}");
    assert_eq!(panes(&rt).len(), before + 1);
    assert!(panes(&rt).iter().any(|p| p.1 == session_of(&rt, "w2")));
    // One started without a place is hidden; the sidebar click (agent.focus) still shows it.
    ok(
        &rt,
        "agent.start",
        json!({"name":"w3","kind":"fixture","argv":ARGV}),
    );
    assert!(!panes(&rt).iter().any(|p| p.1 == session_of(&rt, "w3")));
    let focus = ok(&rt, "agent.focus", json!({"agent":"w3"}));
    assert_eq!(focus["focused"], true, "{focus}");
    assert!(panes(&rt).iter().any(|p| p.1 == session_of(&rt, "w3")));
    assert_eq!(front_focus(&rt), focus["pane"]);
}

#[test]
fn after_a_cold_restart_the_lead_and_every_agent_are_back_and_the_file_is_an_ordinary_layout() {
    let path = common::unique_dir("show-restart4").join("layout.json");
    let (lead_pane, held) = {
        let rt = Runtime::try_with_state(Some(path.clone())).unwrap();
        let ws = ok(&rt, "workspace.create", json!({"name":"request"}));
        let lead = ok(
            &rt,
            "agent.start",
            json!({"name":"lead","kind":"fixture","argv":ARGV,"workspace":ws["workspace"],"placement":"tab"}),
        );
        ok(
            &rt,
            "agent.start",
            json!({"name":"w1","kind":"fixture","argv":ARGV,"parent":"lead","placement":"split","anchor":lead["pane"],"focus":false}),
        );
        let mut held = Vec::new();
        for name in ["w2", "w3"] {
            let out = as_tool(&rt, |rt| {
                ok(
                    rt,
                    "agent.start",
                    json!({"name":name,"kind":"fixture","argv":ARGV,"parent":"lead","placement":"split","anchor":lead["pane"]}),
                )
            });
            // Not in the layout: `pane` is null, the id held for it is `held_pane`.
            assert!(out["pane"].is_null(), "{out}");
            held.push(out["held_pane"].as_str().unwrap().to_owned());
        }
        assert_eq!(panes(&rt).len(), 2, "two agents are hidden");
        rt.shutdown(std::time::Duration::from_secs(5));
        (lead["pane"].as_str().unwrap().to_owned(), held)
    };
    // A reader of the older format: the same keys, schema and shapes as any layout.
    let file: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    assert_eq!(file["schema"], 3, "{file}");
    for key in file["model"].as_object().unwrap().keys() {
        assert!(
            [
                "workspaces",
                "panes",
                "active_workspace",
                "next",
                "templates",
                "scrolling_templates",
                "session_names",
                "initial_suppressed_notice",
            ]
            .contains(&key.as_str()),
            "a key an older reader does not know: {key}"
        );
    }
    let rt = Runtime::try_with_state(Some(path)).unwrap();
    rt.cold_restore();
    let now = panes(&rt);
    assert_eq!(now.len(), 4, "{now:?}");
    for id in held.iter().chain([&lead_pane]) {
        assert!(now.iter().any(|p| &p.0 == id), "{id} is back: {now:?}");
    }
    // Each is listed in a tab and can be clicked to.
    let tabs = ok(&rt, "tab.list", json!({}));
    assert!(tabs.as_array().unwrap().len() >= 3, "{tabs}");
    for id in &held {
        ok(&rt, "pane.reveal", json!({"pane":id}));
    }
}

#[test]
fn a_tool_showing_an_agent_in_a_narrow_tab_never_moves_the_focus_or_the_tab_in_front() {
    let (rt, _, _) = request();
    let tab = ok(&rt, "agent.list", json!({}))[0]["tab"]["id"].clone();
    ok(
        &rt,
        "layout.report_grid",
        json!({"tab":tab,"columns":76,"rows":40}),
    );
    // The person picks w3: it is the one pane of the narrow tab.
    ok(&rt, "agent.show", json!({"agent":"w3"}));
    // Then the person works in another tab.
    let workspace = ok(&rt, "agent.list", json!({}))[0]["workspace"].clone();
    ok(
        &rt,
        "tab.create",
        json!({"workspace":workspace,"name":"elsewhere"}),
    );
    let focus = front_focus(&rt);
    let front = ok(&rt, "tab.list", json!({}))
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["active"] == true)
        .map(|t| t["id"].clone())
        .unwrap();
    assert_ne!(front, tab, "the person is in another tab");
    // A tool shows w3 again: nothing moves.
    let out = as_tool(&rt, |rt| rt.call("agent.show", json!({"agent":"w3"})));
    assert!(
        out.is_err() || out.as_ref().is_ok_and(|v| v["changed"] == false),
        "{out:?}"
    );
    assert_eq!(front_focus(&rt), focus, "the focus stayed");
    let now = ok(&rt, "tab.list", json!({}))
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["active"] == true)
        .map(|t| t["id"].clone())
        .unwrap();
    assert_eq!(now, front, "the tab in front stayed");
}
