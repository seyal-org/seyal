//! What the registry says about repeating and stopping an action is what the action does (F08,
//! #27). `repeatable` is an instruction to clients: after a lost reply, send it again
//! (`seyal-client`, `OutcomeUnknown`). So each case here runs twice against a live runtime, and the
//! declared class must match whether the second call changed or announced anything more.
mod common;

use std::{sync::Arc, time::Duration};

use serde_json::{Value, json};
use seyal_core::{
    policy::{self, Idempotency},
    runtime::{ACTIONS, ActionSpec, Runtime},
};

fn ok(rt: &Arc<Runtime>, m: &str, p: Value) -> Value {
    rt.call(m, p)
        .unwrap_or_else(|e| panic!("{m}: {} {}", e.code, e.message))
}

/// A workspace with three tabs; the first is split into three panes `a`, `b`, `c`.
struct Bench {
    rt: Arc<Runtime>,
    ws: String,
    ws2: String,
    tabs: Vec<String>,
    panes: Vec<String>,
    session: String,
}

fn bench() -> Bench {
    let rt = Runtime::new();
    let s = |v: &Value| v.as_str().unwrap_or_else(|| panic!("{v}")).to_string();
    let argv = json!(["/bin/sh", "-c", "printf 'one\ntwo\nthree\n'; exec sleep 60"]);
    let make = |name: &str| s(&ok(&rt, "workspace.create", json!({"name": name}))["workspace"]);
    let (ws2, ws) = (make("other"), make("bench"));
    let mut tabs = vec![];
    let mut first = Value::Null;
    for _ in 0..3 {
        let t = ok(&rt, "tab.create", json!({"workspace": ws, "argv": argv}));
        tabs.push(s(&t["tab"]));
        if first.is_null() {
            first = t;
        }
    }
    let mut panes = vec![s(&first["pane"])];
    for dir in ["right", "down"] {
        let p = ok(
            &rt,
            "pane.split",
            json!({"pane": panes[0], "dir": dir, "argv": argv}),
        );
        panes.push(s(&p["pane"]));
    }
    ok(&rt, "workspace.activate", json!({"workspace": ws}));
    ok(&rt, "tab.activate", json!({"tab": tabs[0]}));
    for p in [&panes[1], &panes[2], &panes[0]] {
        ok(&rt, "pane.focus", json!({"pane": p}));
    }
    for (name, ratio) in [("t1", 0.3), ("t2", 0.4), ("t3", 0.6)] {
        ok(
            &rt,
            "pane.resize",
            json!({"pane": panes[0], "ratio": ratio}),
        );
        ok(
            &rt,
            "layout.template.save",
            json!({"tab": tabs[0], "name": name}),
        );
    }
    let session = s(&first["session"]);
    let end = std::time::Instant::now() + Duration::from_secs(20);
    while !ok(&rt, "session.read", json!({"session": session}))
        .to_string()
        .contains("three")
    {
        assert!(std::time::Instant::now() < end, "the program never printed");
        std::thread::sleep(Duration::from_millis(20));
    }
    ok(&rt, "copymode.enter", json!({"session": session}));
    Bench {
        rt,
        ws,
        ws2,
        tabs,
        panes,
        session,
    }
}

impl Bench {
    /// Everything a case can change, as one comparable text.
    fn state(&self) -> String {
        // The layout with its revision: a repeat that changes nothing is not counted as an edit.
        [
            ok(&self.rt, "layout.get", json!({})),
            ok(&self.rt, "buffer.list", json!({})),
            ok(&self.rt, "keys.list", json!({})),
            self.rt
                .call("copymode.state", json!({"session": self.session}))
                .unwrap_or(Value::Null),
        ]
        .map(|v| v.to_string())
        .join("\n")
    }
}

#[test]
fn a_second_identical_call_does_what_the_registry_says() {
    type Params = fn(&Bench) -> Value;
    let cases: &[(&str, Params)] = &[
        ("buffer.set", |_| json!({"text": "x"})),
        ("copymode.cancel", |b| json!({"session": b.session})),
        (
            "copymode.move",
            |b| json!({"session": b.session, "motion": "up"}),
        ),
        (
            "copymode.select",
            |b| json!({"session": b.session, "mode": "line"}),
        ),
        (
            "keys.bind",
            |_| json!({"chord": "ctrl+alt+9", "action": "session.list", "replace": true}),
        ),
        ("layout.columns.cycle", |b| json!({"tab": b.tabs[0]})),
        (
            "layout.template.cycle",
            |b| json!({"tab": b.tabs[0], "direction": "next"}),
        ),
        ("pane.balance", |b| json!({"tab": b.tabs[0]})),
        (
            "pane.cycle",
            |b| json!({"pane": b.panes[0], "direction": "next"}),
        ),
        ("pane.focus", |b| json!({"pane": b.panes[1]})),
        (
            "pane.focus_directional",
            |b| json!({"pane": b.panes[0], "direction": "right"}),
        ),
        ("pane.focus_previous", |b| json!({"tab": b.tabs[0]})),
        (
            "pane.move",
            |b| json!({"pane": b.panes[2], "tab": b.tabs[1]}),
        ),
        (
            "pane.multifocus",
            |b| json!({"pane": b.panes[1], "selected": true}),
        ),
        ("pane.reorder", |b| json!({"pane": b.panes[0], "index": 2})),
        ("pane.resize", |b| json!({"pane": b.panes[0], "ratio": 0.3})),
        (
            "pane.resize_edge",
            |b| json!({"pane": b.panes[0], "edge": "right", "delta_cells": 4, "cols": 200, "rows": 60}),
        ),
        (
            "pane.restore",
            |b| json!({"pane": b.panes[1], "argv": ["/bin/sleep", "60"]}),
        ),
        (
            "pane.retile",
            |b| json!({"pane": b.panes[2], "target": b.panes[1], "edge": "left"}),
        ),
        ("pane.swap", |b| json!({"a": b.panes[0], "b": b.panes[1]})),
        ("pane.title", |b| json!({"pane": b.panes[0], "title": "T"})),
        ("tab.activate", |b| json!({"tab": b.tabs[2]})),
        (
            "tab.move",
            |b| json!({"tab": b.tabs[1], "workspace": b.ws2}),
        ),
        ("tab.navigate", |_| json!({"direction": "next"})),
        ("tab.rename", |b| json!({"tab": b.tabs[0], "name": "n"})),
        ("tab.reorder", |b| json!({"tab": b.tabs[0], "index": 2})),
        ("tab.select", |_| json!({"last": true})),
        ("workspace.activate", |b| json!({"workspace": b.ws2})),
        (
            "workspace.collapse",
            |b| json!({"workspace": b.ws, "collapsed": true}),
        ),
        (
            "workspace.rename",
            |b| json!({"workspace": b.ws, "name": "n"}),
        ),
        ("workspace.slot", |b| json!({"workspace": b.ws, "slot": 5})),
    ];
    let mut wrong = vec![];
    for (action, params) in cases {
        let b = bench();
        let (p, before) = (params(&b), b.state());
        ok(&b.rt, action, p.clone());
        let (once, heard) = (b.state(), announced(&b.rt));
        if before == once {
            wrong.push(format!("{action}: the case changes nothing"));
        }
        // A refusal (already gone) is a fine answer to a retry; a further change is not.
        let _ = b.rt.call(action, p);
        let repeats = b.state() != once || announced(&b.rt) != heard;
        let declared = policy::of_name(action).unwrap().idempotency;
        if repeats != (declared == Idempotency::Once) {
            wrong.push(format!(
                "{action}: declared {}, but a second call {}",
                declared.name(),
                if repeats {
                    "changes more"
                } else {
                    "changes nothing"
                }
            ));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// The events so far, but for what programs and detection report in their own time.
fn announced(rt: &Arc<Runtime>) -> Vec<(String, Value)> {
    const ON_THEIR_OWN: &[&str] = &["session.", "agent.state", "agent.detected", "job."];
    rt.events_after(0, Duration::ZERO)
        .into_iter()
        .filter(|e| {
            e.kind == "session.renamed" || !ON_THEIR_OWN.iter().any(|k| e.kind.starts_with(k))
        })
        .map(|e| (e.kind, e.data))
        .collect()
}

/// Every file below `dir` and what it holds.
fn files(dir: &std::path::Path) -> std::collections::BTreeMap<std::path::PathBuf, Vec<u8>> {
    let mut out = std::collections::BTreeMap::new();
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let p = e.path();
        if p.is_dir() {
            out.extend(files(&p));
        } else if let Ok(b) = std::fs::read(&p) {
            out.insert(p, b);
        }
    }
    out
}

/// The actions outside the layout: the first call announces what it did, and the same call again
/// announces nothing, writes nothing new and answers the same or says it is gone.
#[test]
fn a_repeatable_action_announces_and_records_itself_once() {
    let dir = common::unique_dir("retry-once");
    let rt = Runtime::with_state(Some(dir.join("state").join("layout.json")));
    let text = |v: &Value| v.as_str().unwrap_or_else(|| panic!("{v}")).to_string();
    let sleep = json!(["/bin/sleep", "60"]);
    // What the cases act on.
    let ws = ok(&rt, "workspace.create", json!({"name": "w"}))["workspace"].clone();
    let tab = ok(&rt, "tab.create", json!({"workspace": ws, "argv": sleep}));
    ok(
        &rt,
        "agent.start",
        json!({"name": "a", "kind": "fake", "argv": sleep, "placement": "tab"}),
    );
    ok(&rt, "pane.focus", json!({"pane": tab["pane"]}));
    ok(&rt, "agent.mark_unread", json!({"agent": "a", "by": "me"}));
    ok(&rt, "agent.attach", json!({"agent": "a", "holder": "me"}));
    let task = text(&ok(&rt, "task.create", json!({"title": "t"}))["id"]);
    let work = text(&ok(&rt, "work.create", json!({"objective": "w", "owner": "me"}))["id"]);
    let job = ok(&rt, "job.start", json!({"argv": sleep}))["job"].clone();
    let put = json!({"name": "x", "media_type": "text/plain", "data": "YWJj"});
    let sha = ok(&rt, "attachment.put", put)["sha256"].clone();
    let token =
        json!({"label": "t", "kind": "agent", "subject": "s", "scopes": ["read"], "ttl_secs": 600});
    let token = ok(&rt, "token.issue", token)["token_id"].clone();
    let src = dir.join("plugin");
    std::fs::create_dir_all(&src).unwrap();
    let action = json!({"name": "go", "description": "d", "argv": ["/bin/cat"], "scope": "read"});
    std::fs::write(
        src.join("plugin.json"),
        json!({"name": "pl", "version": "1", "actions": [action]}).to_string(),
    )
    .unwrap();
    let linked = ok(&rt, "plugin.link", json!({"dir": src}));
    let yes = json!({"id": linked["request"], "approve": true});
    ok(&rt, "request.answer", yes);
    let repo = dir.join("repo");
    std::fs::create_dir_all(&repo).unwrap();
    let git = std::process::Command::new("git")
        .args(["init", "-q"])
        .current_dir(&repo)
        .status();
    assert!(git.unwrap().success());

    // `plugin.disable` only announces a plugin that is on.
    ok(&rt, "plugin.activate", json!({"name": "pl"}));
    let cases = [
        ("agent.focus", json!({"agent": "a"}), "agent.seen"),
        (
            "attachment.link",
            json!({"task": task, "sha256": sha}),
            "task.attachment",
        ),
        (
            "keys.bind",
            json!({"chord": "ctrl+alt+9", "action": "session.list"}),
            "keys.changed",
        ),
        ("keys.preset", json!({"name": "prefix"}), "keys.changed"),
        ("plugin.disable", json!({"name": "pl"}), "plugin.disabled"),
        (
            "review.link",
            json!({"task": task, "kind": "test", "ref": job}),
            "task.review_link",
        ),
        (
            "session.rename",
            json!({"session": tab["session"], "name": "n"}),
            "session.renamed",
        ),
        (
            "settings.set",
            json!({"key": "term.font_size", "value": 17}),
            "settings.changed",
        ),
        (
            "settings.set",
            json!({"key": "term.font_size", "value": 18, "client": "c"}),
            "settings.changed",
        ),
        (
            "task.policy",
            json!({"require_review": true}),
            "task.policy",
        ),
        ("theme.apply", json!({"name": "sand"}), "settings.changed"),
        ("token.revoke", json!({"token_id": token}), "token.revoked"),
        (
            "verify.configure",
            json!({"argv": ["/usr/bin/true"]}),
            "verify.configured",
        ),
        (
            "work.close",
            json!({"id": work, "outcome": "done"}),
            "work.closed",
        ),
        (
            "work.link",
            json!({"id": work, "kind": "session", "ref": "s1"}),
            "work.linked",
        ),
    ];
    // Linking a closed record works, so the order above (by name) is as good as any.
    let mut wrong = vec![];
    for (action, p, event) in cases {
        let what = format!("{action} {p}");
        let before = announced(&rt).len();
        ok(&rt, action, p.clone());
        let heard = announced(&rt);
        if !heard[before..].iter().any(|(k, _)| k == event) {
            wrong.push(format!("{what}: the first call did not announce {event}"));
        }
        let kept = (
            files(&dir.join("state")),
            ok(&rt, "plugin.info", json!({"name": "pl"}))["history"].clone(),
        );
        let _ = rt.call(action, p);
        let again = announced(&rt);
        if again != heard {
            wrong.push(format!(
                "{what}: announced again: {:?}",
                &again[heard.len()..]
            ));
        }
        let now = (
            files(&dir.join("state")),
            ok(&rt, "plugin.info", json!({"name": "pl"}))["history"].clone(),
        );
        if now != kept {
            let changed: Vec<_> = now
                .0
                .iter()
                .filter(|(f, b)| kept.0.get(*f) != Some(*b))
                .map(|(f, _)| f)
                .collect();
            wrong.push(format!("{what}: recorded again: {changed:?}"));
        }
        let declared = policy::of_name(action).unwrap().idempotency;
        if declared != Idempotency::Repeatable {
            wrong.push(format!("{action}: declared {}", declared.name()));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// A preview hides the stored colours; applying the theme that is stored already must bring them
/// back on every client although no setting changed.
#[test]
fn applying_the_stored_theme_ends_a_preview() {
    let rt = Runtime::new();
    let name = json!({"name": "sand"});
    ok(&rt, "theme.apply", name.clone());
    ok(&rt, "theme.preview", json!({"name": "graphite"}));
    let n = announced(&rt).len();
    ok(&rt, "theme.apply", name);
    let kinds: Vec<_> = announced(&rt).drain(n..).map(|e| e.0).collect();
    assert_eq!(kinds, ["theme.reverted"]);
}

/// Closing the last tab under `keep_empty` keeps the tab and its id, so a late retry of the same
/// close still reaches it. Something moved into the kept tab after the first call (`pane.move`
/// from another workspace, so no new tab is created) is destroyed by the retry: that is why the
/// class is `once`.
#[test]
fn a_retry_of_the_last_tab_close_destroys_what_was_put_in_the_kept_tab() {
    let rt = Runtime::new();
    let argv = json!(["/bin/sleep", "60"]);
    let s = |v: &Value| v.as_str().unwrap().to_string();
    let ws = s(&ok(&rt, "workspace.create", json!({"name": "solo"}))["workspace"]);
    let other = s(&ok(&rt, "workspace.create", json!({"name": "elsewhere"}))["workspace"]);
    let tab = s(&ok(&rt, "tab.create", json!({"workspace": ws, "argv": argv}))["tab"]);
    let newer = s(&ok(&rt, "tab.create", json!({"workspace": other, "argv": argv}))["pane"]);
    let closed = ok(&rt, "tab.close", json!({"tab": tab, "confirm": true}));
    assert_eq!(closed["kept_empty_tab"], true, "{closed}");
    // Between the call and its retry, a newer pane lands in the kept tab.
    ok(&rt, "pane.move", json!({"pane": newer, "tab": tab}));
    let again = ok(&rt, "tab.close", json!({"tab": tab, "confirm": true}));
    assert_eq!(again["closed_panes"], json!([newer]), "{again}");
    assert_eq!(
        policy::of_name("tab.close").unwrap().idempotency,
        Idempotency::Once
    );
}

/// What erases, asks a person, writes a file or can resolve to newer state on retry is not for a
/// client to resend blindly.
#[test]
fn actions_that_are_unsafe_to_retry_are_once() {
    for a in [
        "agent.close",
        "agent.release",
        "artifact.remove",
        "buffer.delete",
        "capture.prune",
        "capture.stop",
        "git.trust",
        "history.clear",
        "host.remove",
        "keys.reset",
        "layout.template.delete",
        "pane.close",
        "pane.terminate",
        "pane.timeline_clear",
        "plugin.activate",
        "plugin.remove",
        "plugin.unlink",
        "session.close",
        "settings.reset",
        "tab.close",
        "secret.remove",
        "tool.remove",
        "artifact.prune",
        "workspace.close",
        "worktree.remove",
        "attachment.gc",
        "browser.pick",
        "browser.screenshot",
        "config.reload",
        "privacy.delete",
        "session.clear",
        "session.reset",
    ] {
        let p = policy::of_name(a).unwrap();
        assert_eq!(p.idempotency, Idempotency::Once, "{a}");
    }
    let dir = common::unique_dir("reload");
    let rt = Runtime::with_state(Some(dir.join("layout.json")));
    let file = dir.join("config.toml");
    std::fs::write(&file, "version = 1\n").unwrap();
    for n in 1..3 {
        ok(&rt, "config.reload", json!({"path": file}));
        let reloads = announced(&rt)
            .iter()
            .filter(|e| e.0 == "config.reloaded")
            .count();
        assert_eq!(reloads, n);
    }
    // An observation that is not `safe` says why.
    let mut specs: Vec<ActionSpec> = ACTIONS.to_vec();
    specs.retain(|s| s.name != "browser.pick");
    assert!(
        policy::problems(&specs)
            .iter()
            .any(|p| p.contains("browser.pick: once observation row")),
    );
}

#[test]
fn an_action_with_no_declared_retry_or_stop_behaviour_fails_validation() {
    let with = |name: &'static str, params: &'static str| {
        let mut specs: Vec<ActionSpec> = ACTIONS.to_vec();
        specs.retain(|s| s.name != name);
        specs.push(ActionSpec {
            name,
            description: "test action",
            scope: "control",
            params,
        });
        policy::problems(&specs)
    };
    let has = |p: &[String], why: &str| assert!(p.iter().any(|m| m.contains(why)), "{why}: {p:?}");
    has(
        &with("task.create", "{title, timeout_ms?}"),
        "task.create: takes a time limit but declares no deadline or stop action",
    );
    has(
        &with("job.wait", "{job}"),
        "job.wait: declares a deadline but takes no time limit",
    );
    has(
        &with("brand.new_action", "{}"),
        "brand.new_action: no idempotency declared",
    );
    // A stop action that goes away leaves what it stopped claiming something untrue.
    let mut specs: Vec<ActionSpec> = ACTIONS.to_vec();
    specs.retain(|s| s.name != "capture.stop");
    has(
        &policy::problems(&specs),
        "capture.stop: stop action row for an action that is not registered",
    );
}

/// An action whose description says it steps or toggles is relative to where things are, unless it
/// names its starting point.
#[test]
fn a_relative_action_is_never_repeatable() {
    /// Steps from the pane named in the call, so the same call lands on the same pane.
    const ANCHORED: &[&str] = &["pane.cycle"];
    let bad: Vec<&str> = ACTIONS
        .iter()
        .filter(|a| policy::of(a).unwrap().idempotency == Idempotency::Repeatable)
        .filter(|a| a.params.contains("next|previous") || a.params.contains("delta"))
        .map(|a| a.name)
        .filter(|n| !ANCHORED.contains(n))
        .collect();
    assert!(bad.is_empty(), "{bad:?}");
}

/// A lifetime counted from now starts again on a retry, so the second call moves the deadline.
#[test]
fn an_action_that_sets_a_relative_deadline_is_never_repeatable() {
    /// Takes the field for the family's shared shape and ignores it: a dismissal has no end.
    const IGNORES_IT: &[&str] = &["inbox.dismiss"];
    let bad: Vec<&str> = ACTIONS
        .iter()
        .filter(|a| policy::of(a).unwrap().effect != policy::Effect::Observe)
        .filter(|a| policy::of(a).unwrap().idempotency == Idempotency::Repeatable)
        .filter(|a| {
            [
                "ttl_ms",
                "ttl_secs",
                "for_ms",
                "for_secs",
                "snooze_ms",
                "expires_in",
            ]
            .iter()
            .any(|p| a.params.contains(p))
        })
        .map(|a| a.name)
        .filter(|n| !IGNORES_IT.contains(n))
        .collect();
    assert!(bad.is_empty(), "{bad:?}");
}

#[test]
fn a_repeated_snooze_moves_its_deadline() {
    let rt = Runtime::new();
    ok(
        &rt,
        "agent.start",
        json!({"name": "z", "kind": "fake", "argv": ["sleep", "60"]}),
    );
    let snooze = || {
        ok(&rt, "agent.snooze", json!({"agent": "z", "for_ms": 60_000}))["snoozed_until_ms"]
            .as_u64()
            .unwrap()
    };
    let first = snooze();
    std::thread::sleep(Duration::from_millis(20));
    assert!(snooze() > first);
    for a in [
        "agent.snooze",
        "inbox.snooze",
        "agent.meta",
        "request.responder",
    ] {
        assert_eq!(
            policy::of_name(a).unwrap().idempotency,
            Idempotency::Once,
            "{a}"
        );
    }
}

/// The fingerprint binds an answer to a prompt, not to one use: a program slow to redraw still
/// shows the same prompt, and a resent answer is typed into it again.
#[test]
fn a_resent_answer_types_again_while_the_prompt_is_still_showing() {
    let rt = Runtime::new();
    let script = r#"printf 'Do you want to proceed? (y/n) '; stty -icanon -echo; n=0; while k=$(dd bs=1 count=1 2>/dev/null); do n=$((n+1)); printf '%s' "$n" > "$KEYS"; done"#;
    let keys = common::unique_dir("answer").join("keys");
    let script = script.replace("$KEYS", keys.to_str().unwrap());
    ok(
        &rt,
        "agent.start",
        json!({"name": "b", "kind": "fake", "argv": ["sh", "-c", script]}),
    );
    let until = |what: &str, f: &dyn Fn() -> bool| {
        let end = std::time::Instant::now() + Duration::from_secs(20);
        while !f() {
            assert!(
                std::time::Instant::now() < end,
                "timed out waiting for {what}"
            );
            std::thread::sleep(Duration::from_millis(20));
        }
    };
    let blocked = || ok(&rt, "agent.blocked", json!({"agent": "b"}));
    until("the prompt", &|| blocked()["blocked"] == true);
    let fp = blocked()["fingerprint"].clone();
    let answer = json!({"agent": "b", "fingerprint": fp, "choice": "approve"});
    let typed = || {
        std::fs::read_to_string(&keys)
            .ok()
            .and_then(|t| t.parse::<u32>().ok())
            .unwrap_or(0)
    };
    ok(&rt, "agent.answer", answer.clone());
    until("the first answer", &|| typed() > 0);
    std::thread::sleep(Duration::from_millis(200));
    let once = typed();
    ok(&rt, "agent.answer", answer);
    until("the resent answer", &|| typed() > once);
    assert_eq!(
        policy::of_name("agent.answer").unwrap().idempotency,
        Idempotency::Once
    );
}

/// A client that never got the reply asks again, so reading must not move past what it lost.
#[test]
fn mail_whose_reply_was_lost_is_read_again_until_its_ids_are_acknowledged() {
    let rt = Runtime::new();
    ok(
        &rt,
        "agent.start",
        json!({"name": "m", "kind": "fake", "argv": ["sleep", "60"]}),
    );
    for body in ["one", "two", "three"] {
        ok(&rt, "agent.mail_send", json!({"to": "m", "body": body}));
    }
    let batch = || {
        let r = ok(
            &rt,
            "agent.mail_read",
            json!({"agent": "m", "unread_only": true, "limit": 2}),
        );
        let list = r["messages"].as_array().unwrap().clone();
        let bodies: Vec<String> = list
            .iter()
            .map(|x| x["body"].as_str().unwrap().into())
            .collect();
        let ids: Vec<Value> = list.iter().map(|x| x["id"].clone()).collect();
        (bodies, ids)
    };
    let (lost, _) = batch();
    assert_eq!(lost, ["one", "two"]);
    let (bodies, ids) = batch();
    assert_eq!(bodies, lost, "the retry skipped what the client never got");
    let ack = || {
        ok(
            &rt,
            "agent.mail_ack",
            json!({"agent": "m", "ids": ids.clone()}),
        )["marked"]
            .clone()
    };
    assert_eq!(ack(), 2);
    // A lost acknowledgement sent again does not reach the next message.
    assert_eq!(ack(), 0);
    assert_eq!(batch().0, ["three"]);
    let e = rt
        .call("agent.mail_read", json!({"agent": "m", "mark_seen": true}))
        .unwrap_err();
    assert!(
        e.code == "invalid_params" && e.message.contains("agent.mail_ack"),
        "{e:?}"
    );
    for ids in [json!([]), json!(["1"]), json!([-1]), Value::Null] {
        let e = rt
            .call("agent.mail_ack", json!({"agent": "m", "ids": ids}))
            .unwrap_err();
        assert_eq!(e.code, "invalid_params");
    }
}

/// A record of who acted and when is written again by a repeat, and announced again.
#[test]
fn marking_unread_twice_records_and_announces_it_twice() {
    let rt = Runtime::new();
    ok(
        &rt,
        "agent.start",
        json!({"name": "u", "kind": "fake", "argv": ["sleep", "60"]}),
    );
    let mark = || {
        ok(&rt, "agent.mark_unread", json!({"agent": "u", "by": "me"}))["at_ms"]
            .as_u64()
            .unwrap()
    };
    let first = mark();
    std::thread::sleep(Duration::from_millis(5));
    assert!(mark() > first);
    let events = ok(&rt, "events.poll", json!({"after": 0})).to_string();
    assert_eq!(events.matches("agent.marked_unread").count(), 2, "{events}");
    for a in ["agent.mark_unread", "agent.settle", "fan.select"] {
        assert_eq!(
            policy::of_name(a).unwrap().idempotency,
            Idempotency::Once,
            "{a}"
        );
    }
}

/// It hands back a job that is still running, so `job.cancel` must be what its entry names.
#[test]
fn a_job_started_with_secrets_is_declared_and_is_stopped_by_job_cancel() {
    use std::os::unix::fs::PermissionsExt;
    let spec = ACTIONS.iter().find(|a| a.name == "secret.job").unwrap();
    assert_eq!(
        policy::of(spec).unwrap().cancellation,
        policy::Cancellation::Cancellable
    );
    let rt = Runtime::new();
    let file = common::unique_dir("secret-job").join("s.txt");
    std::fs::write(&file, "value\n").unwrap();
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o600)).unwrap();
    let sleep = std::fs::canonicalize("/bin/sleep").unwrap();
    ok(
        &rt,
        "secret.set",
        json!({"name": "k", "source": {"kind": "file", "path": file}, "allow": [sleep]}),
    );
    let job = ok(
        &rt,
        "secret.job",
        json!({"argv": [sleep, "60"], "secrets": [{"name": "k", "env": "K_ENV"}]}),
    )["job"]
        .clone();
    let state = || ok(&rt, "job.get", json!({"job": job}))["state"].clone();
    assert_eq!(state(), "running");
    ok(&rt, "job.cancel", json!({"job": job}));
    let end = std::time::Instant::now() + Duration::from_secs(20);
    while state() == "running" {
        assert!(
            std::time::Instant::now() < end,
            "job.cancel did not stop it"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
}
