//! Runtime-level tests of the route table and the decision log (no agents, no screens).

use serde_json::json;

use std::time::{Duration, Instant};

use super::{gate::INPUT_NOT_GATED, seam::GAP, *};

fn route(digest: &str, phase: Phase, request: Option<&str>) -> Route {
    Route::new(
        digest,
        "r",
        vec!["line".into()],
        request.map(String::from),
        phase,
        None,
    )
}

fn rec(rt: &Arc<Runtime>, outcome: &str, digest: &str) {
    rt.push_record(
        json!({"agent": "a", "session": "s", "digest": digest, "rule": "r",
        "choice": null, "decider": {"type": "none"}, "request": null,
        "outcome": outcome, "prompt": ["x"]}),
    );
}

#[test]
fn a_new_route_never_replaces_one_that_claimed_the_slot_meanwhile() {
    let rt = Runtime::new();
    // `agent.answer` claimed this prompt between the tick's removal of the old route and its insert.
    rt.x_inner(|i| {
        i.approvals
            .routes
            .insert("s".into(), route("d", Phase::Claimed, None));
    });
    let back = rt.insert_new_route("s", route("d", Phase::Open, Some("r7")));
    assert_eq!(
        back.unwrap_err().as_deref(),
        Some("r7"),
        "the request comes back to withdraw"
    );
    let phase = rt.x_inner(|i| i.approvals.routes.get("s").map(|r| r.phase));
    assert_eq!(phase, Some(Phase::Claimed), "the claimed route stands");
    // An empty slot takes it.
    assert!(
        rt.insert_new_route("t", route("d", Phase::Open, None))
            .is_ok()
    );
}

#[test]
fn agent_prompt_reviews_carry_only_the_matching_sessions_local_pane() {
    let rt = Runtime::new();
    let (session, rule, digest, lines) = blocked_agent(&rt, "prompt-pane");
    let view = rt
        .call("agent.get", json!({"agent":"prompt-pane"}))
        .unwrap();
    let pane = view["pane"].as_str().expect("the test agent has a pane");
    rt.open_request(
        "prompt-pane",
        &session,
        "kind-a",
        &digest,
        &rule,
        &lines,
        &[],
    )
    .unwrap();
    let requests = rt
        .call("request.list", json!({"status":"pending"}))
        .unwrap();
    let rows = requests["items"].as_array().or_else(|| requests.as_array());
    let request = rows
        .into_iter()
        .flatten()
        .find(|request| request["review"]["kind"] == "agent_prompt")
        .expect("a permission prompt review");
    assert_eq!(request["review"]["version"], 1);
    assert_eq!(request["review"]["session"], session);
    assert_eq!(request["review"]["pane"], pane);
    let focused = rt
        .call(
            "agent.focus",
            json!({"agent":"prompt-pane", "session":session, "pane":pane}),
        )
        .unwrap();
    assert_eq!(focused["focused"], true);
    assert_eq!(focused["marked_seen"], true);
    rt.x_per("prompt-pane", &session, |per| per.unread = true);
    let unread_focus = rt
        .call(
            "agent.focus",
            json!({"agent":"prompt-pane", "session":session, "pane":pane}),
        )
        .unwrap();
    assert_eq!(unread_focus["marked_seen"], true);
    let repeated = rt
        .call(
            "agent.focus",
            json!({"agent":"prompt-pane", "session":session, "pane":pane}),
        )
        .unwrap();
    assert_eq!(repeated["marked_seen"], true);
    let events = rt.call("events.poll", json!({"after": 0})).unwrap();
    assert_eq!(
        events
            .as_array()
            .into_iter()
            .flatten()
            .filter(|event| event["kind"] == "agent.seen")
            .count(),
        1,
        "agent.seen is emitted only for the unread-to-seen transition"
    );

    let stale = rt.call(
        "agent.focus",
        json!({"agent":"prompt-pane", "session":"old-session", "pane":pane}),
    );
    assert_eq!(stale.unwrap_err().code, "conflict");
    let moved = rt.call(
        "agent.focus",
        json!({"agent":"prompt-pane", "session":session, "pane":"moved-pane"}),
    );
    assert_eq!(moved.unwrap_err().code, "conflict");

    let old_pane_session = rt
        .model
        .locked()
        .panes
        .iter()
        .find(|candidate| candidate.id == pane)
        .expect("the pane remains present")
        .session
        .clone();
    rt.model
        .locked()
        .panes
        .iter_mut()
        .find(|candidate| candidate.id == pane)
        .expect("the pane remains present")
        .session = "replacement-pane-session".into();
    let replaced_pane = rt.call(
        "agent.focus",
        json!({"agent":"prompt-pane", "session":session, "pane":pane}),
    );
    assert_eq!(replaced_pane.unwrap_err().code, "conflict");
    rt.model
        .locked()
        .panes
        .iter_mut()
        .find(|candidate| candidate.id == pane)
        .expect("the pane remains present")
        .session = old_pane_session;

    rt.agents.locked().get_mut("prompt-pane").unwrap().session = "replacement-session".into();
    rt.x_per("prompt-pane", "replacement-session", |per| {
        per.unread = true
    });
    let old_seen = rt.x_per_of("prompt-pane", &session, |per| {
        std::mem::take(&mut per.unread)
    });
    assert!(old_seen.is_none());
    assert_eq!(
        rt.x_per_of("prompt-pane", "replacement-session", |per| per.unread),
        Some(true),
        "an old focus cannot clear the replacement occupant's unread state"
    );
    let replaced_focus = rt.call(
        "agent.focus",
        json!({"agent":"prompt-pane", "session":session, "pane":pane}),
    );
    assert!(matches!(
        replaced_focus.unwrap_err().code.as_str(),
        "conflict" | "not_found"
    ));
    rt.open_request(
        "prompt-pane",
        &session,
        "kind-a",
        &digest,
        &rule,
        &lines,
        &[],
    )
    .unwrap();
    let requests = rt
        .call("request.list", json!({"status":"pending"}))
        .unwrap();
    let rows = requests["items"].as_array().or_else(|| requests.as_array());
    let replaced = rows
        .into_iter()
        .flatten()
        .find(|request| {
            request["review"]["kind"] == "agent_prompt"
                && request["review"]["session"] == session
                && request["review"]["pane"].is_null()
        })
        .expect("same-name replacement cannot be attached as the requester");
    assert!(replaced["review"]["pane"].is_null());

    let focus_spec = rt
        .action_specs()
        .into_iter()
        .find(|spec| spec.name == "agent.focus")
        .expect("agent.focus remains registered");
    assert!(focus_spec.params.contains("session?, pane?"));
}

#[test]
fn a_full_log_drops_non_decisions_first_and_keeps_sent_ones() {
    let rt = Runtime::new();
    rec(&rt, "sent", "first");
    for n in 0..(MAX_RECORDS + 40) {
        rec(&rt, "prompt_changed", &format!("d{n}"));
    }
    let (len, kept) = rt.x_inner(|i| {
        (
            i.approvals.records.len(),
            i.approvals.records.iter().any(|r| r["outcome"] == "sent"),
        )
    });
    assert_eq!(len, MAX_RECORDS, "bounded");
    assert!(kept, "the sent record was not pushed out by redraws");
    // Only decisions: the oldest goes.
    let rt = Runtime::new();
    for n in 0..(MAX_RECORDS + 3) {
        rec(&rt, "sent", &format!("d{n}"));
    }
    let first = rt.x_inner(|i| i.approvals.records.front().map(|r| r["digest"].clone()));
    assert_eq!(first, Some(json!("d3")));
}

#[test]
fn a_runtime_that_lost_the_directory_never_writes_the_log_and_a_retake_catches_up() {
    let dir = crate::test_support::unique_dir("approvals-lost");
    let rt = Runtime::try_with_state(Some(dir.join("state.json"))).unwrap();
    let file = dir.join("runs").join("approvals.json");
    rec(&rt, "sent", "one");
    assert!(file.exists());
    rt.release_state_lock();
    let claim = crate::statelock::acquire(&dir).unwrap();
    std::fs::write(&file, "{\"theirs\":true}").unwrap();
    rt.retake_state_lock();
    assert!(!rt.owns_state_dir());
    rec(&rt, "sent", "two");
    assert_eq!(
        std::fs::read_to_string(&file).unwrap(),
        "{\"theirs\":true}",
        "the successor's file is untouched"
    );
    drop(claim);
    rt.retake_state_lock();
    assert!(rt.owns_state_dir());
    let text = std::fs::read_to_string(&file).unwrap();
    assert!(
        text.contains("\"two\""),
        "the retake wrote what changed meanwhile"
    );
    let _ = crate::test_support::remove_own(&dir);
}

#[test]
fn a_hostile_log_file_is_cleaned_bounded_and_cannot_wrap_the_counter() {
    let dir = crate::test_support::unique_dir("approvals-hostile");
    let file = dir.join("runs").join("approvals.json");
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    let big = "x".repeat(100_000);
    let doc = json!({"version": 1, "next_record": u64::MAX, "records": [
        {"id": "decision5", "outcome": "sent", "decider": {"type": "person", "by": "me"},
         "agent": big, "prompt": [big, "ok"], "extra": big, "choice": "approve", "at_ms": 7},
        {"id": "decision6", "outcome": "launch_missiles", "decider": {"type": "none"}},
        {"id": "../etc", "outcome": "sent", "decider": {"type": "none"}},
        {"id": "decision7", "outcome": "sent", "decider": {"type": "root"}},
        {"id": "decision8", "outcome": "prompt_gone", "decider": {"type": "none"}, "count": u64::MAX}
    ]});
    std::fs::write(&file, doc.to_string()).unwrap();
    let rt = Runtime::try_with_state(Some(dir.join("state.json"))).unwrap();
    let kept = rt.x_inner(|i| i.approvals.records.clone());
    let ids: Vec<&str> = kept.iter().filter_map(|r| r["id"].as_str()).collect();
    assert_eq!(ids, ["decision5", "decision8"], "{kept:?}");
    assert!(kept[0].get("extra").is_none(), "unknown fields are dropped");
    assert!(kept[0]["agent"].is_null(), "an oversized string is dropped");
    assert_eq!(kept[0]["prompt"].as_array().unwrap().len(), 2);
    assert!(kept[0]["prompt"][0].as_str().unwrap().len() <= 300);
    assert!(kept[1]["count"].as_u64().unwrap() <= 1 << 32);
    // The counter is capped: new records neither panic nor wrap.
    for _ in 0..3 {
        rec(&rt, "sent", "n");
    }
    let next = rt.x_inner(|i| i.approvals.next_record);
    assert!(next > 8 && next < (1 << 41), "{next}");
    let _ = crate::test_support::remove_own(&dir);
}

#[test]
fn every_input_scope_action_is_gated_or_listed_as_not_typing_an_answer() {
    let rt = Runtime::new();
    let specs = rt.action_specs();
    let input: Vec<&str> = specs
        .iter()
        .filter(|s| s.scope == "input")
        .map(|s| s.name)
        .collect();
    for needed in [
        "session.send_text",
        "session.send_key",
        "session.type_text",
        "session.paste",
        "session.paste_image",
        "session.insert_path",
        "session.mouse",
        "session.wheel",
        "session.click_cursor",
        "tape.run",
        "buffer.paste",
        "agent.keys",
        "agent.prompt",
        "pane.broadcast_text",
    ] {
        assert!(input.contains(&needed), "{needed} is an input action");
        assert!(rt.gates_input(needed), "{needed} must be gated");
    }
    for (exempt, reason) in INPUT_NOT_GATED {
        assert!(reason.len() > 10, "{exempt} needs its reason");
        assert!(
            input.contains(exempt),
            "{exempt} is listed but is not an input action"
        );
        assert!(!rt.gates_input(exempt));
    }
    let gated = input.iter().filter(|m| rt.gates_input(m)).count();
    assert_eq!(
        gated + INPUT_NOT_GATED.len(),
        input.len(),
        "every input action is one or the other"
    );
}

#[test]
fn the_request_of_a_churning_route_is_withdrawn_when_an_answer_replaces_it() {
    let mut churned = route("d", Phase::Closed, Some("r1"));
    churned.churned = Some(Instant::now());
    assert_eq!(stale_request(Some(churned)).as_deref(), Some("r1"));
    assert_eq!(
        stale_request(Some(route("d", Phase::Open, Some("r2")))).as_deref(),
        Some("r2")
    );
    assert_eq!(
        stale_request(Some(route("d", Phase::Claimed, Some("r3")))),
        None
    );
    assert_eq!(
        stale_request(Some(route("d", Phase::Closed, Some("r4")))),
        None
    );
    assert_eq!(stale_request(None), None);
}

const ASK: &str = "printf 'Bash: ls\\nDo you want to proceed? (y/n)\\n'; sleep 120";

/// A started agent that reads as blocked, and its session, rule and shown-prompt digest.
fn blocked_agent(rt: &Arc<Runtime>, name: &str) -> (String, ScreenRule, String, Vec<String>) {
    rt.call(
        "agent.start",
        json!({"name": name, "kind": "kind-a", "argv": ["/bin/sh", "-c", ASK], "placement": "tab"}),
    )
    .unwrap();
    let end = Instant::now() + Duration::from_secs(30);
    loop {
        if let Ok((view, sid, det, _)) = rt.blocked_info(name)
            && det.state == "blocked"
            && let Some(rule) = det.rule
        {
            let (lines, digest) = rt.shown_prompt(view["text"].as_str().unwrap_or(""), &rule);
            return (sid, rule, digest, lines);
        }
        assert!(Instant::now() < end, "never blocked");
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn pending_requests(rt: &Arc<Runtime>) -> usize {
    let l = rt
        .call("request.list", json!({"status": "pending"}))
        .unwrap();
    l["items"]
        .as_array()
        .or_else(|| l.as_array())
        .map_or(0, Vec::len)
}

/// Lands, once, in the named unlocked gap of this runtime's tick, what an answer does there.
fn in_gap(
    rt: &Arc<Runtime>,
    session: &str,
    at: &'static str,
    f: impl Fn(&Arc<Runtime>) + Send + 'static,
) {
    GAP.lock().unwrap().push((
        Arc::as_ptr(rt) as usize,
        session.to_string(),
        at,
        Box::new(f),
    ));
}

/// `agent.answer` claiming another prompt's route (what `route_claim_manual` leaves behind).
fn claimed_elsewhere(rt: &Arc<Runtime>, session: &str, at: &'static str) {
    let s = session.to_string();
    in_gap(rt, session, at, move |rt| {
        // The request the tick just opened is really there (the no-keys case would pass vacuously).
        assert_eq!(pending_requests(rt), 1, "a request was opened in the gap");
        rt.x_inner(|i| {
            i.approvals
                .routes
                .insert(s.clone(), route("other", Phase::Claimed, None));
        });
    });
}

#[test]
fn route_one_does_not_overwrite_a_route_an_answer_claimed_while_its_request_was_made() {
    let rt = Runtime::new();
    let (sid, _rule, _digest, _lines) = blocked_agent(&rt, "gap-new");
    claimed_elsewhere(&rt, &sid, "new");
    rt.route_one("gap-new", &sid, "kind-a", &[("pane-x".into(), None)])
        .unwrap();
    let (digest, phase) = rt.x_inner(|i| {
        let r = &i.approvals.routes[&sid];
        (r.digest.clone(), r.phase)
    });
    assert_eq!((digest.as_str(), phase), ("other", Phase::Claimed));
    assert_eq!(
        pending_requests(&rt),
        0,
        "the request it opened is withdrawn"
    );
}

#[test]
fn an_escalation_does_not_reopen_a_route_that_moved_on_while_its_request_was_made() {
    let rt = Runtime::new();
    let (sid, _rule, digest, lines) = blocked_agent(&rt, "gap-esc");
    let mut stuck = Route::new(&digest, "r", lines, None, Phase::Claimed, None);
    stuck.sent_at = Instant::now().checked_sub(Duration::from_secs(10));
    rt.x_inner(|i| i.approvals.routes.insert(sid.clone(), stuck));
    claimed_elsewhere(&rt, &sid, "escalate");
    rt.route_one("gap-esc", &sid, "kind-a", &[("pane-x".into(), None)])
        .unwrap();
    let (digest, phase, request) = rt.x_inner(|i| {
        let r = &i.approvals.routes[&sid];
        (r.digest.clone(), r.phase, r.request.clone())
    });
    assert_eq!(
        (digest.as_str(), phase, request),
        ("other", Phase::Claimed, None)
    );
    assert_eq!(pending_requests(&rt), 0);
}

#[test]
fn handing_a_prompt_to_a_person_does_not_attach_a_request_to_another_prompts_route() {
    let rt = Runtime::new();
    let (sid, rule, digest, lines) = blocked_agent(&rt, "gap-ask");
    rt.x_inner(|i| {
        i.approvals.routes.insert(
            sid.clone(),
            Route::new(&digest, &rule.id, lines.clone(), None, Phase::Open, None),
        )
    });
    claimed_elsewhere(&rt, &sid, "ask");
    rt.ask_person(
        "gap-ask",
        &sid,
        &digest,
        &rule,
        &lines,
        &[("pane-x".into(), None)],
    )
    .unwrap();
    let (d, request) = rt.x_inner(|i| {
        let r = &i.approvals.routes[&sid];
        (r.digest.clone(), r.request.clone())
    });
    assert_eq!((d.as_str(), request), ("other", None));
    assert_eq!(pending_requests(&rt), 0);
}

#[test]
fn an_escalation_is_not_fooled_by_two_answers_that_leave_the_same_prompt_claimed_again() {
    let rt = Runtime::new();
    let (sid, _rule, digest, lines) = blocked_agent(&rt, "gap-aba");
    let mut stuck = Route::new(&digest, "r", lines.clone(), None, Phase::Claimed, None);
    stuck.sent_at = Instant::now().checked_sub(Duration::from_secs(10));
    rt.x_inner(|i| i.approvals.routes.insert(sid.clone(), stuck));
    let (s2, d2, l2) = (sid.clone(), digest.clone(), lines);
    in_gap(&rt, &sid, "escalate", move |rt| {
        // D2 then D again: the slot ends up as Claimed(D) with a fresh send time.
        rt.x_inner(|i| {
            i.approvals
                .routes
                .insert(s2.clone(), route("other", Phase::Claimed, None));
            let mut again = Route::new(&d2, "r", l2.clone(), None, Phase::Claimed, None);
            again.sent_at = Some(Instant::now());
            i.approvals.routes.insert(s2.clone(), again);
        });
    });
    rt.route_one("gap-aba", &sid, "kind-a", &[("pane-x".into(), None)])
        .unwrap();
    let (phase, request) = rt.x_inner(|i| {
        let r = &i.approvals.routes[&sid];
        (r.phase, r.request.clone())
    });
    assert_eq!(
        (phase, request),
        (Phase::Claimed, None),
        "the fresh claim stands"
    );
    assert_eq!(pending_requests(&rt), 0);
}

#[test]
fn an_answer_to_a_request_that_could_not_be_attached_is_recorded_as_unused() {
    let rt = Runtime::new();
    let (sid, _rule, _digest, _lines) = blocked_agent(&rt, "gap-answered");
    let s = sid.clone();
    in_gap(&rt, &sid, "new", move |rt| {
        // A person answers the request in the gap, and another answer claims the route.
        let l = rt
            .call("request.list", json!({"status": "pending"}))
            .unwrap();
        let id = l["items"].as_array().or_else(|| l.as_array()).unwrap()[0]["id"].clone();
        rt.call("request.answer", json!({"id": id, "approve": true}))
            .unwrap();
        rt.x_inner(|i| {
            i.approvals
                .routes
                .insert(s.clone(), route("other", Phase::Claimed, None));
        });
    });
    rt.route_one("gap-answered", &sid, "kind-a", &[("pane-x".into(), None)])
        .unwrap();
    let kept = rt.x_inner(|i| {
        i.approvals
            .records
            .iter()
            .any(|r| r["outcome"] == "answer_unused")
    });
    assert!(kept, "the dropped answer is on record");
    let l = rt.call("request.list", json!({})).unwrap();
    let items = l["items"].as_array().or_else(|| l.as_array()).unwrap();
    assert!(
        items.iter().any(|r| r["reason"]
            .as_str()
            .is_some_and(|x| x.contains("nothing was typed"))),
        "the person sees that nothing was typed: {items:?}"
    );
}

#[test]
fn an_answer_on_a_churning_prompt_is_refused_whatever_the_tick_last_saw() {
    let rt = Runtime::new();
    let (sid, rule, digest, lines) = blocked_agent(&rt, "gap-churn");
    let text = rt.blocked_info("gap-churn").unwrap().0["text"]
        .as_str()
        .unwrap_or("")
        .to_string();
    for seen in [digest.as_str(), "an-older-frame"] {
        let mut r = Route::new(
            seen,
            &rule.id,
            lines.clone(),
            Some("r1".into()),
            Phase::Closed,
            None,
        );
        r.churned = Some(Instant::now());
        rt.x_inner(|i| i.approvals.routes.insert(sid.clone(), r));
        let e = rt.route_claim_manual(&sid, &text, &rule, None).unwrap_err();
        assert_eq!(e.code, "conflict", "{seen}: {e:?}");
        assert!(
            e.message.contains("keeps changing"),
            "{seen}: {}",
            e.message
        );
        let phase = rt.x_inner(|i| i.approvals.routes[&sid].phase);
        assert_eq!(phase, Phase::Closed, "nothing was claimed");
    }
}

#[test]
fn a_lapsed_request_is_not_replaced_on_a_route_that_moved_on() {
    use crate::requests::Status;
    let rt = Runtime::new();
    let (sid, rule, digest, lines) = blocked_agent(&rt, "gap-reask");
    // An open route whose request has expired.
    let old = rt
        .open_request(
            "gap-reask",
            &sid,
            "kind-a",
            &digest,
            &rule,
            &lines,
            &[("pane-x".into(), None)],
        )
        .unwrap();
    rt.x_inner(|i| {
        i.approvals.routes.insert(
            sid.clone(),
            Route::new(
                &digest,
                &rule.id,
                lines.clone(),
                Some(old.clone()),
                Phase::Open,
                None,
            ),
        )
    });
    rt.requests.locked().items.get_mut(&old).unwrap().status = Status::Expired;
    claimed_elsewhere_after_expiry(&rt, &sid);
    rt.route_one("gap-reask", &sid, "kind-a", &[("pane-x".into(), None)])
        .unwrap();
    let (d, request) = rt.x_inner(|i| {
        let r = &i.approvals.routes[&sid];
        (r.digest.clone(), r.request.clone())
    });
    assert_eq!((d.as_str(), request), ("other", None));
    assert_eq!(
        pending_requests(&rt),
        0,
        "the re-asked request is withdrawn"
    );
}

fn claimed_elsewhere_after_expiry(rt: &Arc<Runtime>, session: &str) {
    let s = session.to_string();
    in_gap(rt, session, "reask", move |rt| {
        rt.x_inner(|i| {
            i.approvals
                .routes
                .insert(s.clone(), route("other", Phase::Claimed, None));
        });
    });
}

#[test]
fn manual_text_answer_rechecks_screen_and_foreground_after_claiming() {
    let rt = Runtime::new();
    for change in ["foreground", "redraw", "unchanged"] {
        let dir = std::env::temp_dir().join(crate::agents::random_token().unwrap());
        std::fs::create_dir(&dir).unwrap();
        let marker = dir.join("change");
        let input = dir.join("answer");
        let script = r#"
import os, select, sys
from pathlib import Path

marker, answer, change = sys.argv[1:]
def capture(timeout):
    if select.select([0], [], [], timeout)[0]:
        pending = Path(answer).with_suffix(".incoming")
        pending.write_bytes(os.read(0, 4096))
        pending.replace(answer)

print('Allow change? (y/n)', flush=True)
while not Path(marker).exists():
    capture(0.05)
if change == 'redraw':
    print('Allow a different change? (y/n)', flush=True)
    capture(2)
elif change == 'foreground':
    ready, release = os.pipe()
    child = os.fork()
    if child == 0:
        os.close(release)
        os.read(ready, 1)
        capture(2)
        os._exit(0)
    os.close(ready)
    os.setpgid(child, child)
    os.tcsetpgrp(0, child)
    os.write(release, b'x')
    os.close(release)
    os.waitpid(child, 0)
"#;
        let name = format!("manual-{change}");
        let start = rt
            .call(
                "agent.start",
                json!({
                    "name": name, "kind": "kind-a", "placement": "tab",
                    "argv": ["python3", "-c", script, marker, input, change]
                }),
            )
            .unwrap();
        let sid = start["session"].as_str().unwrap();
        let session = rt.get(sid).unwrap();
        let end = Instant::now() + Duration::from_secs(5);
        let blocked = loop {
            let blocked = rt.call("agent.blocked", json!({"agent": name})).unwrap();
            if blocked["can_approve"] == true {
                break blocked;
            }
            assert!(
                Instant::now() < end,
                "{blocked}: {:?}",
                rt.call("agent.read", json!({"agent":name}))
            );
            let generation = session.generation();
            session.wait_change(generation, Duration::from_millis(50));
        };
        if change != "unchanged" {
            in_gap(&rt, sid, "manual_enqueue", move |_| {
                let screen = session.generation();
                let foreground = session.pids().1;
                std::fs::write(&marker, "").unwrap();
                let end = Instant::now() + Duration::from_secs(3);
                while if change == "foreground" {
                    session.pids().1 == foreground
                } else {
                    session.generation() == screen
                } {
                    assert!(Instant::now() < end, "{change} failed");
                    std::thread::sleep(Duration::from_millis(5));
                }
                if change == "foreground" {
                    assert_eq!(session.generation(), screen);
                } else {
                    assert_eq!(session.pids().1, foreground);
                }
            });
        }
        let answer = rt.call(
            "agent.answer",
            json!({
                "agent": name, "fingerprint": blocked["fingerprint"], "choice": "approve"
            }),
        );
        if change == "unchanged" {
            assert_eq!(answer.unwrap()["keys"], json!(["y", "Enter"]));
            let end = Instant::now() + Duration::from_secs(2);
            while !input.exists() {
                assert!(Instant::now() < end);
                std::thread::sleep(Duration::from_millis(5));
            }
            assert_eq!(std::fs::read_to_string(&input).unwrap(), "y\n");
        } else {
            let code = if change == "foreground" {
                "foreground_changed"
            } else {
                "not_ready"
            };
            assert_eq!(answer.unwrap_err().code, code);
            assert!(!rt.x_inner(|i| i.approvals.routes.contains_key(sid)));
            let end = Instant::now() + Duration::from_secs(4);
            let session = rt.get(sid).unwrap();
            while !session.snapshot().output_ended {
                assert!(Instant::now() < end);
                std::thread::sleep(Duration::from_millis(10));
            }
            assert!(!input.exists(), "the stale answer reached the pane");
        }
        std::fs::remove_dir_all(dir).unwrap();
    }
}
