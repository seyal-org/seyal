//! A person's unsent draft in an agent's input line is never merged with automated text (#374).
//! Stand-ins are shell loops that echo what is typed after a prompt mark; the person is
//! `session.type_text` / `session.send_key`, automation is `agent.prompt`.
mod common;

use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use seyal_core::access::{Caller, with_caller};
use seyal_core::runtime::Runtime;

fn ok(r: &Arc<Runtime>, m: &str, p: Value) -> Value {
    r.call(m, p)
        .unwrap_or_else(|e| panic!("{m}: {} {}", e.code, e.message))
}
fn until<T>(what: &str, mut f: impl FnMut() -> Option<T>) -> T {
    let end = Instant::now() + Duration::from_secs(60);
    loop {
        if let Some(v) = f() {
            return v;
        }
        assert!(Instant::now() < end, "timed out: {what}");
        thread::sleep(Duration::from_millis(40));
    }
}
fn screen(r: &Arc<Runtime>, name: &str) -> String {
    ok(r, "agent.read", json!({"agent": name, "redact": false}))["text"]
        .as_str()
        .unwrap_or_default()
        .to_string()
}
fn session(r: &Arc<Runtime>, name: &str) -> String {
    ok(r, "agent.get", json!({"agent": name}))["session"]
        .as_str()
        .unwrap()
        .to_string()
}
/// A stand-in: `prompt` printed (with optional raw bytes after it), then each line is echoed.
fn start(r: &Arc<Runtime>, name: &str, kind: &str, prompt: &str) {
    let script = format!("{prompt}; while IFS= read -r l; do echo \"got: $l\"; {prompt}; done");
    ok(
        r,
        "agent.start",
        json!({"name": name, "kind": kind, "argv": ["/bin/sh", "-c", script]}),
    );
    until(&format!("{name} prompt"), || {
        screen(r, name)
            .lines()
            .any(|l| {
                l.trim_end().ends_with(['>', '❯', '»', '%'])
                    || l.contains("Open the PR")
                    || l.contains("Try \"how")
                    || l.contains("Try\"how")
            })
            .then_some(())
    });
}
fn person_types(r: &Arc<Runtime>, name: &str, text: &str) {
    let sid = session(r, name);
    ok(
        r,
        "session.type_text",
        json!({"session": sid, "text": text}),
    );
    until("echo", || screen(r, name).contains(text).then_some(()));
}
/// The longest of the grace windows, so only the draft (not a recent keystroke) can refuse.
fn past_grace() {
    thread::sleep(Duration::from_millis(3300));
}
fn prompt(r: &Arc<Runtime>, name: &str, text: &str) -> Result<Value, String> {
    r.call("agent.prompt", json!({"agent": name, "text": text}))
        .map_err(|e| e.code)
}

#[test]
fn a_draft_is_kept_byte_for_byte_and_delivery_waits_until_it_is_sent() {
    let r = Runtime::new();
    // Kinds with no entry of their own and a manifest-only kind with its own mark.
    let kinds = [
        ("one", "claude", "printf '> '"),
        ("two", "codex", "printf '> '"),
        ("three", "gemini", "printf '> '"),
        ("four", "cust", "printf '» '"),
    ];
    ok(
        &r,
        "agent.manifest_load",
        json!({"json": json!({"version": 1, "kinds": {
        "cust": {"process_names": ["cust"], "input": {"marks": ["»"]}}}}).to_string()}),
    );
    for (n, k, p) in kinds {
        start(&r, n, k, p);
    }
    for (n, _, _) in kinds {
        person_types(&r, n, "half-written");
    }
    past_grace();
    for (n, _, _) in kinds {
        assert_eq!(
            prompt(&r, n, "AUTOMATED").unwrap_err(),
            "person_draft",
            "{n}"
        );
        let s = screen(&r, n);
        assert!(
            s.contains("half-written") && !s.contains("AUTOMATED"),
            "{n}: {s}"
        );
        let v = ok(&r, "agent.get", json!({"agent": n}));
        assert_eq!(v["person_draft"], true, "{n}: {v}");
        // Not submitted either: the stand-in would print `got:`.
        assert!(!s.contains("got:"), "{n}: {s}");
    }
    // The person sends it; then delivery goes through.
    for (n, _, _) in kinds {
        let sid = session(&r, n);
        ok(
            &r,
            "session.send_key",
            json!({"session": sid, "key": "Enter"}),
        );
        until("sent", || {
            screen(&r, n).contains("got: half-written").then_some(())
        });
    }
    past_grace();
    for (n, _, _) in kinds {
        prompt(&r, n, "AUTOMATED").unwrap_or_else(|e| panic!("{n}: {e}"));
        until("delivered", || {
            screen(&r, n).contains("got: AUTOMATED").then_some(())
        });
        assert_eq!(
            ok(&r, "agent.get", json!({"agent": n}))["person_draft"],
            false
        );
    }
}

#[test]
fn a_dimmed_placeholder_or_suggestion_in_an_empty_box_is_not_a_draft() {
    let r = Runtime::new();
    // Faint text after the mark, and plain text that matches a configured placeholder.
    start(
        &r,
        "faint",
        "claude",
        "printf '> \\0337\\033[2mOpen the PR for this\\033[0m\\0338'",
    );
    start(
        &r,
        "plain",
        "codex",
        "printf '> \\0337Try \"how do I log\"\\0338'",
    );
    for n in ["faint", "plain"] {
        prompt(&r, n, "AUTOMATED").unwrap_or_else(|e| panic!("{n}: {e}"));
        until("delivered", || {
            screen(&r, n).contains("got: AUTOMATED").then_some(())
        });
    }
}

#[test]
fn a_blank_cell_inside_a_plain_suggestion_is_not_a_draft() {
    let r = Runtime::new();
    // CSI cursor-forward leaves a real blank cell between `Try` and the quote. A plain cursor
    // placement then puts the visible cursor at the start of this suggested text.
    start(
        &r,
        "gap",
        "claude",
        "printf '❯ Try\\033[1C\"how do I log\"\\033[1;1H'",
    );
    assert_eq!(
        ok(&r, "agent.get", json!({"agent": "gap"}))["person_draft"],
        false
    );
    prompt(&r, "gap", "AUTOMATED").expect("a spaced suggestion is a placeholder");
    until("delivered", || {
        screen(&r, "gap").contains("got: AUTOMATED").then_some(())
    });
}

#[test]
fn a_pane_with_no_input_rule_is_judged_conservatively() {
    let r = Runtime::new();
    // No mark this kind (or the shared rules) knows: the screen cannot say, so what the person
    // typed and never sent counts as a draft; a pane nobody typed in takes the text.
    start(&r, "plain-a", "claude", "printf '%% '");
    start(&r, "plain-b", "codex", "printf '%% '");
    prompt(&r, "plain-b", "AUTOMATED").unwrap();
    until("delivered", || {
        screen(&r, "plain-b")
            .contains("got: AUTOMATED")
            .then_some(())
    });
    person_types(&r, "plain-a", "half");
    past_grace();
    assert_eq!(
        prompt(&r, "plain-a", "AUTOMATED").unwrap_err(),
        "person_draft"
    );
    assert!(!screen(&r, "plain-a").contains("AUTOMATED"));
}

#[test]
fn automation_cannot_force_a_merge() {
    let r = Runtime::new();
    start(&r, "x", "claude", "printf '> '");
    person_types(&r, "x", "half");
    past_grace();
    let force = json!({"agent": "x", "text": "AUTOMATED", "force": true});
    let no_approve = {
        let mut c = Caller::full();
        c.scopes.retain(|s| s != "approve" && s != "admin");
        c
    };
    // A token without approve, a full-scope grant and a pane-restricted caller are automation.
    let grant = Caller {
        token: Some("t".into()),
        ..Caller::full()
    };
    let pane = Caller {
        panes: Some(vec!["p1".into()]),
        ..Caller::full()
    };
    for who in [no_approve, grant, pane] {
        let denied = with_caller(Some(who), || r.call("agent.prompt", force.clone())).unwrap_err();
        assert_eq!(denied.code, "denied", "{}", denied.message);
        assert!(!screen(&r, "x").contains("AUTOMATED"));
    }
    // A person accepting the merge may.
    with_caller(Some(Caller::full()), || {
        r.call("agent.prompt", force.clone())
    })
    .unwrap();
    until("merged", || {
        screen(&r, "x").contains("got: halfAUTOMATED").then_some(())
    });
}

#[test]
fn the_screen_decides_where_it_can_read_and_keys_that_do_not_type_change_nothing() {
    let r = Runtime::new();
    // Typed then deleted: the screen reads an empty box while the keys said "typed".
    start(&r, "cleared", "claude", "printf '> '");
    person_types(&r, "cleared", "abc");
    let sid = session(&r, "cleared");
    for _ in 0..3 {
        ok(
            &r,
            "session.send_key",
            json!({"session": sid, "key": "Backspace"}),
        );
    }
    until("erased", || {
        (!screen(&r, "cleared").contains("abc")).then_some(())
    });
    past_grace();
    prompt(&r, "cleared", "AUTOMATED").expect("an emptied box takes text");
    until("delivered", || {
        screen(&r, "cleared")
            .contains("got: AUTOMATED")
            .then_some(())
    });
    // Escape alone is not a draft, on a pane the screen cannot read either.
    start(&r, "esc", "codex", "printf '%% '");
    let sid = session(&r, "esc");
    for key in ["Escape", "Up", "Tab"] {
        ok(&r, "session.send_key", json!({"session": sid, "key": key}));
    }
    past_grace();
    prompt(&r, "esc", "AUTOMATED").expect("keys that type nothing leave no draft");
    // A draft that merely contains the placeholder words is a draft.
    start(&r, "tryq", "claude", "printf '> '");
    person_types(&r, "tryq", "Try \"cargo test -p x\"");
    past_grace();
    assert_eq!(
        ok(&r, "agent.get", json!({"agent": "tryq"}))["person_draft"],
        true
    );
    assert_eq!(prompt(&r, "tryq", "AUTOMATED").unwrap_err(), "person_draft");
    // A hidden cursor: the input line is still read from its text.
    start(&r, "hidden", "gemini", "printf '\\033[?25l> '");
    person_types(&r, "hidden", "half");
    past_grace();
    assert_eq!(
        prompt(&r, "hidden", "AUTOMATED").unwrap_err(),
        "person_draft"
    );
}

#[test]
fn input_sent_by_a_token_or_a_pane_does_not_type_over_a_draft() {
    let r = Runtime::new();
    start(&r, "w", "claude", "printf '> '");
    person_types(&r, "w", "half");
    past_grace();
    let sid = session(&r, "w");
    let pane = Caller {
        panes: Some(vec!["p9".into()]),
        sessions: Some(vec![sid.clone()]),
        ..Caller::full()
    };
    for (m, p) in [
        (
            "session.send_text",
            json!({"session": sid, "text": "AUTOMATED"}),
        ),
        (
            "session.type_text",
            json!({"session": sid, "text": "AUTOMATED"}),
        ),
        ("session.send_key", json!({"session": sid, "key": "Enter"})),
    ] {
        let e = with_caller(Some(pane.clone()), || r.call(m, p)).unwrap_err();
        assert_eq!(e.code, "person_draft", "{m}: {}", e.message);
    }
    let grant = Caller {
        token: Some("t".into()),
        ..Caller::full()
    };
    let e = with_caller(Some(grant), || {
        r.call("agent.keys", json!({"agent": "w", "keys": ["Enter"]}))
    })
    .unwrap_err();
    assert_eq!(e.code, "person_draft", "agent.keys: {}", e.message);
    let s = screen(&r, "w");
    assert!(
        s.contains("half") && !s.contains("AUTOMATED") && !s.contains("got:"),
        "{s}"
    );
}

#[test]
fn bulk_session_input_by_a_token_does_not_type_over_or_submit_a_draft() {
    // The input actions that formerly bypassed the session draft guard (#374): session.paste
    // reached a scripting path that skipped it; insert_path, paste_image, run and broadcast_text
    // never called it. All are now refused for a token when the person has an unsent draft.
    let r = Runtime::new();
    start(&r, "p", "claude", "printf '> '");
    person_types(&r, "p", "half");
    past_grace();
    let sid = session(&r, "p");
    let grant = Caller {
        token: Some("t".into()),
        ..Caller::full()
    };
    for (m, p) in [
        (
            "session.paste",
            json!({"session": &sid, "text": "AUTOMATED\n"}),
        ),
        (
            "session.run",
            json!({"session": &sid, "command": "echo AUTOMATED"}),
        ),
        (
            "session.insert_path",
            json!({"session": &sid, "path": "/tmp/AUTOMATED"}),
        ),
        (
            "session.paste_image",
            json!({"session": &sid, "path": "/tmp/AUTOMATED.png"}),
        ),
    ] {
        let e = with_caller(Some(grant.clone()), || r.call(m, p)).unwrap_err();
        assert_eq!(e.code, "person_draft", "{m}: {}", e.message);
    }
    let s = screen(&r, "p");
    assert!(
        s.contains("half") && !s.contains("AUTOMATED") && !s.contains("got:"),
        "the draft is untouched and nothing was submitted: {s}"
    );
}

#[test]
fn a_task_waits_for_the_person_shows_it_and_then_goes_through_or_says_why_not() {
    let r = Runtime::new();
    start(&r, "boss", "claude", "printf '> '");
    start(&r, "worker", "codex", "printf '> '");
    ok(
        &r,
        "settings.set",
        json!({"key": "agent.draft_wait_secs", "value": 1}),
    );
    person_types(&r, "worker", "half-written");
    past_grace();
    let task = ok(
        &r,
        "agent.task",
        json!({"from": "boss", "to": "worker", "task": "TASKTEXT", "delivery_timeout_secs": 30}),
    )["task"]
        .as_str()
        .unwrap()
        .to_string();
    let view = |r: &Arc<Runtime>| {
        let a = ok(
            r,
            "agent.await",
            json!({"tasks": [task], "timeout_ms": 100}),
        );
        a["pending"][0].clone()
    };
    until("waiting for the person", || {
        (view(&r)["delivery"] == "waiting_for_person").then_some(())
    });
    let v = view(&r);
    assert_ne!(v["status"], "running", "{v}");
    let s = screen(&r, "worker");
    assert!(s.contains("half-written") && !s.contains("TASKTEXT"), "{s}");
    assert_eq!(
        ok(&r, "agent.get", json!({"agent": "worker"}))["person_draft"],
        true
    );
    // The person sends their line; the task is then delivered.
    let sid = session(&r, "worker");
    ok(
        &r,
        "session.send_key",
        json!({"session": sid, "key": "Enter"}),
    );
    until("delivered", || {
        screen(&r, "worker").contains("TASKTEXT").then_some(())
    });
}

#[test]
fn a_draft_that_outlasts_the_delivery_deadline_ends_the_task_with_its_true_reason() {
    let r = Runtime::new();
    start(&r, "boss", "claude", "printf '> '");
    start(&r, "worker", "codex", "printf '> '");
    person_types(&r, "worker", "never sent");
    past_grace();
    let task = ok(
        &r,
        "agent.task",
        json!({"from": "boss", "to": "worker", "task": "TASKTEXT", "delivery_timeout_secs": 2}),
    )["task"]
        .as_str()
        .unwrap()
        .to_string();
    until("undelivered with its reason", || {
        let a = ok(
            &r,
            "agent.await",
            json!({"tasks": [task], "timeout_ms": 100}),
        );
        let t = a["done"][0].clone();
        (t["delivery"] == "person_draft").then_some(())
    });
    assert!(!screen(&r, "worker").contains("TASKTEXT"));
}

#[test]
fn an_answer_refuses_when_the_screen_shows_a_draft_the_dialog_is_not() {
    let r = Runtime::new();
    start(&r, "dlg", "claude", "printf 'Do you want to proceed?\\n> '");
    until("blocked", || {
        (ok(&r, "agent.get", json!({"agent": "dlg"}))["state"] == "blocked").then_some(())
    });
    let fp = ok(&r, "agent.blocked", json!({"agent": "dlg"}))["fingerprint"]
        .as_str()
        .unwrap()
        .to_string();
    // No draft: the answer goes ahead as far as the rule allows.
    let ans = |r: &Arc<Runtime>| {
        r.call(
            "agent.answer",
            json!({"agent": "dlg", "fingerprint": fp, "choice": "deny"}),
        )
    };
    assert_ne!(ans(&r).err().map(|e| e.code), Some("person_draft".into()));
    person_types(&r, "dlg", "half");
    past_grace();
    // The draft changes the screen, so ask again with the prompt now showing.
    let fp = ok(&r, "agent.blocked", json!({"agent": "dlg"}))["fingerprint"]
        .as_str()
        .unwrap()
        .to_string();
    let e = r
        .call(
            "agent.answer",
            json!({"agent": "dlg", "fingerprint": fp, "choice": "deny"}),
        )
        .unwrap_err();
    assert_eq!(e.code, "person_draft", "{}", e.message);
}

#[test]
fn an_answer_preserves_unsent_placeholder_text_when_the_cursor_is_home() {
    let r = Runtime::new();
    start(
        &r,
        "gapped-dlg",
        "claude",
        "stty -echo; printf 'Do you want to proceed?\\n> Try\\033[1C\"how do I log\"\\r'",
    );
    until("blocked", || {
        (ok(&r, "agent.get", json!({"agent": "gapped-dlg"}))["state"] == "blocked").then_some(())
    });
    let sid = session(&r, "gapped-dlg");
    ok(
        &r,
        "session.type_text",
        json!({"session": sid, "text": "Try \"how do I log\""}),
    );
    past_grace();
    assert_eq!(
        ok(&r, "agent.get", json!({"agent": "gapped-dlg"}))["person_draft"],
        true
    );
    let fp = ok(&r, "agent.blocked", json!({"agent": "gapped-dlg"}))["fingerprint"]
        .as_str()
        .unwrap()
        .to_string();
    let error = r
        .call(
            "agent.answer",
            json!({"agent":"gapped-dlg", "fingerprint":fp, "choice":"deny"}),
        )
        .unwrap_err();
    assert_eq!(error.code, "person_draft", "{error:?}");
}

/// The approval route's input gate and the draft guard stand side by side: an open prompt is
/// refused as `denied` (waiting on an approval prompt), a draft as `person_draft`, and an
/// approver is refused by neither for the prompt.
#[test]
fn the_approval_gate_and_the_draft_guard_refuse_for_their_own_reasons() {
    use seyal_core::{client::Client, server};
    let rt = Runtime::new();
    ok(
        &rt,
        "settings.set",
        json!({"key": "agents.spawn_max_children", "value": 64}),
    );
    let dir = std::env::temp_dir().join(format!(
        "sad{}-{:x}",
        std::process::id(),
        common::unique_id()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::set_permissions(&dir, std::os::unix::fs::PermissionsExt::from_mode(0o700)).unwrap();
    let sock = dir.join("core.sock");
    let (rt2, s2) = (rt.clone(), sock.clone());
    thread::spawn(move || server::serve_with(rt2, &s2, &[]).unwrap());
    common::wait_ready(&sock);
    let pane = ok(
        &rt,
        "pane.new",
        json!({"argv":["/bin/sh","-c","printf 'TOK=%s\\n' \"$SEYAL_PANE_TOKEN\"; sleep 600"]}),
    );
    let token = until("token", || {
        let t = ok(&rt, "session.read", json!({"session": pane["session"]}));
        t["text"]
            .as_str()?
            .split("TOK=")
            .nth(1)
            .and_then(|x| x.split_whitespace().next())
            .filter(|x| x.starts_with("syt_"))
            .map(String::from)
    });
    let mut orch = Client::connect(&sock).unwrap();
    orch.call("core.auth", json!({"token": token})).unwrap();
    let child = |orch: &mut Client, name: &str, kind: &str, script: &str| {
        orch.call(
            "agent.start",
            json!({"name": name, "kind": kind, "argv": ["/bin/sh", "-c", script],
                "placement": "split", "focus": false}),
        )
        .unwrap_or_else(|e| panic!("start {name}: {e}"));
    };
    // One child asks for approval; one only waits at an input line with a person's draft.
    child(
        &mut orch,
        "asking",
        "opencode",
        "printf 'Bash: ls\\nDo you want to proceed? (y/n)\\n'; while read a; do echo GOT:$a; done; sleep 60",
    );
    child(
        &mut orch,
        "drafty",
        "claude",
        "printf '> '; while IFS= read -r l; do echo \"got: $l\"; printf '> '; done",
    );
    until("asking is blocked", || {
        (ok(&rt, "agent.get", json!({"agent": "asking"}))["state"] == "blocked").then_some(())
    });
    until("drafty prompt", || {
        screen(&rt, "drafty")
            .trim_end()
            .ends_with('>')
            .then_some(())
    });
    person_types(&rt, "drafty", "half");
    past_grace();
    let (asking, drafty) = (session(&rt, "asking"), session(&rt, "drafty"));
    // A connection narrowed to read and input: not an approver, not tied to one pane.
    let mut orch = Client::connect(&sock).unwrap();
    orch.call("core.restrict", json!({"scopes": ["read", "input"]}))
        .unwrap();
    for (m, p) in [
        ("session.send_text", json!({"session": asking, "text": "y"})),
        ("agent.keys", json!({"agent": "asking", "keys": ["y"]})),
    ] {
        let e = orch.call(m, p).unwrap_err().to_string();
        assert!(e.contains("waiting on an approval prompt"), "{m}: {e}");
        assert!(!e.contains("person_draft"), "{m}: {e}");
    }
    for (m, p) in [
        (
            "session.send_text",
            json!({"session": drafty, "text": "AUTOMATED"}),
        ),
        ("agent.keys", json!({"agent": "drafty", "keys": ["Enter"]})),
    ] {
        let e = orch.call(m, p).unwrap_err().to_string();
        assert!(e.contains("person_draft"), "{m}: {e}");
        assert!(!e.contains("approval prompt"), "{m}: {e}");
    }
    let s = screen(&rt, "drafty");
    assert!(
        s.contains("half") && !s.contains("AUTOMATED") && !s.contains("got:"),
        "{s}"
    );
    assert_eq!(
        ok(&rt, "agent.get", json!({"agent": "drafty"}))["person_draft"],
        true
    );
    let _ = common::remove_own(&dir);
}

#[test]
fn agent_paste_delay_allows_enter_without_merging_person_input() {
    let python = std::process::Command::new("python3")
        .arg("--version")
        .output();
    if !python.is_ok_and(|output| output.status.success()) {
        common::skipped("python3 is not installed");
        return;
    }
    let r = Runtime::new();
    let fixture = r#"
import os, time, tty
tty.setraw(0)
os.write(1, b"\x1b[?2004h> ")
data = bytearray()
finished = None
phase = "paste"
while True:
    for byte in os.read(0, 4096):
        if phase == "paste":
            data.append(byte)
            if data.endswith(b"\x1b[201~"):
                finished = time.monotonic()
                phase = "enter"
                os.write(1, b"\r\nPaste read\r\n")
        elif phase == "enter":
            if byte != 13:
                os.write(1, b"\r\nMixed input\r\n")
            elif time.monotonic() - finished < .04:
                os.write(1, b"\r\nEnter ignored\r\n")
            elif data == b"\x1b[200~AUTOMATION\x1b[201~":
                os.write(1, b"\r\nPrompt accepted\r\n")
            phase = "human"
        else:
            os.write(1, bytes([byte]))
"#;
    ok(
        &r,
        "agent.start",
        json!({"name":"delayed","kind":"gemini","argv":["python3","-c",fixture]}),
    );
    until("fixture prompt", || {
        screen(&r, "delayed").contains('>').then_some(())
    });
    prompt(&r, "delayed", "AUTOMATION").unwrap();
    let session = session(&r, "delayed");
    ok(
        &r,
        "session.type_text",
        json!({"session":session,"text":"PERSON"}),
    );
    let seen = until("submit and following input", || {
        let output = screen(&r, "delayed");
        (output.contains("PERSON") || output.contains("Mixed input")).then_some(output)
    });
    assert!(seen.contains("Prompt accepted"), "{seen}");
    assert!(
        !seen.contains("Enter ignored") && !seen.contains("Mixed input"),
        "{seen}"
    );
}

#[test]
fn a_prompt_left_in_the_composer_does_not_count_as_activity() {
    let r = Runtime::new();
    let script = "printf '> '; while IFS= read -r _; do printf '> Pasted text'; done";
    ok(
        &r,
        "agent.start",
        json!({"name":"stalled","kind":"generic","argv":["/bin/sh","-c",script]}),
    );
    until("fixture prompt", || {
        screen(&r, "stalled").contains('>').then_some(())
    });
    ok(
        &r,
        "agent.prompt",
        json!({"agent":"stalled","text":"AUTOMATION"}),
    );
    let view = until("pending composer", || {
        let view = ok(&r, "agent.get", json!({"agent":"stalled"}));
        (view["submission_input_pending"] == true).then_some(view)
    });
    assert_eq!(view["submission_settled"], false, "{view}");
}
