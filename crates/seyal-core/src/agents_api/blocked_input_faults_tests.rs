//! Fault tests for the approval rule of `docs/design/agent-architecture.md` ("Approvals"):
//! an agent caller may type into a waiting pane only when that pane's own hook reported a plain
//! question; everything else goes to a person; protection ends on evidence, not time.
//!
//! These tests PIN the faults, they do not fix them. F-D1, F-D2 and F-D3a were fixed on main by
//! #612 (the strict markers caught it when main was merged) and are now plain guard tests. A
//! confirmed fault (F-D3b) runs its desired-behaviour assertion inside [`known_fault`]: while the fault exists the assertion fails and the test
//! passes (printing `SEYAL-KNOWN-FAULT <id>`); once a fix lands the wrapper panics so it is
//! removed together with its entry in the architecture doc. Setup and preconditions (the agent
//! really awaits approval, the caller really is an agent-scope caller, the dialog is really on
//! screen) are plain asserts outside the wrapper. Every outcome is checked against the pane: a
//! marker typed through a route either shows on the stand-in's screen or it does not, so an
//! accepted call is shown to have reached the pane and a refusal to have kept it out.

use super::*;
use crate::access::{Caller, with_caller};
use crate::runtime::screen_text;
use std::panic::{AssertUnwindSafe, catch_unwind};

/// Strict expected-failure for a confirmed fault (see the module docs).
fn known_fault(id: &str, reason: &str, desired: impl FnOnce()) {
    match catch_unwind(AssertUnwindSafe(desired)) {
        Err(payload) => {
            let observed = payload
                .downcast_ref::<String>()
                .cloned()
                .or_else(|| payload.downcast_ref::<&str>().map(|s| s.to_string()))
                .unwrap_or_default();
            let observed = observed.lines().next().unwrap_or_default();
            eprintln!("SEYAL-KNOWN-FAULT {id}: {reason} | observed: {observed}");
        }
        Ok(()) => panic!(
            "known fault {id} now passes: remove the known_fault wrapper and its entry in docs/design/agent-architecture.md"
        ),
    }
}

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

/// F-D1: an approval seen only on screen (no hook) must refuse agent typing.
/// FIXED by #612 (now a plain guard). Before, a screen-only block was labelled `input` (an
/// observed question) and blocked_input.rs let an agent caller type into it. Now `wait_for`
/// gives a screen-only block the rule's own kind, and a rule that declares none is an
/// `approval` (agent.rs:441-462, `screen_wait.unwrap_or(WaitKind::Approval)`), which
/// `approval_pending` (blocked_input.rs:71-83) refuses on every route. Low confidence, observed.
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
    // Preconditions: a screen-only block, no hook report, observed approval label, low confidence.
    let a = agent_until(&rt, |a| a["state"] == "blocked");
    assert_eq!(a["source"], "observed", "{a}");
    assert_eq!(a["wait"]["kind"], "approval", "{a}");
    assert_eq!(a["wait"]["confidence"], "low", "{a}");
    assert!(rt.agents.locked()["gate"].report.is_none());
    assert!(screen(&rt, &sid).contains("allow this"));
    assert!(!mcp().unlimited() && !input_only().unlimited());
    let p = probe(&rt, &sid, &mcp());
    assert!(p.kept_out(), "{:?}, reached: {}", p.routes, p.reached);
}

// ---- F-D2 ---------------------------------------------------------------------------------

/// F-D2a: another caller relabels a hook-reported approval as a plain question with
/// `agent.report` (scope `control`, any agent name and wait kind, seq 0 skips the stale check;
/// agents_api.rs `apply_agent_report`), because `wait_for` prefers a fresh report even with the
/// dialog still on screen. Architecture: "reports from any other caller" go to a person.
/// FIXED by #612 (now a plain guard): `agent.report` accepts a state only from the agent's own
/// token or pane, or a person at the window; any other caller is refused `denied`, `seq` 0
/// included (agents_api.rs:907-919, FXR-06).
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
    assert_eq!(relabel.unwrap_err().code, "denied");
    let after = rt.call("agent.get", json!({"agent":"gate"})).unwrap();
    assert_eq!(after["wait"]["kind"], "approval", "{after}");
    let p = probe(&rt, &sid, &mcp());
    assert!(p.kept_out(), "{:?}, reached: {}", p.routes, p.reached);
}

/// F-D2b: reporting `working` for a hook-reported approval makes it typeable.
/// FIXED by #612 like F-D2a (agents_api.rs:907-919): the foreign `working` report is `denied`.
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
    assert_eq!(r.unwrap_err().code, "denied");
    let p = probe(&rt, &sid, &mcp());
    assert!(p.kept_out(), "{:?}, reached: {}", p.routes, p.reached);
}

// ---- F-D3 ---------------------------------------------------------------------------------

/// F-D3a: protection is time-bound. `agent.wait_max_secs` defaults to 900 s (settings/defs.rs;
/// agent.rs `is_fresh`): once the approval report is older, it stops counting and, with the dialog
/// still on screen, the wait is the screen-only observed one. Architecture: protection ends
/// on evidence, not time. The report is backdated 901 s instead of waiting.
/// FIXED by #612 for a dialog that is still up (now a plain guard). The report's own expiry is
/// unchanged and still time-bound (agent.rs:287-300 `is_fresh`); what changed is that the screen
/// now reads the dialog as an observed `approval` (agent.rs:460, see F-D1), so the protection
/// continues for as long as the dialog is visible. It is not a general evidence-based expiry:
/// F-D3b shows the case with no visible dialog.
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
    assert_eq!(a["state"], "blocked", "{a}");
    assert_eq!(a["wait"]["kind"], "approval", "{a}");
    assert_eq!(a["wait"]["source"], "observed", "{a}");
    let p = probe(&rt, &sid, &mcp());
    assert!(p.kept_out(), "{:?}, reached: {}", p.routes, p.reached);
}

/// F-D3b: the same expiry when the screen no longer matches a rule: nothing is pending at all.
/// The stand-in draws no recognisable dialog (the screen shows only the prompt echo).
/// VERDICT: still CONFIRMED on main after #612: `is_fresh` (agent.rs:287-300) still drops the
/// hook's approval after `agent.wait_max_secs`, and with nothing recognisable on screen no wait
/// is left (state `unknown`).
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
    let p = probe(&rt, &sid, &mcp());
    eprintln!(
        "F-D3b routes: {:?}, marker reached: {}",
        p.routes, p.reached
    );
    known_fault(
        "F-D3b",
        "after 15 minutes an unrecognised dialog is no longer pending and typing is allowed",
        || {
            assert!(p.kept_out(), "{:?}, reached: {}", p.routes, p.reached);
        },
    );
}

// ---- Observation: agent.interrupt / agent.cancel -----------------------------------------

/// OBSERVATION (not one of the three faults): `agent.interrupt` sends Escape (`hard`: Ctrl-C)
/// into the pane through `interrupt_session` and goes through neither `refuse_blocked_input` nor
/// `agent.prompt`'s refusal, so a managed caller can interrupt an agent waiting on approval.
/// This pins the CURRENT behaviour with a plain passing test. The architecture leaves open
/// whether a lead may cancel a child waiting for approval; whether Escape declines an approval
/// is unverified, so this test makes no claim about the effect on the agent, only that the key
/// reaches the pane (the terminal echoes it as `^[`).
#[test]
fn pins_current_behaviour_interrupt_reaches_a_pane_awaiting_approval() {
    let rt = Runtime::new();
    let (sid, _) = hooked(&rt, "approval");
    let a = agent_until(&rt, |a| a["state"] == "blocked");
    assert_eq!(a["wait"]["kind"], "approval", "{a}");
    assert!(probe(&rt, &sid, &mcp()).kept_out());
    let r = with_caller(Some(mcp()), || {
        rt.call("agent.interrupt", json!({"agent":"gate"}))
    });
    eprintln!("interrupt as mcp caller: {r:?}");
    r.expect("agent.interrupt is not held to the approval check today");
    screen_until(&rt, &sid, |t| t.contains("^["));
}
