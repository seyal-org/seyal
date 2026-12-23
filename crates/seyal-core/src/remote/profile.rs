//! Saved host profiles: validated on every write, persisted atomically, no implicit fallback to
//! local (a profile only ever names a remote host).

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::remote::valid_host;

pub const MAX_PROFILES: usize = 64;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Profile {
    /// Stable id (`h1`, `h2`, ...); labels may change, ids do not.
    pub id: String,
    pub label: String,
    pub host: String,
    pub user: Option<String>,
    pub port: Option<u16>,
    /// Absolute path of a private key file (never its contents).
    pub identity_file: Option<String>,
    pub proxy_jump: Option<String>,
    /// Off unless the person opts this host in (REMOTE-014).
    #[serde(default)]
    pub forward_agent: bool,
    /// `None` leaves the user's ssh configuration in charge.
    pub keepalive_secs: Option<u32>,
    /// Use a private ssh ControlMaster for connection reuse; `false` disables managed config.
    #[serde(default = "yes")]
    pub managed_control: bool,
    /// Globally unique id (random, stable across machines and edits). `id` is only the short name
    /// on this machine; two machines that sync profiles must match on `uid`. Empty in a file
    /// written before it existed: loading assigns one and saves it.
    #[serde(default)]
    pub uid: String,
    /// Fields a newer build wrote that this one does not know: kept, so a save never drops them.
    #[serde(flatten)]
    pub extra: serde_json::Map<String, Value>,
}

/// The profile fields that are the same wherever the profile is used, so a sync may carry them.
/// Everything else is a fact about this machine and never leaves it: `identity_file` is a path on
/// this machine and `managed_control` names this machine's own ssh control sockets. The split is
/// data: `hosts.meta.json` records it beside the store.
pub const SYNCABLE_FIELDS: &[&str] = &[
    "uid",
    "label",
    "host",
    "user",
    "port",
    "proxy_jump",
    "forward_agent",
    "keepalive_secs",
];
/// The fields that stay on this machine (see [`SYNCABLE_FIELDS`]).
pub const MACHINE_LOCAL_FIELDS: &[&str] = &["id", "identity_file", "managed_control"];

impl Profile {
    /// The part of the profile a sync may carry: [`SYNCABLE_FIELDS`] only.
    pub fn syncable(&self) -> Value {
        let all = serde_json::to_value(self).unwrap_or(Value::Null);
        let mut out = serde_json::Map::new();
        for k in SYNCABLE_FIELDS {
            if let Some(v) = all.get(*k) {
                out.insert((*k).to_string(), v.clone());
            }
        }
        Value::Object(out)
    }
}

fn yes() -> bool {
    true
}

fn word(s: &str, max: usize) -> bool {
    !s.is_empty()
        && s.len() <= max
        && !s.starts_with('-')
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
}

fn plain_host(h: &str) -> bool {
    valid_host(h) && !h.contains('@')
}

impl Profile {
    /// Checks every field; ssh options are never built from unchecked text.
    pub fn validate(&self) -> Result<(), String> {
        if self.label.is_empty()
            || self.label.len() > 64
            || self.label.chars().any(|c| c.is_control())
        {
            return Err("label must be 1..64 printable characters".into());
        }
        if !plain_host(&self.host) {
            return Err("invalid host (letters, digits, . - _ : [ ] % only; no @)".into());
        }
        if self.user.as_deref().is_some_and(|u| !word(u, 64)) {
            return Err("invalid user".into());
        }
        if self.port == Some(0) {
            return Err("port must be 1..65535".into());
        }
        if let Some(i) = &self.identity_file
            && (!i.starts_with('/')
                || i.len() > 1024
                || i.chars().any(|c| c.is_control())
                || i.contains(','))
        {
            return Err("identity_file must be an absolute path".into());
        }
        if let Some(j) = &self.proxy_jump {
            let ok = !j.is_empty()
                && j.len() <= 512
                && j.split(',').all(|hop| {
                    let (u, h) = hop
                        .rsplit_once('@')
                        .map_or((None, hop), |(u, h)| (Some(u), h));
                    u.is_none_or(|u| word(u, 64)) && plain_host(h)
                });
            if !ok {
                return Err("invalid proxy_jump".into());
            }
        }
        if self.keepalive_secs.is_some_and(|k| k > 300) {
            return Err("keepalive_secs must be 0..=300".into());
        }
        Ok(())
    }
}

/// Applies the given JSON fields over `p` (unknown fields are an error, so typos do not pass).
pub fn patch(p: &mut Profile, fields: &Value) -> Result<(), String> {
    let obj = fields.as_object().ok_or("params must be an object")?;
    for (k, v) in obj {
        let text = || v.as_str().map(str::to_string);
        let opt = |v: &Value| -> Result<Option<String>, String> {
            if v.is_null() {
                Ok(None)
            } else {
                v.as_str()
                    .map(|s| Some(s.to_string()))
                    .ok_or_else(|| format!("{k} must be text or null"))
            }
        };
        match k.as_str() {
            "host_id" | "confirm" => {}
            "label" => p.label = text().ok_or("label must be text")?,
            "host" => p.host = text().ok_or("host must be text")?,
            "user" => p.user = opt(v)?,
            "identity_file" => p.identity_file = opt(v)?,
            "proxy_jump" => p.proxy_jump = opt(v)?,
            "port" => {
                p.port = if v.is_null() {
                    None
                } else {
                    Some(
                        v.as_u64()
                            .and_then(|n| u16::try_from(n).ok())
                            .ok_or("port must be 1..65535")?,
                    )
                }
            }
            "keepalive_secs" => {
                p.keepalive_secs = if v.is_null() {
                    None
                } else {
                    Some(
                        v.as_u64()
                            .and_then(|n| u32::try_from(n).ok())
                            .ok_or("keepalive_secs must be a number")?,
                    )
                }
            }
            "forward_agent" => p.forward_agent = v.as_bool().ok_or("forward_agent must be bool")?,
            "managed_control" => {
                p.managed_control = v.as_bool().ok_or("managed_control must be bool")?
            }
            other => return Err(format!("unknown field {other}")),
        }
    }
    p.validate()
}

/// Fields that change how the connection itself is made; editing one drops a live connection.
pub fn connection_changed(a: &Profile, b: &Profile) -> bool {
    (&a.host, &a.user, a.port, &a.identity_file, &a.proxy_jump)
        != (&b.host, &b.user, b.port, &b.identity_file, &b.proxy_jump)
        || a.forward_agent != b.forward_agent
        || a.managed_control != b.managed_control
        || a.keepalive_secs != b.keepalive_secs
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn base() -> Profile {
        Profile {
            id: "h1".into(),
            label: "l".into(),
            host: "a.example".into(),
            user: None,
            port: None,
            identity_file: None,
            proxy_jump: None,
            forward_agent: false,
            keepalive_secs: Some(15),
            managed_control: true,
            uid: String::new(),
            extra: Default::default(),
        }
    }

    #[test]
    fn validation_rejects_option_injection() {
        let mut p = base();
        assert!(p.validate().is_ok());
        for bad in [
            json!({"host": "-oProxyCommand=x"}),
            json!({"host": "u@h"}),
            json!({"user": "-x"}),
            json!({"user": "a b"}),
            json!({"identity_file": "relative"}),
            json!({"identity_file": "/a,b"}),
            json!({"proxy_jump": "-oX=1"}),
            json!({"port": 0}),
            json!({"port": 70000}),
            json!({"keepalive_secs": 9999}),
            json!({"nope": 1}),
            json!({"forward_agent": "yes"}),
        ] {
            let mut q = p.clone();
            assert!(patch(&mut q, &bad).is_err(), "{bad}");
        }
        patch(
            &mut p,
            &json!({"user":"me","port":2200,"proxy_jump":"j@jump.example,k.example","forward_agent":true}),
        )
        .unwrap();
        assert!(p.forward_agent && p.port == Some(2200));
    }
}
