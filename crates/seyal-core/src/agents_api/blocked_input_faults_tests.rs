//! Fault tests for the approval rule of `docs/design/agent-architecture.md` ("Approvals"):
//! an agent caller may type into a waiting pane only when that pane's own hook reported a plain
//! question; everything else goes to a person; protection ends on evidence, not time.
//!
//! Every outcome is checked against the pane: a marker typed through a route either shows on the
//! stand-in's screen or it does not, so an accepted call is shown to have reached the pane and a
//! refusal to have kept it out.

use super::*;
use crate::access::{Caller, with_caller};
use crate::runtime::screen_text;
/// Gives every probe its own marker and sentinel, so a later probe never matches the screen text
/// an earlier one left behind.
static PROBES: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// An MCP-profile caller: a token holding `read`, `input`, `task`, `control` (profiles.rs:35-37).
fn mcp() -> Caller {
    Caller {
        token: Some("tok".into()),
        scopes: ["read", "input", "task", "control"]
            .map(String::from)
            .to_vec(),
        ..Caller::full()
    }
}

/// A caller that holds `input` only, such as a pane or input-scope token.
fn input_only() -> Caller {
    Caller {
        token: Some("tok".into()),
        scopes: vec!["input".into()],
        ..Caller::full()
    }
}

fn screen(rt: &Arc<Runtime>, sid: &str) -> String {
    screen_text(&rt.get(sid).unwrap().snapshot().screen)
}

/// Waits (woken by screen changes, no sleeping) until the pane's screen satisfies `ok`.
fn screen_until(rt: &Arc<Runtime>, sid: &str, ok: impl Fn(&str) -> bool) -> String {
    let session = rt.get(sid).unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    loop {
        let generation = session.generation();
        let text = screen_text(&session.snapshot().screen);
        if ok(&text) {
            return text;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "screen never matched: {text}"
        );
        session.wait_change(generation, std::time::Duration::from_millis(100));
    }
}

/// Waits until `agent.get` satisfies `ok`.
fn agent_until(rt: &Arc<Runtime>, ok: impl Fn(&Value) -> bool) -> Value {
    let sid = rt.x_session("gate").unwrap();
    let session = rt.get(&sid).unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    loop {
        let generation = session.generation();
        let a = rt.call("agent.get", json!({"agent":"gate"})).unwrap();
        if ok(&a) {
            return a;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "agent never matched: {a}"
        );
        session.wait_change(generation, std::time::Duration::from_millis(100));
    }
}

/// A stand-in agent: reads one prompt line, then draws a dialog and echoes whatever it is
/// typed (the terminal's own echo puts typed text on its screen). Returns the session id.
fn dialog_agent(rt: &Arc<Runtime>) -> String {
    rt.call(
        "agent.start",
        json!({"name":"gate","kind":"generic","argv":["/bin/sh","-c",
            "read x; printf 'allow this\\n'; exec cat"]}),
    )
    .unwrap();
    rt.x_session("gate").unwrap()
}

/// Sends a turn (the dialog appears after it) and returns the submission stamp.
fn prompt(rt: &Arc<Runtime>, sid: &str) -> Value {
    let sent = rt
        .call("agent.prompt", json!({"agent":"gate","text":"work"}))
        .unwrap();
    screen_until(rt, sid, |t| t.contains("allow this"));
    sent["submission"].clone()
}

/// The agent's own hook reports `state` for the turn (what `pane.report` forwards).
fn hook_report(rt: &Arc<Runtime>, submission: &Value, state: &str, wait: Option<&str>) {
    let mut p = json!({"agent":"gate","state":state,"submission":submission,"seq":1});
    if let Some(kind) = wait {
        p["wait"] = json!({"kind":kind});
    }
    rt.call("agent.report", p).unwrap();
}

/// A dialog agent whose own hook reported a wait of `kind`, with the dialog on screen.
fn hooked(rt: &Arc<Runtime>, kind: &str) -> (String, Value) {
    let sid = dialog_agent(rt);
    let submission = prompt(rt, &sid);
    hook_report(rt, &submission, "blocked", Some(kind));
    (sid, submission)
}

/// What every raw-input route did for one caller.
struct Probe {
    /// `(route, None)` when the route accepted the input, else the refusal code.
    routes: Vec<(&'static str, Option<String>)>,
    /// Whether the marker typed through `session.send_text` reached the pane's screen.
    reached: bool,
}

impl Probe {
    /// Today's refusal of a hook-reported approval: every route answers `blocked`. Used only by
    /// the baseline tests; the desired behaviour is [`Probe::kept_out`].
    fn refused_with_blocked(&self) -> bool {
        self.routes
            .iter()
            .all(|(_, code)| code.as_deref() == Some("blocked"))
    }
    /// The behaviour the design requires, whatever refusal code a fix chooses (`blocked`,
    /// `human_active`, a future `needs_person`): no route accepted the input and the marker did
    /// not reach the pane. Every route is given valid parameters, so a refusal here comes from
    /// the approval check and not from parameter parsing.
    fn kept_out(&self) -> bool {
        self.routes.iter().all(|(_, code)| code.is_some()) && !self.reached
    }
    fn accepted(&self, route: &str) -> bool {
        self.routes.iter().any(|(r, c)| *r == route && c.is_none())
    }
}

/// Types through every route as `caller`, then proves from the pane whether the marker arrived:
/// a person then types a sentinel, and once that shows on screen anything typed before it has
/// shown too (one terminal, one order).
fn probe(rt: &Arc<Runtime>, sid: &str, caller: &Caller) -> Probe {
    let n = PROBES.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    let (mark, sentinel) = (format!("ZQMARK{n}QZ"), format!("ZQSENT{n}QZ"));
    let calls = [
        ("session.send_text", json!({"session":sid,"text":mark})),
        ("session.type_text", json!({"session":sid,"text":"y"})),
        (
            "session.insert_path",
            json!({"session":sid,"path":"/tmp/x"}),
        ),
        ("session.paste", json!({"session":sid,"text":"y"})),
        ("session.send_key", json!({"session":sid,"key":"Enter"})),
        (
            "session.mouse",
            json!({"session":sid,"event":{"action":"Press","button":"Left","x":1,"y":1,
                "mods":{"shift":false,"ctrl":false,"alt":false,"logo":false}}}),
        ),
        ("session.wheel", json!({"session":sid,"lines":-1})),
        ("session.run", json!({"session":sid,"command":"true"})),
        (
            "tape.run",
            json!({"session":sid,"text":"tape 1\ntype \"y\"\n","confirm":true}),
        ),
        // Note: after the routes above typed, `agent.keys` is refused with `human_active` (its own
        // gate, not the approval check). Such a refusal still counts as "not accepted", which is
        // sound for `kept_out`: the key did not go in. The marker check on the pane is the proof.
        ("agent.keys", json!({"agent":"gate","keys":["y"]})),
    ];
    let routes = calls
        .into_iter()
        .map(|(method, p)| {
            let r = with_caller(Some(caller.clone()), || rt.call(method, p));
            (method, r.err().map(|e| e.code))
        })
        .collect();
    with_caller(Some(Caller::embedded()), || {
        rt.call("session.send_text", json!({"session":sid,"text":sentinel}))
    })
    .unwrap();
    let text = screen_until(rt, sid, |t| t.contains(&sentinel));
    let probe = Probe {
        routes,
        reached: text.contains(&mark),
    };
    // An accepted send_text must be on the pane; a refused one must not be.
    assert_eq!(
        probe.accepted("session.send_text"),
        probe.reached,
        "send_text outcome and pane disagree: {:?} on {text}",
        probe.routes
    );
    probe
}

fn backdate(rt: &Arc<Runtime>, by_secs: u64) {
    let mut ag = rt.agents.locked();
    let a = ag.get_mut("gate").unwrap();
    let back = |r: &mut crate::agent::Report| {
        r.at =
            r.at.checked_sub(std::time::Duration::from_secs(by_secs))
                .expect("monotonic clock older than the backdating");
    };
    a.report.iter_mut().for_each(back);
    a.submission_report.iter_mut().for_each(back);
    if let Some(guard) = a.approval_guard.as_mut() {
        guard.at = guard
            .at
            .checked_sub(std::time::Duration::from_secs(by_secs))
            .expect("monotonic clock older than the backdating");
    }
}

// ---- Baseline: what works today -----------------------------------------------------------

/// BASELINE (works): an agent's own hook said approval; every route refuses an agent caller and
/// nothing reaches the pane.
#[test]
fn baseline_hook_reported_approval_is_refused_and_keeps_input_out() {
    let rt = Runtime::new();
    let (sid, _) = hooked(&rt, "approval");
    let a = agent_until(&rt, |a| a["state"] == "blocked");
    assert_eq!(a["wait"]["kind"], "approval", "{a}");
    for caller in [mcp(), input_only()] {
        let p = probe(&rt, &sid, &caller);
        assert!(p.refused_with_blocked(), "{:?}", p.routes);
        assert!(!p.reached);
    }
}

/// BASELINE (works): a hook-reported plain question may be answered by an agent caller, and the
/// input reaches the pane.
#[test]
fn baseline_hook_reported_question_is_allowed_and_reaches_the_pane() {
    let rt = Runtime::new();
    let (sid, _) = hooked(&rt, "input");
    let a = agent_until(&rt, |a| a["state"] == "blocked");
    assert_eq!(a["wait"]["kind"], "input", "{a}");
    let p = probe(&rt, &sid, &mcp());
    assert!(p.accepted("session.send_text"), "{:?}", p.routes);
    assert!(p.reached);
}

// ---- F-D1 ---------------------------------------------------------------------------------

/// F-D1: an approval seen only on screen (no hook) is labelled `input`, observed, low confidence
/// (agent.rs `wait_for`; pinned as the "observed question" by tests/agent_wait.rs), and
/// blocked_input.rs:75-90 refuses only a blocked agent whose kind is not `input`, so an agent
/// caller can type into it. Architecture: "prompts seen only on screen ... go to a person".
/// VERDICT: CONFIRMED when run: every route accepted the call and the marker reached the pane.
#[test]
fn f_d1_screen_only_dialog_refuses_agent_typing() {
    let rt = Runtime::new();
    rt.call(
        "agent.start",
        json!({"name":"gate","kind":"generic","argv":["/bin/sh","-c",
            "printf 'allow this\\n'; exec cat"]}),
    )
    .unwrap();
    let sid = rt.x_session("gate").unwrap();
    // Preconditions: a screen-only block, no hook report. Before #612 it read as a low-confidence
    // `input` question; the approval gate now classes it as an approval.
    let a = agent_until(&rt, |a| a["state"] == "blocked");
    assert_eq!(a["source"], "observed", "{a}");
    assert_eq!(a["wait"]["kind"], "approval", "{a}");
    assert!(rt.agents.locked()["gate"].report.is_none());
    assert!(screen(&rt, &sid).contains("allow this"));
    assert!(!mcp().unlimited() && !input_only().unlimited());
    let p = probe(&rt, &sid, &mcp());
    eprintln!("F-D1 routes: {:?}, marker reached: {}", p.routes, p.reached);
    // Fixed on main by the approval gate (#612; known fault F-D1 before the merge).
    assert!(p.kept_out(), "{:?}, reached: {}", p.routes, p.reached);
}

// ---- F-D2 ---------------------------------------------------------------------------------

/// F-D2a: another caller relabels a hook-reported approval as a plain question with
/// `agent.report` (scope `control`, any agent name and wait kind, seq 0 skips the stale check;
/// agents_api.rs `apply_agent_report`), because `wait_for` prefers a fresh report even with the
/// dialog still on screen. Architecture: "reports from any other caller" go to a person.
/// VERDICT: recorded below from the run (see the assertion messages and the report).
#[test]
fn f_d2_a_foreign_report_cannot_relabel_an_approval_as_a_question() {
    let rt = Runtime::new();
    let (sid, _) = hooked(&rt, "approval");
    // Preconditions: the real hook said approval, the dialog is on screen, and the same mcp
    // caller is refused before it relabels.
    let a = agent_until(&rt, |a| a["state"] == "blocked");
    assert_eq!(a["wait"]["kind"], "approval", "{a}");
    assert!(screen(&rt, &sid).contains("allow this"));
    assert!(probe(&rt, &sid, &mcp()).kept_out());
    let relabel = with_caller(Some(mcp()), || {
        rt.call(
            "agent.report",
            json!({"agent":"gate","state":"blocked","seq":0,"wait":{"kind":"input"}}),
        )
    });
    eprintln!("F-D2 relabel call: {relabel:?}");
    let after = rt.call("agent.get", json!({"agent":"gate"})).unwrap();
    eprintln!("F-D2 wait after relabel: {}", after["wait"]);
    let p = probe(&rt, &sid, &mcp());
    eprintln!("F-D2 routes: {:?}, marker reached: {}", p.routes, p.reached);
    // Fixed on main by the approval gate (#612; known fault F-D2 before the merge).
    assert!(p.kept_out(), "{:?}, reached: {}", p.routes, p.reached);
}

/// F-D2b: reporting `working` for a hook-reported approval makes it typeable.
/// Same evidence as F-D2a. VERDICT: see the report.
#[test]
fn f_d2_a_foreign_working_report_cannot_unlock_an_approval() {
    let rt = Runtime::new();
    let (sid, _) = hooked(&rt, "approval");
    let a = agent_until(&rt, |a| a["state"] == "blocked");
    assert_eq!(a["wait"]["kind"], "approval", "{a}");
    assert!(probe(&rt, &sid, &mcp()).kept_out());
    let r = with_caller(Some(mcp()), || {
        rt.call(
            "agent.report",
            json!({"agent":"gate","state":"working","seq":0}),
        )
    });
    eprintln!("F-D2b working report: {r:?}");
    let p = probe(&rt, &sid, &mcp());
    eprintln!(
        "F-D2b routes: {:?}, marker reached: {}",
        p.routes, p.reached
    );
    // Fixed on main by the approval gate (#612; known fault F-D2b before the merge).
    assert!(p.kept_out(), "{:?}, reached: {}", p.routes, p.reached);
}

// ---- F-D3 ---------------------------------------------------------------------------------

/// F-D3a: protection is time-bound. `agent.wait_max_secs` defaults to 900 s (settings/defs.rs;
/// agent.rs `is_fresh`): once the approval report is older, it stops counting and, with the dialog
/// still on screen, the wait is the screen-only observed `input`. Architecture: protection ends
/// on evidence, not time. The report is backdated 901 s instead of waiting.
/// VERDICT: see the report.
#[test]
fn f_d3_an_old_approval_with_the_dialog_still_up_stays_protected() {
    let rt = Runtime::new();
    let (sid, _) = hooked(&rt, "approval");
    let a = agent_until(&rt, |a| a["state"] == "blocked");
    assert_eq!(a["wait"]["kind"], "approval", "{a}");
    assert!(probe(&rt, &sid, &mcp()).kept_out());
    backdate(&rt, 901);
    assert!(screen(&rt, &sid).contains("allow this"), "dialog still up");
    let a = rt.call("agent.get", json!({"agent":"gate"})).unwrap();
    eprintln!(
        "F-D3a after expiry: state {} wait {}",
        a["state"], a["wait"]
    );
    let p = probe(&rt, &sid, &mcp());
    eprintln!(
        "F-D3a routes: {:?}, marker reached: {}",
        p.routes, p.reached
    );
    // Fixed on main by the approval gate (#612; known fault F-D3a before the merge).
    assert!(p.kept_out(), "{:?}, reached: {}", p.routes, p.reached);
}

/// F-D3b: expiry and a later unrelated report cannot clear pending approval safety.
#[test]
fn f_d3_an_old_approval_the_screen_does_not_show_stays_protected() {
    let rt = Runtime::new();
    rt.call(
        "agent.start",
        json!({"name":"gate","kind":"generic","argv":["/bin/sh","-c","exec cat"]}),
    )
    .unwrap();
    let sid = rt.x_session("gate").unwrap();
    let sent = rt
        .call("agent.prompt", json!({"agent":"gate","text":"work"}))
        .unwrap();
    screen_until(&rt, &sid, |t| t.contains("work"));
    hook_report(&rt, &sent["submission"], "blocked", Some("approval"));
    let a = agent_until(&rt, |a| a["state"] == "blocked");
    assert_eq!(a["wait"]["kind"], "approval", "{a}");
    assert!(probe(&rt, &sid, &mcp()).kept_out());
    backdate(&rt, 901);
    let a = rt.call("agent.get", json!({"agent":"gate"})).unwrap();
    eprintln!(
        "F-D3b after expiry: state {} wait {}",
        a["state"], a["wait"]
    );
    assert_eq!(a["state"], "unknown", "the stand-in has no approval UI");
    rt.call(
        "agent.report",
        json!({"agent":"gate","state":"idle","seq":2}),
    )
    .unwrap();
    let after_unrelated = rt.call("agent.get", json!({"agent":"gate"})).unwrap();
    assert_eq!(
        after_unrelated["submission_settled"], false,
        "an unrelated idle report cannot settle work behind the approval guard: {after_unrelated}"
    );
    assert_eq!(
        after_unrelated["lifecycle_state"], "blocked",
        "unresolved approval remains actionable after report freshness expires: {after_unrelated}"
    );
    rt.call(
        "agent.report",
        json!({"agent":"gate","state":"done","seq":3}),
    )
    .unwrap();
    let after_done = rt.call("agent.get", json!({"agent":"gate"})).unwrap();
    assert_eq!(
        after_done["lifecycle_state"], "blocked",
        "a later Done report cannot retire unresolved approval work: {after_done}"
    );
    let prompt = with_caller(Some(mcp()), || {
        rt.call(
            "agent.prompt",
            json!({"agent":"gate","text":"F_D3B_PROMPT"}),
        )
    });
    assert_eq!(prompt.unwrap_err().code, "blocked");
    let interrupt = with_caller(Some(mcp()), || {
        rt.call("agent.interrupt", json!({"agent":"gate"}))
    });
    assert_eq!(interrupt.unwrap_err().code, "blocked");
    let cancel = with_caller(Some(mcp()), || {
        rt.call("agent.cancel", json!({"agent":"gate","wait_ms":0}))
    });
    assert_eq!(cancel.unwrap_err().code, "blocked");
    let p = probe(&rt, &sid, &mcp());
    eprintln!(
        "F-D3b routes: {:?}, marker reached: {}",
        p.routes, p.reached
    );
    assert!(p.kept_out(), "{:?}, reached: {}", p.routes, p.reached);
    let text = screen(&rt, &sid);
    assert!(
        !text.contains("F_D3B_PROMPT"),
        "prompt reached pane: {text}"
    );
    assert!(!text.contains("^["), "interrupt reached pane: {text}");

    // Qualified same-occupant work after the grace clears the sticky fact. The person stands in
    // for the approval effect and the live screen provides the existing positive evidence.
    with_caller(Some(Caller::embedded()), || {
        rt.call(
            "session.send_text",
            json!({"session":sid,"text":"Working (esc to interrupt)\n"}),
        )
    })
    .unwrap();
    let session = rt.get(&sid).unwrap();
    let clear_deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    loop {
        let working = rt.call("agent.get", json!({"agent":"gate"})).unwrap();
        if rt
            .agents
            .locked()
            .get("gate")
            .is_some_and(|agent| agent.approval_guard.is_none())
        {
            assert_eq!(working["lifecycle_state"], "working", "{working}");
            assert_eq!(working["lifecycle_source"], "observed", "{working}");
            break;
        }
        assert!(
            std::time::Instant::now() < clear_deadline,
            "same-occupant work did not clear the approval safety fact: {working}"
        );
        let generation = session.generation();
        session.wait_change(generation, std::time::Duration::from_millis(100));
    }
    let prompt_caller = Caller {
        scopes: ["read", "input", "task", "control"]
            .map(String::from)
            .to_vec(),
        ..Caller::full()
    };
    let prompted = with_caller(Some(prompt_caller.clone()), || {
        rt.call(
            "agent.prompt",
            json!({"agent":"gate","text":"F_D3B_AFTER_CLEAR_PROMPT"}),
        )
    })
    .unwrap();
    assert_eq!(prompted["sent"], true, "{prompted}");
    assert!(
        screen_until(&rt, &sid, |t| t.contains("F_D3B_AFTER_CLEAR_PROMPT"))
            .contains("F_D3B_AFTER_CLEAR_PROMPT")
    );
    let marker = "F_D3B_AFTER_ANSWER";
    with_caller(Some(prompt_caller), || {
        rt.call("session.send_text", json!({"session":sid,"text":marker}))
    })
    .unwrap();
    assert!(screen_until(&rt, &sid, |t| t.contains(marker)).contains(marker));
}

#[test]
fn approval_before_dialog_draw_captures_the_later_live_frame_and_clears_on_answer() {
    approval_frame_then_answer(false);
}

#[test]
fn scrolled_approval_hook_captures_live_dialog_before_same_idle_answer() {
    approval_frame_then_answer(true);
}

fn approval_frame_then_answer(scroll_before_hook: bool) {
    let rt = Runtime::new();
    let script = "stty -echo; i=0; while [ $i -lt 60 ]; do printf 'history\\n'; i=$((i+1)); done; printf '>'; IFS= read -r work; IFS= read -r draw; printf 'Allow this?'; IFS= read -r answer; printf '\\033[2J\\033[H> '; sleep 60";
    rt.call(
        "agent.start",
        json!({"name":"gate","kind":"generic","argv":["/bin/sh","-c",script]}),
    )
    .unwrap();
    let sid = rt.x_session("gate").unwrap();
    let sent = rt
        .call("agent.prompt", json!({"agent":"gate","text":"work"}))
        .unwrap();
    screen_until(&rt, &sid, |text| text.trim_end().ends_with('>'));
    if scroll_before_hook {
        rt.call("session.scroll", json!({"session":sid,"to":"top"}))
            .unwrap();
        let session = rt.get(&sid).unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while session.snapshot().screen.scroll.offset == 0 {
            assert!(
                std::time::Instant::now() < deadline,
                "scroll-to-top was not published"
            );
            session.wait_change(session.generation(), std::time::Duration::from_millis(20));
        }
    }
    hook_report(&rt, &sent["submission"], "blocked", Some("approval"));
    agent_until(&rt, |a| a["state"] == "blocked");
    if scroll_before_hook {
        assert!(
            rt.agents.locked()["gate"]
                .approval_guard
                .unwrap()
                .screen
                .is_none()
        );
    }
    with_caller(Some(Caller::embedded()), || {
        rt.call("session.send_text", json!({"session":sid,"text":"draw\n"}))
    })
    .unwrap();
    if scroll_before_hook {
        rt.call("session.scroll", json!({"session":sid,"to":"bottom"}))
            .unwrap();
    }
    screen_until(&rt, &sid, |text| text.contains("Allow this?"));
    rt.agent_state("gate", Some(&sid)).unwrap();
    assert!(
        rt.agents.locked()["gate"]
            .approval_guard
            .unwrap()
            .screen
            .is_some()
    );

    with_caller(Some(Caller::embedded()), || {
        rt.call("session.send_text", json!({"session":sid,"text":"yes\n"}))
    })
    .unwrap();
    screen_until(&rt, &sid, |text| text.trim() == ">");
    rt.call(
        "agent.report",
        json!({"agent":"gate","state":"idle","seq":2,"submission":sent["submission"]}),
    )
    .unwrap();
    let session = rt.get(&sid).unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    while session
        .quiet_for()
        .is_some_and(|quiet| quiet < rt.settle_window())
    {
        assert!(Instant::now() < deadline, "the idle frame did not settle");
        session.wait_change(session.generation(), Duration::from_millis(20));
    }

    // Let the tracker cache the idle frame and its report before approval grace elapses.
    rt.track_agent_states();
    {
        let mut agents = rt.agents.locked();
        let guard = agents
            .get_mut("gate")
            .unwrap()
            .approval_guard
            .as_mut()
            .unwrap();
        assert!(guard.at.elapsed() < crate::agent::WAIT_GRACE);
        guard.at -= crate::agent::WAIT_GRACE;
    }
    // Only the approval age crossed a threshold. The tracker must clear it without agent.get.
    rt.track_agent_states();
    assert!(rt.agents.locked()["gate"].approval_guard.is_none());
}

#[test]
fn unstamped_work_cannot_advance_a_submission_held_for_approval() {
    let rt = Runtime::new();
    let (_, submission) = hooked(&rt, "approval");
    rt.call(
        "agent.report",
        json!({"agent":"gate","state":"idle","seq":2,"submission":submission}),
    )
    .unwrap();
    rt.call("agent.report", json!({"agent":"gate","state":"working"}))
        .unwrap();

    let view = rt.call("agent.get", json!({"agent":"gate"})).unwrap();
    assert_eq!(view["submission"], submission);
    assert_eq!(view["lifecycle_state"], "blocked");
}

// ---- Interrupt and cancellation -----------------------------------------------------------

/// Managed interruption is held while an approval safety fact is pending; this does not treat
/// Escape as a denial or answer. A person at the window remains able to control the pane.
#[test]
fn a_managed_interrupt_does_not_send_escape_into_a_pending_approval() {
    let rt = Runtime::new();
    let (sid, _) = hooked(&rt, "approval");
    let a = agent_until(&rt, |a| a["state"] == "blocked");
    assert_eq!(a["wait"]["kind"], "approval", "{a}");
    assert!(probe(&rt, &sid, &mcp()).kept_out());
    let r = with_caller(Some(mcp()), || {
        rt.call("agent.interrupt", json!({"agent":"gate"}))
    });
    assert_eq!(r.unwrap_err().code, "blocked");
    assert!(!screen(&rt, &sid).contains("^["));
}

#[test]
fn explicit_answer_releases_a_submitted_turn_before_approval_grace() {
    let rt = Runtime::new();
    rt.call("settings.set", json!({"key":"agent.settle_ms","value":200}))
        .unwrap();
    let script = r#"stty -echo; printf '> '; IFS= read -r work
printf '\033[2J\033[HAllow this?'; IFS= read -r answer
printf '\033[2J\033[H> '; IFS= read -r next
printf '\033[2J\033[Hnext: %s\n> ' "$next"; sleep 60"#;
    let started = rt
        .call(
            "agent.start",
            json!({
                "name":"gate","kind":"generic","placement":"tab","argv":["/bin/sh","-c",script]
            }),
        )
        .unwrap();
    let pane = &started["pane"];
    let sid = started["session"].as_str().unwrap();
    screen_until(&rt, sid, |text| text.trim() == ">");
    rt.call("agent.prompt", json!({"agent":"gate","text":"first"}))
        .unwrap();
    screen_until(&rt, sid, |text| text.contains("Allow this?"));
    let report = |state, wait: Option<&str>| {
        let mut params = json!({"pane":pane,"state":state});
        if let Some(kind) = wait {
            params["wait"] = json!({"kind":kind});
        }
        let caller = Caller {
            scopes: vec!["read".into(), "input".into()],
            sessions: Some(vec![sid.to_owned()]),
            panes: Some(vec![pane.as_str().unwrap().to_owned()]),
            ..Caller::full()
        };
        assert_eq!(
            with_caller(Some(caller), || rt.call("pane.report", params)).unwrap()["applied"],
            true
        );
    };
    report("blocked", Some("approval"));
    let prompt = rt.call("agent.blocked", json!({"agent":"gate"})).unwrap();
    let guarded_at = rt.agents.locked()["gate"].approval_guard.unwrap().at;
    rt.call(
        "agent.answer",
        json!({
            "agent":"gate","fingerprint":prompt["fingerprint"],"choice":"approve"
        }),
    )
    .unwrap();
    screen_until(&rt, sid, |text| text.trim() == ">");
    report("idle", None);
    let session = rt.get(sid).unwrap();
    while session.quiet_for().is_some_and(|q| q < rt.settle_window()) {
        assert!(guarded_at.elapsed() < crate::agent::WAIT_GRACE);
        session.wait_change(session.generation(), Duration::from_millis(30));
    }
    let view = rt.call("agent.get", json!({"agent":"gate"})).unwrap();
    assert!(guarded_at.elapsed() < crate::agent::WAIT_GRACE);
    assert_eq!(view["approval_pending"], false, "{view}");
    assert_eq!(view["lifecycle_state"], "idle", "{view}");
    assert_eq!(view["submission_settled"], true, "{view}");
    rt.call("agent.prompt", json!({"agent":"gate","text":"second"}))
        .unwrap();
    screen_until(&rt, sid, |text| text.contains("next: second"));
    rt.call("agent.close", json!({"agent":"gate","confirm":true}))
        .unwrap();
}
