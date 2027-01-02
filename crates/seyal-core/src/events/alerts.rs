//! Alerts for a person at a client (ACT-026, ACT-027, ACT-028): when an agent finishes or asks
//! for approval, core decides whether anyone should be told and how, and emits one `alert.new`
//! event with everything a client needs to draw it, sound it and focus its target. Policy lives
//! here so every client agrees: muted agents and sub-agents are quiet, an agent in a tab a client
//! is looking at is quiet, a repeat of the same news is dropped, and what was not seen stays
//! unread until acknowledged. (Outbound notices to other devices are `notify.*`.)

use crate::sync::LockExt;
use std::{
    collections::{HashMap, HashSet, VecDeque},
    sync::Arc,
};

use serde::Deserialize;
use serde_json::{Value, json};

use crate::platform::clip;
use crate::platform::now_ms;
use crate::{
    proto::Event,
    runtime::{ActionSpec, CallResult, Runtime, err, params},
};

/// A hook that reports an approval does so the moment the request is made, often before the
/// person could have looked up, and the answer may follow at once. Alerts and outbound notices
/// for it wait `WAIT_GRACE` and are dropped if the agent has moved on by then (a screen that
/// shows work ends the wait). The state itself (header, `agent.state`) is not delayed.
use crate::agent::WAIT_GRACE as APPROVAL_GRACE;
const MAX_ALERTS: usize = 100;
const MAX_MUTED: usize = 64;
const MAX_CLIENTS: usize = 32;
/// Last-news entries kept before those of closed agents and past requests are dropped.
const MAX_LAST: usize = 256;

pub const SPECS: &[ActionSpec] = &[
    ActionSpec {
        name: "alert.list",
        description: "Recent alerts for people (an agent finished a turn or exited, failed, or needs approval; kind is request, done, turn or failed), unread first-class; each names the pane, tab, session and agent to focus on click",
        scope: "read",
        params: "{unread?, limit?}",
    },
    ActionSpec {
        name: "alert.ack",
        description: "Mark alerts as seen: one id, every alert of an agent or tab, or all",
        scope: "control",
        params: "{id?, agent?, tab?, all?}",
    },
    ActionSpec {
        name: "alert.mute",
        description: "Silence (or un-silence) alerts from one agent; they still appear in alert.list as muted",
        scope: "control",
        params: "{agent, muted}",
    },
    ActionSpec {
        name: "alert.focus",
        description: "A client reports the tab it is showing (or null when it is not looking); alerts for agents in that tab are not raised",
        scope: "control",
        params: "{client, tab?}",
    },
    ActionSpec {
        name: "alert.tabs",
        description: "Per tab, the agents in it and their combined state (blocked beats working beats done beats idle), each with a text and shape indicator, never colour alone",
        scope: "read",
        params: "{}",
    },
    ActionSpec {
        name: "alert.config",
        description: "The alert policy in force (channel, delay, position, sounds, sub-agent rule), the muted agents and how many alerts each rule has held back",
        scope: "read",
        params: "{}",
    },
];

#[derive(Default)]
pub struct Store {
    list: VecDeque<Value>,
    next: u64,
    muted: Vec<String>,
    /// Client (window) id -> the tab it is showing.
    focus: HashMap<String, Focus>,
    /// The kind last raised per agent, until it moves to another state.
    last: HashMap<String, String>,
    held: HashMap<&'static str, u64>,
    /// Reported approvals waiting out `APPROVAL_GRACE`, by agent.
    pending: HashMap<String, (std::time::Instant, Event)>,
}

/// How long a window's focus outlives its connection: long enough for a window that lost its
/// link to come back, short enough that one that ended does not silence a tab (#536).
const FOCUS_GRACE: std::time::Duration = std::time::Duration::from_secs(20);

struct Focus {
    tab: String,
    /// The connection that reported it.
    conn: Option<String>,
    /// When that connection closed; `None` while it is open.
    lost: Option<std::time::Instant>,
}

impl Focus {
    fn holds(&self, now: std::time::Instant) -> bool {
        self.lost
            .is_none_or(|t| now.saturating_duration_since(t) < FOCUS_GRACE)
    }
}

impl Store {
    /// Whether some window is (or was just now) showing `tab`.
    fn in_view(&self, tab: &str, now: std::time::Instant) -> bool {
        self.focus.values().any(|f| f.tab == tab && f.holds(now))
    }

    pub fn is_muted(&self, agent: &str) -> bool {
        self.muted.iter().any(|m| m == agent)
    }
}

pub(crate) fn handles(m: &str) -> bool {
    SPECS.iter().any(|s| s.name == m)
}

/// A window's socket closed: the focus it reported lapses after `FOCUS_GRACE` unless the same
/// client reports again (#536).
pub(crate) fn forget_connection(rt: &Arc<Runtime>, conn: &str) {
    let now = std::time::Instant::now();
    for f in rt.alerts.locked().focus.values_mut() {
        if f.conn.as_deref() == Some(conn) {
            f.lost.get_or_insert(now);
        }
    }
}

pub(crate) fn call(rt: &Arc<Runtime>, m: &str, p: Value) -> Option<CallResult> {
    handles(m).then(|| dispatch(rt, m, p))
}

#[derive(Deserialize, Default)]
struct A {
    id: Option<String>,
    agent: Option<String>,
    tab: Option<String>,
    #[serde(default)]
    all: bool,
    #[serde(default)]
    unread: bool,
    limit: Option<usize>,
    muted: Option<bool>,
    client: Option<String>,
}

fn dispatch(rt: &Arc<Runtime>, m: &str, p: Value) -> CallResult {
    let a: A = params(p)?;
    let mut st = rt.alerts.locked();
    match m {
        "alert.list" => {
            let n = a.limit.unwrap_or(50).min(MAX_ALERTS);
            let items: Vec<&Value> = st
                .list
                .iter()
                .rev()
                .filter(|x| !a.unread || x["unread"] == true)
                .take(n)
                .collect();
            let unread = st.list.iter().filter(|x| x["unread"] == true).count();
            Ok(json!({"alerts": items, "unread": unread}))
        }
        "alert.ack" => {
            if [a.id.is_some(), a.agent.is_some(), a.tab.is_some(), a.all]
                .iter()
                .filter(|x| **x)
                .count()
                != 1
            {
                return Err(err(
                    "invalid_params",
                    "give exactly one of id, agent, tab or all",
                ));
            }
            let mut n = 0;
            let mut cleared = Vec::new();
            for x in st.list.iter_mut().filter(|x| x["unread"] == true) {
                let hit = a.all
                    || a.id.as_deref().is_some_and(|i| x["id"] == i)
                    || a.agent.as_deref().is_some_and(|i| x["agent"] == i)
                    || a.tab.as_deref().is_some_and(|i| x["tab"] == i);
                if hit {
                    x["unread"] = json!(false);
                    cleared.push(x["id"].clone());
                    n += 1;
                }
            }
            if a.id.is_some()
                && n == 0
                && !st
                    .list
                    .iter()
                    .any(|x| Some(x["id"].as_str()) == Some(a.id.as_deref()))
            {
                return Err(err("not_found", "no such alert"));
            }
            drop(st);
            if n > 0 {
                rt.emit("alert.cleared", json!({"ids": cleared}));
            }
            Ok(json!({"acked": n}))
        }
        "alert.mute" => {
            let agent = a
                .agent
                .ok_or_else(|| err("invalid_params", "missing agent"))?;
            if !crate::agent::valid_name(&agent) {
                return Err(err("invalid_params", "not an agent name"));
            }
            if a.muted.unwrap_or(true) {
                if !st.muted.contains(&agent) {
                    if st.muted.len() >= MAX_MUTED {
                        return Err(err("busy", format!("at most {MAX_MUTED} muted agents")));
                    }
                    st.muted.push(agent.clone());
                }
            } else {
                st.muted.retain(|x| x != &agent);
            }
            Ok(json!({"agent": agent, "muted": st.muted.contains(&agent)}))
        }
        "alert.focus" => {
            let client = a
                .client
                .ok_or_else(|| err("invalid_params", "missing client"))?;
            if client.is_empty() || client.len() > 64 || client.chars().any(char::is_control) {
                return Err(err(
                    "invalid_params",
                    "client is 1..64 characters without controls",
                ));
            }
            match a.tab {
                Some(tab) => {
                    let now = std::time::Instant::now();
                    st.focus.retain(|_, f| f.holds(now));
                    if !st.focus.contains_key(&client) && st.focus.len() >= MAX_CLIENTS {
                        return Err(err("busy", "too many focused clients"));
                    }
                    let conn = crate::runtime::state::current_ctx()
                        .and_then(|c| c["client"].as_str().map(String::from));
                    let focus = Focus {
                        tab: tab.clone(),
                        conn,
                        lost: None,
                    };
                    st.focus.insert(client, focus);
                    // Looking at a tab is seeing what it raised.
                    drop(st);
                    dispatch(rt, "alert.ack", json!({"tab": tab})).map(|_| json!({"focused": true}))
                }
                None => {
                    st.focus.remove(&client);
                    Ok(json!({"focused": false}))
                }
            }
        }
        "alert.tabs" => {
            drop(st);
            let rank = |s: &str| match s {
                "blocked" => 5,
                "failed" => 4,
                "working" => 3,
                "done" => 2,
                "idle" => 1,
                _ => 0,
            };
            let agents: Vec<(String, Option<String>, String)> = rt
                .agents
                .locked()
                .values()
                .map(|a| {
                    (
                        a.name.clone(),
                        a.pane.clone(),
                        a.last_state.to_string_lower().to_string(),
                    )
                })
                .collect();
            let model = rt.model.locked();
            let mut tabs: std::collections::BTreeMap<String, Vec<(String, String)>> =
                Default::default();
            for (name, pane, state) in agents {
                if let Some(t) = pane.and_then(|p| model.tab_id_of_pane(&p)) {
                    tabs.entry(t).or_default().push((name, state));
                }
            }
            drop(model);
            let muted = rt.alerts.locked().muted.clone();
            let out: Vec<Value> = tabs
                .into_iter()
                .map(|(tab, mut list)| {
                    list.sort();
                    let state = list.iter().map(|x| x.1.as_str()).max_by_key(|s| rank(s)).unwrap_or("unknown").to_string();
                    json!({"tab": tab, "state": state, "indicator": crate::activity::indicator(rt, &state),
                        "agents": list.iter().map(|(n, s)| json!({"agent": n, "state": s, "muted": muted.contains(n)})).collect::<Vec<_>>(),
                        "blocked": list.iter().filter(|x| x.1 == "blocked").count()})
                })
                .collect();
            Ok(json!(out))
        }
        _ => {
            // alert.config
            let held = &st.held;
            let held = json!({"channel_off": held.get("channel_off"), "muted": held.get("muted"),
                "subagent": held.get("subagent"), "focused": held.get("focused"), "duplicate": held.get("duplicate")});
            let muted = st.muted.clone();
            drop(st);
            let setting = |k: &str| rt.settings.locked().get(k);
            Ok(
                json!({"channel": setting("notify.channel"), "delay_ms": setting("notify.delay_ms"),
                "position": setting("notify.position"), "sound_done": setting("notify.sound_done"),
                "sound_request": setting("notify.sound_request"), "subagents": setting("notify.subagents"),
                "muted": muted, "held_back": held}),
            )
        }
    }
}

/// An `agent.state` that reports an approval the agent's hook announced.
pub(crate) fn is_early_approval(ev: &Event) -> bool {
    ev.kind == "agent.state"
        && ev.data["state"] == "blocked"
        && ev.data["wait"]["kind"] == "approval"
        && ev.data["wait"]["source"] == "reported"
}

/// Ordinary news from a snoozed agent is quiet until the deadline.
pub(super) fn is_snoozed_news(rt: &Runtime, ev: &Event) -> bool {
    if ev.kind != "agent.state"
        || !matches!(ev.data["state"].as_str(), Some("done" | "failed" | "idle"))
    {
        return false;
    }
    let (Some(agent), Some(session)) = (ev.data["agent"].as_str(), ev.data["session"].as_str())
    else {
        return false;
    };
    rt.x_per_of(agent, session, |per| per.snoozed_until)
        .flatten()
        .is_some_and(|until| until > now_ms())
}

/// Called for every event: raises an alert when the policy says someone should hear of it. A
/// reported approval waits out `APPROVAL_GRACE` first (see `release_due`).
pub(crate) fn on_event(rt: &Runtime, ev: &Event) {
    if ev.kind == "agent.state"
        && let Some(agent) = ev.data["agent"].as_str()
    {
        let mut st = rt.alerts.locked();
        if is_early_approval(ev) {
            st.pending
                .insert(agent.to_string(), (std::time::Instant::now(), ev.clone()));
            return;
        }
        st.pending.remove(agent);
    }
    raise(rt, ev);
}

/// Delivers the approvals whose grace is over and whose agent is still waiting for one. Called
/// from the supervisor tick.
pub(crate) fn release_due(rt: &Runtime) {
    let due: Vec<Event> = {
        let mut st = rt.alerts.locked();
        let names: Vec<String> = st
            .pending
            .iter()
            .filter(|(_, (at, _))| at.elapsed() >= APPROVAL_GRACE)
            .map(|(n, _)| n.clone())
            .collect();
        names
            .iter()
            .filter_map(|n| st.pending.remove(n).map(|p| p.1))
            .collect()
    };
    for ev in due {
        // Look again now: a quick answer leaves nothing else to trigger a new look.
        if let Some(n) = ev.data["agent"].as_str() {
            let _ = rt.agent_json(n, false, None);
        }
        let still = ev.data["agent"].as_str().is_some_and(|n| {
            rt.agents.locked().get(n).is_some_and(|a| {
                a.last_state == crate::agent::State::Blocked
                    && a.last_wait == Some(crate::agent::WaitKind::Approval)
            })
        });
        if still {
            crate::events::notify::deliver(rt, &ev);
            raise(rt, &ev);
        }
    }
}

/// Drops the last kind of agents and requests that are gone once `last` holds `MAX_LAST` entries,
/// so it is bounded by what is open. The other tables are read without holding the alert lock.
fn forget_past_news(rt: &Runtime) {
    if rt.alerts.locked().last.len() < MAX_LAST {
        return;
    }
    let mut open: HashSet<String> = rt.agents.locked().keys().cloned().collect();
    open.extend(rt.requests.locked().items.keys().cloned());
    rt.alerts.locked().last.retain(|key, _| open.contains(key));
}

fn raise(rt: &Runtime, ev: &Event) {
    let (kind, agent, line, request) = match ev.kind.as_str() {
        "agent.state" => {
            let Some(agent) = ev.data["agent"].as_str() else {
                return;
            };
            let kind = match ev.data["state"].as_str() {
                Some("blocked") => "request",
                Some("done") => "done",
                Some("failed") => "failed",
                // The end of a real turn is news, though the agent is only idle (its state does
                // not change; see `agents_api::turn_ended`).
                Some("idle") if ev.data["turn_finished"] == true => "turn",
                _ => {
                    // Any other state ends the previous news, so the next blocked/done is new.
                    rt.alerts.locked().last.remove(agent);
                    return;
                }
            };
            (
                kind,
                Some(agent.to_string()),
                format!(
                    "{agent} {}",
                    match kind {
                        "done" | "turn" => "finished",
                        "failed" => "failed",
                        _ => "needs you",
                    }
                ),
                None,
            )
        }
        "request.created" => {
            let Some(id) = ev.data["id"].as_str() else {
                return;
            };
            let rq = rt.requests.locked();
            let Some(r) = rq.items.get(id) else { return };
            if r.kind != "approve" {
                return;
            }
            (
                "request",
                r.agent.clone(),
                r.title.clone(),
                Some(id.to_string()),
            )
        }
        _ => return,
    };
    let setting = |k: &str| rt.settings.locked().get(k);
    let channel = setting("notify.channel")
        .and_then(|v| v.as_str().map(String::from))
        .unwrap_or_default();
    let (pane, session, parent) = match &agent {
        Some(n) => rt
            .agents
            .locked()
            .get(n)
            .map(|a| (a.pane.clone(), Some(a.session.clone()), a.parent.clone()))
            .unwrap_or_default(),
        None => (None, None, None),
    };
    let tab = pane
        .as_deref()
        .and_then(|p| rt.model.locked().tab_id_of_pane(p));
    // An agent that is not in the layout has no pane, as in 1.0.0; the id held for it is the
    // additive `held_pane`.
    let held_pane = match (&pane, &session) {
        (Some(p), Some(s)) if tab.is_none() => {
            let model = rt.model.locked();
            (model.reserved_pane(s) == Some(p.as_str())).then(|| p.clone())
        }
        _ => None,
    };
    let pane = if held_pane.is_some() { None } else { pane };
    let subagents = setting("notify.subagents")
        .and_then(|v| v.as_str().map(String::from))
        .unwrap_or_default();
    let snoozed = is_snoozed_news(rt, ev);
    forget_past_news(rt);
    let mut st = rt.alerts.locked();
    // News about an agent repeats by agent; each approval request is its own news.
    let key = match (&request, &agent) {
        (Some(r), _) => r.clone(),
        (None, Some(a)) => a.clone(),
        (None, None) => String::new(),
    };
    let hold = if channel == "off" {
        Some("channel_off")
    } else if snoozed {
        Some("snoozed")
    } else if agent.as_ref().is_some_and(|a| st.muted.contains(a)) {
        Some("muted")
    } else if parent.is_some() && subagents != "show" {
        Some("subagent")
    } else if tab
        .as_ref()
        .is_some_and(|t| st.in_view(t, std::time::Instant::now()))
    {
        Some("focused")
    } else if st.last.get(&key).is_some_and(|k| k == kind) {
        Some("duplicate")
    } else {
        None
    };
    if let Some(h) = hold {
        *st.held.entry(h).or_default() += 1;
        // A muted or quiet item still counts as news already seen, so it does not re-raise.
        if h != "duplicate" {
            st.last.insert(key, kind.to_string());
        }
        return;
    }
    st.last.insert(key, kind.to_string());
    st.next += 1;
    // A failure is news like a finish, not a decision: it uses the finish sound.
    let sound = setting(if matches!(kind, "done" | "failed" | "turn") {
        "notify.sound_done"
    } else {
        "notify.sound_request"
    })
    .and_then(|v| v.as_str().map(String::from))
    .unwrap_or_default();
    let wait = &ev.data["wait"];
    let reason = if wait["source"] == "observed"
        && request.is_none()
        && matches!(kind, "request" | "failed")
    {
        wait["detail"].as_str().map(|detail| {
            clip(
                &rt.redact_text(&detail.replace(|c: char| c.is_control(), " ")),
                200,
            )
        })
    } else {
        None
    };
    let line = if let Some(reason) = &reason {
        format!("{line} · {reason}")
    } else {
        line
    };
    let line = clip(
        &rt.redact_text(&line.replace(|c: char| c.is_control(), " ")),
        160,
    );
    let alert = json!({"id": format!("n{}", st.next), "kind": kind, "agent": agent,
        "title": match kind { "done" | "turn" => "An agent finished", "failed" => "An agent failed", _ => "Needs your decision" },
        "line": line, "reason": reason,
        "request": request, "channel": channel, "sound": sound,
        "delay_ms": setting("notify.delay_ms"), "position": setting("notify.position"),
        "target": {"agent": agent, "pane": pane, "held_pane": held_pane, "tab": tab, "session": session},
        "tab": tab, "unread": true, "at_ms": now_ms()});
    st.list.push_back(alert.clone());
    while st.list.len() > MAX_ALERTS {
        st.list.pop_front();
    }
    drop(st);
    rt.emit("alert.new", alert);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    fn blocked(rt: &Arc<Runtime>, name: &str) -> Event {
        rt.call(
            "agent.start",
            json!({"name": name, "kind": "standin", "placement": "tab", "argv": ["/bin/sh", "-c", "sleep 60"]}),
        )
        .unwrap();
        rt.call(
            "agent.report",
            json!({"agent": name, "state": "blocked", "wait": {"kind": "approval"}}),
        )
        .unwrap();
        rt.call("agent.get", json!({"agent": name})).unwrap();
        Event {
            seq: 1,
            kind: "agent.state".into(),
            data: json!({"agent": name, "state": "blocked",
                "wait": {"kind": "approval", "source": "reported"}}),
        }
    }

    /// The approval's event arrived `APPROVAL_GRACE` ago and is waiting to be released.
    fn due(rt: &Runtime, ev: &Event, name: &str) {
        let old = Instant::now() - APPROVAL_GRACE - Duration::from_secs(1);
        rt.alerts
            .locked()
            .pending
            .insert(name.into(), (old, ev.clone()));
    }

    #[test]
    fn a_due_approval_that_is_still_pending_raises_its_alert() {
        let rt = Runtime::new();
        let ev = blocked(&rt, "a");
        due(&rt, &ev, "a");
        release_due(&rt);
        let st = rt.alerts.locked();
        assert_eq!(st.list.len(), 1);
        assert!(st.pending.is_empty());
    }

    /// Release looks at the agent again itself: here the approval was answered by a report that
    /// no event has announced, so nothing but that look can drop the alert.
    #[test]
    fn a_due_approval_that_was_answered_is_dropped_without_an_event() {
        let rt = Runtime::new();
        let ev = blocked(&rt, "b");
        rt.call("agent.report", json!({"agent": "b", "state": "working"}))
            .unwrap();
        due(&rt, &ev, "b");
        release_due(&rt);
        let st = rt.alerts.locked();
        assert!(st.list.is_empty(), "{:?}", st.list);
        assert!(st.pending.is_empty());
    }

    #[test]
    fn an_approval_still_inside_its_grace_is_kept_for_later() {
        let rt = Runtime::new();
        let ev = blocked(&rt, "c");
        rt.alerts
            .locked()
            .pending
            .insert("c".into(), (Instant::now(), ev));
        release_due(&rt);
        let st = rt.alerts.locked();
        assert!(st.list.is_empty());
        assert_eq!(st.pending.len(), 1);
    }

    /// #536: a window that ends while showing a tab must not mute that tab's alerts for good,
    /// and one that only lost its link keeps the tab in view while it comes back.
    #[test]
    fn a_closed_windows_focus_lapses_after_a_grace() {
        let rt = Runtime::new();
        // A window on connection "c7" reports it is showing tab "t1".
        let focus = |conn: &str| {
            crate::runtime::state::with_ctx(json!({"client": conn, "origin": "socket"}), || {
                rt.call("alert.focus", json!({"client": "win-1", "tab": "t1"}))
                    .unwrap();
            });
        };
        let in_view = |after: std::time::Duration| {
            rt.alerts
                .locked()
                .in_view("t1", std::time::Instant::now() + after)
        };
        focus("c7");
        // Another window's socket closing leaves win-1's focus alone.
        forget_connection(&rt, "c9");
        assert!(in_view(FOCUS_GRACE * 2));
        forget_connection(&rt, "c7");
        assert!(in_view(std::time::Duration::ZERO), "gone at once");
        assert!(
            !in_view(FOCUS_GRACE),
            "a dead window still silences the tab"
        );
        // The window comes back on a new connection; the old one closing again changes nothing.
        focus("c8");
        forget_connection(&rt, "c7");
        assert!(in_view(FOCUS_GRACE * 2));
    }

    #[test]
    fn observed_attention_keeps_a_safe_bounded_line_and_a_longer_reason() {
        let rt = Runtime::new();
        let suffix = " try again at 9:30 PM.";
        let detail = format!(
            "Usage limit\nsyt_fixture_private {}{suffix}",
            "more request credits ".repeat(6)
        );
        on_event(
            &rt,
            &Event {
                seq: 1,
                kind: "agent.state".into(),
                data: json!({"agent": "fixture\n", "state": "failed",
                "wait": {"source": "observed", "kind": "error", "detail": detail}}),
            },
        );
        let st = rt.alerts.locked();
        let alert = &st.list[0];
        let line = alert["line"].as_str().unwrap();
        let reason = alert["reason"].as_str().unwrap();
        assert_eq!(line.len(), 160);
        assert!(reason.len() <= 200 && reason.ends_with(suffix));
        for text in [line, reason] {
            assert!(!text.chars().any(char::is_control));
            assert!(!text.contains("fixture_private"), "{text}");
        }
    }

    fn alert_kinds(rt: &Runtime) -> Vec<String> {
        rt.alerts
            .locked()
            .list
            .iter()
            .map(|a| a["kind"].as_str().unwrap_or("").to_string())
            .collect()
    }

    /// A reported Stop after reported work is the end of a turn: news ("turn"), once, while the
    /// agent's own state is just idle.
    #[test]
    fn a_reported_stop_after_work_raises_a_finished_turn_alert_and_the_state_stays_idle() {
        let rt = Runtime::new();
        rt.call(
            "agent.start",
            json!({"name": "t", "kind": "standin", "placement": "tab", "argv": ["/bin/sh", "-c", "sleep 60"]}),
        )
        .unwrap();
        let submit = || {
            rt.call("agent.prompt", json!({"agent": "t", "text": "work"}))
                .unwrap()["submission"]
                .clone()
        };
        let report = |state: &str, submission: &Value| {
            rt.call(
                "agent.report",
                json!({"agent": "t", "state": state, "submission": submission, "seq": if state == "working" { 1 } else { 2 }}),
            )
            .unwrap();
            rt.call("agent.get", json!({"agent": "t"})).unwrap()
        };
        let submission = submit();
        report("working", &submission);
        assert!(alert_kinds(&rt).is_empty(), "work is not news");
        let idle = report("idle", &submission);
        assert_eq!(idle["state"], "idle", "the agent's state does not change");
        assert_eq!(alert_kinds(&rt), ["turn"]);
        let list = rt.call("alert.list", json!({})).unwrap();
        assert_eq!(list["alerts"][0]["line"], "t finished");
        // Looking again is not new news; another turn is.
        report("idle", &submission);
        assert_eq!(alert_kinds(&rt).len(), 1);
        let submission = submit();
        report("working", &submission);
        report("idle", &submission);
        assert_eq!(alert_kinds(&rt), ["turn", "turn"]);
    }

    /// Idle that never followed work (a start-up report) is not a finished turn.
    #[test]
    fn idle_without_work_before_it_is_not_news() {
        let rt = Runtime::new();
        rt.call(
            "agent.start",
            json!({"name": "u", "kind": "standin", "placement": "tab", "argv": ["/bin/sh", "-c", "sleep 60"]}),
        )
        .unwrap();
        rt.call("agent.report", json!({"agent": "u", "state": "idle"}))
            .unwrap();
        rt.call("agent.get", json!({"agent": "u"})).unwrap();
        assert!(alert_kinds(&rt).is_empty());
    }

    #[test]
    fn only_work_that_reported_or_lasted_a_few_seconds_counts_as_a_turn() {
        use crate::agent::{Source, State};
        use crate::agents_api::turn_ended;
        let (short, long) = (Duration::from_millis(500), Duration::from_secs(5));
        assert!(turn_ended(
            State::Working,
            State::Idle,
            Source::Reported,
            short
        ));
        assert!(turn_ended(
            State::Working,
            State::Idle,
            Source::Observed,
            long
        ));
        assert!(!turn_ended(
            State::Working,
            State::Idle,
            Source::Observed,
            short
        ));
        assert!(!turn_ended(
            State::Idle,
            State::Idle,
            Source::Reported,
            long
        ));
        assert!(!turn_ended(
            State::Blocked,
            State::Idle,
            Source::Reported,
            long
        ));
        assert!(!turn_ended(
            State::Working,
            State::Done,
            Source::Reported,
            long
        ));
    }

    /// #390: one entry per agent and request ever announced would grow for the service's life.
    #[test]
    fn last_news_of_agents_that_are_gone_is_bounded() {
        let rt = Runtime::new();
        blocked(&rt, "open");
        let done = |name: &str| Event {
            seq: 1,
            kind: "agent.state".into(),
            data: json!({"agent": name, "state": "done"}),
        };
        raise(&rt, &done("open"));
        for n in 0..MAX_LAST * 3 {
            raise(&rt, &done(&format!("gone-{n}")));
        }
        let st = rt.alerts.locked();
        assert!(st.last.len() <= MAX_LAST, "{} kept", st.last.len());
        assert_eq!(st.last.get("open").map(String::as_str), Some("done"));
    }
}
