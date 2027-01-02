//! Environment labels and protected targets (CONN-004, #449).
//!
//! A label (`dev`, `staging`, `prod`, or any the person adds) has a display name, a colour and a
//! `protected` flag. The set is user data: shipped defaults, overridden and extended by the
//! `[environments.<name>]` tables of the config file, which also assign host groups (`groups`)
//! and Kubernetes contexts (`contexts`) to a label. A saved host's own `environment` overrides its
//! group's. A pane takes its label when it is opened and keeps it (layout, restore, handoff);
//! whether it is protected is read from the current set, so a change applies at once, and the one
//! human switch `connections.protection` turns every protection off.
//!
//! Protection limits only input Seyal itself delivers: an agent's input or commands need a grant
//! that includes protected targets, and a person's multi-line paste or broadcast asks first.
//! Ordinary typing is never intercepted.

use std::collections::BTreeMap;

use crate::sync::LockExt;

use serde_json::{Value, json};

/// Labels a config file may define in all (defaults included).
pub const MAX_LABELS: usize = 16;
/// Groups or contexts one label may list.
pub const MAX_MEMBERS: usize = 32;
/// Characters of a label name.
pub const MAX_NAME: usize = 32;
/// Characters of a display name.
pub const MAX_DISPLAY: usize = 32;

/// What one `[environments.<name>]` table says; every field optional, so a table can change only
/// what it names of a shipped label.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Spec {
    pub display: Option<String>,
    pub color: Option<String>,
    pub protected: Option<bool>,
    pub groups: Option<Vec<String>>,
    pub contexts: Option<Vec<String>>,
}

/// One label as it applies now.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Label {
    pub name: String,
    pub display: String,
    pub color: String,
    pub protected: bool,
    pub groups: Vec<String>,
    pub contexts: Vec<String>,
}

/// Whether the ssh destination `dest` (`[user@]host`) is the saved host `prof`. Host names and
/// aliases ignore case here, as in `protected_destination`: only stricter.
pub(crate) fn names_destination(dest: &str, prof: &super::profile::Profile) -> bool {
    let split = |d: &str| {
        let (user, host) = d.rsplit_once('@').map_or((None, d), |(u, h)| (Some(u), h));
        (
            user.map(str::to_owned),
            host.trim_end_matches('.').to_lowercase(),
        )
    };
    let asked = split(dest);
    split(&super::ssh::destination(prof)) == asked
        || asked.0.is_none() && split(&prof.host) == asked
}

impl Label {
    /// What `panel.state` and `connections.environments` say about it; `protected` already
    /// takes the human switch into account.
    pub fn view(&self, protection: bool) -> Value {
        json!({"name": self.name, "display": self.display, "color": self.color,
            "protected": protection && self.protected})
    }
}

/// The shipped labels: only `prod` is protected.
pub fn defaults() -> Vec<Label> {
    let label = |name: &str, display: &str, color: &str, protected| Label {
        name: name.into(),
        display: display.into(),
        color: color.into(),
        protected,
        groups: vec![],
        contexts: vec![],
    };
    vec![
        label("dev", "dev", "#3E9B5F", false),
        label("staging", "staging", "#B8892A", false),
        label("prod", "prod", "#C8463D", true),
    ]
}

/// The shipped labels with the config file's tables applied: a table with a shipped name changes
/// that label, any other adds one (in name order after the shipped ones).
pub fn resolve(user: &BTreeMap<String, Spec>) -> Vec<Label> {
    let mut out = defaults();
    for (name, spec) in user {
        let at = match out.iter().position(|l| l.name == *name) {
            Some(i) => i,
            None => {
                out.push(Label {
                    name: name.clone(),
                    display: name.clone(),
                    color: "#7A7F8A".into(),
                    protected: false,
                    groups: vec![],
                    contexts: vec![],
                });
                out.len() - 1
            }
        };
        let l = &mut out[at];
        if let Some(v) = &spec.display {
            l.display.clone_from(v);
        }
        if let Some(v) = &spec.color {
            l.color.clone_from(v);
        }
        if let Some(v) = spec.protected {
            l.protected = v;
        }
        if let Some(v) = &spec.groups {
            l.groups.clone_from(v);
        }
        if let Some(v) = &spec.contexts {
            l.contexts.clone_from(v);
        }
    }
    out
}

/// A label name: 1..32 lower-case letters, digits, `-` or `_`, starting with a letter or digit.
pub fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= MAX_NAME
        && !name.starts_with(['-', '_'])
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_')
}

fn rgb_hex(v: &str) -> bool {
    v.strip_prefix('#')
        .is_some_and(|h| h.len() == 6 && h.bytes().all(|b| b.is_ascii_hexdigit()))
}

fn printable(v: &str, max: usize) -> bool {
    !v.trim().is_empty() && v.chars().count() <= max && !v.chars().any(char::is_control)
}

/// Checks one field of a table: `None` when it is valid, else what it must be.
pub fn check_field(field: &str, value: &Value) -> Option<String> {
    let list = |max_chars: usize| -> Result<(), String> {
        let items = value
            .as_array()
            .ok_or_else(|| format!("{field} is a list of names"))?;
        if items.len() > MAX_MEMBERS {
            return Err(format!("{field} lists at most {MAX_MEMBERS} names"));
        }
        if items
            .iter()
            .all(|v| v.as_str().is_some_and(|s| printable(s, max_chars)))
        {
            Ok(())
        } else {
            Err(format!(
                "{field} entries are 1..{max_chars} printable characters"
            ))
        }
    };
    let checked = match field {
        "display" => value
            .as_str()
            .filter(|s| printable(s, MAX_DISPLAY))
            .map(|_| ())
            .ok_or_else(|| format!("display is 1..{MAX_DISPLAY} printable characters")),
        "color" => value
            .as_str()
            .filter(|s| rgb_hex(s))
            .map(|_| ())
            .ok_or_else(|| "color is #RRGGBB".to_owned()),
        "protected" => value
            .as_bool()
            .map(|_| ())
            .ok_or_else(|| "protected is true or false".to_owned()),
        "groups" => list(crate::remote::profile::MAX_GROUP_CHARS),
        // A Kubernetes context name (DNS subdomain rules allow up to 253 characters).
        "contexts" => list(253),
        _ => Err("unknown field (display, color, protected, groups, contexts)".to_owned()),
    };
    checked.err()
}

/// Builds a table's spec from fields already checked with [`check_field`].
pub fn spec_of(fields: &BTreeMap<String, Value>) -> Spec {
    let strings = |v: &Value| -> Vec<String> {
        v.as_array()
            .into_iter()
            .flatten()
            .filter_map(|s| s.as_str().map(|s| s.trim().to_owned()))
            .collect()
    };
    Spec {
        display: fields
            .get("display")
            .and_then(|v| v.as_str().map(|s| s.trim().to_owned())),
        color: fields
            .get("color")
            .and_then(|v| v.as_str().map(str::to_owned)),
        protected: fields.get("protected").and_then(Value::as_bool),
        groups: fields.get("groups").map(strings),
        contexts: fields.get("contexts").map(strings),
    }
}

/// Whether two names are the same host group: the whole of both in Unicode lower case. Every
/// place that selects hosts by group or asks whether a label lists one uses this, so no spelling
/// reaches a group while missing its label.
pub(crate) fn same_group(a: &str, b: &str) -> bool {
    a.to_lowercase() == b.to_lowercase()
}

/// The label of a saved host: its own, else the first label that lists its group.
pub fn for_host(labels: &[Label], own: Option<&str>, group: Option<&str>) -> Option<String> {
    if let Some(own) = own {
        return Some(own.to_owned());
    }
    let group = group?;
    labels
        .iter()
        .find(|l| l.groups.iter().any(|g| same_group(g, group)))
        .map(|l| l.name.clone())
}

/// The label of a Kubernetes context: the first label that lists it (names are exact).
pub fn for_context(labels: &[Label], context: &str) -> Option<String> {
    labels
        .iter()
        .find(|l| l.contexts.iter().any(|c| c == context))
        .map(|l| l.name.clone())
}

impl crate::runtime::Runtime {
    /// The labels that apply now: shipped defaults with the config file's tables.
    pub(crate) fn labels(&self) -> Vec<Label> {
        resolve(&self.sx.environments.locked())
    }

    /// The one human switch: off, nothing is protected (labels still show).
    pub(crate) fn protection_on(&self) -> bool {
        self.settings
            .locked()
            .get("connections.protection")
            .and_then(|v| v.as_bool())
            .unwrap_or(true)
    }

    /// A label's view (name, display, colour, protected now); an unknown name keeps its name and
    /// is not protected.
    pub(crate) fn label_view(&self, name: &str) -> Value {
        let protection = self.protection_on();
        self.labels().iter().find(|l| l.name == name).map_or_else(
            || json!({"name": name, "display": name, "color": null, "protected": false}),
            |l| l.view(protection),
        )
    }

    /// The label a session carries: the one it was opened with, else its pane's (a pane brought
    /// back by a cold restore keeps the label in the layout).
    pub(crate) fn session_environment(&self, session: &str) -> Option<String> {
        // A pane on a Kubernetes context carries the label its context has now: one given since,
        // and the one of the context it was switched to.
        if let Some(Some(context)) = self.kube_live_context(session) {
            return for_context(&self.labels(), &context);
        }
        let own = self
            .st
            .meta
            .locked()
            .get(session)
            .and_then(|m| m.environment.clone());
        own.or_else(|| {
            self.model
                .locked()
                .panes
                .iter()
                .find(|p| p.session == session)
                .and_then(|p| p.environment.clone())
        })
    }

    /// The label view of what protects a session now: its own label, else that of a protected
    /// saved host an `ssh` in front of it was told to reach. `None` when it is not protected.
    pub(crate) fn session_protection(&self, session: &str) -> Option<Value> {
        if !self.protection_on() {
            return None;
        }
        self.session_environment(session)
            .filter(|name| self.label_protected(name))
            .or_else(|| self.typed_ssh_protection(session))
            .map(|name| self.label_view(&name))
            .or_else(|| self.unknown_place_protection(session))
    }

    /// A pane on a Kubernetes context whose shell left the kubeconfig Seyal gave it, or whose
    /// file cannot be read, is somewhere Seyal cannot name: it counts as protected until its place
    /// is known again, so no switch in the shell drops a lock.
    pub(crate) fn unknown_place_protection(&self, session: &str) -> Option<Value> {
        (self.kube_live_context(session) == Some(None)).then(|| {
            json!({"name": "unknown", "display": "unknown place", "color": null,
                "protected": true})
        })
    }

    /// Whether the label `name` protects its targets now.
    pub(crate) fn workflow_context_environment(&self, context: &str) -> Option<String> {
        for_context(&self.labels(), context)
    }

    pub(crate) fn label_protected(&self, name: &str) -> bool {
        self.protection_on() && self.labels().iter().any(|l| l.name == name && l.protected)
    }

    /// `connections.environments`: every label with its groups and contexts, and the switch.
    pub(crate) fn environments_view(&self) -> Value {
        let protection = self.protection_on();
        let labels: Vec<Value> = self
            .labels()
            .iter()
            .map(|l| {
                let mut v = l.view(protection);
                v["label_protected"] = json!(l.protected);
                v["groups"] = json!(l.groups);
                v["contexts"] = json!(l.contexts);
                v
            })
            .collect();
        json!({"protection": protection, "labels": labels})
    }
}

/// Actions that send input into the session they name: refused to a grant on a protected pane
/// unless the grant includes protected targets. Typing by a person never passes this way.
const SESSION_INPUT: &[&str] = &[
    "session.send_text",
    "session.paste",
    "session.type_text",
    "session.send_key",
    "session.insert_path",
    "session.paste_image",
    "session.run",
    "buffer.paste",
    "tape.run",
    "resume.run",
    "session.mouse",
    "session.click_cursor",
    "session.wheel",
];

/// Actions that send input to an agent's session, with the parameter that names the agent:
/// the same refusal applies to the session the agent runs in.
const AGENT_INPUT: &[(&str, &str)] = &[
    ("agent.prompt", "agent"),
    ("agent.keys", "agent"),
    ("agent.answer", "agent"),
    ("agent.interrupt", "agent"),
    ("agent.cancel", "agent"),
    ("agent.queue_reply", "agent"),
    ("agent.queue_edit", "agent"),
    ("agent.queue_remove", "agent"),
    ("agent.queue_send_now", "agent"),
    ("review.send", "agent"),
    ("agent.handover", "to"),
];

/// Actions that run a command on, call into or write to a saved host (`host_id`).
const HOST_COMMANDS: &[&str] = &["host.exec", "host.api", "host.copy_to", "host.install_key"];

/// The same for an ssh destination (`host`).
const DESTINATION_COMMANDS: &[&str] = &["remote.exec", "remote.write_file"];

/// The pod actions (CONN-009): each names a Kubernetes context, whose label decides.
const CONTEXT_COMMANDS: &[&str] = &[
    "kube.pods",
    "kube.exec_pane",
    "kube.logs_pane",
    "kube.port_forward",
    "kube.pane_set",
];

impl crate::runtime::Runtime {
    /// Whether `caller` may reach protected targets: a person, the window and a call a person
    /// approved always may; a grant only when it was issued with `protected: true`, or for a
    /// pane's own credential, its own session. A grant of another machine never may.
    fn reaches_protected(&self, caller: &crate::access::Caller, session: Option<&str>) -> bool {
        if !caller.is_grant() {
            return true;
        }
        if caller.remote_grant.is_some() {
            return false;
        }
        let Some(id) = caller.token.as_deref() else {
            return false;
        };
        self.tokens().items.iter().any(|g| {
            g.id == id
                && (g.protected
                    || matches!((&g.origin, session),
                        (Some(crate::security::token::Origin::Pane(own)), Some(s)) if own == s))
        })
    }

    fn protected_refusal(method: &str, target: &str, label: &Value) -> crate::proto::ErrorBody {
        crate::runtime::err(
            "protected_target",
            format!(
                "{method}: {target} is labelled {}, a protected target; this grant does not include protected targets (a person can issue one with token.issue protected:true, or turn connections.protection off)",
                label["display"].as_str().unwrap_or("protected")
            ),
        )
    }

    /// The label of an ssh destination. A protected one of that machine first, by the rule
    /// typed panes follow (`protected_destination`): whatever the user, and however the alias or
    /// host name is written. Else that of a saved host with the same destination. `None` when
    /// there is neither.
    pub(crate) fn destination_environment(&self, dest: &str) -> Option<String> {
        let (user, host) = match dest.rsplit_once('@') {
            Some((user, host)) => (Some(user), host),
            None => (None, dest),
        };
        let machine = crate::remote::ssh_text::Destination {
            host: host.to_owned(),
            user: user.map(str::to_owned),
            port: None,
            hostname: None,
        };
        if let Some(protected) = self.protected_destination(&machine) {
            return Some(protected);
        }
        let labels = self.labels();
        let h = self.rx().hosts.locked();
        h.profiles
            .iter()
            .filter(|x| names_destination(dest, x))
            .find_map(|x| for_host(&labels, x.environment.as_deref(), x.group.as_deref()))
    }

    pub(crate) fn workflow_destination_environment(&self, destination: &str) -> Option<String> {
        if let Some(environment) = self.destination_environment(destination)
            && self.label_protected(&environment)
        {
            return Some(environment);
        }
        let labels = self.labels();
        self.rx()
            .hosts
            .locked()
            .profiles
            .iter()
            .filter(|profile| profile.id == destination || profile.label == destination)
            .filter_map(|profile| {
                for_host(
                    &labels,
                    profile.environment.as_deref(),
                    profile.group.as_deref(),
                )
            })
            .find(|name| {
                labels
                    .iter()
                    .any(|label| label.name == *name && label.protected)
            })
    }

    /// Refuses input to protected sessions for a caller that may not reach them (CONN-004).
    pub(crate) fn refuse_protected_sessions(
        &self,
        caller: &crate::access::Caller,
        method: &str,
        sessions: &[String],
    ) -> Result<(), crate::proto::ErrorBody> {
        if !caller.is_grant() {
            return Ok(());
        }
        for session in sessions {
            // A pane's own credential reaches its own pane when that pane carries the protected
            // label, and not when only a typed `ssh` protects it.
            let labelled = self
                .session_environment(session)
                .is_some_and(|name| self.label_protected(&name));
            if !self.reaches_protected(caller, labelled.then_some(session.as_str()))
                && let Some(label) = self.session_protection(session)
            {
                return Err(Self::protected_refusal(method, session, &label));
            }
        }
        Ok(())
    }

    /// Refuses a grant without protected targets a call that moves the pane of `session` away
    /// from the place that protects it (`kube.pane_set`): that would drop the protection and then
    /// open the pane to input. Unlike input, a pane's own credential does not pass: an agent
    /// never takes its own pane off a protected place. A person is never refused here.
    pub(crate) fn refuse_leaving_protected(
        &self,
        caller: &crate::access::Caller,
        method: &str,
        session: &str,
    ) -> Result<(), crate::proto::ErrorBody> {
        if !caller.is_grant() || self.reaches_protected(caller, None) {
            return Ok(());
        }
        match self.session_protection(session) {
            Some(label) => Err(Self::protected_refusal(method, session, &label)),
            None => Ok(()),
        }
    }

    /// The protected-target check of one call, after the gate (`Runtime::call`): input to a
    /// protected pane and commands on a protected host need a grant that includes them.
    pub(crate) fn protected_gate(
        &self,
        caller: &crate::access::Caller,
        method: &str,
        p: &Value,
    ) -> Result<(), crate::proto::ErrorBody> {
        if !caller.is_grant() {
            return Ok(());
        }
        if SESSION_INPUT.contains(&method) {
            let Some(session) = p["session"].as_str() else {
                return Ok(());
            };
            return self.refuse_protected_sessions(caller, method, &[session.to_owned()]);
        }
        if let Some((_, key)) = AGENT_INPUT.iter().find(|(m, _)| *m == method) {
            let session = p[*key]
                .as_str()
                .and_then(|name| self.agents.locked().get(name).map(|a| a.session.clone()));
            return match session {
                Some(session) => self.refuse_protected_sessions(caller, method, &[session]),
                None => Ok(()),
            };
        }
        let label = if HOST_COMMANDS.contains(&method) {
            p["host_id"].as_str().and_then(|id| {
                let h = self.rx().hosts.locked();
                let prof = h.profiles.iter().find(|x| x.id == id)?;
                for_host(
                    &self.labels(),
                    prof.environment.as_deref(),
                    prof.group.as_deref(),
                )
            })
        } else if CONTEXT_COMMANDS.contains(&method) {
            p["context"]
                .as_str()
                .and_then(|c| for_context(&self.labels(), c))
        } else if DESTINATION_COMMANDS.contains(&method) {
            p["host"]
                .as_str()
                .and_then(|dest| self.destination_environment(dest))
        } else {
            return Ok(());
        };
        match label {
            Some(name) if self.label_protected(&name) && !self.reaches_protected(caller, None) => {
                let target = p["host_id"]
                    .as_str()
                    .or(p["host"].as_str())
                    .or(p["context"].as_str())
                    .unwrap_or("host");
                Err(Self::protected_refusal(
                    method,
                    target,
                    &self.label_view(&name),
                ))
            }
            _ => Ok(()),
        }
    }
}

impl crate::runtime::Runtime {
    /// The protected panes among `panes` (pane, session), each with its label: what a
    /// confirmation names before input reaches several panes at once.
    pub(crate) fn protected_panes(&self, panes: &[(String, String)]) -> Vec<Value> {
        panes
            .iter()
            .filter_map(|(pane, session)| {
                let label = self.session_protection(session)?;
                Some(json!({"pane": pane, "session": session, "environment": label}))
            })
            .collect()
    }

    /// The answer that asks before a broadcast set includes protected panes (nothing changed):
    /// `params` are the call's own, to repeat with `confirm: true`.
    pub(crate) fn protected_broadcast_question(protected: Vec<Value>, params: Value) -> Value {
        json!({"needs_confirm": true, "reasons": ["protected"], "protected_panes": protected,
            "params": params,
            "next": "repeat with confirm:true to send typing to these protected panes too"})
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_panes_own_token_does_not_reach_a_machine_typed_ssh_points_at() {
        use crate::access::Caller;
        let rt = crate::runtime::Runtime::new();
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port().to_string();
        rt.call(
            "host.add",
            json!({"label": "db", "host": "127.0.0.1", "environment": "prod"}),
        )
        .unwrap();
        let pane = rt
            .call(
                "pane.new",
                json!({"argv": ["ssh", "-F", "/dev/null", "-p", port, "127.0.0.1"]}),
            )
            .unwrap();
        let session = pane["session"].as_str().unwrap().to_owned();
        let _held = listener.accept().unwrap();
        let scopes = vec!["read".to_owned(), "input".to_owned()];
        let (token, _) = rt
            .tokens()
            .issue_pane(
                "pane",
                "pane-session:t",
                scopes.clone(),
                (None, None, None),
                600,
                &session,
            )
            .unwrap();
        let mut own = Caller::full();
        own.scopes = scopes;
        own.token = Some(token);
        let e = rt
            .protected_gate(&own, "session.send_text", &json!({"session": session}))
            .unwrap_err();
        assert_eq!(e.code, "protected_target", "{e:?}");
    }

    /// The protected-target gate (#449 review): agent input, a pane's own credential, an approved
    /// call, and a grant turning broadcast on.
    #[test]
    fn the_gate_covers_agents_own_pane_tokens_approved_calls_and_broadcast() {
        use crate::access::{Caller, with_caller};
        let rt = crate::runtime::Runtime::new();
        let started = rt
            .call(
                "agent.start",
                json!({"name": "ops", "kind": "generic", "argv": ["/bin/sh", "-c", "sleep 60"]}),
            )
            .unwrap();
        let prod = started["session"].as_str().unwrap().to_owned();
        // Two panes in one tab, the second protected: the broadcast part.
        let a = rt
            .call("pane.new", json!({"argv": ["/bin/sh", "-c", "sleep 60"]}))
            .unwrap();
        let plain_s = a["session"].as_str().unwrap().to_owned();
        let b = rt
            .call(
                "pane.split",
                json!({"pane": a["pane"], "dir": "right", "argv": ["/bin/sh", "-c", "sleep 60"]}),
            )
            .unwrap();
        let b_session = b["session"].as_str().unwrap().to_owned();
        rt.st.meta.locked().get_mut(&b_session).unwrap().environment = Some("prod".into());
        rt.st.meta.locked().get_mut(&prod).unwrap().environment = Some("prod".into());
        let scopes = || vec!["read".to_owned(), "input".to_owned(), "control".to_owned()];
        let caller = |id: String| {
            let mut c = Caller::full();
            c.scopes = scopes();
            c.token = Some(id);
            c
        };
        let issued = rt
            .call(
                "token.issue",
                json!({"label": "a", "kind": "agent", "subject": "gate-test",
                    "scopes": scopes(), "ttl_secs": 600}),
            )
            .unwrap();
        let grant = caller(issued["token_id"].as_str().unwrap().to_owned());
        // Agent input reaches the agent's session: refused like session input.
        for (m, p) in [
            ("agent.prompt", json!({"agent": "ops", "text": "x"})),
            ("agent.keys", json!({"agent": "ops", "keys": ["Enter"]})),
            ("agent.interrupt", json!({"agent": "ops"})),
            ("agent.cancel", json!({"agent": "ops"})),
            ("agent.queue_reply", json!({"agent": "ops", "text": "x"})),
            ("agent.handover", json!({"to": "ops", "task": "x"})),
            ("session.mouse", json!({"session": prod})),
            ("session.wheel", json!({"session": prod})),
        ] {
            let e = rt.protected_gate(&grant, m, &p).unwrap_err();
            assert_eq!(e.code, "protected_target", "{m}");
        }
        assert!(
            rt.protected_gate(&grant, "agent.prompt", &json!({"agent": "nobody"}))
                .is_ok()
        );
        // A pane's own credential reaches its own session only.
        let (own, _) = rt
            .tokens()
            .issue_pane(
                "pane",
                "pane-session:t",
                scopes(),
                (None, None, None),
                600,
                &prod,
            )
            .unwrap();
        let own = caller(own);
        let send = |s: &str| json!({"session": s, "text": "x"});
        assert!(
            rt.protected_gate(&own, "session.send_text", &send(&prod))
                .is_ok()
        );
        let (other, _) = rt
            .tokens()
            .issue_pane(
                "pane",
                "pane-session:u",
                scopes(),
                (None, None, None),
                600,
                &plain_s,
            )
            .unwrap();
        let other = caller(other);
        assert_eq!(
            rt.protected_gate(&other, "session.send_text", &send(&prod))
                .unwrap_err()
                .code,
            "protected_target"
        );
        // A call a person approved is not a grant.
        let approved = Caller::approved(&grant, "session.send_text", "input", &send(&prod));
        assert!(
            rt.protected_gate(&approved, "session.send_text", &send(&prod))
                .is_ok()
        );
        // A grant cannot turn broadcast on over the protected pane, even with confirm.
        let e = with_caller(Some(grant.clone()), || {
            rt.call("tab.broadcast", json!({"on": true, "confirm": true}))
        })
        .unwrap_err();
        assert_eq!(e.code, "protected_target");
        let e = with_caller(Some(grant), || {
            rt.call(
                "pane.multifocus",
                json!({"pane": a["pane"], "selected": true}),
            )?;
            rt.call(
                "pane.multifocus",
                json!({"pane": b["pane"], "selected": true, "confirm": true}),
            )
        })
        .unwrap_err();
        assert_eq!(e.code, "protected_target");
    }

    /// A protected ssh destination cannot be dodged by a different user name or spelling: the
    /// protected-target check matches the machine, not the raw `user@host` text (#449 hardening).
    #[test]
    fn a_protected_ssh_destination_cannot_be_dodged_by_user_or_case() {
        use crate::access::Caller;
        let rt = crate::runtime::Runtime::new();
        rt.call(
            "host.add",
            json!({"label": "db", "host": "prod-db", "user": "root", "environment": "prod"}),
        )
        .unwrap();
        // The saved host is root@prod-db; a grant naming the same machine another way still hits it.
        assert_eq!(
            rt.destination_environment("ops@PROD-DB").as_deref(),
            Some("prod")
        );
        assert_eq!(
            rt.destination_environment("prod-db").as_deref(),
            Some("prod")
        );
        let mut grant = Caller::full();
        grant.scopes = vec!["read".into(), "control".into()];
        grant.token = Some("tok-not-protected".into());
        for dest in ["ops@PROD-DB", "prod-db", "root@prod-db"] {
            let e = rt
                .protected_gate(
                    &grant,
                    "remote.exec",
                    &json!({"host": dest, "command": "true"}),
                )
                .unwrap_err();
            assert_eq!(e.code, "protected_target", "{dest}");
        }
        // A genuinely different machine is not protected by this host.
        assert_eq!(rt.destination_environment("root@other-box"), None);
    }

    #[test]
    fn defaults_protect_only_prod_and_tables_override_or_add() {
        let d = resolve(&BTreeMap::new());
        let names: Vec<_> = d.iter().map(|l| (l.name.as_str(), l.protected)).collect();
        assert_eq!(names, [("dev", false), ("staging", false), ("prod", true)]);
        let mut user = BTreeMap::new();
        user.insert(
            "prod".to_owned(),
            Spec {
                protected: Some(false),
                groups: Some(vec!["Production".into()]),
                ..Default::default()
            },
        );
        user.insert(
            "dr".to_owned(),
            Spec {
                display: Some("Disaster recovery".into()),
                protected: Some(true),
                contexts: Some(vec!["dr-eu".into()]),
                ..Default::default()
            },
        );
        let r = resolve(&user);
        let prod = r.iter().find(|l| l.name == "prod").unwrap();
        assert!(!prod.protected, "a table may turn protection off");
        assert_eq!(
            prod.color, "#C8463D",
            "fields it does not name stay shipped"
        );
        assert_eq!(r.last().unwrap().display, "Disaster recovery");
        assert_eq!(
            for_host(&r, None, Some("production")).as_deref(),
            Some("prod")
        );
        assert_eq!(
            for_host(&r, Some("dev"), Some("Production")).as_deref(),
            Some("dev")
        );
        assert_eq!(for_host(&r, None, None), None);
        assert_eq!(for_context(&r, "dr-eu").as_deref(), Some("dr"));
        assert_eq!(for_context(&r, "DR-EU"), None, "context names are exact");
        assert_eq!(
            r[2].view(false)["protected"],
            false,
            "the switch turns it off"
        );
    }

    #[test]
    fn names_and_fields_are_checked() {
        assert!(valid_name("prod") && valid_name("eu-west_2"));
        for bad in ["", "Prod", "-x", "a b", &"x".repeat(33)] {
            assert!(!valid_name(bad), "{bad:?}");
        }
        assert!(check_field("color", &json!("#00ff00")).is_none());
        assert!(check_field("color", &json!("red")).is_some());
        assert!(check_field("protected", &json!("yes")).is_some());
        assert!(check_field("groups", &json!(["a", ""])).is_some());
        assert!(check_field("contexts", &json!(["kind-a"])).is_none());
        assert!(check_field("display", &json!("\u{7}")).is_some());
        assert!(check_field("colour", &json!("#000000")).is_some());
    }

    /// Every place that decides or shows the protection of a destination gives the same answer
    /// however the machine is written.
    #[test]
    fn a_protected_host_stays_protected_however_it_is_written() {
        use crate::access::Caller;
        let rt = crate::runtime::Runtime::new();
        let add = |label: &str, host: &str| {
            let p = json!({"label": label, "host": host, "user": "deploy", "environment": "prod"});
            rt.call("host.add", p).unwrap()["host_id"]
                .as_str()
                .unwrap()
                .to_owned()
        };
        let named = add("named", "db.example");
        let by_address = add("address", "10.9.8.7");
        // Only an import sets an alias.
        rt.rx().hosts.locked().profiles[0].ssh_alias = Some("Prod-Db".into());
        let mut grant = Caller::full();
        grant.token = Some("t9".into());

        let names = [
            "Prod-Db",
            "Prod-Db.",
            "PROD-DB",
            "PROD-DB.",
            "prod-db",
            "db.example",
            "db.example.",
            "DB.Example",
            "DB.EXAMPLE.",
            "10.9.8.7",
        ];
        let written: Vec<String> = names
            .iter()
            .flat_map(|n| [(*n).to_owned(), format!("deploy@{n}"), format!("other@{n}")])
            .collect();

        // Typed in a pane, and opened by address: the same reading of the same words.
        let mut lines: Vec<String> = written.iter().map(|w| format!("ssh {w}")).collect();
        for n in names {
            lines.extend([
                format!("ssh -l other {n}"),
                format!("ssh -p 9 {n}"),
                format!("ssh -o HostName={n} jump"),
                format!("ssh -o HostName={n}. jump"),
            ]);
        }
        for line in &lines {
            // Two root dots are no name ssh reads.
            if line.contains("..") {
                continue;
            }
            let argv: Vec<String> = line.split(' ').map(str::to_owned).collect();
            let typed =
                crate::panel_api::typed_ssh::parse(&argv).unwrap_or_else(|| panic!("{line}"));
            assert_eq!(
                rt.protected_destination(&typed).as_deref(),
                Some("prod"),
                "pane: {line}"
            );
            assert_eq!(
                rt.typed_destination(&typed)["environment"]["name"],
                "prod",
                "row: {line}"
            );
            let read =
                crate::remote::ssh_text::parse(line).unwrap_or_else(|e| panic!("{line}: {e:?}"));
            let opened = crate::remote::open_typed::destination(&read);
            assert_eq!(
                rt.protected_destination(&opened).as_deref(),
                Some("prod"),
                "open_typed: {line}"
            );
        }

        // By destination: remote.session, exec and write_file.
        for host in &written {
            assert_eq!(
                rt.destination_environment(host).as_deref(),
                Some("prod"),
                "remote.session: {host}"
            );
            for (action, p) in [
                ("remote.exec", json!({"host": host, "command": "uptime"})),
                (
                    "remote.write_file",
                    json!({"host": host, "path": "/tmp/x", "text": "x"}),
                ),
            ] {
                let refused = rt.protected_gate(&grant, action, &p);
                assert_eq!(
                    refused.map_err(|e| e.code),
                    Err("protected_target".to_owned()),
                    "{action}: {host}"
                );
            }
        }
        assert_eq!(rt.destination_environment("other.example"), None);

        // By id: host actions, what a list and a reconnect carry.
        for id in [&named, &by_address] {
            for action in ["host.exec", "host.api", "host.copy_to", "host.install_key"] {
                let refused = rt.protected_gate(&grant, action, &json!({"host_id": id}));
                assert!(refused.is_err(), "{action}");
            }
            let listed = rt.call("host.list", json!({})).unwrap();
            let row = listed
                .as_array()
                .unwrap()
                .iter()
                .find(|h| h["host_id"] == id.as_str())
                .unwrap()
                .clone();
            assert_eq!(row["environment_label"]["name"], "prod");
            let prof = rt.host(id).unwrap();
            let meta = rt.saved_host_meta(&prof);
            assert_eq!(meta.environment.as_deref(), Some("prod"));
        }
    }

    fn typed_line(line: &str) -> crate::remote::ssh_text::Destination {
        let argv: Vec<String> = line.split(' ').map(str::to_owned).collect();
        crate::panel_api::typed_ssh::parse(&argv).unwrap_or_else(|| panic!("{line}"))
    }

    /// A root dot in the saved name, from a real import, does not matter either.
    #[test]
    fn a_dotted_saved_name_is_the_same_machine() {
        let rt = crate::runtime::Runtime::new();
        let d = crate::test_support::unique_dir("dotted-import");
        std::fs::create_dir_all(&d).unwrap();
        let config = d.join("config");
        std::fs::write(&config, "Host Dotted.Alias.\n  HostName dotted.example.\n").unwrap();
        let p = json!({"path": config, "confirm": true, "select": ["Dotted.Alias."]});
        let got = rt.call("host.import_ssh_config", p).unwrap();
        let id = got["imported"][0]["host_id"].as_str().unwrap().to_owned();
        rt.call("host.edit", json!({"host_id": id, "environment": "prod"}))
            .unwrap();
        for name in [
            "Dotted.Alias.",
            "Dotted.Alias",
            "dotted.alias",
            "DOTTED.ALIAS.",
            "dotted.example",
            "dotted.example.",
            "DOTTED.Example",
        ] {
            for line in [
                format!("ssh {name}"),
                format!("ssh other@{name}"),
                format!("ssh -o HostName={name} jump"),
            ] {
                let d = typed_line(&line);
                assert_eq!(
                    rt.protected_destination(&d).as_deref(),
                    Some("prod"),
                    "{line}"
                );
            }
            assert_eq!(
                rt.destination_environment(name).as_deref(),
                Some("prod"),
                "{name}"
            );
            let d = typed_line(&format!("ssh {name}"));
            assert!(
                rt.typed_destination(&d)["saved_label"].is_string(),
                "{name}"
            );
        }
    }

    /// One address written several ways is one machine.
    #[test]
    fn a_protected_address_stays_protected_in_every_form() {
        let rt = crate::runtime::Runtime::new();
        for (label, host) in [
            ("v4", "10.0.0.1"),
            ("v6", "2001:db8::1"),
            ("zoned", "fe80::1%en0"),
            ("name", "db.example"),
        ] {
            let p = json!({"label": label, "host": host, "environment": "prod"});
            rt.call("host.add", p).unwrap();
        }
        for name in [
            "10.0.0.1",
            "10.1",
            "10.0.1",
            "167772161",
            "0x0a000001",
            "012.0.0.1",
            "0xa.0.0.01",
            "::ffff:10.0.0.1",
            "[::ffff:a00:1]",
            "2001:db8::1",
            "[2001:db8::1]",
            "2001:DB8:0:0:0:0:0:1",
            "2001:0db8::0001",
            "fe80:0::1%en0",
        ] {
            let d = crate::remote::ssh_text::Destination {
                host: name.to_owned(),
                user: None,
                port: None,
                hostname: None,
            };
            assert_eq!(
                rt.protected_destination(&d).as_deref(),
                Some("prod"),
                "{name}"
            );
        }
        for name in [
            "10.0.0.2",
            "10.0.0.1.example",
            "2001:db8::2",
            "fe80::1%en1",
            "09.0.0.1",
        ] {
            let d = crate::remote::ssh_text::Destination {
                host: name.to_owned(),
                user: None,
                port: None,
                hostname: None,
            };
            assert_eq!(rt.protected_destination(&d), None, "{name}");
        }
        // HostName as ssh reads it: quoted, or with the typed name put in for `%h`.
        for line in [
            "ssh -o HostName=\"db.example\" jump",
            "ssh -o HostName=%h.example db",
            "ssh -o HostName=\"%h\" DB.example.",
            "ssh -oHostName=10.1 jump",
        ] {
            let d = typed_line(line);
            assert_eq!(
                rt.protected_destination(&d).as_deref(),
                Some("prod"),
                "{line}"
            );
            let read =
                crate::remote::ssh_text::parse(line).unwrap_or_else(|e| panic!("{line}: {e:?}"));
            let opened = crate::remote::open_typed::destination(&read);
            assert_eq!(
                rt.protected_destination(&opened).as_deref(),
                Some("prod"),
                "open: {line}"
            );
        }
    }
}
