//! Saved host profiles: validated on every write, persisted atomically, no implicit fallback to
//! local (a profile only ever names a remote host).

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::remote::valid_host;

/// Saved hosts kept at most; a large imported ssh config fits (owner default, #447).
pub const MAX_PROFILES: usize = 256;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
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
    // OpenSSH config reference (#447), kept as one block.
    /// The `Host` alias this saved host was imported from. When set, ssh is given the alias as the
    /// destination so the user's config keeps applying; `host` is the HostName at import (display
    /// and duplicate checks only) and the other connection fields are explicit overrides.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ssh_alias: Option<String>,
    /// Absolute path of the OpenSSH config file the alias came from (`None` when added by hand).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    // ---- organisation (CONN-003): non-secret, never part of how the connection is made.
    /// One optional group name the Connections popover lists the host under.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<String>,
    /// Short labels to find the host by (at most [`MAX_TAGS`] of [`MAX_TAG_CHARS`]).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub favorite: bool,
    /// When a pane was last opened from this profile (Unix ms); set by Core only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_opened_ms: Option<u64>,
    // ---- environment label (CONN-004): overrides the label of the host's group.
    /// The environment label panes opened from this host carry (`prod`, ...), by name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub environment: Option<String>,
    // ---- saved forwards (CONN-005): non-secret; changed only by the forward.rule_* actions.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub forward_rules: Vec<super::forward_rules::ForwardRule>,
    // ---- keys (CONN-010)
    /// Offer only the identity files ssh is given (`-o IdentitiesOnly=yes`), not every agent key.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub identities_only: bool,
    // ---- file transfer (CONN-013).
    /// Remote directory a dropped file is uploaded to; absolute or `~/…`. Unset means the home
    /// directory. Seyal never reads the remote working directory.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub upload_dir: Option<String>,
    /// Globally unique id (random, stable across machines and edits). `id` is only the short name
    /// on this machine; two machines that sync profiles must match on `uid`. Empty in a file
    /// written before it existed: loading assigns one and saves it.
    #[serde(default, skip_serializing_if = "String::is_empty")]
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

pub const MAX_TAGS: usize = 8;
pub const MAX_TAG_CHARS: usize = 24;
pub const MAX_GROUP_CHARS: usize = 48;

fn tag_ok(t: &str) -> bool {
    let n = t.chars().count();
    (1..=MAX_TAG_CHARS).contains(&n)
        && t.chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '-' | '_' | '.' | ':' | '/'))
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

/// A user name a saved or remembered host may hold.
pub(crate) fn valid_user(u: &str) -> bool {
    word(u, 64)
}

fn plain_host(h: &str) -> bool {
    valid_host(h) && !h.contains('@')
}

/// A `proxy_jump` value: `[user@]host` hops separated by commas.
pub(crate) fn valid_jump(j: &str) -> bool {
    !j.is_empty()
        && j.len() <= 512
        && j.split(',').all(|hop| {
            let (u, h) = hop
                .rsplit_once('@')
                .map_or((None, hop), |(u, h)| (Some(u), h));
            u.is_none_or(|u| word(u, 64)) && plain_host(h)
        })
}

/// An ssh config alias that ssh can be given as one argv item: printable ASCII, no space, quote,
/// comma or pattern character, and never an option.
pub fn valid_alias(a: &str) -> bool {
    !a.is_empty()
        && a.len() <= 255
        && !a.starts_with('-')
        && !crate::redact::carries_password(a)
        && a.chars().all(|c| {
            c.is_ascii_graphic() && !matches!(c, '"' | '\\' | '\'' | ',' | '*' | '?' | '!')
        })
}

/// The rule for a group name, surrounding space already removed.
pub(crate) fn valid_group(g: &str) -> bool {
    g.trim() == g
        && !g.is_empty()
        && g.chars().count() <= MAX_GROUP_CHARS
        && !g.chars().any(char::is_control)
}

/// What [`valid_group`] asks, for a refusal.
pub(crate) fn group_rule() -> String {
    format!("group must be 1..{MAX_GROUP_CHARS} printable characters")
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
        if self.proxy_jump.as_deref().is_some_and(|j| !valid_jump(j)) {
            return Err("invalid proxy_jump".into());
        }
        if self.keepalive_secs.is_some_and(|k| k > 300) {
            return Err("keepalive_secs must be 0..=300".into());
        }
        if self.ssh_alias.as_deref().is_some_and(|a| !valid_alias(a)) {
            return Err("invalid ssh_alias".into());
        }
        if self.source.is_some() && self.ssh_alias.is_none() {
            return Err("source needs ssh_alias".into());
        }
        if let Some(s) = &self.source
            && (!s.starts_with('/') || s.len() > 1024 || s.chars().any(|c| c.is_control()))
        {
            return Err("source must be an absolute path".into());
        }
        if self.group.as_deref().is_some_and(|g| !valid_group(g)) {
            return Err(group_rule());
        }
        if self
            .environment
            .as_deref()
            .is_some_and(|e| !super::environments::valid_name(e))
        {
            return Err(
                "environment is a label name: 1..32 lower-case letters, digits, - or _".into(),
            );
        }
        if let Some(d) = &self.upload_dir {
            let ok = d == "~"
                || (!d.is_empty()
                    && d.len() <= 1024
                    && (d == "/" || d.starts_with('/') || d.starts_with("~/"))
                    && !d.chars().any(char::is_control)
                    && !d.split('/').any(|c| c == ".."));
            if !ok {
                return Err(
                    "upload_dir must be an absolute remote directory (or ~/…), without ..".into(),
                );
            }
        }
        if self.tags.len() > MAX_TAGS || !self.tags.iter().all(|t| tag_ok(t)) {
            return Err(format!(
                "tags: at most {MAX_TAGS}, each 1..{MAX_TAG_CHARS} letters, digits or - _ . : /"
            ));
        }
        super::forward_rules::validate_all(&self.forward_rules).map_err(|e| e.0)?;
        Ok(())
    }
}

/// Applies the given JSON fields over `p` (unknown fields are an error, so typos do not pass).
pub fn patch(p: &mut Profile, fields: &Value) -> Result<(), String> {
    let before_host = p.host.clone();
    let obj = fields.as_object().ok_or("params must be an object")?;
    for (k, v) in obj {
        // Refused as given, before anything is trimmed or cut; the message repeats nothing.
        let texts = v.as_array().map_or(std::slice::from_ref(v), Vec::as_slice);
        // In a name a person reads, the two joiners are part of words and emoji.
        let name = matches!(k.as_str(), "label" | "group" | "tags");
        if texts
            .iter()
            .filter_map(Value::as_str)
            .any(|t| super::ssh_text::holds_hidden(t, name))
        {
            return Err(super::ssh_text::HIDDEN.into());
        }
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
            "ssh_alias" => {
                p.ssh_alias = opt(v)?;
                if p.ssh_alias.is_none() {
                    p.source = None;
                }
            }
            "group" => {
                // Surrounding space is not part of the name; an empty one clears it.
                p.group = opt(v)?
                    .map(|g| g.trim().to_string())
                    .filter(|g| !g.is_empty())
            }
            "tags" => {
                let list = v.as_array().ok_or("tags must be a list of text")?;
                let mut tags: Vec<String> = Vec::new();
                for t in list {
                    let t = t.as_str().ok_or("tags must be a list of text")?.trim();
                    if !tags.iter().any(|x| x.to_lowercase() == t.to_lowercase()) {
                        tags.push(t.to_string());
                    }
                }
                p.tags = tags;
            }
            "favorite" => p.favorite = v.as_bool().ok_or("favorite must be bool")?,
            "environment" => p.environment = opt(v)?.filter(|e| !e.is_empty()),
            "identities_only" => {
                p.identities_only = v.as_bool().ok_or("identities_only must be bool")?
            }
            "upload_dir" => p.upload_dir = opt(v)?.filter(|e| !e.is_empty()),
            other => return Err(format!("unknown field {other}")),
        }
    }
    if p.ssh_alias.is_some() && !p.id.is_empty() && p.host != before_host {
        return Err(
            "host comes from the ssh config alias; set ssh_alias to null first to use host directly"
                .into(),
        );
    }
    p.validate()
}

/// `host.list`'s optional filters; every one given must match.
#[derive(Debug, Default, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ListFilter {
    group: Option<String>,
    tag: Option<String>,
    favorite: Option<bool>,
    text: Option<String>,
}

impl ListFilter {
    pub(crate) fn parse(p: Value) -> Result<Self, crate::proto::ErrorBody> {
        if p.is_null() {
            return Ok(Self::default());
        }
        crate::runtime::params(p)
    }

    /// Group and tag compare without case; text is found, without case, in the label, host,
    /// user, group or a tag.
    pub fn keeps(&self, p: &Profile) -> bool {
        let same = |a: &str, b: &str| a.to_lowercase() == b.trim().to_lowercase();
        self.group.as_deref().is_none_or(|g| {
            p.group
                .as_deref()
                .is_some_and(|x| super::environments::same_group(x, g.trim()))
        }) && self
            .tag
            .as_deref()
            .is_none_or(|t| p.tags.iter().any(|x| same(x, t)))
            && self.favorite.is_none_or(|f| p.favorite == f)
            && self.text.as_deref().is_none_or(|t| {
                let t = t.trim().to_lowercase();
                [
                    Some(&p.label),
                    Some(&p.host),
                    p.user.as_ref(),
                    p.group.as_ref(),
                ]
                .into_iter()
                .flatten()
                .chain(&p.tags)
                .any(|x| x.to_lowercase().contains(&t))
            })
    }
}

/// Fields that change how the connection itself is made; editing one drops a live connection.
pub fn connection_changed(a: &Profile, b: &Profile) -> bool {
    (&a.host, &a.user, a.port, &a.identity_file, &a.proxy_jump)
        != (&b.host, &b.user, b.port, &b.identity_file, &b.proxy_jump)
        || a.forward_agent != b.forward_agent
        || a.managed_control != b.managed_control
        || a.keepalive_secs != b.keepalive_secs
        || (&a.ssh_alias, &a.source) != (&b.ssh_alias, &b.source)
        || a.identities_only != b.identities_only
}

/// The part of a connection change that says where the connection goes or who signs in. Only
/// such a change can put right a sign-in or host-key failure.
pub(crate) fn target_changed(a: &Profile, b: &Profile) -> bool {
    (&a.host, &a.user, a.port, &a.identity_file, &a.proxy_jump)
        != (&b.host, &b.user, b.port, &b.identity_file, &b.proxy_jump)
        || (&a.ssh_alias, &a.source) != (&b.ssh_alias, &b.source)
        || a.identities_only != b.identities_only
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
            ssh_alias: None,
            source: None,
            ..Profile::default()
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

    #[test]
    fn an_alias_host_keeps_its_hostname_until_the_alias_is_cleared() {
        let mut p = base();
        p.ssh_alias = Some("web".into());
        p.source = Some("/c".into());
        assert!(patch(&mut p.clone(), &json!({"host": "b.example"})).is_err());
        assert!(patch(&mut p.clone(), &json!({"ssh_alias": "-oX"})).is_err());
        assert!(patch(&mut p.clone(), &json!({"ssh_alias": "a b"})).is_err());
        patch(&mut p, &json!({"user": "ops"})).unwrap();
        patch(&mut p, &json!({"ssh_alias": null, "host": "b.example"})).unwrap();
        assert_eq!((p.host.as_str(), p.source.as_deref()), ("b.example", None));
        let mut q = base();
        q.source = Some("/c".into());
        assert!(q.validate().is_err(), "source without an alias");
    }

    #[test]
    fn old_hosts_files_read_and_write_unchanged() {
        let old = r#"{"id":"h1","label":"l","host":"a.example","user":null,"port":null,"identity_file":null,"proxy_jump":null,"forward_agent":false,"keepalive_secs":15,"managed_control":true}"#;
        let p: Profile = serde_json::from_str(old).unwrap();
        assert_eq!(p.ssh_alias, None);
        assert_eq!(serde_json::to_string(&p).unwrap(), old);
    }
}
