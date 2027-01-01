//! The messages waiting for an agent, read, edited, removed and sent now (D13): two messages,
//! edit, remove with undo, send now while working, an agent that fails, one that asks, and a
//! second agent that cannot read them.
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
    runtime::Runtime,
};

fn ok(rt: &Arc<Runtime>, m: &str, p: Value) -> Value {
    rt.call(m, p)
        .unwrap_or_else(|e| panic!("{m}: {} {}", e.code, e.message))
}

fn code(rt: &Arc<Runtime>, m: &str, p: Value) -> String {
    rt.call(m, p).expect_err(m).code
}

fn until(what: &str, mut f: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(60);
    while !f() {
        assert!(Instant::now() < end, "timed out waiting for {what}");
        thread::sleep(Duration::from_millis(25));
    }
}

fn screen(rt: &Arc<Runtime>, name: &str) -> String {
    match rt.call("agent.read", json!({"agent": name, "redact": false})) {
        Ok(v) => v["text"].as_str().unwrap_or("").to_string(),
        Err(_) => String::new(),
    }
}

/// A working agent that starts reading its input when `go` exists.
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

fn queue(rt: &Arc<Runtime>, name: &str, text: &str) -> u64 {
    ok(rt, "agent.queue_reply", json!({"agent": name, "text": text}))["id"]
        .as_u64()
        .unwrap()
}

fn messages(rt: &Arc<Runtime>, name: &str) -> Value {
    ok(rt, "agent.queue_messages", json!({"agent": name}))
}

fn status_of(list: &Value, id: u64) -> String {
    list["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|i| i["id"] == id)
        .map(|i| i["status"].as_str().unwrap().to_string())
        .unwrap_or_default()
}

fn text_of(list: &Value, id: u64) -> Option<String> {
    list["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|i| i["id"] == id)
        .and_then(|i| i["text"].as_str().map(str::to_string))
}

fn grant(rt: &Arc<Runtime>) -> Caller {
    let t = ok(
        rt,
        "token.issue",
        json!({"label": "g", "kind": "agent", "subject": "g", "scopes": ["read", "input", "task", "control"], "ttl_secs": 600}),
    );
    let mut c = Caller::full();
    c.scopes = ["read", "input", "task", "control"]
        .map(String::from)
        .to_vec();
    c.token = Some(t["token_id"].as_str().unwrap().to_string());
    c
}

fn as_caller(rt: &Arc<Runtime>, c: &Caller, m: &str, p: Value) -> Result<Value, seyal_core::proto::ErrorBody> {
    access::with_caller(Some(c.clone()), || rt.call(m, p))
}

#[test]
fn two_messages_can_be_read_edited_removed_taken_back_and_arrive_in_order() {
    let rt = Runtime::new();
    let go = common::unique_dir("qm1").join("go");
    busy_until(&rt, "q", &go);
    let first = queue(&rt, "q", "first message");
    let second = queue(&rt, "q", "second message");
    let list = messages(&rt, "q");
    assert_eq!(list["agent_state"], "working");
    assert_eq!(text_of(&list, first).as_deref(), Some("first message"));
    assert_eq!(text_of(&list, second).as_deref(), Some("second message"));
    // Edit keeps the place and the id.
    let edited = ok(
        &rt,
        "agent.queue_edit",
        json!({"agent": "q", "id": first, "text": "first, better"}),
    );
    assert_eq!(edited["id"], first);
    assert_eq!(text_of(&messages(&rt, "q"), first).as_deref(), Some("first, better"));
    // Remove, and the text is still there to take back.
    ok(&rt, "agent.queue_remove", json!({"agent": "q", "id": second}));
    let list = messages(&rt, "q");
    assert_eq!(status_of(&list, second), "removed");
    assert_eq!(code(&rt, "agent.queue_edit", json!({"agent": "q", "id": second, "text": "x"})), "conflict");
    ok(&rt, "agent.queue_remove", json!({"agent": "q", "id": second, "undo": true}));
    assert_eq!(status_of(&messages(&rt, "q"), second), "queued");
    // Line breaks are one line, as the message will arrive.
    let third = queue(&rt, "q", "one\ntwo");
    assert_eq!(text_of(&messages(&rt, "q"), third).as_deref(), Some("onetwo"));
    ok(&rt, "agent.queue_remove", json!({"agent": "q", "id": third}));
    std::fs::write(&go, "").unwrap();
    until("both messages typed", || {
        let t = screen(&rt, "q");
        t.contains("GOT:second message")
    });
    let t = screen(&rt, "q");
    assert!(t.contains("GOT:first, better"), "{t}");
    assert!(!t.contains("onetwo"), "a removed message is never typed: {t}");
    let list = messages(&rt, "q");
    assert_eq!(status_of(&list, first), "delivered");
    assert_eq!(status_of(&list, second), "delivered");
    assert_eq!(code(&rt, "agent.queue_remove", json!({"agent": "q", "id": first})), "conflict");
}

#[test]
fn send_now_types_a_message_while_the_agent_works_and_only_once() {
    let rt = Runtime::new();
    let go = common::unique_dir("qm2").join("go");
    busy_until(&rt, "w", &go);
    let id = queue(&rt, "w", "now please");
    let sent = ok(&rt, "agent.queue_send_now", json!({"agent": "w", "id": id}));
    assert_eq!(sent["status"], "delivered");
    assert_eq!(status_of(&messages(&rt, "w"), id), "delivered");
    assert_eq!(code(&rt, "agent.queue_send_now", json!({"agent": "w", "id": id})), "conflict");
    std::fs::write(&go, "").unwrap();
    until("the message arrives", || screen(&rt, "w").contains("GOT:now please"));
    thread::sleep(Duration::from_millis(600));
    assert_eq!(screen(&rt, "w").matches("GOT:now please").count(), 1);
}

#[test]
fn an_agent_that_asks_keeps_the_messages_and_nothing_is_typed_into_the_question() {
    let rt = Runtime::new();
    ok(
        &rt,
        "agent.start",
        json!({"name": "ask", "kind": "claude", "argv": ["sh", "-c",
            "printf '%s' \"$1\"; read a; echo GOT:$a; sleep 60", "fixture", common::CLAUDE_BASH_APPROVAL]}),
    );
    until("the question", || {
        ok(&rt, "agent.get", json!({"agent": "ask"}))["state"] == "blocked"
    });
    let id = queue(&rt, "ask", "sneak");
    let list = messages(&rt, "ask");
    assert_eq!(list["agent_state"], "asks");
    assert_eq!(code(&rt, "agent.queue_send_now", json!({"agent": "ask", "id": id})), "blocked");
    thread::sleep(Duration::from_millis(700));
    let list = messages(&rt, "ask");
    assert_eq!(status_of(&list, id), "queued", "the message stays");
    assert!(!screen(&rt, "ask").contains("GOT:"), "nothing typed into the question");
}

#[test]
fn an_agent_that_fails_keeps_the_text_of_what_was_not_sent_and_it_can_be_dismissed() {
    let rt = Runtime::new();
    ok(
        &rt,
        "agent.start",
        json!({"name": "later", "kind": "claude", "placement": "tab", "argv": ["/bin/sh", "-c",
            "printf 'thinking (esc to interrupt)\\n'; sleep 2; exit 3"]}),
    );
    common::report_as(&rt, json!({"agent": "later", "state": "working"})).unwrap();
    let id = queue(&rt, "later", "never typed");
    until("the agent failed", || {
        ok(&rt, "agent.get", json!({"agent": "later"}))["process"]["exited"] == true
    });
    until("the message is dropped", || {
        status_of(&messages(&rt, "later"), id) == "dropped"
    });
    let list = messages(&rt, "later");
    assert_eq!(list["agent_state"], "ended");
    assert_eq!(text_of(&list, id).as_deref(), Some("never typed"));
    assert_eq!(
        code(&rt, "agent.queue_send_now", json!({"agent": "later", "id": id})),
        "conflict"
    );
    ok(&rt, "agent.queue_remove", json!({"agent": "later", "id": id}));
    assert_eq!(status_of(&messages(&rt, "later"), id), "removed");
}

#[test]
fn a_second_agent_cannot_read_or_change_another_ones_messages() {
    let rt = Runtime::new();
    let go = common::unique_dir("qm4").join("go");
    busy_until(&rt, "s", &go);
    let (mine, other) = (grant(&rt), grant(&rt));
    let own = as_caller(&rt, &mine, "agent.queue_reply", json!({"agent": "s", "text": "secret plan"}))
        .unwrap()["id"]
        .as_u64()
        .unwrap();
    let person = queue(&rt, "s", "the person's note");
    // The sender reads its own text, not the person's.
    let list = as_caller(&rt, &mine, "agent.queue_messages", json!({"agent": "s"})).unwrap();
    assert_eq!(text_of(&list, own).as_deref(), Some("secret plan"));
    assert_eq!(text_of(&list, person), None);
    // Another agent sees that messages wait, and no text at all.
    let list = as_caller(&rt, &other, "agent.queue_messages", json!({"agent": "s"})).unwrap();
    assert_eq!(list["items"].as_array().unwrap().len(), 2);
    assert!(!list.to_string().contains("secret plan"));
    assert!(!list.to_string().contains("person's note"));
    for (m, p) in [
        ("agent.queue_edit", json!({"agent": "s", "id": own, "text": "x"})),
        ("agent.queue_remove", json!({"agent": "s", "id": own})),
        ("agent.queue_send_now", json!({"agent": "s", "id": own})),
    ] {
        let e = as_caller(&rt, &other, m, p).expect_err(m);
        assert_eq!(e.code, "denied", "{m}");
    }
    // Nor can the sender change the person's.
    let e = as_caller(&rt, &mine, "agent.queue_remove", json!({"agent": "s", "id": person})).unwrap_err();
    assert_eq!(e.code, "denied");
    // The person sees both.
    let list = messages(&rt, "s");
    assert_eq!(text_of(&list, own).as_deref(), Some("secret plan"));
    assert_eq!(text_of(&list, person).as_deref(), Some("the person's note"));
}
