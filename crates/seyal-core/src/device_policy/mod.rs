//! Administrator device policy: a restrict-only file an administrator owns (docs/design/device-policy.md).
//!
//! A policy can lock a lockable setting to its safe value (a pack off, `mcp.grant` off, ...). It
//! never turns anything on and never grants authority. The strictest source wins: a key is locked
//! when any source locks it. A source that is present but untrusted (wrong owner, writable by
//! others, a symbolic link, unreadable, malformed, wrong type) locks every lockable key: fail
//! closed, never ignored. No policy file means no lock and behaviour identical to before.
//!
//! The policy is read once, when the runtime is built. Nothing the user controls (environment,
//! flag, setting, state directory) names a policy path; only the embedder that builds the runtime
//! can, through [`PolicySources`].
//!
//! ## macOS configuration profile (hook, not implemented)
//! A managed preference delivered by a configuration profile is another [`Source`] with the same
//! JSON content and the same trust question (is it administrator-managed). Add it as one more
//! entry of [`PolicySources::system`] reading the managed-preferences location, never the
//! user-level preference of the same name.

mod load;
mod status;

pub(crate) use status::SPECS;

use std::{collections::BTreeMap, path::PathBuf};

use serde_json::{Value, json};

use crate::runtime::err;

pub(crate) use load::read_source;

/// Where one policy comes from.
#[derive(Clone, Debug)]
pub struct Source {
    pub label: String,
    pub path: PathBuf,
}

/// Which owners count as administrators. Production: root only.
#[derive(Clone, Debug)]
pub struct TrustRules {
    pub admin_uids: Vec<u32>,
}

/// The sources an embedder reads and who may own them.
#[derive(Clone, Debug)]
pub struct PolicySources {
    pub sources: Vec<Source>,
    pub trust: TrustRules,
}

impl PolicySources {
    /// The system location, owned by root.
    pub fn system() -> PolicySources {
        #[cfg(target_os = "macos")]
        let path = "/Library/Application Support/Seyal/policy.json";
        #[cfg(not(target_os = "macos"))]
        let path = "/etc/seyal/policy.json";
        PolicySources {
            sources: vec![Source {
                label: "system".into(),
                path: path.into(),
            }],
            trust: TrustRules {
                admin_uids: vec![0],
            },
        }
    }

    /// No source at all (an embedder that wants none).
    pub fn none() -> PolicySources {
        PolicySources {
            sources: vec![],
            trust: TrustRules {
                admin_uids: vec![0],
            },
        }
    }
}

/// What reading one source found.
#[derive(Clone, Debug)]
pub enum SourceState {
    Absent,
    Valid {
        organisation: Option<String>,
        locks: Vec<String>,
        warnings: Vec<String>,
    },
    /// Present but not trusted or not valid; why.
    Untrusted(String),
}

#[derive(Clone, Debug)]
pub struct SourceReport {
    pub source: Source,
    pub state: SourceState,
}

/// One locked key.
#[derive(Clone, Debug)]
pub struct Lock {
    /// The only value the key may have while locked.
    pub value: Value,
    /// Labels of the sources that lock it.
    pub by: Vec<String>,
    pub reason: String,
}

/// The merged policy of every source.
#[derive(Clone, Debug, Default)]
pub struct DevicePolicy {
    pub reports: Vec<SourceReport>,
    pub locks: BTreeMap<String, Lock>,
    pub organisation: Option<String>,
}

/// The safe value of a lockable key: the one value a policy may force. `None` for any other key.
pub fn safe_value(key: &str) -> Option<Value> {
    match key {
        "mcp.grant" | "update.auto_check" => Some(json!(false)),
        _ => key
            .strip_prefix("packs.")
            .and_then(crate::packs::pack)
            .map(|_| json!("off")),
    }
}

/// Every lockable key, in a stable order.
pub fn lockable_keys() -> Vec<String> {
    let mut v: Vec<String> = crate::packs::PACKS
        .iter()
        .map(|p| crate::packs::setting_key(p.id))
        .collect();
    v.push("mcp.grant".into());
    v.push("update.auto_check".into());
    v
}

impl DevicePolicy {
    /// Reads every source and merges them: strictest wins, an untrusted source locks everything.
    pub fn load(sources: &PolicySources) -> DevicePolicy {
        let mut p = DevicePolicy::default();
        for s in &sources.sources {
            let state = read_source(&s.path, &sources.trust);
            match &state {
                SourceState::Absent => {}
                SourceState::Valid {
                    organisation,
                    locks,
                    ..
                } => {
                    if p.organisation.is_none() {
                        p.organisation.clone_from(organisation);
                    }
                    for k in locks {
                        p.add(k, &s.label, "locked by the administrator's policy");
                    }
                }
                SourceState::Untrusted(why) => {
                    let reason = format!("policy source {} is untrusted: {why}", s.label);
                    for k in lockable_keys() {
                        p.add(&k, &s.label, &reason);
                    }
                }
            }
            p.reports.push(SourceReport {
                source: s.clone(),
                state,
            });
        }
        p
    }

    fn add(&mut self, key: &str, by: &str, reason: &str) {
        let Some(value) = safe_value(key) else { return };
        let l = self.locks.entry(key.to_owned()).or_insert_with(|| Lock {
            value,
            by: vec![],
            reason: reason.to_owned(),
        });
        if !l.by.iter().any(|b| b == by) {
            l.by.push(by.to_owned());
        }
    }

    /// The lock on `key`, if any.
    pub fn lock(&self, key: &str) -> Option<&Lock> {
        self.locks.get(key)
    }

    /// The forced values, for the settings overlay.
    pub fn values(&self) -> BTreeMap<String, Value> {
        self.locks
            .iter()
            .map(|(k, l)| (k.clone(), l.value.clone()))
            .collect()
    }

    /// The path of the first source that locks `key`.
    fn policy_path(&self, key: &str) -> Option<String> {
        let by = self.lock(key)?.by.first()?;
        self.reports
            .iter()
            .find(|r| &r.source.label == by)
            .map(|r| r.source.path.display().to_string())
    }

    /// The refusal for a change to locked `key`: code `locked`, detail `{policy, key, reason}`
    /// (plus `organisation`) as one JSON object at the end of the message (the wire error has no
    /// detail field; read it back with [`refusal_detail`]).
    pub fn refusal(&self, key: &str, what: &str) -> Option<crate::proto::ErrorBody> {
        let l = self.lock(key)?;
        let mut detail = json!({
            "policy": self.policy_path(key).unwrap_or_default(),
            "key": key,
            "reason": l.reason,
        });
        if let Some(o) = &self.organisation {
            detail["organisation"] = json!(o);
        }
        Some(err(
            "locked",
            format!(
                "{what} is locked by device policy; only an administrator can change it {detail}"
            ),
        ))
    }
}

/// The machine-readable detail of a `locked` refusal, if `e` is one.
pub fn refusal_detail(e: &crate::proto::ErrorBody) -> Option<Value> {
    if e.code != "locked" {
        return None;
    }
    let at = e.message.rfind(" {")?;
    serde_json::from_str(&e.message[at + 1..]).ok()
}
