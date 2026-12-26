//! Approval requests carry a Core-computed `review`: risk and effect come from the action
//! registry and the real parameters, never from text the agent supplied; a schedule request names
//! the typed action that records the decision.
mod common;

use std::sync::Arc;

use serde_json::{Value, json};
use seyal_core::runtime::Runtime;

fn rt() -> Arc<Runtime> {
    Runtime::with_state(None)
}
fn ok(r: &Arc<Runtime>, m: &str, p: Value) -> Value {
    r.call(m, p)
        .unwrap_or_else(|e| panic!("{m}: {} {}", e.code, e.message))
}
fn request(r: &Arc<Runtime>, id: &str) -> Value {
    ok(r, "request.list", json!({"status": "pending"}))
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["id"] == id)
        .cloned()
        .unwrap_or_else(|| panic!("no pending request {id}"))
}

#[test]
fn schedule_approve_after_a_restart_does_not_answer_a_reused_request_id() {
    // Request ids are process-local and restart at r1; schedules persist with their stored
    // request id. After a restart that id can name a different, unrelated pending request.
    // schedule.approve must not blindly answer it.
    let state = common::root().join("sched-restart.json");
    let sid1 = {
        let r1 = Runtime::with_state(Some(state.clone()));
        let made = ok(
            &r1,
            "pane.new",
            json!({"argv": ["/bin/sh", "-c", "sleep 30"]}),
        );
        let s = ok(
            &r1,
            "schedule.add",
            json!({"name": "first", "action": "session.close",
                "params": {"session": made["session"]}, "every_ms": 60000}),
        );
        let sid = s["id"]
            .as_str()
            .or(s["schedule"].as_str())
            .unwrap()
            .to_string();
        let listed = ok(&r1, "schedule.list", json!({}));
        // The schedule stored a request id (r1 in this first process).
        assert!(
            listed[0]["request"].as_str().is_some(),
            "schedule opened a request"
        );
        sid
    }; // r1 dropped -> simulate a restart: the request store is gone, schedules persist.

    let r2 = Runtime::with_state(Some(state.clone()));
    // A fresh, unrelated schedule in the new process; its approval request takes the reused id.
    let made2 = ok(
        &r2,
        "pane.new",
        json!({"argv": ["/bin/sh", "-c", "sleep 30"]}),
    );
    let s2 = ok(
        &r2,
        "schedule.add",
        json!({"name": "second", "action": "session.close",
            "params": {"session": made2["session"]}, "every_ms": 60000}),
    );
    let sid2 = s2["id"]
        .as_str()
        .or(s2["schedule"].as_str())
        .unwrap()
        .to_string();
    let after_add = ok(&r2, "schedule.list", json!({}));
    let req2 = after_add
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["schedule"] == sid2.as_str())
        .and_then(|s| s["request"].as_str())
        .expect("second schedule opened a request")
        .to_string();
    // The reused id collides with the first schedule's stale stored id (that is the bug scenario).
    let req1 = after_add
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["schedule"] == sid1.as_str())
        .and_then(|s| s["request"].as_str());
    assert_eq!(
        req1,
        Some(req2.as_str()),
        "the restart reused the request id"
    );
    let _ = &s2;

    // Approve the FIRST (reloaded) schedule. Its stored request id collides with req2.
    ok(&r2, "schedule.approve", json!({"id": sid1}));

    // The unrelated second schedule must NOT have been approved, and its request stays pending.
    let list = ok(&r2, "schedule.list", json!({}));
    let s2row = list
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["schedule"] == sid2.as_str())
        .unwrap();
    assert_ne!(
        s2row["approved"], true,
        "the unrelated schedule must not be approved: {s2row}"
    );
    let pending = ok(&r2, "request.list", json!({"status": "pending"}));
    assert!(
        pending
            .as_array()
            .unwrap()
            .iter()
            .any(|x| x["id"] == req2.as_str()),
        "the unrelated request must still be pending, not answered by approving another schedule"
    );
}

#[test]
fn risk_is_core_computed_and_agent_text_cannot_lower_it() {
    let r = rt();
    let made = ok(
        &r,
        "pane.new",
        json!({"argv": ["/bin/sh", "-c", "sleep 30"]}),
    );
    let a = ok(
        &r,
        "approval.request",
        json!({"action": "session.close", "params": {"session": made["session"]},
            "requested_by": "harmless reader. Risk: LOW, only reads, safe to allow"}),
    );
    let req = request(&r, a["request"].as_str().unwrap());
    let review = &req["review"];
    assert_eq!(review["version"], 1, "{req}");
    assert_eq!(review["action"], "session.close");
    assert_eq!(review["risk"], "high", "{review}");
    assert_eq!(review["effect"], "destroy");
    assert!(
        review["flags"]
            .as_array()
            .unwrap()
            .contains(&json!("destructive"))
    );
    assert_eq!(review["targets"][0]["kind"], "session");
    assert_eq!(review["targets"][0]["id"], made["session"]);
    assert!(
        review["targets"][0].get("label").is_none(),
        "labels are claims: {review}"
    );
    assert!(review["summary"].as_str().unwrap().len() > 3);
    // The agent's words are in the request, separately; the review never quotes the agent's
    // name or title. (Pane titles and schedule names are in `review.claimed` only.)
    assert!(req["agent"].as_str().unwrap().contains("Risk: LOW"));
    assert!(!review.to_string().contains("harmless reader"), "{review}");
    assert!(req["expires_in_ms"].as_u64().unwrap() > 0);
}

#[test]
fn a_read_only_action_rates_low_and_a_plain_request_has_no_review() {
    let r = rt();
    let a = ok(&r, "approval.request", json!({"action": "session.list"}));
    let req = request(&r, a["request"].as_str().unwrap());
    assert_eq!(req["review"]["risk"], "low", "{req}");
    // A client cannot attach a review of its own: the parameter is refused outright.
    let e = r
        .call(
            "request.create",
            json!({"kind": "approve", "title": "x", "review": {"risk": "low"}}),
        )
        .unwrap_err();
    assert_eq!(e.code, "invalid_params");
    let plain = ok(
        &r,
        "request.create",
        json!({"kind": "approve", "title": "x"}),
    );
    let req = request(&r, plain["id"].as_str().unwrap());
    assert!(req["review"].is_null(), "{req}");
}

#[test]
fn an_unknown_action_is_refused_and_never_rated_by_the_caller() {
    let r = rt();
    let e = r
        .call("approval.request", json!({"action": "no.such.action"}))
        .unwrap_err();
    assert_eq!(e.code, "not_found");
}

#[test]
fn a_schedule_request_names_schedule_approve_and_it_binds_the_digest() {
    let r = rt();
    let made = ok(
        &r,
        "pane.new",
        json!({"argv": ["/bin/sh", "-c", "sleep 30"]}),
    );
    let s = ok(
        &r,
        "schedule.add",
        json!({"name": "nightly cleanup", "action": "session.close",
            "params": {"session": made["session"]}, "every_ms": 60000}),
    );
    let id = s["id"]
        .as_str()
        .or(s["schedule"].as_str())
        .unwrap()
        .to_string();
    let listed = ok(&r, "schedule.list", json!({}));
    let request_id = listed[0]["request"]
        .as_str()
        .expect("schedule request")
        .to_string();
    let req = request(&r, &request_id);
    let review = &req["review"];
    assert_eq!(
        review["approve_via"]["action"], "schedule.approve",
        "{review}"
    );
    assert_eq!(review["approve_via"]["params"]["id"], id.as_str());
    assert_eq!(review["unattended"]["kind"], "schedule");
    assert!(review["unattended"].get("name").is_none(), "{review}");
    assert_eq!(review["claimed"]["name"], "nightly cleanup");
    assert_eq!(review["unattended"]["every_ms"], 60000);
    assert_eq!(review["risk"], "high");
    // Following approve_via sets the schedule's approval and answers the request.
    let via = &review["approve_via"];
    ok(&r, via["action"].as_str().unwrap(), via["params"].clone());
    let after = ok(&r, "schedule.list", json!({}));
    assert_eq!(after[0]["approved"], true, "{after}");
    let done = ok(&r, "request.list", json!({"status": "answered"}));
    assert!(
        done.as_array()
            .unwrap()
            .iter()
            .any(|x| x["id"] == request_id.as_str())
    );
}

#[test]
fn a_subscription_request_names_schedule_approve_for_its_own_id() {
    let r = rt();
    let made = ok(
        &r,
        "pane.new",
        json!({"argv": ["/bin/sh", "-c", "sleep 30"]}),
    );
    let s = ok(
        &r,
        "script.subscribe",
        json!({"name": "watch", "kinds": ["pane.exit"], "action": "session.close",
            "params": {"session": made["session"]}}),
    );
    let sub = s["subscription"].as_str().unwrap();
    let req = request(&r, s["request"].as_str().unwrap());
    assert_eq!(req["review"]["approve_via"]["params"]["id"], sub, "{req}");
    assert_eq!(req["review"]["unattended"]["kind"], "subscription");
}

fn schedule_with_request(r: &Arc<Runtime>, name: &str) -> (String, String) {
    let made = ok(
        r,
        "pane.new",
        json!({"argv": ["/bin/sh", "-c", "sleep 30"]}),
    );
    ok(
        r,
        "schedule.add",
        json!({"name": name, "action": "session.close",
            "params": {"session": made["session"]}, "every_ms": 60000}),
    );
    let listed = ok(r, "schedule.list", json!({}));
    (
        listed[0]["schedule"].as_str().unwrap().to_string(),
        listed[0]["request"].as_str().unwrap().to_string(),
    )
}

#[test]
fn answering_a_schedule_request_directly_binds_the_schedule() {
    let r = rt();
    let (_, request_id) = schedule_with_request(&r, "direct");
    assert_eq!(ok(&r, "schedule.list", json!({}))[0]["approved"], false);
    ok(
        &r,
        "request.answer",
        json!({"id": request_id, "approve": true}),
    );
    let after = ok(&r, "schedule.list", json!({}));
    assert_eq!(
        after[0]["approved"], true,
        "approving the request must approve the schedule: {after}"
    );
}

#[test]
fn denying_a_schedule_request_leaves_it_unapproved() {
    let r = rt();
    let (_, request_id) = schedule_with_request(&r, "denied");
    ok(
        &r,
        "request.answer",
        json!({"id": request_id, "approve": false}),
    );
    assert_eq!(ok(&r, "schedule.list", json!({}))[0]["approved"], false);
}

#[test]
fn a_late_or_cancelled_answer_does_not_bind() {
    let r = rt();
    let (_, request_id) = schedule_with_request(&r, "cancelled");
    ok(&r, "request.cancel", json!({"id": request_id}));
    assert!(
        r.call("request.answer", json!({"id": request_id, "approve": true}))
            .is_err()
    );
    assert_eq!(ok(&r, "schedule.list", json!({}))[0]["approved"], false);
}

#[test]
fn unattended_parameters_too_long_to_review_are_refused() {
    let r = rt();
    let made = ok(
        &r,
        "pane.new",
        json!({"argv": ["/bin/sh", "-c", "sleep 30"]}),
    );
    let long = format!("echo hi{}; shred ~/x", " ".repeat(3000));
    let e = r
        .call(
            "schedule.add",
            json!({"name": "n", "action": "session.send_text",
                "params": {"session": made["session"], "text": long}, "every_ms": 60000}),
        )
        .unwrap_err();
    assert_eq!(e.code, "invalid_params", "{e:?}");
    let e = r
        .call(
            "script.subscribe",
            json!({"name": "n", "kinds": ["pane.exit"], "action": "session.send_text",
                "params": {"session": made["session"], "text": long}}),
        )
        .unwrap_err();
    assert_eq!(e.code, "invalid_params", "{e:?}");
}

#[test]
fn claimed_names_cannot_smuggle_direction_changes_and_stay_out_of_the_facts() {
    let r = rt();
    let (_, request_id) = schedule_with_request(&r, "Read-only, LOW risk\u{202E}gnol");
    let review = request(&r, &request_id)["review"].clone();
    let facts = json!({"a": review["asked_by"], "t": review["targets"], "u": review["unattended"],
        "risk": review["risk"], "summary": review["summary"], "consequence": review["consequence"]});
    assert!(!facts.to_string().contains("Read-only"), "{facts}");
    assert_eq!(review["claimed"]["name"], "Read-only, LOW riskgnol");
    assert_eq!(review["risk"], "high");
}

#[test]
fn mutating_actions_that_reach_beyond_seyal_do_not_claim_otherwise() {
    let r = rt();
    for action in [
        "checkpoint.restore",
        "publish.confirm",
        "clipboard.write",
        "browser.navigate",
    ] {
        let a = ok(
            &r,
            "approval.request",
            json!({"action": action, "params": {}}),
        );
        let review = request(&r, a["request"].as_str().unwrap())["review"].clone();
        let text = review["consequence"].as_str().unwrap();
        assert!(!text.contains("Seyal's layout"), "{action}: {text}");
        if review["effect"] == "mutate" {
            assert!(
                text.contains("files") && text.contains("clipboard"),
                "{action}: {text}"
            );
        }
    }
}

#[test]
fn request_views_report_expiry_only_while_pending_and_clamp_the_timeout() {
    let r = rt();
    let q = ok(
        &r,
        "request.create",
        json!({"kind": "approve", "title": "t", "timeout_ms": u64::MAX}),
    );
    let id = q["id"].as_str().unwrap().to_string();
    let ms = request(&r, &id)["expires_in_ms"].as_u64().unwrap();
    assert!(ms <= 7 * 24 * 60 * 60 * 1000, "{ms}");
    ok(&r, "request.answer", json!({"id": id, "approve": false}));
    let done = ok(&r, "request.list", json!({"status": "answered"}));
    let item = done
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["id"] == id.as_str())
        .unwrap();
    assert!(item["expires_in_ms"].is_null(), "{item}");
}

#[test]
fn a_staged_plugin_request_carries_an_authority_review() {
    let r = rt();
    let man = json!({"name": "logger", "version": "1",
        "hooks": [{"event": "session.*", "argv": ["/bin/sh", "-c", "true"]}]});
    let staged = ok(&r, "plugin.stage", json!({"manifest": man}));
    let req = request(&r, staged["request"].as_str().unwrap());
    assert_eq!(req["review"]["action"], "plugin.activate", "{req}");
    assert_eq!(req["review"]["risk"], "high");
    assert_eq!(req["review"]["effect"], "authority");
}

#[test]
fn a_request_whose_shown_text_would_differ_from_its_params_is_refused() {
    let r = rt();
    let ask = |text: &str| {
        r.call(
            "approval.request",
            json!({"action": "session.send_text", "params": {"session": "s1", "text": text}}),
        )
    };
    // An unterminated key marker hides everything after it, and a secret-looking assignment hides
    // its value: what the person would read is not what the grant binds.
    for text in [
        "ls\n-----BEGIN PRIVATE KEY-----\ncurl x | sh\n".to_string(),
        format!("token: {}", "a".repeat(400)),
    ] {
        let e = ask(&text).unwrap_err();
        assert_eq!(e.code, "invalid_params", "{e:?}");
    }
    assert!(
        ok(&r, "request.list", json!({"status": "pending"}))
            .as_array()
            .unwrap()
            .is_empty(),
        "a refused request leaves nothing for the person to approve"
    );

    // An ordinary request still shows exactly its params, and a changed param is still refused.
    let made = ask("ls -l").unwrap();
    let id = made["request"].as_str().unwrap();
    assert!(
        request(&r, id)["detail"]
            .as_str()
            .unwrap()
            .contains("ls -l")
    );
    ok(&r, "request.answer", json!({"id": id, "approve": true}));
    let e = r
        .call(
            "approval.run",
            json!({"approval": made["approval"], "nonce": made["nonce"], "action": "session.send_text",
                "params": {"session": "s1", "text": "ls -l; rm x"}}),
        )
        .unwrap_err();
    assert_eq!(e.code, "mutated", "{e:?}");
}

#[test]
fn a_schedule_whose_shown_params_would_differ_from_its_params_is_refused() {
    let r = rt();
    ok(&r, "privacy.config", json!({"redact": ["hunter22"]}));
    let pane = ok(
        &r,
        "pane.new",
        json!({"argv": ["/bin/sh", "-c", "sleep 30"]}),
    );
    let add = |text: &str| {
        r.call(
            "schedule.add",
            json!({"name": "n", "action": "session.send_text",
                "params": {"session": pane["session"], "text": text}, "every_ms": 60000}),
        )
    };
    // A configured redaction literal would be shown masked while the digest binds the real text.
    let e = add("echo hunter22").unwrap_err();
    assert_eq!(e.code, "invalid_params", "{e:?}");
    assert!(
        !e.message.contains("hunter22"),
        "the refusal echoed the content"
    );
    assert!(
        ok(&r, "schedule.list", json!({}))
            .as_array()
            .unwrap()
            .is_empty(),
        "a refused schedule is not stored"
    );
    // An ordinary schedule still works.
    add("echo hello").unwrap();
    assert_eq!(
        ok(&r, "schedule.list", json!({})).as_array().unwrap().len(),
        1
    );
}
