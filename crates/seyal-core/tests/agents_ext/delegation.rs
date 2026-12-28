use super::*;

#[test]
fn local_owner_delegation_result_is_receipt_only_and_awaitable() {
    let r = rt();
    let created = ok(
        &r,
        "agent.task",
        json!({
            "task":"return a local result",
            "new":{"name":"local-result","kind":"fake","placement":"tab",
                "argv":["sh","-c","echo TOK=$SEYAL_AGENT_TOKEN; printf '> '; while IFS= read -r line; do printf '> '; done"]}
        }),
    );
    let task = created["task"].as_str().unwrap();
    let token = until("local worker token", 30, || {
        screen(&r, "local-result")
            .split("TOK=")
            .nth(1)
            .and_then(|text| text.split_whitespace().next())
            .map(String::from)
    });
    until("local task delivery", 30, || {
        screen(&r, "local-result")
            .contains("return a local result")
            .then_some(())
    });
    let empty = r
        .call(
            "agent.delegation_result",
            json!({"task":task,"token":token,"result":"   "}),
        )
        .unwrap_err();
    assert_eq!(empty.code, "invalid_params");
    let accepted = ok(
        &r,
        "agent.delegation_result",
        json!({"task":task,"token":token,"result":"owner result"}),
    );
    assert_eq!(accepted["accepted"], true);
    assert_eq!(accepted["persisted"], false);
    assert_eq!(accepted["persistence"], "memory_only");
    assert_eq!(
        accepted["notification"]["reason"],
        "local_owner_uses_agent_await"
    );
    let duplicate = ok(
        &r,
        "agent.delegation_result",
        json!({"task":task,"token":token,"result":"second result"}),
    );
    assert_eq!(duplicate["accepted"], false);
    assert_eq!(duplicate["notification"]["reason"], "duplicate_result");
    let delegation = ok(&r, "agent.delegation", json!({"task":task}));
    assert_eq!(delegation["result"]["text"], "owner result");
    assert_eq!(delegation["result"]["source"], "claimed");
}

#[test]
fn legacy_work_and_approval_reports_are_ordered_within_one_second() {
    let r = rt();
    let snippet = ok(&r, "integration.hook_snippet", json!({"kind":"claude"}));
    let hooks = &snippet["content"]["hooks"];
    let command = |name: &str| hooks[name][0]["hooks"][0]["command"].as_str().unwrap();
    let script = format!(
        "date() {{ printf '123\\n'; }}\n{}\nread proceed\n{}\nsleep 60",
        command("UserPromptSubmit"),
        command("PermissionRequest")
    );
    start(&r, "legacy-order", "fake", &script);
    until("legacy work applied", 10, || {
        let v = ok(&r, "agent.get", json!({"agent":"legacy-order"}));
        (v["state"] == "working" && v["source"] == "reported").then_some(())
    });
    ok(
        &r,
        "agent.keys",
        json!({"agent":"legacy-order","keys":["Enter"]}),
    );
    let v = until("legacy approval applied", 10, || {
        let v = ok(&r, "agent.get", json!({"agent":"legacy-order"}));
        (v["state"] == "blocked").then_some(v)
    });
    assert_eq!(v["wait"]["kind"], "approval");
}

#[test]
fn delegation_refuses_to_submit_over_a_human_draft() {
    let r = rt();
    start(&r, "boss", "fake", "sleep 60");
    let worker = {
        let r = r.clone();
        thread::spawn(move || {
            r.call("agent.delegate", json!({
            "parent":"boss", "name":"child", "kind":"generic", "prompt":"automated prompt",
            "argv":["/bin/sh","-c","printf 'esc to interrupt'; sleep 2; printf '\\033[2J\\033[H> '; while read line; do echo GOT:$line; done"]
        }))
            .map_err(common::code)
        })
    };
    let session = until("child session", 10, || {
        r.call("agent.get", json!({"agent":"child"})).ok()?["session"]
            .as_str()
            .map(str::to_owned)
    });
    until("child startup", 10, || {
        screen(&r, "child")
            .contains("esc to interrupt")
            .then_some(())
    });
    ok(
        &r,
        "session.type_text",
        json!({"session":session, "text":"human draft"}),
    );
    assert_eq!(worker.join().unwrap().unwrap_err(), "human_active");
    ok(
        &r,
        "session.type_text",
        json!({"session":session, "text":"\n"}),
    );
    until("draft submitted intact", 10, || {
        screen(&r, "child")
            .contains("GOT:human draft")
            .then_some(())
    });
    assert!(!screen(&r, "child").contains("automated prompt"));
}
