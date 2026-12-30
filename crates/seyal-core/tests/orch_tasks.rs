//! Orchestration tasks end to end with stand-in agents (shell loops, not real agent programs):
//! agent.task, agent.await, follow-ups, dependencies, verify, close policy, wake, deadlines,
//! cancellation order, budgets, deadlock refusal and approval routing. A stand-in reports its
//! result the way a real child does: through `agent.result` with its own pane token.
mod common;
#[path = "orch_tasks/preflight.rs"]
mod preflight;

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
    if cfg!(target_os = "macos") && Path::new("/usr/bin/sandbox-exec").is_file() {
        assert_eq!(reply["verify"]["isolation"]["enforced"], false, "{reply}");
        assert_eq!(reply["verify"]["isolation"]["mechanism"], "none", "{reply}");
        assert!(
            reply["verify"]["reason"]
                .as_str()
                .unwrap()
                .contains("checkout"),
            "{reply}"
        );
    } else {
        assert_eq!(
            reply["verify"]["isolation"]["mechanism"], "unsupported",
            "{reply}"
        );
        assert_eq!(reply["verify"]["passed"], Value::Null, "{reply}");
        assert_eq!(reply["verify"]["ran"], false, "{reply}");
        assert!(reply["verify"]["candidate_tree"].is_null(), "{reply}");
    }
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
        assert!(
            ok_r["verify"]["candidate_tree"].is_null(),
            "unsupported isolation does not inspect or materialize the candidate: {ok_r}"
        );
        assert_eq!(ok_r["verified"], false);
    }
    assert_eq!(ok_r["verify"]["task"], t_ok);
    if ok_r["verify"]["isolation"]["enforced"] == true {
        assert!(ok_r["verify"]["candidate_tree"].as_str().is_some());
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

/// The verification is bound to the child's tree by a *content* fingerprint, so a change to an
/// already-modified file is noticed (`void`); a digest of only `git status --porcelain` would be
/// identical before and after and read as still-current.
#[test]
fn verify_void_detects_a_content_change_to_an_already_modified_file() {
    let rt = Runtime::new();
    let sock = tmp_sock(rt.clone());
    ok(&rt, "agent.start", tab_child("boss9"));
    let dir = git_repo("orch-void");
    let g = |a: &[&str]| {
        assert!(
            Command::new("git")
                .arg("-C")
                .arg(&dir)
                .args(a)
                .status()
                .unwrap()
                .success()
        );
    };
    g(&["config", "user.name", "t"]);
    g(&["config", "user.email", "t@t"]);
    std::fs::write(dir.join("f.txt"), "one\n").unwrap();
    g(&["add", "."]);
    g(&["commit", "-qm", "init"]);
    // Already modified before the verify runs: `git status --porcelain` is ` M f.txt` and stays so.
    std::fs::write(dir.join("f.txt"), "one\ntwo\n").unwrap();
    let mut n = tab_child("vvoid");
    n["cwd"] = json!(dir);
    // The command appends to that same file: content changes, porcelain does not.
    let cmd = format!("printf 'three\\n' >> '{}/f.txt'", dir.display());
    let t = ok(
        &rt,
        "agent.task",
        json!({"from": "boss9", "new": n, "task": "do it", "verify": {"command": cmd}}),
    )["task"]
        .as_str()
        .unwrap()
        .to_string();
    until("delivered", || {
        screen(&rt, "vvoid").contains("got: Task").then_some(())
    });
    report(&rt, &sock, "vvoid", &t, "done");
    let row = await_rt(&rt, &t, 15000);
    assert_eq!(row["verify"]["ran"], true, "{row}");
    assert!(
        row["verify"]["void"].is_string(),
        "a content change to an already-modified file must void the verification: {row}"
    );
}

#[test]
fn close_when_clean_uses_live_pty_cwd_without_an_osc_report() {
    let rt = Runtime::new();
    let sock = tmp_sock(rt.clone());
    ok(&rt, "agent.start", tab_child("cwd-boss"));
    let admitted = git_repo("orch-cwd-admitted");
    let dirty = git_repo("orch-cwd-dirty");
    std::fs::write(dirty.join("wip.txt"), "unsaved").unwrap();
    let argv = json!([
        "/bin/sh",
        "-c",
        "printf 'ID=%s\\nTOK=%s\\n' \"$SEYAL_AGENT_NAME\" \"$SEYAL_PANE_TOKEN\"; printf '> '; while IFS= read -r line; do eval \"$line\"; printf 'handled:%s\\n> ' \"$line\"; done"
    ]);
    let task = ok(
        &rt,
        "agent.task",
        json!({"from":"cwd-boss", "new":{"name":"cwd-worker", "kind":"standin",
            "argv":argv, "cwd":admitted, "placement":"tab"},
            "task":format!("cd {}", dirty.display()), "close":"when_clean"}),
    )["task"]
        .as_str()
        .unwrap()
        .to_owned();
    until("worker changed directory without OSC", || {
        screen(&rt, "cwd-worker")
            .contains("handled:cd ")
            .then_some(())
    });
    report(&rt, &sock, "cwd-worker", &task, "done");
    let result = until("dirty live PTY cwd keeps worker", || {
        let row = await_rt(&rt, &task, 500);
        (!row["close"].is_null()).then_some(row)
    });
    assert_eq!(result["close"]["kept"], true, "{result}");
    assert!(
        result["close"]["why"]
            .as_str()
            .unwrap()
            .contains("uncommitted")
    );
    let agents = ok(&rt, "agent.list", json!({}));
    assert!(
        agents
            .as_array()
            .unwrap()
            .iter()
            .any(|agent| agent["agent"] == "cwd-worker")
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
    let intent =
        json!({"new": tab_child("must-not-start"), "task": "x", "request_id": "failed-sync-1"});
    let error = rt.call("agent.task", intent.clone()).unwrap_err();
    assert_eq!(error.code, "persistence_unavailable", "{}", error.message);
    let retry = rt.call("agent.task", intent).unwrap_err();
    assert_eq!(retry.code, "persistence_unavailable", "{retry}");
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
fn a_changed_confirmed_task_directory_is_refused_before_start() {
    let rt = Runtime::new();
    let cwd = common::unique_dir("task-confirmed-cwd");
    let error = rt
        .call(
            "agent.task",
            json!({"task":"must not start", "new":{"name":"confirmed-target","kind":"fake",
                "argv":["/bin/sh","-c","touch should-not-run"], "cwd":cwd},
                "expected_target_identity":[0,0]}),
        )
        .unwrap_err();
    assert_eq!(error.code, "target_changed", "{error:?}");
    assert!(
        rt.call("agent.get", json!({"agent":"confirmed-target"}))
            .is_err()
    );
    assert!(!cwd.join("should-not-run").exists());
    let _ = common::remove_own(&cwd);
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

#[path = "orch_tasks/cancellation.rs"]
mod cancellation;
#[path = "orch_tasks/consent.rs"]
mod consent;

#[path = "orch_tasks/scope.rs"]
mod scope;

#[path = "orch_tasks/worktree_identity.rs"]
mod worktree_identity;
