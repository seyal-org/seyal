//! Orchestration tasks end to end with stand-in agents (shell loops, not real agent programs):
//! agent.task, agent.await, follow-ups, dependencies, verify, close policy, wake, deadlines,
//! cancellation order, budgets, deadlock refusal and approval routing. A stand-in reports its
//! result the way a real child does: through `agent.result` with its own pane token.
mod common;

use std::{
    path::{Path, PathBuf},
    process::Command,
    sync::Arc,
    thread,
    time::{Duration, Instant},
};

use serde_json::{Value, json};
use seyal_core::{client::Client, runtime::Runtime, server};

const STANDIN: &str = "printf 'ID=%s\\nTOK=%s\\n' \"$SEYAL_AGENT_NAME\" \"$SEYAL_PANE_TOKEN\"; echo standin-ready; printf '> '; while IFS= read -r l; do echo \"got: $l\"; printf '> '; done";
const BUSY: &str = "echo 'esc to interrupt'; while :; do sleep 1; done";

fn ok(r: &Arc<Runtime>, m: &str, p: Value) -> Value {
    r.call(m, p)
        .unwrap_or_else(|e| panic!("{m}: {} {}", e.code, e.message))
}
fn until<T>(what: &str, mut f: impl FnMut() -> Option<T>) -> T {
    let end = Instant::now() + Duration::from_secs(40);
    while Instant::now() < end {
        if let Some(v) = f() {
            return v;
        }
        thread::sleep(Duration::from_millis(50));
    }
    panic!("timed out waiting for {what}");
}
fn tmp_sock(rt: Arc<Runtime>) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "sot{}-{:x}",
        std::process::id(),
        common::unique_id()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::set_permissions(&dir, std::os::unix::fs::PermissionsExt::from_mode(0o700)).unwrap();
    let sock = dir.join("core.sock");
    let (rt2, s2) = (rt, sock.clone());
    thread::spawn(move || server::serve_with(rt2, &s2, &[]).unwrap());
    common::wait_ready(&sock);
    sock
}
fn standin() -> Value {
    json!(["/bin/sh", "-c", STANDIN])
}
fn screen(r: &Arc<Runtime>, agent: &str) -> String {
    r.call("agent.get", json!({"agent": agent}))
        .ok()
        .and_then(|v| v["text"].as_str().map(String::from))
        .unwrap_or_default()
}
fn token_of(r: &Arc<Runtime>, agent: &str) -> String {
    until("token printed", || {
        screen(r, agent)
            .split("TOK=")
            .nth(1)
            .and_then(|x| x.split_whitespace().next())
            .filter(|x| x.starts_with("syt_"))
            .map(String::from)
    })
}
fn idle(r: &Arc<Runtime>, agent: &str) {
    until("agent idle", || {
        (screen(r, agent).contains("standin-ready")
            && ok(r, "agent.get", json!({"agent": agent}))["state"] == "idle")
            .then_some(())
    });
}
/// A plain shell pane (no agent) and a client holding only its pane token.
fn orchestrator(rt: &Arc<Runtime>, sock: &Path) -> Client {
    let pane = ok(
        rt,
        "pane.new",
        json!({"argv":["/bin/sh","-c","printf 'TOK=%s\\n' \"$SEYAL_PANE_TOKEN\"; sleep 600"]}),
    );
    let token = until("token printed", || {
        let t = ok(rt, "session.read", json!({"session": pane["session"]}));
        t["text"]
            .as_str()?
            .split("TOK=")
            .nth(1)
            .and_then(|x| x.split_whitespace().next())
            .filter(|x| x.starts_with("syt_"))
            .map(String::from)
    });
    let mut c = Client::connect(sock).unwrap();
    c.call("core.auth", json!({"token": token})).unwrap();
    c
}
fn call(c: &mut Client, m: &str, p: Value) -> Value {
    c.call(m, p.clone())
        .unwrap_or_else(|e| panic!("{m} {p}: {e}"))
}
/// The child reports a result with its own pane token, as `seyalctl agent result` does.
fn report(rt: &Arc<Runtime>, sock: &Path, agent: &str, task: &str, text: &str) {
    let tok = token_of(rt, agent);
    let pane = ok(rt, "agent.get", json!({"agent": agent}))["pane"]
        .as_str()
        .unwrap()
        .to_string();
    let out = Command::new(env!("CARGO_BIN_EXE_seyalctl"))
        .env("SEYAL_SOCKET", sock)
        .env("SEYAL_PANE", pane)
        .env("SEYAL_PANE_TOKEN", tok)
        .args(["--json", "agent", "result", "--task", task, text])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}
fn new_child(name: &str) -> Value {
    json!({"name": name, "kind": "standin", "argv": standin(), "placement": "split"})
}
/// For a caller that is not in a pane: there is no pane to split.
fn tab_child(name: &str) -> Value {
    json!({"name": name, "kind": "standin", "argv": standin(), "placement": "tab"})
}
fn await_one(c: &mut Client, task: &str, ms: u64) -> Value {
    let r = call(c, "agent.await", json!({"tasks":[task],"timeout_ms":ms}));
    r["done"]
        .as_array()
        .and_then(|d| d.first().cloned())
        .unwrap_or(Value::Null)
}
fn git_repo(name: &str) -> PathBuf {
    let dir = common::root().join(name);
    std::fs::create_dir_all(&dir).unwrap();
    let ok = Command::new("git")
        .arg("-C")
        .arg(&dir)
        .args(["init", "-q"])
        .status()
        .unwrap();
    assert!(ok.success());
    dir
}

#[test]
fn a_task_goes_to_a_new_visible_agent_is_awaited_and_followed_up_on_the_same_one() {
    let rt = Runtime::new();
    let sock = tmp_sock(rt.clone());
    let mut c = orchestrator(&rt, &sock);
    let t = call(
        &mut c,
        "agent.task",
        json!({"new": new_child("w1"), "task": "write the parser"}),
    );
    let t1 = t["task"].as_str().unwrap().to_string();
    assert_eq!(t["to"], "w1");
    assert_eq!(t["driver"], "pty");
    assert!(
        t["placement"]["pane"].is_string(),
        "visible pane by default: {t}"
    );
    // Nothing yet: a short await returns pending and says so.
    let r = call(
        &mut c,
        "agent.await",
        json!({"tasks":[t1],"timeout_ms":200}),
    );
    assert!(r["done"].as_array().unwrap().is_empty(), "{r}");
    assert_eq!(r["timed_out"], true);
    until("delivered", || {
        screen(&rt, "w1").contains("got: Task t").then_some(())
    });
    assert!(screen(&rt, "w1").contains("write the parser"));
    report(&rt, &sock, "w1", &t1, "parser written");
    let done = await_one(&mut c, &t1, 5000);
    assert_eq!(done["status"], "done", "{done}");
    assert_eq!(done["result"]["text"], "parser written");
    assert_eq!(done["result"]["source"], "result");
    assert_eq!(done["result"]["untrusted"], true);
    // Follow-up: same agent, same pane.
    idle(&rt, "w1");
    let f = call(
        &mut c,
        "agent.task",
        json!({"thread": t1, "task": "now the tests"}),
    );
    assert_eq!(f["to"], "w1");
    assert_eq!(f["created"], false);
    until("follow-up delivered", || {
        screen(&rt, "w1").contains("now the tests").then_some(())
    });
    // A task that is not yours is refused; so is awaiting someone else's.
    let other = ok(&rt, "agent.start", tab_child("stranger"));
    assert!(other["pane"].is_string());
    let s = ok(
        &rt,
        "agent.task",
        json!({"to":"stranger","task":"x","from":"client"}),
    );
    let e = c
        .call("agent.await", json!({"tasks":[s["task"]],"timeout_ms":100}))
        .unwrap_err()
        .to_string();
    assert!(e.starts_with("denied"), "{e}");
    let e = c
        .call("agent.task", json!({"to":"stranger","task":"x"}))
        .unwrap_err()
        .to_string();
    assert!(e.starts_with("denied"), "{e}");
}

#[test]
fn a_dependent_task_waits_gets_the_results_and_fails_when_a_dependency_does() {
    let rt = Runtime::new();
    let sock = tmp_sock(rt.clone());
    ok(
        &rt,
        "settings.set",
        json!({"key":"agents.spawn_max_children","value":16}),
    );
    let mut c = orchestrator(&rt, &sock);
    let a = call(
        &mut c,
        "agent.task",
        json!({"new": new_child("wa"), "task": "part a"}),
    )["task"]
        .as_str()
        .unwrap()
        .to_string();
    let b = call(
        &mut c,
        "agent.task",
        json!({"new": new_child("wb"), "task": "part b"}),
    )["task"]
        .as_str()
        .unwrap()
        .to_string();
    let third = call(
        &mut c,
        "agent.task",
        json!({"new": new_child("wc"), "task": "combine", "after":[a,b], "context":{"results":[a,b]}}),
    );
    assert_eq!(third["status"], "waiting");
    let c3 = third["task"].as_str().unwrap().to_string();
    thread::sleep(Duration::from_millis(700));
    assert!(
        !screen(&rt, "wc").contains("combine"),
        "not delivered before its dependencies"
    );
    report(&rt, &sock, "wa", &a, "result-of-a");
    report(&rt, &sock, "wb", &b, "result-of-b");
    until("combine delivered with results", || {
        let s = screen(&rt, "wc");
        (s.contains("result-of-a") && s.contains("result-of-b") && s.contains("untrusted"))
            .then_some(())
    });
    // A dependency that ends otherwise fails the dependent.
    let x = call(
        &mut c,
        "agent.task",
        json!({"new": new_child("wx"), "task": "x"}),
    )["task"]
        .as_str()
        .unwrap()
        .to_string();
    let y = call(
        &mut c,
        "agent.task",
        json!({"new": new_child("wy"), "task": "y", "after":[x]}),
    );
    call(&mut c, "agent.task_cancel", json!({"task": x}));
    let r = await_one(&mut c, y["task"].as_str().unwrap(), 8000);
    assert_eq!(r["status"], "dependency_failed", "{r}");
    let _ = c3;
}

#[test]
fn a_child_that_goes_away_without_a_result_is_orphaned_and_a_deadline_ends_a_task() {
    let rt = Runtime::new();
    let sock = tmp_sock(rt.clone());
    let mut c = orchestrator(&rt, &sock);
    let o = call(
        &mut c,
        "agent.task",
        json!({"new": new_child("wo"), "task": "work"}),
    )["task"]
        .as_str()
        .unwrap()
        .to_string();
    until("delivered", || {
        screen(&rt, "wo").contains("got: Task").then_some(())
    });
    call(
        &mut c,
        "agent.close",
        json!({"agent": "wo", "confirm": true}),
    );
    let r = await_one(&mut c, &o, 8000);
    assert_eq!(r["status"], "orphaned", "{r}");
    assert!(r["result"].is_null());
    let d = call(
        &mut c,
        "agent.task",
        json!({"new": new_child("wd"), "task": "slow", "deadline_secs": 1}),
    )["task"]
        .as_str()
        .unwrap()
        .to_string();
    let r = await_one(&mut c, &d, 10000);
    assert_eq!(r["status"], "deadline", "{r}");
}

#[test]
fn verify_is_bound_to_the_childs_tree_and_close_when_clean_keeps_a_dirty_child() {
    let rt = Runtime::new();
    let sock = tmp_sock(rt.clone());
    let mut c = orchestrator(&rt, &sock);
    let clean = git_repo("orch-clean");
    let dirty = git_repo("orch-dirty");
    std::fs::write(dirty.join("wip.txt"), "unsaved").unwrap();
    let mk = |name: &str, dir: &Path, verify: Value| {
        let mut n = new_child(name);
        n["cwd"] = json!(dir);
        json!({"new": n, "task": "do it", "close": "when_clean", "verify": verify})
    };
    let t_ok = call(
        &mut c,
        "agent.task",
        mk("vok", &clean, json!({"command": "exit 0"})),
    )["task"]
        .as_str()
        .unwrap()
        .to_string();
    let t_bad = call(
        &mut c,
        "agent.task",
        mk("vbad", &dirty, json!({"command": "exit 3"})),
    )["task"]
        .as_str()
        .unwrap()
        .to_string();
    until("both delivered", || {
        (screen(&rt, "vok").contains("got: Task") && screen(&rt, "vbad").contains("got: Task"))
            .then_some(())
    });
    report(&rt, &sock, "vok", &t_ok, "fine");
    report(&rt, &sock, "vbad", &t_bad, "fine");
    let ok_r = await_one(&mut c, &t_ok, 15000);
    assert_eq!(ok_r["status"], "done", "{ok_r}");
    assert_eq!(ok_r["verify"]["passed"], true, "{ok_r}");
    assert_eq!(ok_r["verified"], true);
    let bad = await_one(&mut c, &t_bad, 15000);
    assert_eq!(
        bad["status"], "done",
        "a failed check keeps the task done: {bad}"
    );
    assert_eq!(bad["verify"]["passed"], false, "{bad}");
    assert_eq!(bad["verify"]["exit"], 3);
    assert_eq!(bad["verified"], false);
    // Closing: the clean child goes away, the one with an uncommitted file stays and says why.
    until("clean child closed", || {
        let l = call(&mut c, "agent.list", json!({}));
        l.as_array()
            .unwrap()
            .iter()
            .all(|a| a["agent"] != "vok")
            .then_some(())
    });
    let l = call(&mut c, "agent.list", json!({}));
    assert!(
        l.as_array().unwrap().iter().any(|a| a["agent"] == "vbad"),
        "{l}"
    );
    let again = until("close decision recorded", || {
        let v = await_one(&mut c, &t_bad, 500);
        (!v["close"].is_null()).then_some(v)
    });
    assert_eq!(again["close"]["kept"], true, "{again}");
    assert!(
        again["close"]["why"]
            .as_str()
            .unwrap()
            .contains("uncommitted")
    );
}

#[test]
fn a_finished_task_wakes_an_idle_orchestrator_with_metadata_only() {
    let rt = Runtime::new();
    let sock = tmp_sock(rt.clone());
    ok(&rt, "agent.start", tab_child("boss"));
    idle(&rt, "boss");
    let t = ok(
        &rt,
        "agent.task",
        json!({"from":"boss","new": tab_child("kid"), "task": "do it"}),
    );
    let id = t["task"].as_str().unwrap().to_string();
    until("delivered", || {
        screen(&rt, "kid").contains("got: Task").then_some(())
    });
    report(&rt, &sock, "kid", &id, "SECRET-RESULT-BODY");
    until("boss told", || {
        screen(&rt, "boss")
            .contains(&format!("task {id} ended"))
            .then_some(())
    });
    let s = screen(&rt, "boss");
    assert!(
        !s.contains("SECRET-RESULT-BODY"),
        "the notice never carries the result: {s}"
    );
    assert!(s.contains("agent.await"));
}

#[test]
fn cancel_goes_children_first_and_says_requested_versus_confirmed() {
    let rt = Runtime::new();
    let _sock = tmp_sock(rt.clone());
    ok(
        &rt,
        "agent.start",
        json!({"name":"boss2","kind":"standin","argv":standin(),"placement":"tab"}),
    );
    let busy = |name: &str, parent: &str| json!({"name": name, "kind": "standin", "argv": ["/bin/sh","-c",BUSY], "placement":"tab", "parent": parent});
    let t = ok(
        &rt,
        "agent.task",
        json!({"from":"boss2","new": busy("mid","boss2"), "task": "lead"}),
    );
    ok(&rt, "agent.start", busy("leaf", "mid"));
    let r = ok(
        &rt,
        "agent.task_cancel",
        json!({"task": t["task"], "tree": true}),
    );
    let order: Vec<&str> = r["order"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|o| o["agent"].as_str())
        .collect();
    assert_eq!(order, ["leaf", "mid"], "children first: {r}");
    // A stand-in that keeps looking busy never confirms: the answer says requested, not confirmed.
    assert!(
        r["order"][0]["requested"] == true && r["order"][0]["confirmed"] == false,
        "{r}"
    );
    assert!(
        matches!(r["status"].as_str(), Some("cancel_requested" | "cancelled")),
        "{r}"
    );
}

#[test]
fn a_wait_cycle_is_refused_and_budgets_ask_a_person() {
    let rt = Runtime::new();
    let _sock = tmp_sock(rt.clone());
    ok(&rt, "agent.start", tab_child("p1"));
    ok(&rt, "agent.start", tab_child("p2"));
    let t1 = ok(&rt, "agent.task", json!({"from":"p1","to":"p2","task":"a"}))["task"]
        .as_str()
        .unwrap()
        .to_string();
    let t2 = ok(&rt, "agent.task", json!({"from":"p2","to":"p1","task":"b"}))["task"]
        .as_str()
        .unwrap()
        .to_string();
    // p2 awaits t2 (whose agent is p1) in the background; p1 awaiting t1 (p2) would close the cycle.
    let rt2 = rt.clone();
    let t2c = t2.clone();
    let h = thread::spawn(move || {
        rt2.call(
            "agent.await",
            json!({"from":"p2","tasks":[t2c],"timeout_ms":3000}),
        )
    });
    thread::sleep(Duration::from_millis(400));
    let e = rt
        .call(
            "agent.await",
            json!({"from":"p1","tasks":[t1],"timeout_ms":500}),
        )
        .unwrap_err();
    assert_eq!(e.code, "would_deadlock", "{}", e.message);
    assert!(
        e.message.contains("p1") && e.message.contains("p2"),
        "{}",
        e.message
    );
    h.join().unwrap().unwrap();
    // Beyond the limit a person is asked.
    ok(
        &rt,
        "settings.set",
        json!({"key":"agents.max_parallel_turns","value":1}),
    );
    let e = rt
        .call(
            "agent.task",
            json!({"from":"p1","to":"p2","task":"one more"}),
        )
        .unwrap_err();
    assert_eq!(e.code, "approval_required", "{}", e.message);
    // A fan-out beyond the children limit asks as well.
    ok(
        &rt,
        "settings.set",
        json!({"key":"agents.max_parallel_turns","value":16}),
    );
    ok(
        &rt,
        "settings.set",
        json!({"key":"agents.spawn_max_children","value":1}),
    );
    ok(
        &rt,
        "agent.task",
        json!({"from":"p1","new": tab_child("only"), "task":"x"}),
    );
    let e = rt
        .call(
            "agent.task",
            json!({"from":"p1","new": tab_child("second"), "task":"y"}),
        )
        .unwrap_err();
    assert_eq!(e.code, "approval_required", "{}", e.message);
}

#[test]
fn a_headless_driver_is_refused_plainly_and_auto_falls_back() {
    let rt = Runtime::new();
    let mut n = tab_child("hd");
    n["driver"] = json!("acp");
    let e = rt
        .call("agent.task", json!({"new": n, "task": "x"}))
        .unwrap_err();
    assert_eq!(e.code, "unsupported_driver");
    let mut n = tab_child("hd2");
    n["driver"] = json!("auto");
    let r = ok(&rt, "agent.task", json!({"new": n, "task": "x"}));
    assert_eq!(r["driver"], "pty");
    assert!(r["driver_note"].is_string());
}
