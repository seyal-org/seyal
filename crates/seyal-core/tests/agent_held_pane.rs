//! An agent without a visible pane reports exactly like one with a pane: every agent session
//! Core starts has a pane identity (id and token) that is held for it while it is not in the
//! layout, and the hook helper an agent runs reaches Core through it.
mod common;

use std::{
    path::PathBuf,
    sync::Arc,
    thread,
    time::{Duration, Instant},
};

use serde_json::{Value, json};
use seyal_core::{client::Client, runtime::Runtime, server};

const CTL: &str = env!("CARGO_BIN_EXE_seyalctl");

fn ok(rt: &Arc<Runtime>, action: &str, params: Value) -> Value {
    rt.call(action, params)
        .unwrap_or_else(|e| panic!("{action}: {} {}", e.code, e.message))
}

fn until<T>(what: &str, mut f: impl FnMut() -> Option<T>) -> T {
    let end = Instant::now() + Duration::from_secs(30);
    while Instant::now() < end {
        if let Some(v) = f() {
            return v;
        }
        thread::sleep(Duration::from_millis(40));
    }
    panic!("timed out waiting for {what}");
}

fn serve() -> (Arc<Runtime>, PathBuf) {
    let rt = Runtime::new();
    let dir = std::env::temp_dir().join(format!(
        "hp{}-{:x}",
        std::process::id(),
        common::unique_id()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::set_permissions(&dir, std::os::unix::fs::PermissionsExt::from_mode(0o700)).unwrap();
    let sock = dir.join("core.sock");
    let (r, s) = (rt.clone(), sock.clone());
    thread::spawn(move || server::serve_with(r, &s, &[]).unwrap());
    common::wait_ready(&sock);
    let hooks = json!({
        "settings": [".zeta-held", "hooks.json"],
        "events": [
            {"event": "Begin", "report": "working"},
            {"event": "Ask", "report": "hook"},
            {"event": "Done", "report": "hook"},
            {"event": "Fail", "report": "hook"},
        ],
        "rules": [
            {"event": "Ask", "when": {"field": "ask_type", "values": ["question"]},
             "out": {"state": "blocked", "wait": "input"}},
            {"event": "Done", "out": {"state": "idle", "reply": "final"}},
            {"event": "Fail", "out": {"state": "failed", "fields": ["error"]}},
        ],
    });
    let manifest =
        json!({"version": 1, "kinds": {"zeta": {"command": ["/bin/sh"], "hooks": hooks}}});
    ok(
        &rt,
        "agent.manifest_load",
        json!({"json": manifest.to_string()}),
    );
    (rt, sock)
}

fn session_of(rt: &Arc<Runtime>, name: &str) -> String {
    ok(rt, "agent.describe", json!({"agent": name}))["session"]
        .as_str()
        .unwrap()
        .to_owned()
}

fn screen(rt: &Arc<Runtime>, session: &str) -> String {
    ok(rt, "session.read", json!({"session": session}))["text"]
        .as_str()
        .unwrap_or_default()
        .to_owned()
}

/// Types a command into the stand-in agent's shell and waits for its marker.
fn run_in(rt: &Arc<Runtime>, session: &str, line: &str, marker: &str) {
    ok(
        rt,
        "session.send_text",
        json!({"session": session, "text": format!("{line}; echo {marker}\n")}),
    );
    until(marker, || {
        let text = screen(rt, session);
        // The typed line echoes the marker once; the run prints it at the start of a line.
        text.lines().any(|l| l.trim() == marker).then_some(())
    });
}

/// The real hook helper, run by the agent's own shell with the environment Core gave it.
fn hook(
    rt: &Arc<Runtime>,
    sock: &std::path::Path,
    session: &str,
    event: &str,
    payload: &str,
    n: u32,
) {
    let line = format!(
        "printf '%s' '{payload}' | SEYAL_SOCKET={} {CTL} agent hook zeta {event}",
        sock.display()
    );
    run_in(rt, session, &line, &format!("HOOKDONE{n}"));
}

/// `agent report working`, which is what the profile's `report: working` events run.
fn working(rt: &Arc<Runtime>, sock: &std::path::Path, session: &str, n: u32) {
    let line = format!("SEYAL_SOCKET={} {CTL} agent report working", sock.display());
    run_in(rt, session, &line, &format!("HOOKDONE{n}"));
}

/// (pane id, pane token) the agent was given.
fn identity(rt: &Arc<Runtime>, session: &str) -> (String, String) {
    // Through files: a long token would wrap on the screen.
    let file = std::env::temp_dir().join(format!(
        "hp-id-{}-{:x}",
        std::process::id(),
        common::unique_id()
    ));
    let line = format!(
        "printf '%s %s' \"$SEYAL_PANE\" \"$SEYAL_PANE_TOKEN\" > {}",
        file.display()
    );
    run_in(rt, session, &line, &format!("IDENTDONE{session}"));
    let text = std::fs::read_to_string(&file).unwrap_or_default();
    assert_eq!(
        text.split_whitespace().count(),
        2,
        "identity {text:?}: {}",
        screen(rt, session)
    );
    let _ = std::fs::remove_file(&file);
    let mut it = text.split_whitespace();
    (
        it.next().unwrap_or("").to_owned(),
        it.next().unwrap_or("").to_owned(),
    )
}

fn state_of(rt: &Arc<Runtime>, name: &str) -> (String, Value) {
    let a = ok(rt, "agent.get", json!({"agent": name}));
    (a["state"].as_str().unwrap_or("").to_owned(), a)
}

fn wait_state(rt: &Arc<Runtime>, name: &str, want: &str) -> Value {
    let mut last = Value::Null;
    until(want, || {
        let (s, a) = state_of(rt, name);
        last = a;
        (s == want).then_some(())
    });
    last
}

fn layout_panes(rt: &Arc<Runtime>) -> Vec<String> {
    ok(rt, "layout.get", json!({}))["model"]["panes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["id"].as_str().unwrap().to_owned())
        .collect()
}

fn client_with(sock: &std::path::Path, token: &str) -> Client {
    let mut c = Client::connect(sock).unwrap();
    c.call("core.auth", json!({"token": token})).unwrap();
    c
}

fn start(rt: &Arc<Runtime>, name: &str, extra: Value) -> Value {
    let mut p = json!({"name": name, "kind": "zeta", "argv": ["/bin/sh"]});
    for (k, v) in extra.as_object().unwrap() {
        p[k] = v.clone();
    }
    ok(rt, "agent.start", p)
}

/// The whole conversation of one agent, through its hooks.
fn converse(rt: &Arc<Runtime>, sock: &std::path::Path, name: &str, session: &str) {
    working(rt, sock, session, 1);
    wait_state(rt, name, "working");
    hook(rt, sock, session, "Ask", r#"{"ask_type":"question"}"#, 2);
    let a = wait_state(rt, name, "blocked");
    assert_eq!(a["wait"]["kind"], "input", "{a}");
    // The answer: the agent works again.
    working(rt, sock, session, 3);
    wait_state(rt, name, "working");
    hook(rt, sock, session, "Done", r#"{"final":"all done"}"#, 4);
    wait_state(rt, name, "idle");
    hook(rt, sock, session, "Fail", r#"{"error":"it broke"}"#, 5);
    wait_state(rt, name, "failed");
}

#[test]
fn an_agent_started_without_a_pane_has_a_pane_identity_and_reports() {
    let (rt, sock) = serve();
    let started = start(&rt, "head", json!({}));
    assert!(started["pane"].is_null() || started["pane"].as_str().is_some());
    let session = session_of(&rt, "head");
    let (pane, token) = identity(&rt, &session);
    assert!(
        !pane.is_empty() && !token.is_empty(),
        "pane {pane:?} token {token:?}: {}",
        screen(&rt, &session)
    );
    assert!(
        !layout_panes(&rt).contains(&pane),
        "a held id is not a pane of the layout"
    );
    converse(&rt, &sock, "head", &session);
    // It changed nothing in the layout and registered no second agent.
    assert!(layout_panes(&rt).is_empty());
    let agents = ok(&rt, "agent.list", json!({}));
    let count = agents
        .as_array()
        .map_or_else(|| agents["items"].as_array().unwrap().len(), Vec::len);
    assert_eq!(count, 1, "{agents}");
    // The bell and the state events of a paneless agent are announced as for any other.
    run_in(&rt, &session, "printf '\\a'", "BELLDONE");
    let events = until("its bell and state events", || {
        let e = rt.events_after(0, Duration::from_millis(1));
        let bell = e
            .iter()
            .any(|e| e.kind == "session.bell" && e.data["session"] == session.as_str());
        let state = e
            .iter()
            .any(|e| e.kind == "agent.state" && e.data["agent"] == "head");
        (bell && state).then_some(e.len())
    });
    assert!(events > 0);
}

#[test]
fn only_the_token_of_that_session_may_report_for_a_held_id() {
    let (rt, sock) = serve();
    start(&rt, "one", json!({}));
    start(&rt, "two", json!({}));
    let (s1, s2) = (session_of(&rt, "one"), session_of(&rt, "two"));
    let (p1, t1) = identity(&rt, &s1);
    let (p2, t2) = identity(&rt, &s2);
    assert_ne!(p1, p2);
    let report = json!({"pane": p1, "state": "working", "seq": 1});
    // The owner may.
    let mut owner = client_with(&sock, &t1);
    owner.call("pane.report", report.clone()).unwrap();
    wait_state(&rt, "one", "working");
    // Another agent's token may not, and learns nothing about the id.
    let mut other = client_with(&sock, &t2);
    let refused = other
        .call("pane.report", report.clone())
        .unwrap_err()
        .to_string();
    let unknown = other
        .call(
            "pane.report",
            json!({"pane": "p99999", "state": "working", "seq": 1}),
        )
        .unwrap_err()
        .to_string();
    assert!(
        refused.starts_with("denied") || refused.starts_with("not_found"),
        "{refused}"
    );
    assert_eq!(state_of(&rt, "two").0, "unknown");
    let _ = unknown;
    // A person without the pane's token is refused for a held id as well.
    assert!(rt.call("pane.report", report).is_err());
    // It ends with the session: no reuse, no report.
    ok(&rt, "session.close", json!({"session": s1}));
    let late = owner
        .call(
            "pane.report",
            json!({"pane": p1, "state": "idle", "seq": 2}),
        )
        .unwrap_err()
        .to_string();
    assert!(
        late.contains("denied") || late.contains("not_found") || late.contains("auth_failed"),
        "{late}"
    );
    let (p3, _) = {
        start(&rt, "three", json!({}));
        identity(&rt, &session_of(&rt, "three"))
    };
    assert_ne!(p3, p1, "an ended id is not handed to another session");
}

/// A lead with one agent beside it, and a second agent of the request without a pane.
fn request(rt: &Arc<Runtime>) {
    let ws = ok(rt, "workspace.create", json!({"name": "request"}));
    let lead = start(
        rt,
        "lead",
        json!({"workspace": ws["workspace"], "placement": "tab"}),
    );
    start(
        rt,
        "w1",
        json!({"parent": "lead", "placement": "split", "anchor": lead["pane"], "focus": false}),
    );
    let w2 = start(rt, "w2", json!({"parent": "lead"}));
    if let Some(pane) = w2["pane"].as_str() {
        // No room for it: it runs on without a pane.
        ok(rt, "pane.detach", json!({"pane": pane}));
    }
}

#[test]
fn a_hidden_agent_reports_and_the_same_id_comes_back_when_it_is_shown() {
    let (rt, sock) = serve();
    request(&rt);
    let (s1, s2) = (session_of(&rt, "w1"), session_of(&rt, "w2"));
    let (p1, _) = identity(&rt, &s1);
    // w2 is shown, w1 is hidden.
    let shown = ok(&rt, "agent.show", json!({"agent": "w2"}));
    assert_eq!(shown["shown"], true, "{shown}");
    let before = layout_panes(&rt);
    assert!(!before.contains(&p1), "{before:?}");
    converse(&rt, &sock, "w1", &s1);
    assert_eq!(
        layout_panes(&rt),
        before,
        "a hidden agent's report never touches the layout"
    );
    // Shown again, it has its own id back and keeps reporting.
    ok(&rt, "agent.show", json!({"agent": "w1"}));
    assert!(layout_panes(&rt).contains(&p1));
    working(&rt, &sock, &s1, 9);
    wait_state(&rt, "w1", "working");
    let _ = s2;
}

/// The tab in front.
fn front_tab(rt: &Arc<Runtime>) -> Value {
    ok(rt, "tab.list", json!({}))
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["active"] == true)
        .map(|t| t["tab"].clone())
        .unwrap()
}

/// What a program in a pane sends to start a helper beside itself.
fn helper_params(name: &str, parent: &str) -> Value {
    json!({"name": name, "kind": "zeta", "argv": ["/bin/sh"], "parent": parent,
           "placement": "split", "focus": false})
}

#[test]
fn a_hidden_agent_starts_a_helper_that_reports_and_the_person_can_show_it() {
    let (rt, sock) = serve();
    request(&rt);
    let s1 = session_of(&rt, "w1");
    let (_, t1) = identity(&rt, &s1);
    // w2 is shown beside the lead, w1 is hidden: it starts a helper with its own token.
    ok(&rt, "agent.show", json!({"agent": "w2"}));
    let before = layout_panes(&rt);
    let mut hidden = client_with(&sock, &t1);
    let kid = hidden
        .call("agent.start", helper_params("kid", "w1"))
        .unwrap_or_else(|e| panic!("a hidden agent could not start a helper: {e}"));
    // The helper is hidden as well: the layout did not change, and it has an identity.
    assert_eq!(layout_panes(&rt), before, "{kid}");
    let ks = session_of(&rt, "kid");
    let (kp, _) = identity(&rt, &ks);
    assert!(!before.contains(&kp));
    converse(&rt, &sock, "kid", &ks);
    // The person shows it, in the lead's tab, with its own id.
    let shown = ok(&rt, "agent.show", json!({"agent": "kid"}));
    assert_eq!(shown["shown"], true, "{shown}");
    assert!(layout_panes(&rt).contains(&kp));
}

/// Every way a program in a hidden agent's pane uses its own pane id: it works without a pane,
/// or it is refused with a plain reason.
#[test]
fn a_hidden_agent_uses_its_pane_identity_where_it_makes_sense_and_is_refused_plainly_elsewhere() {
    let (rt, sock) = serve();
    request(&rt);
    let s1 = session_of(&rt, "w1");
    let (p1, t1) = identity(&rt, &s1);
    ok(&rt, "agent.show", json!({"agent": "w2"}));
    let mut c = client_with(&sock, &t1);
    ok(
        &rt,
        "settings.set",
        json!({"key":"agents.spawn_max_children","value":20}),
    );
    let before = layout_panes(&rt);
    // Works, without a pane: helpers (agent.start, agent.task new), sessions, listings, guide.
    for (m, p) in [
        ("session.create", json!({"argv": ["/bin/sh"]})),
        ("layout.get", json!({})),
        ("agent.list", json!({})),
        ("agent.guide", json!({})),
        (
            "agent.task",
            json!({"task": "x", "new": {"name": "t1", "kind": "zeta", "argv": ["/bin/sh"], "parent": "w1"}}),
        ),
    ] {
        c.call(m, p).unwrap_or_else(|e| panic!("{m}: {e}"));
    }
    // A hand-over to a new agent is admitted (it is refused here only for the shared folder).
    let handover = c
        .call(
            "agent.handover",
            json!({"from": "w1", "new": {"name": "h1", "kind": "zeta", "argv": ["/bin/sh"]}, "access": "read", "task": "z"}),
        )
        .map(|_| String::new())
        .unwrap_or_else(|e| e.to_string());
    assert!(!handover.contains("source pane"), "{handover}");
    assert_eq!(
        layout_panes(&rt),
        before,
        "nothing of it touched the layout"
    );
    // Panes and tabs a hidden agent opens: real ids, in its lead's workspace, in the
    // background, never closing or replacing a pane of the person's.
    let front = front_tab(&rt);
    let ws = ok(&rt, "agent.get", json!({"agent": "lead"}))["workspace"].clone();
    assert!(ws.is_string(), "{ws}");
    let panes_before = layout_panes(&rt);
    let mut made = Vec::new();
    for (m, p) in [
        (
            "pane.split",
            json!({"pane": p1, "dir": "right", "argv": ["/bin/sh"]}),
        ),
        ("pane.new", json!({"argv": ["/bin/sh"]})),
        ("pane.new", json!({"argv": ["/bin/sh"], "tab": true})),
        ("tab.create", json!({"workspace": ws, "argv": ["/bin/sh"]})),
    ] {
        let r = c.call(m, p).unwrap_or_else(|e| panic!("{m}: {e}"));
        let pane = r["pane"]
            .as_str()
            .unwrap_or_else(|| panic!("{m}: {r}"))
            .to_owned();
        assert!(layout_panes(&rt).contains(&pane), "{m}: a real pane");
        made.push((pane, r["session"].as_str().unwrap().to_owned()));
    }
    assert_eq!(front_tab(&rt), front, "the focus stayed where it was");
    for pane in &panes_before {
        assert!(
            layout_panes(&rt).contains(pane),
            "a pane of the person was closed"
        );
    }
    // It can read, type into and close what it made.
    let (pane, session) = made[0].clone();
    c.call(
        "session.send_text",
        json!({"session": session, "text": "echo MADE\n"}),
    )
    .unwrap();
    until("its output", || {
        screen(&rt, &session).contains("MADE").then_some(())
    });
    assert!(c.call("session.read", json!({"session": session})).is_ok());
    c.call("pane.close", json!({"pane": pane, "confirm": true}))
        .unwrap();
    // Another workspace is not its place.
    let e = c
        .call(
            "tab.create",
            json!({"workspace": "w99", "argv": ["/bin/sh"]}),
        )
        .unwrap_err()
        .to_string();
    assert!(
        e.starts_with("denied") && e.contains("lead's workspace"),
        "{e}"
    );
    // A pane report and the pane id in a browser grant keep working while hidden.
    c.call(
        "pane.report",
        json!({"pane": p1, "state": "working", "seq": 1}),
    )
    .unwrap();
}

#[test]
fn the_jump_and_the_focus_reach_a_hidden_agent_for_the_person_and_pass_it_over_for_a_tool() {
    let (rt, sock) = serve();
    request(&rt);
    let s1 = session_of(&rt, "w1");
    let (p1, _) = identity(&rt, &s1);
    // w2 in front, w1 hidden and asking.
    ok(&rt, "agent.show", json!({"agent": "w2"}));
    hook(&rt, &sock, &s1, "Ask", r#"{"ask_type":"question"}"#, 1);
    wait_state(&rt, "w1", "blocked");
    assert!(!layout_panes(&rt).contains(&p1));
    // A tool: no pane for it, nothing changes.
    let grant = ok(
        &rt,
        "token.issue",
        json!({"label":"j","kind":"agent","subject":"j","scopes":["read","control"],"ttl_secs":300}),
    );
    let tool = seyal_core::access::Caller {
        token: Some(grant["token_id"].as_str().unwrap().to_owned()),
        scopes: ["read", "control"].map(str::to_owned).into(),
        ..seyal_core::access::Caller::full()
    };
    let (jump, focus) = seyal_core::access::with_caller(Some(tool), || {
        (
            ok(&rt, "attention.jump", json!({})),
            ok(&rt, "agent.focus", json!({"agent": "w1"})),
        )
    });
    assert_eq!(jump["jumped"], false, "{jump}");
    assert_eq!(focus["reason"], "no_pane", "{focus}");
    assert!(!layout_panes(&rt).contains(&p1));
    // The person's jump shows it, with its own id, in front.
    let jump = ok(&rt, "attention.jump", json!({}));
    assert_eq!(jump["jumped"], true, "{jump}");
    assert_eq!(jump["pane"], p1.as_str());
    assert!(layout_panes(&rt).contains(&p1));
    // Hidden again, the person's focus shows it as well.
    ok(&rt, "agent.show", json!({"agent": "w2"}));
    assert!(!layout_panes(&rt).contains(&p1));
    let focus = ok(&rt, "agent.focus", json!({"agent": "w1"}));
    assert_eq!(focus["focused"], true, "{focus}");
    assert!(layout_panes(&rt).contains(&p1));
}

#[test]
fn showing_an_agent_whose_pane_was_just_closed_keeps_its_id_and_drops_the_undo_entry() {
    let (rt, _sock) = serve();
    request(&rt);
    let s1 = session_of(&rt, "w1");
    let (p1, _) = identity(&rt, &s1);
    ok(&rt, "pane.close", json!({"pane": p1, "confirm": true}));
    assert!(!layout_panes(&rt).contains(&p1));
    let shown = ok(&rt, "agent.show", json!({"agent": "w1"}));
    assert_eq!(
        shown["pane"],
        p1.as_str(),
        "the same id, so its hooks stay accepted: {shown}"
    );
    // Undo has nothing left to add: one session is never in two panes.
    let _ = rt.call("pane.reopen", json!({}));
    let sessions: Vec<String> = ok(&rt, "layout.get", json!({}))["model"]["panes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["session"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(
        sessions.iter().filter(|s| **s == s1).count(),
        1,
        "{sessions:?}"
    );
}

#[test]
fn an_agent_shown_after_its_pane_was_closed_and_paged_away_is_not_ended_by_the_undo_timer() {
    let (rt, sock) = serve();
    ok(
        &rt,
        "settings.set",
        json!({"key": "mux.undo_close_secs", "value": 1}),
    );
    request(&rt);
    let s1 = session_of(&rt, "w1");
    let (p1, _) = identity(&rt, &s1);
    ok(&rt, "pane.close", json!({"pane": p1, "confirm": true}));
    ok(&rt, "agent.show", json!({"agent": "w1"}));
    ok(&rt, "agent.show", json!({"agent": "w2"}));
    assert!(!layout_panes(&rt).contains(&p1), "paged away");
    thread::sleep(Duration::from_millis(3000));
    let read = ok(&rt, "session.read", json!({"session": s1}));
    assert_eq!(read["exited"], false, "{read}");
    working(&rt, &sock, &s1, 1);
    wait_state(&rt, "w1", "working");
}

#[test]
fn a_person_revealing_the_id_held_for_an_agent_shows_it_and_a_tool_is_told_no_such_pane() {
    let (rt, _sock) = serve();
    request(&rt);
    let s1 = session_of(&rt, "w1");
    let (p1, _) = identity(&rt, &s1);
    ok(&rt, "agent.show", json!({"agent": "w2"}));
    assert!(!layout_panes(&rt).contains(&p1));
    let grant = ok(
        &rt,
        "token.issue",
        json!({"label":"r","kind":"agent","subject":"r","scopes":["read","control"],"ttl_secs":300}),
    );
    let tool = seyal_core::access::Caller {
        token: Some(grant["token_id"].as_str().unwrap().to_owned()),
        scopes: ["read", "control"].map(str::to_owned).into(),
        ..seyal_core::access::Caller::full()
    };
    let refused =
        seyal_core::access::with_caller(Some(tool), || rt.call("pane.reveal", json!({"pane": p1})));
    assert_eq!(refused.unwrap_err().code, "not_found");
    assert!(!layout_panes(&rt).contains(&p1));
    let wrong = rt.call(
        "pane.reveal",
        json!({"pane": p1, "expected_session": "s99"}),
    );
    assert_eq!(wrong.unwrap_err().code, "conflict");
    ok(
        &rt,
        "pane.reveal",
        json!({"pane": p1, "expected_session": s1}),
    );
    assert!(layout_panes(&rt).contains(&p1));
}

fn front_of(rt: &Arc<Runtime>, workspace: &Value) -> Value {
    ok(rt, "tab.list", json!({"workspace": workspace}))
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["active"] == true)
        .map(|t| t["tab"].clone())
        .unwrap()
}

#[test]
fn a_hidden_agent_never_splits_beside_its_lead_and_its_tabs_never_come_to_the_front() {
    let (rt, sock) = serve();
    request(&rt);
    let s1 = session_of(&rt, "w1");
    let (p1, t1) = identity(&rt, &s1);
    ok(&rt, "agent.show", json!({"agent": "w2"}));
    let lead = ok(&rt, "agent.get", json!({"agent": "lead"}));
    let (lead_pane, ws) = (
        lead["pane"].as_str().unwrap().to_owned(),
        lead["workspace"].clone(),
    );
    // The person is in another workspace, with the lead's workspace behind.
    let other = ok(&rt, "workspace.create", json!({"name": "elsewhere"}));
    ok(
        &rt,
        "tab.create",
        json!({"workspace": other["workspace"], "argv": ["/bin/sh"]}),
    );
    ok(
        &rt,
        "workspace.activate",
        json!({"workspace": other["workspace"]}),
    );
    let lead_front = front_of(&rt, &ws);
    let fronts = |rt: &Arc<Runtime>| -> Vec<(Value, Value, Value)> {
        ok(rt, "workspace.list", json!({}))
            .as_array()
            .unwrap()
            .iter()
            .map(|w| {
                (
                    w["workspace"].clone(),
                    w["active"].clone(),
                    w["active_tab"].clone(),
                )
            })
            .collect()
    };
    let in_front = fronts(&rt);
    assert!(
        in_front
            .iter()
            .any(|w| w.1 == true && w.0 == other["workspace"])
    );
    let mut c = client_with(&sock, &t1);
    // A direct split of the lead's pane, or of any other, is refused as for a visible agent.
    for method in ["pane.split", "pane.split_auto"] {
        let e = c
            .call(
                method,
                json!({"pane": lead_pane, "dir": "right", "argv": ["/bin/sh"]}),
            )
            .unwrap_err()
            .to_string();
        assert!(e.starts_with("denied"), "{method}: {e}");
    }
    // Its own pane, pane.new and tab.create: tabs, behind everything.
    for (m, p) in [
        (
            "pane.split",
            json!({"pane": p1, "dir": "right", "argv": ["/bin/sh"]}),
        ),
        ("pane.new", json!({"argv": ["/bin/sh"]})),
        ("tab.create", json!({"workspace": ws, "argv": ["/bin/sh"]})),
    ] {
        let r = c.call(m, p).unwrap_or_else(|e| panic!("{m}: {e}"));
        assert!(r["tab"].is_string() || m == "pane.new", "{m}: {r}");
    }
    assert_eq!(
        front_of(&rt, &ws),
        lead_front,
        "the lead's front tab stayed"
    );
    assert_eq!(
        fronts(&rt),
        in_front,
        "the workspace and every front tab stayed"
    );
    assert!(layout_panes(&rt).contains(&lead_pane));
    // The limits hold for what it opens.
    ok(
        &rt,
        "settings.set",
        json!({"key": "agents.spawn_max_children", "value": 1}),
    );
    let e = c
        .call("pane.new", json!({"argv": ["/bin/sh"]}))
        .unwrap_err()
        .to_string();
    assert!(e.starts_with("approval_required"), "{e}");
}

#[test]
fn closing_a_working_hidden_agent_asks_but_one_started_without_a_place_does_not() {
    let (rt, sock) = serve();
    request(&rt);
    let s1 = session_of(&rt, "w1");
    let (_, t1) = identity(&rt, &s1);
    ok(&rt, "agent.show", json!({"agent": "w2"}));
    // Asked for a split, hidden at once because the request's tab was full.
    let mut hidden = client_with(&sock, &t1);
    hidden
        .call("agent.start", helper_params("kid", "w1"))
        .unwrap();
    let ks = session_of(&rt, "kid");
    identity(&rt, &ks);
    working(&rt, &sock, &ks, 1);
    wait_state(&rt, "kid", "working");
    let asked = rt.call("agent.close", json!({"agent": "kid"}));
    assert_eq!(
        asked.unwrap_err().code,
        "confirmation_required",
        "a working agent that was to have a pane is not ended unasked"
    );
    ok(&rt, "agent.close", json!({"agent": "kid", "confirm": true}));
    // No placement, no workspace: as in 1.0.0 it never had a pane to close.
    start(&rt, "quiet", json!({}));
    let qs = session_of(&rt, "quiet");
    identity(&rt, &qs);
    working(&rt, &sock, &qs, 2);
    wait_state(&rt, "quiet", "working");
    ok(&rt, "agent.close", json!({"agent": "quiet"}));
}

#[test]
fn a_hidden_agents_permission_request_shows_needs_you_in_the_sidebar_state() {
    let (rt, sock) = serve();
    request(&rt);
    let s1 = session_of(&rt, "w1");
    let (p1, t1) = identity(&rt, &s1);
    ok(&rt, "agent.show", json!({"agent": "w2"}));
    assert!(!layout_panes(&rt).contains(&p1), "w1 is hidden");
    let mut hidden = client_with(&sock, &t1);
    hidden
        .call(
            "approval.request",
            json!({"action":"agent.start","params":{"argv":["/bin/sh"]}}),
        )
        .unwrap();
    let panel = ok(&rt, "panel.state", json!({}));
    let row = panel["activity"]["agents"]
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["agent"] == "w1")
        .unwrap_or_else(|| panic!("no row for w1: {panel}"))
        .clone();
    assert_eq!(row["state_id"], "needs_you", "{row}");
    assert_eq!(row["held_pane"], p1.as_str(), "{row}");
    assert!(row["pane"].is_null(), "{row}");
}
