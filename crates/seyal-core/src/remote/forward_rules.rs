//! Saved forward rules per host (CONN-005): kind, listen port, target, label and whether the rule
//! opens when the person connects the host. Rules are non-secret metadata stored with the host;
//! opening one goes through the same path as an ad hoc forward, so it rides the host's managed
//! ssh connection and runs nothing on the remote machine.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::sync::Arc;

use super::forward::{self, Kind};
use super::forwards::Open;
use super::profile::Profile;
use crate::runtime::{CallResult, Runtime, err, need};
use crate::sync::LockExt;

pub const MAX_RULES: usize = 16;
/// The most rules `forward.rule_list` returns for every host at once: what fits its reply.
const MAX_ALL_RULES: usize = 400;

/// Why a rule or a host's rule list is not valid (shown to the caller as `invalid_params`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuleError(pub String);

impl From<String> for RuleError {
    fn from(s: String) -> Self {
        RuleError(s)
    }
}

impl From<&str> for RuleError {
    fn from(s: &str) -> Self {
        RuleError(s.into())
    }
}
pub const MAX_RULE_LABEL: usize = 64;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ForwardRule {
    /// Stable within its host (`r1`, `r2`, ...).
    pub id: String,
    pub kind: Kind,
    pub listen_port: u16,
    /// For `local` and `reverse`: where the forward leads.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_host: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_port: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    /// Opens when the person connects the host (`host.connect`); otherwise only on request.
    #[serde(default)]
    pub auto_start: bool,
    /// Bind to every interface instead of loopback (needs the approve scope to set and to open).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub expose: bool,
}

impl ForwardRule {
    fn req(&self) -> forward::Req {
        forward::Req {
            kind: self.kind,
            listen_port: self.listen_port,
            target_host: self
                .target_host
                .clone()
                .unwrap_or_else(|| "127.0.0.1".into()),
            target_port: self.target_port.unwrap_or(0),
            expose: self.expose,
        }
    }

    pub fn validate(&self) -> Result<(), RuleError> {
        let n = self
            .id
            .strip_prefix('r')
            .and_then(|n| n.parse::<u32>().ok());
        if n.is_none_or(|n| n == 0) {
            return Err("rule id must be r<number>".into());
        }
        if let Some(l) = &self.label
            && (l.trim().is_empty()
                || l.chars().count() > MAX_RULE_LABEL
                || l.chars().any(char::is_control))
        {
            return Err(format!("label must be 1..{MAX_RULE_LABEL} printable characters").into());
        }
        if self.kind == Kind::Dynamic && (self.target_host.is_some() || self.target_port.is_some())
        {
            return Err("a dynamic (SOCKS) rule has no target".into());
        }
        if self.kind != Kind::Dynamic && self.target_port.is_none() {
            return Err("target_port is required for local and reverse rules".into());
        }
        forward::spec(&self.req()).map(|_| ()).map_err(RuleError)
    }

    fn listen(&self) -> String {
        let bind = if self.expose { "0.0.0.0" } else { "127.0.0.1" };
        format!("{bind}:{}", self.listen_port)
    }
}

/// Checks a host's whole rule list: count, each rule, unique ids and no two rules of one kind on
/// one listen address.
pub fn validate_all(rules: &[ForwardRule]) -> Result<(), RuleError> {
    if rules.len() > MAX_RULES {
        return Err(format!("at most {MAX_RULES} forward rules per host").into());
    }
    for (i, r) in rules.iter().enumerate() {
        r.validate()?;
        if rules[..i].iter().any(|o| o.id == r.id) {
            return Err(format!("duplicate rule id {}", r.id).into());
        }
        if rules[..i]
            .iter()
            .any(|o| o.kind == r.kind && o.listen() == r.listen())
        {
            return Err(format!(
                "another {} rule already listens on {}",
                r.kind.word(),
                r.listen()
            )
            .into());
        }
    }
    Ok(())
}

/// The fields a rule is added or edited with (unknown fields are an error).
#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct Fields {
    /// Named by the action itself; accepted here so the params can be read whole.
    #[serde(default, rename = "host_id")]
    _host_id: Option<String>,
    #[serde(default)]
    rule_id: Option<String>,
    #[serde(default)]
    kind: Option<Kind>,
    #[serde(default)]
    listen_port: Option<u16>,
    #[serde(default, deserialize_with = "some")]
    target_host: Option<Option<String>>,
    #[serde(default, deserialize_with = "some")]
    target_port: Option<Option<u16>>,
    #[serde(default, deserialize_with = "some")]
    label: Option<Option<String>>,
    #[serde(default)]
    auto_start: Option<bool>,
    #[serde(default)]
    expose: Option<bool>,
}

/// Tells a field given as `null` (clear it) from one left out.
fn some<'de, T: Deserialize<'de>, D: serde::Deserializer<'de>>(
    d: D,
) -> Result<Option<Option<T>>, D::Error> {
    Option::<T>::deserialize(d).map(Some)
}

impl Fields {
    fn apply(self, r: &mut ForwardRule) {
        if let Some(k) = self.kind {
            r.kind = k;
            if k == Kind::Dynamic {
                r.target_host = None;
                r.target_port = None;
            }
        }
        if let Some(p) = self.listen_port {
            r.listen_port = p;
        }
        if let Some(h) = self.target_host {
            r.target_host = h;
        }
        if let Some(p) = self.target_port {
            r.target_port = p;
        }
        if let Some(l) = self.label {
            r.label = l.map(|l| l.trim().to_string()).filter(|l| !l.is_empty());
        }
        if let Some(a) = self.auto_start {
            r.auto_start = a;
        }
        if let Some(e) = self.expose {
            r.expose = e;
        }
    }
}

/// Whether the two rules differ in where a forward would lead (not label or id): the fields that
/// decide what an auto-start rule opens on the person's behalf.
fn routing_changed(old: &ForwardRule, new: &ForwardRule) -> bool {
    old.kind != new.kind
        || old.listen_port != new.listen_port
        || old.target_host != new.target_host
        || old.target_port != new.target_port
        || old.expose != new.expose
}

/// The approve-scope gate for a rule (CONN-005): binding beyond loopback (`expose`), and adding or
/// retargeting an *auto-start* rule, both act with the person's own authority — a non-loopback
/// listener, and a rule that opens automatically on `host.connect` — so a grant without `approve`
/// may not set them up. `old` is the rule before an edit (`None` for a fresh rule). A grant may
/// still edit a benign field (label) of an existing auto-start rule, and turn a rule off.
fn need_approve_for(
    old: Option<&ForwardRule>,
    new: &ForwardRule,
) -> Result<(), crate::proto::ErrorBody> {
    if crate::access::current().has("approve") {
        return Ok(());
    }
    if new.expose && old.is_none_or(|o| !o.expose) {
        return Err(err(
            "denied",
            "a rule with expose:true binds beyond loopback and needs the approve scope",
        ));
    }
    // An auto-start rule that is newly auto-start, or whose routing changed, is being planted or
    // retargeted: it would later open with the person's authority, so a grant needs `approve`.
    if new.auto_start && old.is_none_or(|o| !o.auto_start || routing_changed(o, new)) {
        return Err(err(
            "denied",
            "adding or retargeting an auto-start forward rule (it opens with the person's authority on host.connect) needs the approve scope",
        ));
    }
    Ok(())
}

impl Runtime {
    pub(crate) fn forward_rules_call(self: &Arc<Self>, m: &str, p: Value) -> CallResult {
        match m {
            "forward.rule_list" => {
                // Without a host, every host's: a caller limited to some hosts is refused at
                // the gate unless it names one.
                let hosts = match &p["host_id"] {
                    Value::Null => self.rx().hosts.locked().profiles.clone(),
                    Value::String(id) => vec![self.host(id)?],
                    _ => return Err(err("invalid_params", "host_id must be text")),
                };
                let count: usize = hosts.iter().map(|h| h.forward_rules.len()).sum();
                if count > MAX_ALL_RULES {
                    return Err(err(
                        "too_large",
                        format!(
                            "{count} rules are too many for one reply: ask one host_id at a time"
                        ),
                    ));
                }
                Ok(json!(
                    hosts
                        .iter()
                        .flat_map(|h| h.forward_rules.iter().map(|r| self.rule_view(&h.id, r)))
                        .collect::<Vec<_>>()
                ))
            }
            "forward.rule_add" => {
                let host_id = need(&p, "host_id")?.to_string();
                let f: Fields = crate::runtime::params(p)?;
                if f.rule_id.is_some() {
                    return Err(err("invalid_params", "rule_id is chosen by Seyal"));
                }
                let kind = f
                    .kind
                    .ok_or_else(|| err("invalid_params", "kind is required"))?;
                let mut rule = ForwardRule {
                    id: String::new(),
                    kind,
                    listen_port: f
                        .listen_port
                        .ok_or_else(|| err("invalid_params", "listen_port is required"))?,
                    target_host: None,
                    target_port: None,
                    label: None,
                    auto_start: false,
                    expose: false,
                };
                f.apply(&mut rule);
                if rule.kind != Kind::Dynamic && rule.target_host.is_none() {
                    rule.target_host = Some("127.0.0.1".into());
                }
                need_approve_for(None, &rule)?;
                let rule = self.edit_rules(&host_id, |rules| {
                    let next = rules
                        .iter()
                        .filter_map(|r| r.id.strip_prefix('r')?.parse::<u32>().ok())
                        .max()
                        .unwrap_or(0);
                    rule.id = format!("r{}", next + 1);
                    rules.push(rule.clone());
                    Ok(rule)
                })?;
                Ok(self.rule_view(&host_id, &rule))
            }
            "forward.rule_edit" => {
                let host_id = need(&p, "host_id")?.to_string();
                let rule_id = need(&p, "rule_id")?.to_string();
                let f: Fields = crate::runtime::params(p)?;
                let rule = self.edit_rules(&host_id, |rules| {
                    let r = rules
                        .iter_mut()
                        .find(|r| r.id == rule_id)
                        .ok_or_else(|| err("not_found", format!("no rule {rule_id}")))?;
                    let mut new = r.clone();
                    f.apply(&mut new);
                    if new.kind != Kind::Dynamic && new.target_host.is_none() {
                        new.target_host = Some("127.0.0.1".into());
                    }
                    need_approve_for(Some(r), &new)?;
                    *r = new.clone();
                    Ok(new)
                })?;
                let mut v = self.rule_view(&host_id, &rule);
                if v["state"] == "open" {
                    v["note"] =
                        json!("the open forward keeps its old settings until it is reopened");
                }
                Ok(v)
            }
            "forward.rule_remove" => {
                let host_id = need(&p, "host_id")?.to_string();
                let rule_id = need(&p, "rule_id")?.to_string();
                self.edit_rules(&host_id, |rules| {
                    let i = rules
                        .iter()
                        .position(|r| r.id == rule_id)
                        .ok_or_else(|| err("not_found", format!("no rule {rule_id}")))?;
                    rules.remove(i);
                    Ok(())
                })?;
                // The rule's open forward goes with it (control connection only).
                let open: Vec<_> = {
                    let mut f = self.rx().fwd.locked();
                    f.rule_errors.remove(&(host_id.clone(), rule_id.clone()));
                    let (g, keep): (Vec<_>, Vec<_>) = f.items.drain(..).partition(|x| {
                        x.host_id == host_id && x.rule_id.as_deref() == Some(&rule_id)
                    });
                    f.items = keep;
                    g
                };
                let prof = self.host(&host_id).ok();
                let closed: Vec<String> = open.iter().map(|x| x.id.clone()).collect();
                for x in open {
                    self.end_forward(x, prof.as_ref(), "rule_removed");
                }
                Ok(json!({"rule_id": rule_id, "forwards_closed": closed}))
            }
            _ => Err(err("internal", format!("not a forward rule action: {m}"))),
        }
    }

    /// `forward.open {host_id, rule_id}`: opens a saved rule.
    pub(crate) fn forward_open_rule(self: &Arc<Self>, p: &Value) -> CallResult {
        let prof = self.host(need(p, "host_id")?)?;
        let rule_id = need(p, "rule_id")?;
        if [
            "direction",
            "listen_port",
            "target_port",
            "target_host",
            "expose",
        ]
        .iter()
        .any(|k| p.get(*k).is_some())
        {
            return Err(err(
                "invalid_params",
                "give either rule_id or the forward's own fields, not both",
            ));
        }
        let rule = prof
            .forward_rules
            .iter()
            .find(|r| r.id == rule_id)
            .cloned()
            .ok_or_else(|| err("not_found", format!("no rule {rule_id} on {}", prof.id)))?;
        if let Some(x) = self
            .rx()
            .fwd
            .locked()
            .items
            .iter()
            .find(|x| x.host_id == prof.id && x.rule_id.as_deref() == Some(rule_id))
        {
            return Err(err(
                "conflict",
                format!("rule {rule_id} is already open as {}", x.id),
            ));
        }
        self.open_rule(&prof, &rule)
    }

    fn open_rule(self: &Arc<Self>, prof: &Profile, rule: &ForwardRule) -> CallResult {
        self.open_tcp(
            prof,
            &Open {
                kind: rule.kind,
                listen_port: rule.listen_port,
                target_host: rule.target_host.as_deref().unwrap_or("127.0.0.1"),
                target_port: rule.target_port.unwrap_or(0),
                expose: rule.expose,
                rule_id: Some(&rule.id),
            },
        )
    }

    /// Opens the host's auto-start rules that are not open yet. Called only by an explicit
    /// `host.connect`; a rule that fails is reported (and kept as the rule's last error), and does
    /// not fail the connection.
    pub(crate) fn auto_start_forwards(
        self: &Arc<Self>,
        prof: &Profile,
        stop: &dyn Fn() -> bool,
    ) -> Vec<Value> {
        let mut out = vec![];
        for rule in prof.forward_rules.iter().filter(|r| r.auto_start) {
            if stop() {
                break;
            }
            let open = self
                .rx()
                .fwd
                .locked()
                .items
                .iter()
                .any(|x| x.host_id == prof.id && x.rule_id.as_deref() == Some(&rule.id));
            if open {
                continue;
            }
            out.push(match self.open_rule(prof, rule) {
                Ok(v) => json!({"rule_id": rule.id, "forward_id": v["forward_id"], "state": "open"}),
                Err(e) => {
                    json!({"rule_id": rule.id, "state": "failed", "error": e.code, "last_error": e.message})
                }
            });
        }
        out
    }

    /// A rule with its live state: `open` (with the forward), `failed` (with the last error) or
    /// `closed`.
    pub(crate) fn rule_view(&self, host_id: &str, r: &ForwardRule) -> Value {
        let mut v = serde_json::to_value(r).unwrap_or(Value::Null);
        v["host_id"] = json!(host_id);
        v["rule_id"] = json!(r.id);
        v["listen"] = json!(r.listen());
        let f = self.rx().fwd.locked();
        if let Some(x) = f
            .items
            .iter()
            .find(|x| x.host_id == host_id && x.rule_id.as_deref() == Some(&r.id))
        {
            v["state"] = json!("open");
            v["forward_id"] = json!(x.id);
        } else if let Some(e) = f.rule_errors.get(&(host_id.to_string(), r.id.clone())) {
            v["state"] = json!("failed");
            v["last_error"] = json!(e);
        } else {
            v["state"] = json!("closed");
        }
        v
    }

    /// Changes one host's rule list under the hosts lock, validates the result and saves it.
    fn edit_rules<T>(
        &self,
        host_id: &str,
        f: impl FnOnce(&mut Vec<ForwardRule>) -> Result<T, crate::proto::ErrorBody>,
    ) -> Result<T, crate::proto::ErrorBody> {
        let mut h = self.rx().edit_hosts()?;
        let prof = h
            .profiles
            .iter_mut()
            .find(|p| p.id == host_id)
            .ok_or_else(|| err("not_found", format!("no host {host_id}")))?;
        let mut rules = prof.forward_rules.clone();
        let out = f(&mut rules)?;
        validate_all(&rules).map_err(|e| err("invalid_params", e.0))?;
        prof.forward_rules = rules;
        self.rx().save_hosts(&h);
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rule(id: &str, kind: Kind, port: u16) -> ForwardRule {
        ForwardRule {
            id: id.into(),
            kind,
            listen_port: port,
            target_host: (kind != Kind::Dynamic).then(|| "127.0.0.1".into()),
            target_port: (kind != Kind::Dynamic).then_some(3000),
            label: None,
            auto_start: false,
            expose: false,
        }
    }

    #[test]
    fn rules_are_checked_whole() {
        let ok = vec![
            rule("r1", Kind::Local, 8080),
            rule("r2", Kind::Dynamic, 1080),
        ];
        assert!(validate_all(&ok).is_ok());
        let mut dup = ok.clone();
        dup.push(rule("r3", Kind::Local, 8080));
        assert!(
            validate_all(&dup)
                .unwrap_err()
                .0
                .contains("already listens")
        );
        let mut same_id = ok.clone();
        same_id.push(rule("r1", Kind::Reverse, 9000));
        assert!(validate_all(&same_id).is_err());
        let mut socks_target = rule("r1", Kind::Dynamic, 1080);
        socks_target.target_port = Some(1);
        assert!(socks_target.validate().is_err());
        let mut no_target = rule("r1", Kind::Local, 8080);
        no_target.target_port = None;
        assert!(no_target.validate().is_err());
        let mut bad_host = rule("r1", Kind::Local, 8080);
        bad_host.target_host = Some("-oProxyCommand=x".into());
        assert!(bad_host.validate().is_err());
        let mut bad_label = rule("r1", Kind::Local, 8080);
        bad_label.label = Some("a\nb".into());
        assert!(bad_label.validate().is_err());
        assert!(rule("x1", Kind::Local, 8080).validate().is_err());
        assert!(rule("r1", Kind::Local, 0).validate().is_err());
        let many: Vec<_> = (1..=17)
            .map(|i| rule(&format!("r{i}"), Kind::Local, 8000 + i as u16))
            .collect();
        assert!(validate_all(&many).is_err());
    }

    #[test]
    fn a_rule_round_trips_and_old_hosts_read_without_rules() {
        let r = rule("r1", Kind::Dynamic, 1080);
        let s = serde_json::to_string(&r).unwrap();
        assert!(s.contains("\"kind\":\"dynamic\""), "{s}");
        assert_eq!(serde_json::from_str::<ForwardRule>(&s).unwrap(), r);
        let old: Profile =
            serde_json::from_str(r#"{"id":"h1","label":"l","host":"a.example","user":null,"port":null,"identity_file":null,"proxy_jump":null,"keepalive_secs":15}"#)
                .unwrap();
        assert!(old.forward_rules.is_empty());
    }
}
