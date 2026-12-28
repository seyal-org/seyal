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
use seyal_core::{
    access::{self, Caller},
    client::Client,
    runtime::Runtime,
    server,
};

const STANDIN: &str = "printf 'ID=%s\\nTOK=%s\\n' \"$SEYAL_AGENT_NAME\" \"$SEYAL_PANE_TOKEN\"; echo standin-ready; printf '> '; while IFS= read -r l; do echo \"got: $l\"; printf '> '; done";
const BUSY: &str = "echo 'esc to interrupt'; while :; do sleep 1; done";

fn ok(r: &Arc<Runtime>, m: &str, p: Value) -> Value {
    let p = synthetic_read_intent(m, p);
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
    // `agent.get` masks tokens in the screen text; a test that needs the raw text asks to read it.
    r.call("agent.read", json!({"agent": agent, "redact": false}))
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
    let p = synthetic_read_intent(m, p);
    c.call(m, p.clone())
        .unwrap_or_else(|e| panic!("{m} {p}: {e}"))
}
/// These stand-ins only echo prompts and report results; test calls declare that they read files.
/// The dedicated writer admission test covers the default write policy separately.
fn synthetic_read_intent(m: &str, mut p: Value) -> Value {
    if m == "agent.task" && p["access"].is_null() {
        p["access"] = json!("read");
    }
    p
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
        "{}{}",
        String::from_utf8_lossy(&out.stderr),
        String::from_utf8_lossy(&out.stdout)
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
fn await_rt(rt: &Arc<Runtime>, task: &str, ms: u64) -> Value {
    let r = ok(rt, "agent.await", json!({"tasks":[task],"timeout_ms":ms}));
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
        .call(
            "agent.task",
            json!({"to":"stranger","task":"x","access":"read"}),
        )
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
    until("predecessors received their own tasks", || {
        (screen(&rt, "wa").contains(&format!("got: Task {a}"))
            && screen(&rt, "wb").contains(&format!("got: Task {b}")))
        .then_some(())
    });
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
fn verify_refuses_a_replacement_checkout_at_the_same_path() {
    let rt = Runtime::new();
    let sock = tmp_sock(rt.clone());
    ok(&rt, "agent.start", tab_child("swap-lead"));
    let repo = git_repo("swap-source");
    let original = repo.with_file_name("original-worker-dir");
    let mut worker = tab_child("swap-worker");
    worker["cwd"] = json!(repo);
    let t = ok(
        &rt,
        "agent.task",
        json!({"from":"swap-lead", "new":worker,"task":"check current tree",
        "verify":{"command":"printf checked"}}),
    );
    let id = t["task"].as_str().unwrap();
    until("worker received task", || {
        screen(&rt, "swap-worker")
            .contains("got: Task")
            .then_some(())
    });
    std::fs::rename(&repo, &original).unwrap();
    let replaced = git_repo("swap-source");
    assert!(replaced.is_dir());
    report(&rt, &sock, "swap-worker", id, "worker result");
    let reply = await_rt(&rt, id, 10000);
    assert_eq!(reply["status"], "done", "{reply}");
    assert_eq!(reply["verify"]["ran"], false, "{reply}");
    assert!(reply["verify"]["candidate_tree"].is_null(), "{reply}");
    assert!(
        reply["verify"]["reason"]
            .as_str()
            .unwrap()
            .contains("checkout"),
        "{reply}"
    );
}

#[test]
fn verify_is_bound_to_the_childs_tree_and_close_when_clean_keeps_a_dirty_child() {
    let rt = Runtime::new();
    let sock = tmp_sock(rt.clone());
    ok(&rt, "agent.start", tab_child("boss8"));
    let clean = git_repo("orch-clean");
    // The disposable verification commit must never require a person's Git identity.
    assert!(
        Command::new("git")
            .arg("-C")
            .arg(&clean)
            .args(["config", "user.useConfigOnly", "true"])
            .status()
            .unwrap()
            .success()
    );
    let dirty = git_repo("orch-dirty");
    std::fs::write(dirty.join("wip.txt"), "unsaved").unwrap();
    let mk = |name: &str, dir: &Path, verify: Value| {
        let mut n = tab_child(name);
        n["cwd"] = json!(dir);
        json!({"from": "boss8", "new": n, "task": "do it", "close": "when_clean", "verify": verify})
    };
    let t_ok = ok(
        &rt,
        "agent.task",
        mk(
            "vok",
            &clean,
            json!({"command": "basename \"$PWD\"; (echo denied > \"$PWD/blocked.txt\") 2>/dev/null || echo write-blocked; sh -c 'echo descendant > \"$PWD/child.txt\"' 2>/dev/null || echo child-blocked; printf allowed > \"$TMPDIR/verify-scratch\""}),
        ),
    )["task"]
        .as_str()
        .unwrap()
        .to_string();
    let t_bad = ok(
        &rt,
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
    let ok_r = await_rt(&rt, &t_ok, 15000);
    assert_eq!(ok_r["status"], "done", "{ok_r}");
    assert!(
        !cfg!(target_os = "macos") || ok_r["verify"]["isolation"]["enforced"] == true,
        "macOS verification must fail closed if sandbox-exec write fencing cannot be proven: {ok_r}"
    );
    if ok_r["verify"]["isolation"]["enforced"] == true {
        assert_eq!(ok_r["verify"]["passed"], true, "{ok_r}");
        assert_eq!(ok_r["verified"], true);
    } else {
        assert_eq!(ok_r["verify"]["passed"], Value::Null, "{ok_r}");
        assert_eq!(ok_r["verify"]["ran"], false, "{ok_r}");
        assert_eq!(ok_r["verified"], false);
    }
    assert_eq!(ok_r["verify"]["task"], t_ok);
    assert!(ok_r["verify"]["candidate_tree"].as_str().is_some());
    if ok_r["verify"]["isolation"]["enforced"] == true {
        let output = ok_r["verify"]["output_tail"].as_str().unwrap();
        assert!(output.contains("candidate"), "{ok_r}");
        assert!(output.contains("write-blocked"), "{ok_r}");
        assert!(output.contains("child-blocked"), "{ok_r}");
        assert!(!clean.join("blocked.txt").exists());
        assert!(!clean.join("child.txt").exists());
    }
    let bad = await_rt(&rt, &t_bad, 15000);
    assert_eq!(
        bad["status"], "done",
        "a failed check keeps the task done: {bad}"
    );
    if bad["verify"]["isolation"]["enforced"] == true {
        assert_eq!(bad["verify"]["passed"], false, "{bad}");
        assert_eq!(bad["verify"]["exit"], 3);
    } else {
        assert_eq!(bad["verify"]["passed"], Value::Null, "{bad}");
    }
    assert_eq!(bad["verified"], false);
    // Closing: the clean child goes away, the one with an uncommitted file stays and says why.
    until("clean child closed", || {
        let l = ok(&rt, "agent.list", json!({}));
        l.as_array()
            .unwrap()
            .iter()
            .all(|a| a["agent"] != "vok")
            .then_some(())
    });
    let l = ok(&rt, "agent.list", json!({}));
    assert!(
        l.as_array().unwrap().iter().any(|a| a["agent"] == "vbad"),
        "{l}"
    );
    let again = until("close decision recorded", || {
        let v = await_rt(&rt, &t_bad, 500);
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
fn a_verified_dependency_is_not_released_after_its_candidate_changes() {
    let rt = Runtime::new();
    let sock = tmp_sock(rt.clone());
    ok(&rt, "agent.start", tab_child("gate-boss"));
    let dir = git_repo("orch-gated-candidate");
    let mut first = tab_child("gate-worker");
    first["cwd"] = json!(dir);
    let predecessor = ok(
        &rt,
        "agent.task",
        json!({
            "from": "gate-boss", "new": first, "task": "work", "verify": {"command": "exit 0"}
        }),
    )["task"]
        .as_str()
        .unwrap()
        .to_string();
    until("predecessor delivered", || {
        screen(&rt, "gate-worker")
            .contains("got: Task")
            .then_some(())
    });
    report(&rt, &sock, "gate-worker", &predecessor, "candidate ready");
    let finished = await_rt(&rt, &predecessor, 15000);
    if finished["verify"]["passed"].is_null() {
        assert_eq!(
            finished["verify"]["isolation"]["enforced"], false,
            "{finished}"
        );
        let successor = ok(
            &rt,
            "agent.task",
            json!({
                "from":"gate-boss", "new":tab_child("gate-next"), "task":"use checked result",
                "after":[predecessor], "context":{"results":[predecessor]}
            }),
        )["task"]
            .as_str()
            .unwrap()
            .to_owned();
        assert_eq!(
            await_rt(&rt, &successor, 15000)["status"],
            "dependency_failed"
        );
        assert!(!screen(&rt, "gate-next").contains("use checked result"));
        return;
    }
    assert_eq!(finished["verify"]["passed"], true, "{finished}");
    std::fs::write(dir.join("late-change.txt"), "changed after verification").unwrap();

    let successor = ok(
        &rt,
        "agent.task",
        json!({
            "from": "gate-boss", "new": tab_child("gate-next"), "task": "use checked result",
            "after": [predecessor], "context": {"results": [predecessor]}
        }),
    )["task"]
        .as_str()
        .unwrap()
        .to_string();
    let ended = await_rt(&rt, &successor, 15000);
    assert_eq!(ended["status"], "dependency_failed", "{ended}");
    assert!(
        ended["why"]
            .as_str()
            .unwrap_or("")
            .contains("changed after verification"),
        "{ended}"
    );
    assert!(!screen(&rt, "gate-next").contains("use checked result"));
}

#[test]
fn a_verified_dependency_changed_while_queued_refuses_the_claim_without_requeueing() {
    let rt = Runtime::new();
    let sock = tmp_sock(rt.clone());
    ok(&rt, "agent.start", tab_child("gate-lead"));
    let dir = git_repo("orch-gate-queued");
    let mut worker = tab_child("gate-first");
    worker["cwd"] = json!(dir);
    let predecessor = ok(
        &rt,
        "agent.task",
        json!({
            "from":"gate-lead", "new":worker, "task":"produce",
            "verify":{"command":"exit 0"}
        }),
    )["task"]
        .as_str()
        .unwrap()
        .to_owned();
    until("predecessor delivery", || {
        screen(&rt, "gate-first")
            .contains("got: Task")
            .then_some(())
    });
    report(&rt, &sock, "gate-first", &predecessor, "done");
    let first = await_rt(&rt, &predecessor, 15_000);
    if first["verify"]["passed"].is_null() {
        assert_eq!(first["verify"]["isolation"]["enforced"], false, "{first}");
        let successor = ok(
            &rt,
            "agent.task",
            json!({
                "from":"gate-lead", "new":tab_child("gate-second"), "task":"never-send-this",
                "after":[predecessor], "context":{"results":[predecessor]}
            }),
        )["task"]
            .as_str()
            .unwrap()
            .to_owned();
        assert_eq!(
            await_rt(&rt, &successor, 15000)["status"],
            "dependency_failed"
        );
        assert!(!screen(&rt, "gate-second").contains("never-send-this"));
        return;
    }
    assert_eq!(first["verify"]["passed"], true, "{first}");

    // Only the test controls the readiness transition. Put the readiness file outside
    // the verified checkout so only the explicit edit can invalidate the candidate.
    let gate = common::unique_dir("task-ready").join("release");
    let mut next = tab_child("gate-second");
    let script = format!("echo starting; while [ ! -e \"$1\" ]; do sleep 0.05; done; {STANDIN}");
    next["argv"] = json!(["/bin/sh", "-c", script, "gate", gate]);
    let id = ok(
        &rt,
        "agent.task",
        json!({
            "from":"gate-lead", "new":next, "task":"never-send-this",
            "after":[predecessor], "context":{"results":[predecessor]}
        }),
    )["task"]
        .as_str()
        .unwrap()
        .to_owned();
    until("successor passed its first dependency check", || {
        let row = ok(&rt, "agent.await", json!({"tasks":[id],"timeout_ms":50}));
        (row["pending"][0]["status"] == "queued" && screen(&rt, "gate-second").contains("starting"))
            .then_some(())
    });
    std::fs::write(dir.join("late-change.txt"), "after queue admission").unwrap();
    std::fs::write(gate, "ready").unwrap();
    let refused = await_rt(&rt, &id, 12_000);
    assert_eq!(refused["status"], "dependency_failed", "{refused}");
    assert_eq!(refused["delivery"], "not_sent", "{refused}");
    assert!(
        refused["why"]
            .as_str()
            .is_some_and(|s| s.contains("changed after verification")),
        "{refused}"
    );
    assert!(!screen(&rt, "gate-second").contains("never-send-this"));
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

/// A stand-in that takes one task and then works, ignoring interrupts: a cancel is requested of
/// it but never confirmed.
const WORKS_FOREVER: &str = "printf 'ID=%s\nTOK=%s\n' \"$SEYAL_AGENT_NAME\" \"$SEYAL_PANE_TOKEN\"; echo standin-ready; printf '> '; IFS= read -r l; trap '' INT; echo 'esc to interrupt'; while :; do sleep 1; done";
/// A stand-in that takes one task, works, and stops (back at its prompt) when it gets the
/// interrupt key (Escape, as the stand-in kind's profile says).
const STOPS_WHEN_ASKED: &str = "printf 'ID=%s\nTOK=%s\n' \"$SEYAL_AGENT_NAME\" \"$SEYAL_PANE_TOKEN\"; echo standin-ready; printf '> '; IFS= read -r l; stty -icanon -echo; echo 'esc to interrupt'; while :; do b=$(dd bs=1 count=1 2>/dev/null | od -An -tx1 | tr -d ' \\n'); [ \"$b\" = 1b ] && break; done; stty sane; printf '\\033[2J\\033[H'; echo standin-stopped; printf '> '; while IFS= read -r x; do echo \"got: $x\"; printf '> '; done";

fn tab_with(name: &str, script: &str) -> Value {
    json!({"name": name, "kind": "standin", "argv": ["/bin/sh","-c",script], "placement": "tab"})
}
fn given(rt: &Arc<Runtime>, from: &str, to: Value, text: &str) -> String {
    ok(
        rt,
        "agent.task",
        json!({"from": from, "new": to, "task": text}),
    )["task"]
        .as_str()
        .unwrap()
        .to_string()
}
fn status_of(rt: &Arc<Runtime>, task: &str) -> String {
    let r = ok(rt, "agent.await", json!({"tasks":[task],"timeout_ms":1}));
    r.pointer("/done/0/status")
        .or_else(|| r.pointer("/pending/0/status"))
        .and_then(|v| v.as_str())
        .unwrap_or("?")
        .to_string()
}

#[test]
fn cancel_goes_children_first_and_says_requested_versus_confirmed() {
    let rt = Runtime::new();
    let _sock = tmp_sock(rt.clone());
    ok(&rt, "agent.start", tab_child("boss2"));
    let t = given(&rt, "boss2", tab_with("mid", WORKS_FOREVER), "lead");
    until("delivered", || {
        screen(&rt, "mid").contains("Task t").then_some(())
    });
    let mut leaf = tab_with("leaf", BUSY);
    leaf["parent"] = json!("mid");
    ok(&rt, "agent.start", leaf);
    let r = ok(&rt, "agent.task_cancel", json!({"task": t, "tree": true}));
    let order: Vec<&str> = r["order"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|o| o["agent"].as_str())
        .collect();
    assert_eq!(order, ["leaf", "mid"], "children first: {r}");
    // An agent that keeps working through the interrupt is only ever asked: requested, not confirmed,
    // and the task reads cancel_requested, not cancelled.
    assert_eq!(r["order"][1]["requested"], true, "{r}");
    assert_eq!(r["order"][1]["confirmed"], false, "{r}");
    assert_eq!(r["status"], "cancel_requested", "{r}");
}

#[test]
fn an_agent_that_stops_when_asked_confirms_and_the_task_reads_cancelled() {
    let rt = Runtime::new();
    let _sock = tmp_sock(rt.clone());
    ok(&rt, "agent.start", tab_child("boss3"));
    let t = given(&rt, "boss3", tab_with("stopper", STOPS_WHEN_ASKED), "work");
    until("delivered and working", || {
        (screen(&rt, "stopper").contains("esc to interrupt")
            && ok(&rt, "agent.get", json!({"agent": "stopper"}))["state"] == "working")
            .then_some(())
    });
    let r = ok(&rt, "agent.task_cancel", json!({"task": t}));
    assert_eq!(r["order"][0]["requested"], true, "{r}");
    // Confirmed within the call's own window on an idle machine; on a loaded one the stand-in
    // stops a little later and the task driver confirms it. Either way the agent really stopped:
    // the record says confirmed (a driver that gave up after its window records confirmed false).
    let v = until("the task reads cancelled and confirmed", || {
        let v = await_rt(&rt, &t, 100);
        (v["status"] == "cancelled" && v["cancel"]["confirmed"] == true).then_some(v)
    });
    assert_eq!(v["cancel"]["confirmed"], true, "{v}");
}

#[test]
fn a_cancel_and_deadline_leave_an_approval_guarded_pty_untouched() {
    let rt = Runtime::new();
    let sock = tmp_sock(rt.clone());
    ok(&rt, "agent.start", tab_child("approval-lead"));
    for (worker, deadline) in [("guarded-cancel", None), ("guarded-deadline", Some(5))] {
        let t = ok(
            &rt,
            "agent.task",
            json!({"from":"approval-lead", "new":tab_with(worker, STOPS_WHEN_ASKED),
                "task":"work", "deadline_secs":deadline}),
        )["task"]
            .as_str()
            .unwrap()
            .to_owned();
        until("the worker is reading interrupts", || {
            screen(&rt, worker)
                .contains("esc to interrupt")
                .then_some(())
        });
        let view = ok(&rt, "agent.get", json!({"agent":worker}));
        let mut client = Client::connect(&sock).unwrap();
        call(
            &mut client,
            "core.auth",
            json!({"token":token_of(&rt, worker)}),
        );
        call(
            &mut client,
            "pane.report",
            json!({"pane":view["pane"], "state":"blocked",
            "wait":{"kind":"approval"}}),
        );
        let verdict = if deadline.is_some() {
            let task = until("deadline recorded", || {
                let task = await_rt(&rt, &t, 200);
                (task["status"] == "deadline").then_some(task)
            });
            task["cancel"].clone()
        } else {
            let cancel = ok(&rt, "agent.task_cancel", json!({"task":t}));
            assert_eq!(cancel["changed"], false, "{cancel}");
            assert!(!matches!(
                cancel["status"].as_str(),
                Some("cancelled" | "cancel_requested")
            ));
            cancel
        };
        assert_eq!(verdict["order"][0]["code"], "blocked", "{verdict}");
        assert_eq!(verdict["order"][0]["requested"], false, "{verdict}");
        assert_eq!(verdict["order"][0]["confirmed"], false, "{verdict}");
        assert!(verdict["requested_ms"].is_null(), "{verdict}");
        assert!(!screen(&rt, worker).contains("standin-stopped"));
    }
}

#[test]
fn cancelling_a_task_that_was_never_delivered_does_not_interrupt_or_deliver_it() {
    let rt = Runtime::new();
    let _sock = tmp_sock(rt.clone());
    ok(&rt, "agent.start", tab_child("boss4"));
    // The child is busy from the start, so the task stays queued.
    let t = given(&rt, "boss4", tab_with("slow", BUSY), "never sent");
    thread::sleep(Duration::from_millis(600));
    let r = ok(&rt, "agent.task_cancel", json!({"task": t}));
    assert_eq!(r["status"], "cancelled", "{r}");
    assert!(
        r["order"].as_array().unwrap().is_empty(),
        "no interrupt: {r}"
    );
    thread::sleep(Duration::from_millis(800));
    assert!(
        !screen(&rt, "slow").contains("never sent"),
        "{}",
        screen(&rt, "slow")
    );
    let v = ok(&rt, "agent.await", json!({"tasks":[t],"timeout_ms":100}));
    assert_eq!(v["done"][0]["delivery"], "not_sent", "{v}");
    assert_eq!(v["done"][0]["status"], "cancelled");
}

#[test]
fn a_deadline_stops_delivery_of_a_task_still_queued() {
    let rt = Runtime::new();
    let _sock = tmp_sock(rt.clone());
    ok(&rt, "agent.start", tab_child("boss5"));
    let t = ok(
        &rt,
        "agent.task",
        json!({"from":"boss5","new": tab_with("lazy", BUSY), "task": "too late", "deadline_secs": 1}),
    )["task"]
        .as_str()
        .unwrap()
        .to_string();
    let v = until("deadline", || {
        let v = ok(&rt, "agent.await", json!({"tasks":[t],"timeout_ms":200}));
        (v["done"][0]["status"] == "deadline").then_some(v)
    });
    assert_eq!(
        v["done"][0]["delivery"], "not_sent",
        "never marked delivered: {v}"
    );
    thread::sleep(Duration::from_millis(700));
    assert!(!screen(&rt, "lazy").contains("too late"));
}

#[test]
fn cancelling_a_finished_task_changes_nothing_and_it_stops_counting() {
    let rt = Runtime::new();
    let sock = tmp_sock(rt.clone());
    ok(&rt, "agent.start", tab_child("boss6"));
    ok(
        &rt,
        "settings.set",
        json!({"key":"agents.max_parallel_turns","value":1}),
    );
    let t = given(&rt, "boss6", tab_child("fin"), "quick");
    until("delivered", || {
        screen(&rt, "fin").contains("got: Task").then_some(())
    });
    report(&rt, &sock, "fin", &t, "all done");
    let d = ok(&rt, "agent.await", json!({"tasks":[t],"timeout_ms":5000}));
    assert_eq!(d["done"][0]["status"], "done", "{d}");
    idle(&rt, "fin");
    let before = screen(&rt, "fin");
    let r = ok(&rt, "agent.task_cancel", json!({"task": t}));
    assert_eq!(r["changed"], false, "{r}");
    assert_eq!(r["status"], "done");
    assert!(r["order"].as_array().unwrap().is_empty());
    let d = ok(&rt, "agent.await", json!({"tasks":[t],"timeout_ms":100}));
    assert_eq!(
        d["done"][0]["status"], "done",
        "still done, still returned: {d}"
    );
    assert_eq!(screen(&rt, "fin"), before, "the agent was not interrupted");
    // It no longer counts toward the parallel limit (1): a new task is accepted.
    given(&rt, "boss6", tab_child("fin2"), "next");
}

#[test]
fn a_cancel_leaves_other_callers_tasks_on_the_same_agent_alone() {
    let rt = Runtime::new();
    let _sock = tmp_sock(rt.clone());
    ok(&rt, "agent.start", tab_child("pa"));
    ok(&rt, "agent.start", tab_child("pb"));
    let mine = given(&rt, "pa", tab_with("shared", WORKS_FOREVER), "first");
    until("first delivered", || {
        screen(&rt, "shared").contains("Task t").then_some(())
    });
    // A second caller gives the same agent a task; it waits (the agent is working).
    let theirs = ok(
        &rt,
        "agent.task",
        json!({"from":"pb","to":"shared","task":"second"}),
    )["task"]
        .as_str()
        .unwrap()
        .to_string();
    let r = ok(&rt, "agent.task_cancel", json!({"task": mine}));
    let left = r["left_alone"].as_array().unwrap();
    assert!(
        left.iter()
            .any(|l| l["task"] == theirs.as_str() && l["from"] == "pb"),
        "{r}"
    );
    let v = ok(&rt, "agent.await", json!({"tasks":[theirs],"timeout_ms":1}));
    let st = v["pending"][0]["status"].as_str().unwrap_or("?");
    assert!(
        matches!(st, "queued" | "working"),
        "the other caller's task is untouched: {v}"
    );
}

#[test]
fn a_pane_token_cannot_cancel_or_await_a_task_it_did_not_give() {
    let rt = Runtime::new();
    let sock = tmp_sock(rt.clone());
    ok(&rt, "agent.start", tab_child("other"));
    let theirs = given(&rt, "other", tab_child("theirkid"), "theirs");
    let mut c = orchestrator(&rt, &sock);
    for m in ["agent.task_cancel", "agent.await"] {
        let p = if m == "agent.await" {
            json!({"tasks":[theirs],"timeout_ms":50})
        } else {
            json!({"task": theirs})
        };
        let e = c.call(m, p).unwrap_err().to_string();
        assert!(e.starts_with("denied"), "{m}: {e}");
    }
    // `from` cannot be used to speak as someone else.
    let e = c
        .call(
            "agent.await",
            json!({"tasks":[theirs],"from":"other","timeout_ms":50}),
        )
        .unwrap_err()
        .to_string();
    assert!(e.starts_with("denied"), "{e}");
    assert_ne!(status_of(&rt, &theirs), "cancelled");
}

#[test]
fn transitive_and_after_cycles_are_refused() {
    let rt = Runtime::new();
    let _sock = tmp_sock(rt.clone());
    for n in ["a1", "a2", "a3"] {
        ok(&rt, "agent.start", tab_child(n));
    }
    // a1 waits on a2's task, a2 waits on a3's, a3 awaiting a1's task would close the loop.
    let t12 = ok(&rt, "agent.task", json!({"from":"a1","to":"a2","task":"x"}))["task"]
        .as_str()
        .unwrap()
        .to_string();
    let t23 = ok(&rt, "agent.task", json!({"from":"a2","to":"a3","task":"y"}))["task"]
        .as_str()
        .unwrap()
        .to_string();
    let t31 = ok(&rt, "agent.task", json!({"from":"a3","to":"a1","task":"z"}))["task"]
        .as_str()
        .unwrap()
        .to_string();
    let (r1, r2) = (rt.clone(), rt.clone());
    let (t12c, t23c) = (t12.clone(), t23.clone());
    let h1 = thread::spawn(move || {
        r1.call(
            "agent.await",
            json!({"from":"a1","tasks":[t12c],"timeout_ms":2500}),
        )
    });
    let h2 = thread::spawn(move || {
        r2.call(
            "agent.await",
            json!({"from":"a2","tasks":[t23c],"timeout_ms":2500}),
        )
    });
    thread::sleep(Duration::from_millis(500));
    let e = rt
        .call(
            "agent.await",
            json!({"from":"a3","tasks":[t31],"timeout_ms":300}),
        )
        .unwrap_err();
    assert_eq!(e.code, "would_deadlock", "{}", e.message);
    let _ = (h1.join(), h2.join());
    // `after` edges count: b2's task waits on b1's (b2 holds a task that waits for b1), so b1
    // awaiting b2's task is a cycle.
    ok(&rt, "agent.start", tab_with("b1", BUSY));
    ok(&rt, "agent.start", tab_with("b2", BUSY));
    let tb1 = ok(&rt, "agent.task", json!({"from":"a1","to":"b1","task":"p"}))["task"]
        .as_str()
        .unwrap()
        .to_string();
    let tb2 = ok(
        &rt,
        "agent.task",
        json!({"from":"a1","to":"b2","task":"q","after":[tb1]}),
    )["task"]
        .as_str()
        .unwrap()
        .to_string();
    let e = rt
        .call(
            "agent.await",
            json!({"from":"b1","tasks":[tb2],"timeout_ms":300}),
        )
        .unwrap_err();
    assert_eq!(e.code, "would_deadlock", "{}", e.message);
}

#[test]
fn two_agents_awaiting_each_other_at_once_cannot_both_be_let_in() {
    let rt = Runtime::new();
    let _sock = tmp_sock(rt.clone());
    ok(&rt, "agent.start", tab_child("r1"));
    ok(&rt, "agent.start", tab_child("r2"));
    let t12 = ok(&rt, "agent.task", json!({"from":"r1","to":"r2","task":"x"}))["task"]
        .as_str()
        .unwrap()
        .to_string();
    let t21 = ok(&rt, "agent.task", json!({"from":"r2","to":"r1","task":"y"}))["task"]
        .as_str()
        .unwrap()
        .to_string();
    for _ in 0..5 {
        let gate = Arc::new(std::sync::Barrier::new(2));
        let (ra, rb, ga, gb) = (rt.clone(), rt.clone(), gate.clone(), gate.clone());
        let (a, b) = (t12.clone(), t21.clone());
        let h1 = thread::spawn(move || {
            ga.wait();
            ra.call(
                "agent.await",
                json!({"from":"r1","tasks":[a],"timeout_ms":400}),
            )
        });
        let h2 = thread::spawn(move || {
            gb.wait();
            rb.call(
                "agent.await",
                json!({"from":"r2","tasks":[b],"timeout_ms":400}),
            )
        });
        let res = [h1.join().unwrap(), h2.join().unwrap()];
        let refused = res
            .iter()
            .filter(|r| r.as_ref().is_err_and(|e| e.code == "would_deadlock"))
            .count();
        assert_eq!(
            refused, 1,
            "exactly one is turned away, the other waits: {res:?}"
        );
    }
}

#[test]
fn parallel_turns_are_reserved_so_a_race_cannot_exceed_the_limit() {
    let rt = Runtime::new();
    let _sock = tmp_sock(rt.clone());
    ok(&rt, "agent.start", tab_child("rb"));
    for n in 0..6 {
        ok(&rt, "agent.start", tab_with(&format!("rk{n}"), BUSY));
    }
    ok(
        &rt,
        "settings.set",
        json!({"key":"agents.max_parallel_turns","value":2}),
    );
    let results: Vec<_> = (0..6)
        .map(|n| {
            let r = rt.clone();
            thread::spawn(move || {
                r.call(
                    "agent.task",
                    json!({"from":"rb","to":format!("rk{n}"),"task":"go","access":"read"}),
                )
            })
        })
        .collect::<Vec<_>>()
        .into_iter()
        .map(|h| h.join().unwrap())
        .collect();
    let ok_n = results.iter().filter(|r| r.is_ok()).count();
    assert_eq!(ok_n, 2, "exactly the limit gets in: {results:?}");
    assert!(
        results
            .iter()
            .filter_map(|r| r.as_ref().err())
            .all(|e| e.code == "approval_required")
    );
}

#[test]
fn a_persons_yes_lets_the_identical_retry_through_once() {
    let rt = Runtime::new();
    let sock = tmp_sock(rt.clone());
    ok(
        &rt,
        "settings.set",
        json!({"key":"agents.spawn_max_children","value":1}),
    );
    let mut c = orchestrator(&rt, &sock);
    call(
        &mut c,
        "agent.task",
        json!({"new": new_child("one"), "task": "a"}),
    );
    let second = json!({"new": new_child("two"), "task": "b", "access":"read"});
    let e = c
        .call("agent.task", second.clone())
        .unwrap_err()
        .to_string();
    assert!(e.starts_with("approval_required"), "{e}");
    let req = e
        .split("request ")
        .nth(1)
        .and_then(|x| x.split([' ', ',', ';', ')']).next())
        .unwrap()
        .to_string();
    ok(&rt, "request.answer", json!({"id": req, "approve": true}));
    let r = call(&mut c, "agent.task", second.clone());
    assert_eq!(r["to"], "two");
    // The yes is spent: a third identical-limit call asks again.
    let e = c
        .call(
            "agent.task",
            json!({"new": new_child("three"), "task": "c", "access":"read"}),
        )
        .unwrap_err()
        .to_string();
    assert!(e.starts_with("approval_required"), "{e}");
}

#[test]
fn a_failed_task_start_gives_back_the_place_and_the_yes() {
    let rt = Runtime::new();
    let sock = tmp_sock(rt.clone());
    ok(
        &rt,
        "settings.set",
        json!({"key":"agents.spawn_max_children","value":1}),
    );
    let mut c = orchestrator(&rt, &sock);
    call(
        &mut c,
        "agent.task",
        json!({"new": new_child("keep"), "task": "a"}),
    );
    // A start that cannot run (a name already taken) fails before anything is created: the place
    // it reserved is not left behind.
    let dup = json!({"new": new_child("keep"), "task": "again"});
    assert!(c.call("agent.task", dup).is_err());
    let list = ok(&rt, "agent.list", json!({}));
    assert_eq!(
        list.as_array()
            .unwrap()
            .iter()
            .filter(|a| a["agent"] == "keep")
            .count(),
        1
    );
}

#[test]
fn verify_needs_the_job_scope_and_close_when_clean_only_closes_what_the_task_started() {
    let rt = Runtime::new();
    let sock = tmp_sock(rt.clone());
    ok(&rt, "agent.start", tab_child("preexisting"));
    let clean = git_repo("orch-clean2");
    let mut boss = tab_child("boss7");
    boss["cwd"] = json!(clean);
    ok(&rt, "agent.start", boss);
    // A task to an agent that was already there: close:when_clean never closes it.
    let t = ok(
        &rt,
        "agent.task",
        json!({"from":"boss7","to":"preexisting","task":"x","close":"when_clean"}),
    )["task"]
        .as_str()
        .unwrap()
        .to_string();
    until("delivered", || {
        screen(&rt, "preexisting")
            .contains("got: Task")
            .then_some(())
    });
    report(&rt, &sock, "preexisting", &t, "ok");
    let v = until("closing decision", || {
        let v = ok(&rt, "agent.await", json!({"tasks":[t],"timeout_ms":300}));
        (!v["done"][0]["close"].is_null()).then_some(v)
    });
    assert_eq!(v["done"][0]["close"]["kept"], true, "{v}");
    assert!(
        v["done"][0]["close"]["why"]
            .as_str()
            .unwrap()
            .contains("did not start")
    );
    let l = ok(&rt, "agent.list", json!({}));
    assert!(
        l.as_array()
            .unwrap()
            .iter()
            .any(|a| a["agent"] == "preexisting")
    );
}

#[test]
fn a_person_typing_holds_back_the_wake_notice() {
    let rt = Runtime::new();
    let sock = tmp_sock(rt.clone());
    ok(&rt, "agent.start", tab_child("typist"));
    idle(&rt, "typist");
    let t = ok(
        &rt,
        "agent.task",
        json!({"from":"typist","new": tab_child("tk"), "task": "do"}),
    )["task"]
        .as_str()
        .unwrap()
        .to_string();
    until("delivered", || {
        screen(&rt, "tk").contains("got: Task").then_some(())
    });
    // The person keeps typing in the orchestrator's pane while the child finishes.
    let sid = ok(&rt, "agent.get", json!({"agent": "typist"}))["session"]
        .as_str()
        .unwrap()
        .to_string();
    let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let (rt2, stop2, sid2) = (rt.clone(), stop.clone(), sid.clone());
    let typing = thread::spawn(move || {
        while !stop2.load(std::sync::atomic::Ordering::Relaxed) {
            let _ = rt2.call("session.type_text", json!({"session": sid2, "text": "x"}));
            thread::sleep(Duration::from_millis(100));
        }
    });
    report(&rt, &sock, "tk", &t, "finished");
    thread::sleep(Duration::from_millis(2500));
    assert!(
        !screen(&rt, "typist").contains("ended"),
        "no notice while a person types: {}",
        screen(&rt, "typist")
    );
    stop.store(true, std::sync::atomic::Ordering::Relaxed);
    typing.join().unwrap();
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
    assert_eq!(common::code(e), "unsupported_driver");
    let mut n = tab_child("hd2");
    n["driver"] = json!("auto");
    let r = ok(&rt, "agent.task", json!({"new": n, "task": "x"}));
    assert_eq!(r["driver"], "pty");
    assert!(r["driver_note"].is_string());
}

#[test]
fn task_request_ids_return_the_original_intent_and_reject_changed_replay() {
    let rt = Runtime::new();
    let req = json!({"new": tab_child("idempotent"), "task": "one bounded task", "request_id": "client-call-1"});
    let first = ok(&rt, "agent.task", req.clone());
    assert!(first["run_id"].as_str().is_some());
    let replay = ok(&rt, "agent.task", req.clone());
    assert_eq!(first["task"], replay["task"]);
    assert_eq!(replay["replayed"], true);
    assert_eq!(
        ok(&rt, "agent.list", json!({}))
            .as_array()
            .unwrap()
            .iter()
            .filter(|a| a["agent"] == "idempotent")
            .count(),
        1
    );

    let mut changed = req;
    changed["task"] = json!("different work");
    let error = rt.call("agent.task", changed).unwrap_err();
    assert_eq!(error.code, "request_conflict", "{}", error.message);
}

#[test]
fn a_result_from_an_earlier_turn_cannot_complete_a_followed_up_run() {
    let rt = Runtime::new();
    let sock = tmp_sock(rt.clone());
    ok(&rt, "agent.start", tab_child("turn-boss"));
    ok(&rt, "agent.start", tab_child("turn-worker"));
    idle(&rt, "turn-worker");
    let child_token = token_of(&rt, "turn-worker");
    let first = ok(
        &rt,
        "agent.task",
        json!({"from": "turn-boss", "to": "turn-worker", "task": "first task"}),
    );
    let first_id = first["task"].as_str().unwrap().to_string();
    assert_eq!(
        first["run_id"].as_str(),
        ok(&rt, "agent.get", json!({"agent": "turn-worker"}))["run_id"].as_str()
    );
    until("first prompt", || {
        screen(&rt, "turn-worker")
            .contains(&format!("got: Task {first_id}"))
            .then_some(())
    });
    let next = ok(
        &rt,
        "agent.task",
        json!({"from": "turn-boss", "thread": first_id, "task": "follow up task"}),
    );
    let next_id = next["task"].as_str().unwrap().to_string();
    until("follow up prompt", || {
        screen(&rt, "turn-worker")
            .contains(&format!("got: Task {next_id}"))
            .then_some(())
    });
    let mut child = Client::connect(&sock).unwrap();
    child
        .call("core.auth", json!({"token": child_token}))
        .unwrap();
    let stale = child
        .call(
            "agent.result",
            json!({"task": first_id, "result": "stale reply"}),
        )
        .unwrap_err()
        .to_string();
    assert!(stale.starts_with("stale_submission"), "{stale}");
    child
        .call(
            "agent.result",
            json!({"task": next_id, "result": "current reply"}),
        )
        .unwrap();
}

#[test]
fn configured_task_store_failure_blocks_before_child_launch() {
    let dir = common::root().join("task-store-fail");
    std::fs::create_dir_all(&dir).unwrap();
    let rt = Runtime::try_with_state(Some(dir.join("state.json"))).unwrap();
    std::fs::write(dir.join("runs"), "not a directory").unwrap();
    let error = rt
        .call(
            "agent.task",
            json!({"new": tab_child("must-not-start"), "task": "x"}),
        )
        .unwrap_err();
    assert_eq!(error.code, "persistence_unavailable", "{}", error.message);
    assert!(
        ok(&rt, "agent.list", json!({}))
            .as_array()
            .unwrap()
            .iter()
            .all(|a| a["agent"] != "must-not-start")
    );
}

#[test]
fn cross_workspace_off_refuses_a_new_folder_before_launch() {
    let rt = Runtime::new();
    ok(
        &rt,
        "agent.start",
        json!({"name":"scope-boss", "argv":standin(), "placement":"tab"}),
    );
    let outside = std::env::temp_dir().join(format!("seyal-cross-outside-{}", std::process::id()));
    std::fs::create_dir_all(&outside).unwrap();
    ok(
        &rt,
        "settings.set",
        json!({"key":"agents.cross_workspace", "value":false, "confirm":true}),
    );
    let mut child = new_child("cross-denied");
    child["cwd"] = json!(outside);
    let error = rt
        .call(
            "agent.task",
            json!({"from":"client", "new":child, "task":"selected request"}),
        )
        .unwrap_err();
    assert_eq!(error.code, "cross_workspace_disabled", "{error}");
    assert!(
        rt.call("agent.get", json!({"agent":"cross-denied"}))
            .is_err()
    );
    let mut same = new_child("cross-same");
    let same_folder =
        rt.call("agent.get", json!({"agent":"scope-boss"})).unwrap()["home"]["path"].clone();
    same["cwd"] = same_folder;
    let accepted = rt
        .call(
            "agent.task",
            json!({"from":"scope-boss", "new":same, "task":"same folder work"}),
        )
        .unwrap();
    assert!(accepted["task"].as_str().is_some(), "{accepted}");
}

#[test]
fn agent_cross_workspace_request_is_bound_to_the_exact_handoff() {
    let rt = Runtime::new();
    let sock = tmp_sock(rt.clone());
    ok(
        &rt,
        "agent.start",
        json!({"name":"cross-boss", "argv":standin(), "placement":"tab"}),
    );
    let outside = std::env::temp_dir().join(format!("seyal-cross-approved-{}", std::process::id()));
    std::fs::create_dir_all(&outside).unwrap();
    let mut child_spec = new_child("cross-approved");
    child_spec["cwd"] = json!(outside);
    let request = json!({"from":"cross-boss", "new":child_spec, "task":"selected task", "context":{"notes":"selected context"}});
    let mut child = Client::connect(&sock).unwrap();
    child
        .call("core.auth", json!({"token":token_of(&rt,"cross-boss")}))
        .unwrap();
    let pending = child.call("agent.task", request.clone()).unwrap_err();
    assert!(
        pending.to_string().starts_with("approval_required:"),
        "{pending}"
    );
    let rows = ok(&rt, "request.list", json!({"status":"pending"}));
    let row = rows
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["review"]["action"] == "agent.task")
        .unwrap_or_else(|| panic!("no exact hand-off request in {rows}"));
    assert!(
        row["detail"]
            .as_str()
            .unwrap()
            .contains(&outside.to_string_lossy().to_string())
    );
    assert!(row["detail"].as_str().unwrap().contains("selected task"));
    assert!(row["detail"].as_str().unwrap().contains("selected context"));
    let mut changed = request.clone();
    changed["task"] = json!("different task");
    let conflict = child.call("agent.task", changed).unwrap_err();
    assert!(
        conflict.to_string().starts_with("approval_required:"),
        "{conflict}"
    );
    let id = row["id"].as_str().unwrap();
    ok(&rt, "request.answer", json!({"id":id, "approve":true}));
    let started = child.call("agent.task", request).unwrap();
    assert_eq!(started["status"], "queued", "{started}");
}

#[test]
fn a_pane_token_cannot_use_a_task_to_run_a_verify_command() {
    let rt = Runtime::new();
    let sock = tmp_sock(rt.clone());
    let mut c = orchestrator(&rt, &sock);
    let e = c
        .call(
            "agent.task",
            json!({"new": new_child("vv"), "task": "x", "verify": {"command": "echo ran > /tmp/seyal-verify-should-not-exist"}}),
        )
        .unwrap_err()
        .to_string();
    assert!(e.starts_with("denied") && e.contains("job.start"), "{e}");
    assert!(!std::path::Path::new("/tmp/seyal-verify-should-not-exist").exists());
    let list = ok(&rt, "agent.list", json!({}));
    assert!(
        list.as_array().unwrap().iter().all(|a| a["agent"] != "vv"),
        "nothing was started: {list}"
    );
}

#[test]
fn a_verify_command_does_not_run_once_the_grant_that_created_the_task_is_revoked() {
    // The creator's job.start right is checked at creation; the command runs later, so it must
    // also check the grant still stands (a revoked token cannot leave a command waiting).
    let rt = Runtime::new();
    let sock = tmp_sock(rt.clone());
    let dir = git_repo("orch-revoked");
    let marker = dir.join("verify-ran");
    let id = ok(
        &rt,
        "token.issue",
        json!({"label": "t", "kind": "agent", "subject": "bot", "ttl_secs": 600,
               "scopes": ["read", "input", "task", "control"]}),
    )["token_id"]
        .as_str()
        .unwrap()
        .to_string();
    let mut caller = Caller::full();
    caller.token = Some(id.clone());
    // Both agents are the person's own: revoking the token must not be what stops them.
    let mut n = tab_child("vrev");
    n["cwd"] = json!(dir);
    ok(&rt, "agent.start", n);
    ok(&rt, "agent.start", tab_child("boss"));
    ok(
        &rt,
        "agent.mail_grant",
        json!({"agent": "vrev", "from": "boss"}),
    );
    let task = access::with_caller(Some(caller), || {
        rt.call(
            "agent.task",
            json!({"from": "boss", "to": "vrev", "task": "do it",
                   "verify": {"command": format!("touch {}", marker.display())}}),
        )
    })
    .unwrap_or_else(|e| panic!("agent.task: {} {}", e.code, e.message))["task"]
        .as_str()
        .unwrap()
        .to_string();
    until("delivered", || {
        screen(&rt, "vrev").contains("got: Task").then_some(())
    });
    ok(&rt, "token.revoke", json!({"token_id": id}));
    report(&rt, &sock, "vrev", &task, "fine");
    let r = await_rt(&rt, &task, 15000);
    assert_eq!(r["verify"]["ran"], false, "{r}");
    assert_eq!(r["verify"]["revoked"], true, "{r}");
    assert_eq!(r["verified"], false, "{r}");
    assert!(!marker.exists(), "the command must not run");
}

fn requests(rt: &Arc<Runtime>) -> usize {
    ok(rt, "request.list", json!({}))
        .as_array()
        .map(|a| a.len())
        .unwrap_or(0)
}
fn request_in(e: &str) -> String {
    e.split("request ")
        .nth(1)
        .and_then(|x| x.split([' ', ',', ';', ')']).next())
        .unwrap()
        .to_string()
}

#[test]
fn a_start_that_fails_after_the_reservation_gives_back_the_place_and_the_yes() {
    let rt = Runtime::new();
    let _sock = tmp_sock(rt.clone());
    ok(&rt, "agent.start", tab_child("boss9"));
    ok(
        &rt,
        "settings.set",
        json!({"key":"agents.max_parallel_turns","value":1}),
    );
    given(
        &rt,
        "boss9",
        tab_with("holder", BUSY),
        "occupies the only place",
    );
    // Over the limit: asks. The retry spends the yes, and the start fails on a name that is taken.
    let dup = json!({"from":"boss9","new": tab_with("holder", BUSY), "task":"x", "access":"read"});
    let e = rt.call("agent.task", dup.clone()).unwrap_err();
    assert_eq!(e.code, "approval_required", "{}", e.message);
    ok(
        &rt,
        "request.answer",
        json!({"id": request_in(&e.message), "approve": true}),
    );
    let seen = requests(&rt);
    for _ in 0..2 {
        let e = rt.call("agent.task", dup.clone()).unwrap_err();
        assert_eq!(
            e.code, "conflict",
            "the start failed, not the limit again: {}",
            e.message
        );
    }
    assert_eq!(
        requests(&rt),
        seen,
        "the yes came back each time: nobody was asked again"
    );
}

#[test]
fn a_yes_is_not_given_back_once_a_program_ran() {
    let rt = Runtime::new();
    let _sock = tmp_sock(rt.clone());
    ok(&rt, "agent.start", tab_child("bossa"));
    ok(
        &rt,
        "settings.set",
        json!({"key":"agents.max_parallel_turns","value":1}),
    );
    given(
        &rt,
        "bossa",
        tab_with("holder2", BUSY),
        "occupies the only place",
    );
    // The program starts, then the call fails (a file that is not there cannot be packed).
    let call = json!({"from":"bossa","new": tab_with("runner", BUSY), "task":"x",
        "share": true, "context": {"files": ["/nonexistent/seyal-orch-file"]}});
    let e = rt.call("agent.task", call.clone()).unwrap_err();
    assert_eq!(e.code, "approval_required");
    ok(
        &rt,
        "request.answer",
        json!({"id": request_in(&e.message), "approve": true}),
    );
    let e = rt.call("agent.task", call.clone()).unwrap_err();
    assert_ne!(
        e.code, "approval_required",
        "the retry ran and failed later: {}",
        e.message
    );
    let e = rt.call("agent.task", call).unwrap_err();
    assert_eq!(
        e.code, "approval_required",
        "the program ran, so the yes was spent and cannot start it again: {}",
        e.message
    );
}

#[test]
fn a_pane_over_both_limits_is_asked_once_and_the_retry_goes_through() {
    let rt = Runtime::new();
    let sock = tmp_sock(rt.clone());
    ok(
        &rt,
        "settings.set",
        json!({"key":"agents.spawn_max_children","value":1}),
    );
    ok(
        &rt,
        "settings.set",
        json!({"key":"agents.max_parallel_turns","value":1}),
    );
    let mut c = orchestrator(&rt, &sock);
    call(
        &mut c,
        "agent.task",
        json!({"new": new_child("l1"), "task": "a"}),
    );
    let second = json!({"new": new_child("l2"), "task": "b", "access":"read"});
    let e = c
        .call("agent.task", second.clone())
        .unwrap_err()
        .to_string();
    assert!(e.starts_with("approval_required"), "{e}");
    ok(
        &rt,
        "request.answer",
        json!({"id": request_in(&e), "approve": true}),
    );
    let r = call(&mut c, "agent.task", second);
    assert_eq!(r["to"], "l2", "one yes covers the whole call: {r}");
}

#[test]
fn a_deadline_on_a_working_agent_reads_deadline_and_says_requested_versus_confirmed() {
    let rt = Runtime::new();
    let _sock = tmp_sock(rt.clone());
    ok(&rt, "agent.start", tab_child("bossb"));
    let t = ok(
        &rt,
        "agent.task",
        json!({"from":"bossb","new": tab_with("working", WORKS_FOREVER), "task":"long", "deadline_secs": 2}),
    )["task"]
        .as_str()
        .unwrap()
        .to_string();
    until("delivered", || {
        screen(&rt, "working").contains("Task t").then_some(())
    });
    let v = until("deadline and the stop recorded", || {
        let v = ok(&rt, "agent.await", json!({"tasks":[t],"timeout_ms":200}));
        (v["done"][0]["status"] == "deadline" && !v["done"][0]["cancel"]["order"].is_null())
            .then_some(v)
    });
    assert_eq!(v["done"][0]["cancel"]["why"], "deadline", "{v}");
    assert_eq!(v["done"][0]["cancel"]["order"][0]["requested"], true, "{v}");
    assert_eq!(
        v["done"][0]["cancel"]["order"][0]["confirmed"], false,
        "{v}"
    );
}

#[test]
fn a_cancel_does_not_interrupt_a_descendant_another_callers_task_runs_on() {
    let rt = Runtime::new();
    let _sock = tmp_sock(rt.clone());
    ok(&rt, "agent.start", tab_child("bossc"));
    ok(&rt, "agent.start", tab_child("bossd"));
    let t = given(&rt, "bossc", tab_with("midc", WORKS_FOREVER), "lead");
    until("delivered", || {
        screen(&rt, "midc").contains("Task t").then_some(())
    });
    let mut leaf = tab_with("leafc", BUSY);
    leaf["parent"] = json!("midc");
    ok(&rt, "agent.start", leaf);
    // Someone else has a task on the grandchild.
    let theirs = ok(
        &rt,
        "agent.task",
        json!({"from":"bossd","to":"leafc","task":"theirs"}),
    )["task"]
        .as_str()
        .unwrap()
        .to_string();
    let r = ok(&rt, "agent.task_cancel", json!({"task": t}));
    let order: Vec<&str> = r["order"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|o| o["agent"].as_str())
        .collect();
    assert_eq!(
        order,
        ["midc"],
        "the grandchild with another caller's task was not interrupted: {r}"
    );
    let left = r["left_alone"].as_array().unwrap();
    assert!(
        left.iter().any(|l| l["task"] == theirs.as_str()
            && l["why"].as_str().unwrap().contains("not interrupted")),
        "{r}"
    );
}

#[test]
fn a_follow_up_that_waits_in_a_cycle_is_refused() {
    let rt = Runtime::new();
    let _sock = tmp_sock(rt.clone());
    ok(&rt, "agent.start", tab_child("bosse"));
    let tx = given(&rt, "bosse", tab_with("cx", BUSY), "x");
    let ty = ok(
        &rt,
        "agent.task",
        json!({"from":"bosse","new": tab_with("cy", BUSY), "task":"y", "after":[tx]}),
    )["task"]
        .as_str()
        .unwrap()
        .to_string();
    // cy waits for cx; a follow-up on cx that waits for cy would close the loop.
    let e = rt
        .call(
            "agent.task",
            json!({"from":"bosse","thread": tx, "task":"again", "after":[ty]}),
        )
        .unwrap_err();
    assert_eq!(e.code, "would_deadlock", "{}", e.message);
}

#[test]
fn a_yes_the_pane_gate_spent_comes_back_when_the_call_fails_before_anything_ran() {
    let rt = Runtime::new();
    let sock = tmp_sock(rt.clone());
    ok(
        &rt,
        "settings.set",
        json!({"key":"agents.spawn_max_children","value":1}),
    );
    let mut c = orchestrator(&rt, &sock);
    call(
        &mut c,
        "agent.task",
        json!({"new": new_child("g1"), "task": "a"}),
    );
    // Over the pane limit: asked. The name is taken, so the call fails before a program starts.
    let dup = json!({"new": new_child("g1"), "task": "b"});
    let e = c.call("agent.task", dup.clone()).unwrap_err().to_string();
    assert!(e.starts_with("approval_required"), "{e}");
    assert!(
        e.contains("max_parallel_turns"),
        "the request names every limit it lifts: {e}"
    );
    ok(
        &rt,
        "request.answer",
        json!({"id": request_in(&e), "approve": true}),
    );
    let seen = requests(&rt);
    for _ in 0..2 {
        let e = c.call("agent.task", dup.clone()).unwrap_err().to_string();
        assert!(
            !e.starts_with("approval_required"),
            "the yes came back: {e}"
        );
    }
    assert_eq!(requests(&rt), seen, "nobody was asked again");
}

#[test]
fn a_yes_spent_at_the_pane_gate_comes_back_on_every_early_failure() {
    let rt = Runtime::new();
    let sock = tmp_sock(rt.clone());
    ok(
        &rt,
        "settings.set",
        json!({"key":"agents.spawn_max_children","value":1}),
    );
    let mut c = orchestrator(&rt, &sock);
    call(
        &mut c,
        "agent.task",
        json!({"new": new_child("e1"), "task": "a"}),
    );
    let variants = [
        (
            "verify is a command this pane token may not run",
            "agent.task",
            json!({"new": new_child("e4"), "task": "b", "verify": {"command": "true"}}),
            "job.start",
        ),
        (
            "the name is taken (refused inside agent.start)",
            "agent.start",
            new_child("e1"),
            "e1",
        ),
    ];
    for (what, method, params, mentions) in variants {
        let e = c.call(method, params.clone()).unwrap_err().to_string();
        assert!(
            e.starts_with("approval_required"),
            "{what}: asked first: {e}"
        );
        ok(
            &rt,
            "request.answer",
            json!({"id": request_in(&e), "approve": true}),
        );
        let seen = requests(&rt);
        for _ in 0..2 {
            let e = c.call(method, params.clone()).unwrap_err().to_string();
            assert!(
                !e.starts_with("approval_required"),
                "{what}: the yes came back, nobody is asked again: {e}"
            );
            assert!(
                e.starts_with("denied") || e.starts_with("conflict"),
                "{what}: the intended refusal: {e}"
            );
            assert!(e.contains(mentions), "{what}: names {mentions}: {e}");
        }
        assert_eq!(requests(&rt), seen, "{what}: no new request");
    }
}

#[test]
fn an_early_explicit_result_waits_for_the_exact_turn_before_verification() {
    let rt = Runtime::new();
    let sock = tmp_sock(rt.clone());
    ok(&rt, "agent.start", tab_child("early-lead"));
    let task = ok(
        &rt,
        "agent.task",
        json!({"from":"early-lead","new":tab_child("early-worker"),"task":"finish the work"}),
    );
    let id = task["task"].as_str().unwrap();
    let stamp = until("task submission", || {
        let view = ok(&rt, "agent.get", json!({"agent":"early-worker"}));
        (view["submission"]["generation"]
            .as_u64()
            .is_some_and(|g| g > 0)
            && screen(&rt, "early-worker").contains("got: Task "))
        .then(|| view["submission"].clone())
    });
    ok(
        &rt,
        "agent.report",
        json!({"agent":"early-worker","state":"working","submission":stamp,"seq":1}),
    );
    report(&rt, &sock, "early-worker", id, "still checking");
    let pending = ok(&rt, "agent.await", json!({"tasks":[id],"timeout_ms":750}));
    assert!(pending["done"].as_array().unwrap().is_empty(), "{pending}");
    assert_eq!(pending["pending"][0]["status"], "working", "{pending}");
    ok(
        &rt,
        "agent.report",
        json!({"agent":"early-worker","state":"idle","submission":stamp,"seq":2,"reply":"lower priority reply"}),
    );
    let done = await_rt(&rt, id, 5000);
    assert_eq!(done["status"], "done", "{done}");
    assert_eq!(done["result"]["text"], "still checking");
    assert_eq!(done["result"]["source"], "result");
}
