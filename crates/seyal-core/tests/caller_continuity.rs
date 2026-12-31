//! The initiating caller survives every composed, queued, stored and remote path (F08, #27): one
//! table of limits against one table of paths, with actions each path allows (so the caller's own
//! limit is what refuses, not the path's ceiling), and work that waits for its moment stops with
//! the grant it was made under.
mod common;

use std::{
    path::Path,
    sync::Arc,
    thread,
    time::{Duration, Instant},
};

use serde_json::{Value, json};
use seyal_core::{
    access::{self, Caller},
    events::sched,
    runtime::Runtime,
};

fn ok(rt: &Arc<Runtime>, m: &str, p: Value) -> Value {
    rt.call(m, p)
        .unwrap_or_else(|e| panic!("{m}: {} {}", e.code, e.message))
}

fn until(what: &str, mut f: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(30);
    while !f() {
        assert!(Instant::now() < end, "timed out waiting for {what}");
        thread::sleep(Duration::from_millis(25));
    }
}

/// A screen read while a queued prompt is landing can see the submission change mid-sample.
/// That is a retry, not a failed read.
fn agent_text(rt: &Arc<Runtime>, name: &str) -> String {
    match rt.call("agent.read", json!({"agent": name})) {
        Ok(v) => v["text"].as_str().unwrap_or("").to_string(),
        Err(e)
            if matches!(
                e.code.as_str(),
                "turn_replaced" | "screen_changed" | "report_changed"
            ) =>
        {
            String::new()
        }
        Err(e) => panic!("agent.read: {} {}", e.code, e.message),
    }
}

/// A session that echoes what is typed into it.
fn echo(rt: &Arc<Runtime>) -> String {
    ok(rt, "session.create", json!({"argv": ["/bin/cat"]}))["session"]
        .as_str()
        .unwrap()
        .to_string()
}

fn screen(rt: &Arc<Runtime>, session: &str) -> String {
    ok(rt, "session.read", json!({"session": session})).to_string()
}

/// Every scope a composed call may use, and nothing else limiting it.
fn low() -> Caller {
    let mut c = Caller::full();
    c.scopes = ["read", "input", "task", "control"]
        .map(String::from)
        .to_vec();
    c
}

type Outcome = Result<(), String>;
type Route = fn(&Arc<Runtime>, &Caller, &str, &str, Value) -> Outcome;

fn code(r: Result<Value, seyal_core::proto::ErrorBody>) -> Outcome {
    r.map(|_| ()).map_err(|e| e.code)
}

fn as_caller(
    rt: &Arc<Runtime>,
    c: &Caller,
    m: &str,
    p: Value,
) -> Result<Value, seyal_core::proto::ErrorBody> {
    access::with_caller(Some(c.clone()), || rt.call(m, p))
}

/// Each way one caller's request can reach `action`: `(name, whether it runs now, call)`.
const PATHS: &[(&str, bool, Route)] = &[
    ("direct", true, |rt, c, _, a, p| {
        code(as_caller(rt, c, a, p))
    }),
    ("queued on the pool", true, |rt, c, _, a, p| {
        let (tx, rx) = std::sync::mpsc::channel();
        let (rt2, a) = (rt.clone(), a.to_string());
        access::with_caller(Some(c.clone()), || {
            seyal_core::pool::submit(move || tx.send(code(rt2.call(&a, p))).unwrap()).unwrap()
        });
        rx.recv_timeout(Duration::from_secs(30)).unwrap()
    }),
    ("script.invoke", true, |rt, c, _, a, p| {
        let v = as_caller(
            rt,
            c,
            "script.invoke",
            json!({"action": a, "params": p, "origin": "t"}),
        )
        .map_err(|e| e.code)?;
        match v["error"]["code"].as_str() {
            Some(code) => Err(code.into()),
            None => Ok(()),
        }
    }),
    ("flow.run step", true, |rt, c, _, a, p| {
        let v = as_caller(
            rt,
            c,
            "flow.run",
            json!({"steps": [{"id": "s", "action": a, "params": p}]}),
        )
        .map_err(|e| e.code)?;
        match v.pointer("/steps/0/error/code").and_then(Value::as_str) {
            Some(code) => Err(code.into()),
            None => Ok(()),
        }
    }),
    // Two compositions deep: the innermost step still runs as the caller who asked.
    ("queued flow.run step", true, |rt, c, _, a, p| {
        let (tx, rx) = std::sync::mpsc::channel();
        let (rt2, a) = (rt.clone(), a.to_string());
        access::with_caller(Some(c.clone()), || {
            seyal_core::pool::submit(move || {
                let steps = json!({"steps": [{"id": "s", "action": a, "params": p}]});
                tx.send(rt2.call("flow.run", steps)).unwrap();
            })
            .unwrap()
        });
        let v = rx
            .recv_timeout(Duration::from_secs(30))
            .unwrap()
            .map_err(|e| e.code)?;
        match v.pointer("/steps/0/error/code").and_then(Value::as_str) {
            Some(code) => Err(code.into()),
            None => Ok(()),
        }
    }),
    ("stored work firing", true, |rt, c, _, a, p| {
        code(sched::run_as(rt, &Some(c.clone()), a, p))
    }),
    ("schedule.add", false, |rt, c, _, a, p| {
        code(as_caller(
            rt,
            c,
            "schedule.add",
            json!({"name": "t", "action": a, "params": p, "every_ms": 3_600_000}),
        ))
    }),
    ("script.subscribe", false, |rt, c, _, a, p| {
        code(as_caller(
            rt,
            c,
            "script.subscribe",
            json!({"name": "t", "kinds": ["session.created"], "action": a, "params": p}),
        ))
    }),
    ("host.api", false, |rt, c, host, a, p| {
        code(as_caller(
            rt,
            c,
            "host.api",
            json!({"host_id": host, "method": a, "params": p, "timeout_ms": 1500}),
        ))
    }),
];

#[test]
fn no_path_lets_a_caller_past_its_scopes_targets_or_allowlist() {
    common::stub_ssh();
    let rt = Runtime::new();
    let (mine, victim) = (echo(&rt), echo(&rt));
    let host = ok(
        &rt,
        "host.add",
        json!({"label": "h", "host": "stubhost-table"}),
    )["host_id"]
        .as_str()
        .unwrap()
        .to_string();

    let mut no_input = low();
    no_input.scopes.retain(|s| s != "input");
    let mut other_session = low();
    other_session.sessions = Some(vec![mine.clone()]);
    other_session.hosts = Some(vec![host.clone()]);
    let mut listed = low();
    listed.actions = Some(
        [
            "session.read",
            "script.invoke",
            "flow.run",
            "schedule.add",
            "script.subscribe",
            "host.api",
        ]
        .map(String::from)
        .to_vec(),
    );
    let limits = [
        ("no input scope", no_input),
        ("another session only", other_session),
        ("action not listed", listed),
    ];
    for (limit, caller) in &limits {
        for (path, _, run) in PATHS {
            let p = json!({"session": victim, "text": "ESCAPED\n"});
            assert_eq!(
                run(&rt, caller, &host, "session.send_text", p),
                Err("denied".into()),
                "{limit} through {path}"
            );
        }
    }
    assert!(
        !common::ssh_started("stubhost-table").exists(),
        "a denied call reached the host"
    );
    assert_eq!(ok(&rt, "schedule.list", json!({})), json!([]));

    // The same action through the same paths works for a caller that may do it, so each refusal
    // above came from the caller's limit.
    for (i, (path, now, run)) in PATHS.iter().enumerate() {
        let mark = format!("allowed-{i}.");
        let r = run(
            &rt,
            &low(),
            &host,
            "session.send_text",
            json!({"session": victim, "text": format!("{mark}\n")}),
        );
        if *path == "host.api" {
            // Nothing answers there; what matters is that it was sent.
            assert_ne!(r, Err("denied".into()), "{path}");
            until("the host.api call to start ssh", || {
                common::ssh_started("stubhost-table").exists()
            });
            continue;
        }
        assert_eq!(r, Ok(()), "{path}");
        if *now {
            until(path, || screen(&rt, &victim).contains(&mark));
        }
    }
    assert!(!screen(&rt, &victim).contains("ESCAPED"));
}

/// An agent that shows work until `go` exists, then waits for input and echoes it.
fn busy_until(rt: &Arc<Runtime>, name: &str, go: &Path) {
    let script = format!(
        r#"printf 'thinking (esc to interrupt)\n'; while [ ! -e '{}' ]; do sleep 0.05; done; printf '\033[2J%s' "$1"; while read l; do echo "GOT:$l"; printf '\0337%s\0338\033[?25l' "$1"; done"#,
        go.display()
    );
    ok(
        rt,
        "agent.start",
        json!({"name": name, "kind": "claude", "argv": ["sh", "-c", script, "fixture", common::claude_composer()]}),
    );
    until("the agent to work", || {
        ok(rt, "agent.get", json!({"agent": name}))["state"] == "working"
    });
}

fn granted(rt: &Arc<Runtime>) -> (Caller, String) {
    let t = ok(
        rt,
        "token.issue",
        json!({"label": "g", "kind": "agent", "subject": "g", "scopes": ["read", "input", "task", "control"], "ttl_secs": 600}),
    );
    let id = t["token_id"].as_str().unwrap().to_string();
    let mut c = low();
    c.token = Some(id.clone());
    (c, id)
}

#[test]
fn a_queued_reply_is_dropped_when_the_grant_that_queued_it_ends() {
    let rt = Runtime::new();
    let go = common::unique_dir("queue").join("go");
    busy_until(&rt, "q", &go);
    let (gone, id) = granted(&rt);
    let (live, _) = granted(&rt);
    as_caller(
        &rt,
        &gone,
        "agent.queue_reply",
        json!({"agent": "q", "text": "from-revoked"}),
    )
    .unwrap();
    as_caller(
        &rt,
        &live,
        "agent.queue_reply",
        json!({"agent": "q", "text": "from-live"}),
    )
    .unwrap();
    ok(
        &rt,
        "agent.queue_reply",
        json!({"agent": "q", "text": "from-person"}),
    );
    ok(&rt, "token.revoke", json!({"token_id": id}));
    std::fs::write(&go, "").unwrap();
    let text = || agent_text(&rt, "q");
    // Delivered in order, so the last one arriving means the first was decided.
    until("the remaining replies", || {
        text().contains("GOT:from-person")
    });
    assert!(text().contains("GOT:from-live"), "{}", text());
    assert!(!text().contains("from-revoked"), "{}", text());
    let items = ok(&rt, "agent.queue_list", json!({"agent": "q"}));
    let status: Vec<&str> = items["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i["status"].as_str().unwrap())
        .collect();
    assert_eq!(status, ["dropped", "delivered", "delivered"]);
}

#[test]
fn a_pending_handover_is_not_delivered_after_its_grant_ends() {
    let rt = Runtime::new();
    let go = common::unique_dir("handover").join("go");
    busy_until(&rt, "to", &go);
    let (gone, id) = granted(&rt);
    let (live, _) = granted(&rt);
    // A handover is sent as the caller's own agent (HNB-11): each grant starts its sender.
    let hand = |c: &Caller, from: &str, task: &str| {
        let start = json!({"name": from, "kind": "fake", "argv": ["sleep", "60"]});
        as_caller(&rt, c, "agent.start", start).unwrap();
        as_caller(
            &rt,
            c,
            "agent.handover",
            json!({"from": from, "to": "to", "task": task, "access": "read"}),
        )
        .unwrap()["task"]
            .clone()
    };
    let refused = hand(&gone, "from-gone", "revoked-task");
    let delivered = hand(&live, "from-live", "live-task");
    ok(&rt, "token.revoke", json!({"token_id": id}));
    std::fs::write(&go, "").unwrap();
    let delivery = |t: &Value| ok(&rt, "agent.handovers", json!({"task": t}))["delivery"].clone();
    let end = Instant::now() + Duration::from_secs(30);
    while delivery(&refused) != "refused" || delivery(&delivered) != "delivered" {
        let lost = ok(&rt, "agent.handovers", json!({"task": refused}));
        let kept = ok(&rt, "agent.handovers", json!({"task": delivered}));
        assert!(
            Instant::now() < end
                && kept["status"] != "undelivered"
                && lost["delivery"] != "delivered",
            "revoked handover {lost}, current handover {kept}"
        );
        thread::sleep(Duration::from_millis(25));
    }
    assert_eq!(delivery(&refused), "refused");
    assert_eq!(delivery(&delivered), "delivered");
    let text = agent_text(&rt, "to");
    assert!(!text.contains("revoked-task"), "{text}");
}

/// Replies dropped with their grant are history, and history makes room before anything waiting.
#[test]
fn a_waiting_reply_is_never_discarded_to_make_room_for_later_ones() {
    let rt = Runtime::new();
    let go = common::unique_dir("evict").join("go");
    busy_until(&rt, "q", &go);
    let rows = || {
        ok(&rt, "agent.queue_list", json!({"agent": "q"}))["items"]
            .as_array()
            .unwrap()
            .clone()
    };
    let first = ok(
        &rt,
        "agent.queue_reply",
        json!({"agent": "q", "text": "from-person"}),
    )["id"]
        .clone();
    // Three rounds of twelve are more than the list holds, with few waiting at any time.
    for _ in 0..3 {
        let (c, id) = granted(&rt);
        for _ in 0..12 {
            let p = json!({"agent": "q", "text": "from-revoked"});
            as_caller(&rt, &c, "agent.queue_reply", p).unwrap();
        }
        ok(&rt, "token.revoke", json!({"token_id": id}));
        until("the sweep", || {
            rows().iter().filter(|r| r["status"] == "queued").count() <= 1
        });
    }
    let kept = rows();
    assert!(kept.len() < 37, "nothing was evicted: {}", kept.len());
    assert!(
        kept.iter()
            .any(|r| r["id"] == first && r["status"] == "queued"),
        "{kept:?}"
    );
    std::fs::write(&go, "").unwrap();
    until("the first reply", || {
        agent_text(&rt, "q").contains("GOT:from-person")
    });
}

/// A grant of `read`, `input`, `task` and `control` that expires after `secs`.
/// How long a grant that is to expire by itself lasts: enough for a busy machine to start what it
/// asks for, which is refused once it has expired.
const SHORT_SECS: u64 = 8;

fn short_lived(rt: &Arc<Runtime>, secs: u64) -> (Caller, String) {
    let t = ok(
        rt,
        "token.issue",
        json!({"label": "s", "kind": "agent", "subject": "s", "scopes": ["read", "input", "task", "control"], "ttl_secs": secs}),
    );
    let id = t["token_id"].as_str().unwrap().to_string();
    let mut c = low();
    c.token = Some(id.clone());
    (c, id)
}

/// Nobody revokes anything here: time alone ends the grant, and the work that waited under it.
#[test]
fn a_queued_reply_and_a_handover_are_dropped_when_their_grant_expires() {
    let rt = Runtime::new();
    let dir = common::unique_dir("expiry");
    let (go_q, go_to) = (dir.join("go-q"), dir.join("go-to"));
    busy_until(&rt, "q", &go_q);
    busy_until(&rt, "to", &go_to);
    let (c, id) = short_lived(&rt, SHORT_SECS);
    let issued = Instant::now();
    // A handover is sent as the caller's own agent (HNB-11): the grant starts its sender.
    let start = json!({"name": "from", "kind": "fake", "argv": ["sleep", "60"]});
    as_caller(&rt, &c, "agent.start", start).unwrap();
    let reply = json!({"agent": "q", "text": "from-expired"});
    as_caller(&rt, &c, "agent.queue_reply", reply).unwrap();
    let task = json!({"from": "from", "to": "to", "task": "expired-task", "access": "read"});
    let task = as_caller(&rt, &c, "agent.handover", task).unwrap()["task"].clone();
    let last = json!({"agent": "q", "text": "from-person"});
    ok(&rt, "agent.queue_reply", last);
    let delivery = || ok(&rt, "agent.handovers", json!({"task": task}))["delivery"].clone();
    assert_eq!(delivery(), "queued", "the grant still stood");
    // Past the second it expires in, with both agents still at work.
    thread::sleep(Duration::from_millis(SHORT_SECS * 1000 + 1500).saturating_sub(issued.elapsed()));
    let row = ok(&rt, "token.list", json!({}));
    let row = row
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["token_id"] == id.as_str())
        .cloned();
    assert!(
        row.as_ref().is_none_or(|t| t["revoked"] != true),
        "nothing revoked it: {row:?}"
    );
    std::fs::write(&go_q, "").unwrap();
    std::fs::write(&go_to, "").unwrap();
    let text = |a: &str| agent_text(&rt, a);
    until("the person's reply", || {
        text("q").contains("GOT:from-person")
    });
    until("the handover to settle", || delivery() == "refused");
    assert!(!text("q").contains("from-expired"), "{}", text("q"));
    assert_eq!(delivery(), "refused");
    assert!(!text("to").contains("expired-task"), "{}", text("to"));
}

/// `agent.start {prompt}` types the prompt once the agent is idle, which may be long after the call.
#[test]
fn a_first_prompt_is_typed_only_while_the_grant_that_started_the_agent_stands() {
    let rt = Runtime::new();
    let dir = common::unique_dir("first-prompt");
    let go = dir.join("go");
    // Logs what is typed, so an agent that is stopped with its grant can still be checked.
    let start = |c: Option<&Caller>, name: &str| {
        let log = dir.join(name);
        std::fs::write(&log, "").unwrap();
        let script = format!(
            r#"trap '' HUP; printf 'thinking (esc to interrupt)\n'; while [ ! -e '{}' ]; do sleep 0.05; done; printf '\033[2J%s' "$1"; while read l; do echo "GOT:$l" >> '{}'; done"#,
            go.display(),
            log.display()
        );
        let p = json!({"name": name, "kind": "claude", "argv": ["sh", "-c", script, "fixture", common::claude_composer()], "prompt": format!("first-{name}")});
        let r = match c {
            Some(c) => as_caller(&rt, c, "agent.start", p).unwrap(),
            None => ok(&rt, "agent.start", p),
        };
        assert_eq!(r["prompt"], "queued", "{r}");
    };
    let (revoked, id) = granted(&rt);
    let (live, _) = granted(&rt);
    start(Some(&revoked), "revoked");
    start(Some(&live), "live");
    // Issued last, just before its one start: the others can take long on a busy machine.
    let (expired, _) = short_lived(&rt, SHORT_SECS);
    let issued = Instant::now();
    start(Some(&expired), "expired");
    start(None, "person");
    ok(&rt, "token.revoke", json!({"token_id": id}));
    thread::sleep(Duration::from_millis(SHORT_SECS * 1000 + 1500).saturating_sub(issued.elapsed()));
    std::fs::write(&go, "").unwrap();
    let typed = |name: &str| std::fs::read_to_string(dir.join(name)).unwrap();
    until("the prompts whose callers may still act", || {
        typed("live").contains("GOT:first-live") && typed("person").contains("GOT:first-person")
    });
    // A delivery looks every quarter second, so these have been decided by now.
    thread::sleep(Duration::from_millis(1000));
    assert_eq!(typed("revoked"), "");
    assert_eq!(typed("expired"), "");
}

/// Asks for `action` as `c`, has a person allow it, and runs it as `c`: the approved call's result.
fn run_approved(rt: &Arc<Runtime>, c: &Caller, action: &str, params: Value) -> Value {
    let ask = json!({"action": action, "params": params});
    let a = as_caller(rt, c, "approval.request", ask).unwrap();
    ok(
        rt,
        "request.answer",
        json!({"id": a["request"], "approve": true}),
    );
    let run =
        json!({"approval": a["approval"], "nonce": a["nonce"], "action": action, "params": params});
    as_caller(rt, c, "approval.run", run).unwrap()["result"].clone()
}

/// A person's yes lets a grant make one call; it does not let what that call leaves waiting or
/// running outlive the grant.
#[test]
fn work_begun_through_an_approval_ends_with_the_grant_that_asked() {
    let rt = Runtime::new();
    let dir = common::unique_dir("approved");
    let go = dir.join("go");
    let (gone, id) = granted(&rt);
    let (live, _) = granted(&rt);
    // Logs what is typed and ignores the hangup, so a stopped agent can still be checked.
    for (c, name) in [(&gone, "revoked"), (&live, "live")] {
        let log = dir.join(name);
        std::fs::write(&log, "").unwrap();
        let script = format!(
            r#"trap '' HUP; printf 'thinking (esc to interrupt)\n'; while [ ! -e '{}' ]; do sleep 0.05; done; printf '\033[2J%s' "$1"; while read l; do echo "GOT:$l" >> '{}'; done"#,
            go.display(),
            log.display()
        );
        let p = json!({"name": name, "kind": "claude", "argv": ["sh", "-c", script, "fixture", common::claude_composer()], "prompt": format!("first-{name}")});
        assert_eq!(run_approved(&rt, c, "agent.start", p)["prompt"], "queued");
    }
    // A message to somebody else's agent stays queued there after the asker's own work is stopped.
    let go_q = dir.join("go-q");
    busy_until(&rt, "q", &go_q);
    let reply = |t: &str| json!({"agent": "q", "text": t});
    run_approved(&rt, &gone, "agent.queue_reply", reply("from-revoked"));
    run_approved(&rt, &live, "agent.queue_reply", reply("from-live"));
    let job = json!({"argv": ["/bin/sleep", "120"]});
    let job = run_approved(&rt, &gone, "job.start", job)["job"].clone();

    let out = ok(&rt, "token.revoke", json!({"token_id": id}));
    assert_eq!(out["stopped"]["jobs_cancelled"], json!([job]), "{out}");
    assert_eq!(out["stopped"]["agents_closed"], json!(["revoked"]), "{out}");
    std::fs::write(&go, "").unwrap();
    std::fs::write(&go_q, "").unwrap();
    let typed = |name: &str| std::fs::read_to_string(dir.join(name)).unwrap();
    let text = || agent_text(&rt, "q");
    until("the live grant's messages", || {
        typed("live").contains("GOT:first-live") && text().contains("GOT:from-live")
    });
    // A delivery looks every quarter second, so the other prompt has been decided by now.
    thread::sleep(Duration::from_millis(1000));
    assert_eq!(typed("revoked"), "");
    assert!(!text().contains("from-revoked"), "{}", text());
}

/// A person's approval still carries what a token may not do alone: the call is the person's
/// decision, and only its lifetime is the grant's.
#[test]
fn an_approved_call_is_held_to_the_grants_life_and_not_to_its_limits() {
    let rt = Runtime::new();
    let (c, _) = granted(&rt);
    let bind = json!({"chord": "ctrl+alt+shift+f9", "action": "pane.zoom"});
    assert_eq!(
        as_caller(&rt, &c, "keys.bind", bind.clone())
            .unwrap_err()
            .code,
        "denied"
    );
    run_approved(&rt, &c, "keys.bind", bind);
    let text = json!({"text": "approved"});
    assert_eq!(
        as_caller(&rt, &c, "clipboard.write", text)
            .unwrap_err()
            .code,
        "denied"
    );
}

/// The steps of a flow are calls of their own: one that comes up after the grant ended does not run.
#[test]
fn a_flow_runs_no_further_step_once_its_grant_ends() {
    let rt = Runtime::new();
    let dir = common::unique_dir("flow-revoke");
    let run = |c: &Caller, name: &str, revoke: Option<&str>| {
        let (go, shown) = (dir.join(name), echo(&rt));
        let wait = format!("while [ ! -e '{}' ]; do sleep 0.05; done", go.display());
        let job = ok(&rt, "job.start", json!({"argv": ["sh", "-c", wait]}))["job"].clone();
        let steps = json!({"steps": [
            {"id": "first", "action": "session.send_text", "params": {"session": shown, "text": "first.\n"}},
            {"id": "hold", "action": "job.wait", "params": {"job": job, "timeout_ms": 20_000}, "needs": ["first"]},
            {"id": "last", "action": "session.send_text", "params": {"session": shown, "text": "last.\n"}, "needs": ["hold"]},
        ]});
        let (rt2, c) = (rt.clone(), c.clone());
        let flow = thread::spawn(move || as_caller(&rt2, &c, "flow.run", steps).unwrap());
        until("the first step", || screen(&rt, &shown).contains("first."));
        if let Some(id) = revoke {
            ok(&rt, "token.revoke", json!({"token_id": id}));
        }
        std::fs::write(&go, "").unwrap();
        let out = common::join_within(flow, Duration::from_secs(30));
        (out, shown)
    };
    let (live, _) = granted(&rt);
    let (out, shown) = run(&live, "live", None);
    assert_eq!(out["ok"], true, "{out}");
    until("the last step", || screen(&rt, &shown).contains("last."));
    let (gone, id) = granted(&rt);
    let (out, shown) = run(&gone, "gone", Some(&id));
    assert_eq!(out["steps"][0]["status"], "ok", "{out}");
    assert_ne!(out["steps"][2]["status"], "ok", "{out}");
    assert!(!screen(&rt, &shown).contains("last."));
}
