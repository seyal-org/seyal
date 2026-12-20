//! Scoped device/agent tokens (REMOTE-028). The secret is random, shown once and stored only as
//! a SHA-256 hash. A token grants a subset of `read|input|control` (never `approve`), may be
//! limited to named sessions, expires, and can be revoked. `core.auth {token}` on a connection
//! narrows that connection to the grant; it can never widen it.

use std::{
    path::PathBuf,
    time::{SystemTime, UNIX_EPOCH},
};

pub use crate::private::random_hex;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

pub const MAX_TOKENS: usize = 256;
pub const MAX_TTL_SECS: u64 = 30 * 24 * 3600;
const GRANTABLE: &[&str] = &["read", "input", "task", "control", "spawn"];

pub fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

pub fn hash(secret: &str) -> String {
    Sha256::digest(secret.as_bytes())
        .iter()
        .map(|x| format!("{x:02x}"))
        .collect()
}

/// Optional target lists of a token: sessions, panes, hosts.
pub type Targets = (
    Option<Vec<String>>,
    Option<Vec<String>>,
    Option<Vec<String>>,
);

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Grant {
    pub id: String,
    pub label: String,
    /// `device` or `agent`, plus a caller-chosen identity.
    pub kind: String,
    pub subject: String,
    pub scopes: Vec<String>,
    /// When set, only these sessions may be targeted.
    pub sessions: Option<Vec<String>>,
    /// When set, only these panes may be targeted.
    #[serde(default)]
    pub panes: Option<Vec<String>>,
    /// When set, only these hosts may be targeted.
    #[serde(default)]
    pub hosts: Option<Vec<String>>,
    pub expires: u64,
    pub revoked: bool,
    /// SHA-256 of the secret; the secret itself is never stored.
    pub hash: String,
    /// The managed-caller profile this grant was minted from (`profiles.rs`), if any.
    #[serde(default)]
    pub profile: Option<String>,
    /// When set, the only actions (besides the open ones) this grant may call.
    #[serde(default)]
    pub actions: Option<Vec<String>>,
    /// Presentable once: the first `core.auth` consumes it, atomically.
    #[serde(default)]
    pub single_use: bool,
    #[serde(default)]
    pub used: bool,
    /// The `policy::POLICY_REVISION` it was issued under; `None` for a grant that predates this.
    #[serde(default)]
    pub policy_revision: Option<u32>,
}

/// What a grant is limited to beyond scopes and targets.
#[derive(Clone, Debug, Default)]
pub struct Extras {
    pub profile: Option<String>,
    pub actions: Option<Vec<String>>,
    pub single_use: bool,
}

impl Grant {
    pub fn view(&self) -> Value {
        json!({"token_id": self.id, "label": self.label, "kind": self.kind, "subject": self.subject,
            "scopes": self.scopes, "sessions": self.sessions, "panes": self.panes, "hosts": self.hosts, "expires": self.expires,
            "profile": self.profile, "actions": self.actions, "single_use": self.single_use, "used": self.used,
            "policy_revision": self.policy_revision,
            "isolation": crate::access::isolation_status()["managed_callers"],
            "revoked": self.revoked, "active": self.active(now())})
    }
    pub fn active(&self, at: u64) -> bool {
        !self.revoked && at < self.expires
    }

    pub(crate) fn policy_is_current(&self) -> bool {
        // Unversioned lists predate the split between destinations and saved profile IDs.
        self.policy_revision.map_or(self.hosts.is_none(), |r| {
            r == crate::policy::POLICY_REVISION
        })
    }
}

/// One job or agent a grant started: kind, id and, for an agent, the session it lives in.
pub type Owned = (&'static str, String, Option<String>);

#[derive(Default)]
pub struct Tokens {
    pub items: Vec<Grant>,
    pub next: u64,
    pub file: Option<PathBuf>,
    pub store: crate::store_schema::StoreStatus,
    /// Jobs and agents started under each token id (not persisted: work does not survive a restart).
    pub owned: std::collections::HashMap<String, Vec<Owned>>,
}

/// On-disk schema of tokens.json (0 was the bare array).
pub const STORE_SCHEMA: u32 = 1;

impl Tokens {
    pub fn load(file: Option<PathBuf>) -> Tokens {
        let (payload, store) = match &file {
            Some(f) => crate::store_schema::open_as::<Vec<Grant>>(f, STORE_SCHEMA, &|_, p| Some(p)),
            None => (None, Default::default()),
        };
        let items: Vec<Grant> = payload.unwrap_or_default();
        let next = items
            .iter()
            .filter_map(|g| g.id.strip_prefix('t')?.parse::<u64>().ok())
            .max()
            .unwrap_or(0);
        Tokens {
            items,
            next,
            file,
            store,
            owned: Default::default(),
        }
    }

    /// Writes the table unless the store is frozen. A failed or refused write is recorded in
    /// `store` and returned; the table in memory is unchanged by it.
    fn commit(&mut self) -> Result<(), (String, String)> {
        let Some(f) = &self.file else { return Ok(()) };
        if self.store.frozen.is_some() {
            self.store.note_dropped();
            return Err((
                "store_frozen".into(),
                "the token store is frozen (rolled back, or from a newer build) and cannot be saved until restart".into(),
            ));
        }
        let v = serde_json::to_value(&self.items)
            .map_err(|e| ("internal".to_string(), e.to_string()))?;
        let r = crate::store_schema::write(f, STORE_SCHEMA, &v);
        self.store.note_write(&r);
        r.map_err(|e| {
            (
                "persist_failed".into(),
                format!(
                    "the token store could not be saved ({:?}); nothing was changed on disk",
                    e.kind()
                ),
            )
        })
    }

    /// Saves after a change that only ever narrows access (revoke, use, removal): the change
    /// stays in effect in memory even if the disk refuses it. See [`Tokens::durable`].
    fn save(&mut self) {
        let _ = self.commit();
    }

    /// Tries again after a failed save (a no-op when the last save worked or the store is frozen).
    pub fn retry_save(&mut self) {
        if self.store.write_error.is_some() && self.store.frozen.is_none() {
            let _ = self.commit();
        }
    }

    /// True when the table on disk matches memory (no failed save, not frozen). A revocation made
    /// while this is false holds until restart only; the caller is told.
    pub fn durable(&self) -> bool {
        self.store.frozen.is_none() && self.store.write_error.is_none()
    }

    /// Makes a table usable again after a panic poisoned its lock mid-change (F11). What memory
    /// holds may be half-changed, so only what the disk confirms is kept: the grants stored in the
    /// file that memory also lists, with any revocation or use seen in memory carried over
    /// (state only ever narrows). A table with no file to check against, or whose file cannot be
    /// read back, is emptied and frozen: nothing authenticates and nothing is written over the
    /// stored file. Returns true when the table was kept.
    pub fn revalidate(&mut self) -> bool {
        let reloaded = self
            .file
            .clone()
            .map(|f| Tokens::load(Some(f)))
            .filter(|t| t.store.frozen.is_none() && t.store.quarantined.is_none());
        let Some(disk) = reloaded else {
            self.items.clear();
            self.store.frozen =
                Some("poisoned lock: stored grants could not be validated; all dropped".into());
            return false;
        };
        let mut items = disk.items;
        items.retain(|d| self.items.iter().any(|m| m.id == d.id));
        for d in &mut items {
            if let Some(m) = self.items.iter().find(|m| m.id == d.id && m.hash == d.hash) {
                d.revoked |= m.revoked;
                d.used |= m.used;
            }
        }
        self.items = items;
        self.next = self.next.max(disk.next);
        true
    }

    /// Issues a token; returns its id and the one-time secret.
    pub fn issue(
        &mut self,
        label: &str,
        kind: &str,
        subject: &str,
        scopes: Vec<String>,
        sessions: Option<Vec<String>>,
        ttl_secs: u64,
    ) -> Result<(String, String), (String, String)> {
        self.issue_targets(
            label,
            kind,
            subject,
            scopes,
            (sessions, None, None),
            ttl_secs,
        )
    }

    /// Like `issue`, with target lists for sessions, panes and hosts (each, when given, limits
    /// the token to exactly those).
    pub fn issue_targets(
        &mut self,
        label: &str,
        kind: &str,
        subject: &str,
        scopes: Vec<String>,
        targets: Targets,
        ttl_secs: u64,
    ) -> Result<(String, String), (String, String)> {
        self.issue_with(
            label,
            kind,
            subject,
            scopes,
            targets,
            ttl_secs,
            Extras::default(),
        )
    }

    /// Like `issue_targets`, with a profile, an action allowlist and single use.
    #[allow(clippy::too_many_arguments, reason = "one grant, every bound named")]
    pub fn issue_with(
        &mut self,
        label: &str,
        kind: &str,
        subject: &str,
        scopes: Vec<String>,
        targets: Targets,
        ttl_secs: u64,
        extras: Extras,
    ) -> Result<(String, String), (String, String)> {
        let (sessions, panes, hosts) = targets;
        let bad = |m: &str| Err(("invalid_params".to_string(), m.to_string()));
        if !matches!(kind, "device" | "agent") {
            return bad("kind must be device or agent");
        }
        if label.is_empty() || label.len() > 64 || subject.is_empty() || subject.len() > 128 {
            return bad("label (1..64) and subject (1..128) are required");
        }
        if scopes.is_empty() {
            return bad("scopes must not be empty");
        }
        if let Some(s) = scopes.iter().find(|s| !GRANTABLE.contains(&s.as_str())) {
            return Err((
                "denied".into(),
                format!("scope {s} cannot be granted to a token (grantable: {GRANTABLE:?})"),
            ));
        }
        if ttl_secs == 0 || ttl_secs > MAX_TTL_SECS {
            return bad("ttl_secs must be 1..=2592000");
        }
        for (what, l, max_id_len) in [
            ("sessions", &sessions, 128),
            ("panes", &panes, 128),
            // Saved destinations may contain a 64-byte username plus a 255-byte host.
            ("hosts", &hosts, 320),
        ] {
            if l.as_ref().is_some_and(|s| {
                s.is_empty()
                    || s.len() > 64
                    || s.iter().any(|x| x.is_empty() || x.len() > max_id_len)
            }) {
                return bad(&format!("{what} must list 1..64 ids when given"));
            }
        }
        let at = now();
        self.items
            .retain(|g| g.active(at) || at < g.expires.saturating_add(86_400));
        if self.items.len() >= MAX_TOKENS {
            return Err(("busy".into(), "too many tokens; revoke some".into()));
        }
        let secret = format!(
            "syt_{}",
            random_hex(32).map_err(|e| ("internal".to_string(), e.to_string()))?
        );
        self.next += 1;
        let id = format!("t{}", self.next);
        let mut scopes = scopes;
        scopes.sort();
        scopes.dedup();
        self.items.push(Grant {
            id: id.clone(),
            label: label.into(),
            kind: kind.into(),
            subject: subject.into(),
            scopes,
            sessions,
            panes,
            hosts,
            expires: at + ttl_secs,
            revoked: false,
            hash: hash(&secret),
            profile: extras.profile,
            actions: extras.actions,
            single_use: extras.single_use,
            used: false,
            policy_revision: Some(crate::policy::POLICY_REVISION),
        });
        // A grant that cannot be stored would vanish at restart: refuse it instead of issuing a
        // secret the caller believes is durable.
        if let Err(e) = self.commit() {
            self.items.pop();
            self.next -= 1;
            return Err(e);
        }
        Ok((id, secret))
    }

    pub fn revoke(&mut self, id: &str) -> bool {
        let Some(g) = self.items.iter_mut().find(|g| g.id == id) else {
            return false;
        };
        g.revoked = true;
        self.save();
        true
    }

    /// Deletes every grant of exactly `subject`.
    pub fn remove_subject(&mut self, subject: &str) -> usize {
        let before = self.items.len();
        self.items.retain(|g| g.subject != subject);
        let n = before - self.items.len();
        if n > 0 {
            self.save();
        }
        n
    }

    /// Deletes every grant whose subject starts with `prefix` (not just revoking: tokens of
    /// short-lived panes would otherwise fill the table). Returns how many went.
    pub fn remove_prefix(&mut self, prefix: &str) -> usize {
        let before = self.items.len();
        self.items.retain(|g| !g.subject.starts_with(prefix));
        let n = before - self.items.len();
        if n > 0 {
            self.save();
        }
        n
    }

    /// Revokes every live token of `subject` (`*`: all). Returns how many changed.
    pub fn revoke_subject(&mut self, subject: &str) -> usize {
        self.revoke_subject_ids(subject).len()
    }

    /// Like `revoke_subject`, naming the tokens that changed.
    pub fn revoke_subject_ids(&mut self, subject: &str) -> Vec<String> {
        let mut ids = vec![];
        for g in self
            .items
            .iter_mut()
            .filter(|g| !g.revoked && (subject == "*" || g.subject == subject))
        {
            g.revoked = true;
            ids.push(g.id.clone());
        }
        if !ids.is_empty() {
            self.save();
        }
        ids
    }

    /// The grant for a presented secret, if it is known, unexpired and unrevoked.
    pub fn verify(&self, secret: &str) -> Result<Grant, (String, String)> {
        self.check(secret, None).cloned()
    }

    fn check(&self, secret: &str, subject: Option<&str>) -> Result<&Grant, (String, String)> {
        let h = hash(secret);
        let denied = |m: &str| Err(("auth_failed".to_string(), m.to_string()));
        match self.items.iter().find(|g| g.hash == h) {
            None => denied("unknown token"),
            Some(g) if g.revoked => denied("token revoked"),
            Some(g) if !g.active(now()) => denied("token expired"),
            Some(g) if !g.policy_is_current() => {
                denied("token was issued under another policy revision; issue a new one")
            }
            Some(g) if subject.is_some_and(|s| s != g.subject) => {
                denied("token belongs to a different caller")
            }
            Some(g) if g.single_use && g.used => denied("single-use token already used"),
            Some(g) => Ok(g),
        }
    }

    /// Presents a secret to bind a connection: like `verify`, additionally requires the claimed
    /// `subject` (when given) to match, and consumes a single-use grant. The check and the
    /// consumption are one step under the caller's `&mut`, so of any number of simultaneous
    /// presentations exactly one succeeds.
    pub fn present(
        &mut self,
        secret: &str,
        subject: Option<&str>,
    ) -> Result<Grant, (String, String)> {
        let h = hash(secret);
        let g = self.check(secret, subject)?.clone();
        if g.single_use
            && let Some(m) = self.items.iter_mut().find(|x| x.hash == h)
        {
            m.used = true;
            // A use that cannot be recorded could be replayed after a restart: refuse this
            // presentation (the grant stays burnt in memory) rather than admit it.
            if self.commit().is_err() {
                return Err((
                    "auth_failed".into(),
                    "single-use token cannot be consumed: the token store is not writable".into(),
                ));
            }
        }
        Ok(g)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn issue_verify_revoke_and_no_escalation() {
        let mut t = Tokens::default();
        let (id, secret) = t
            .issue("phone", "device", "pixel", vec!["read".into()], None, 60)
            .unwrap();
        assert!(secret.starts_with("syt_") && secret.len() > 40);
        assert!(
            !serde_json::to_string(&t.items).unwrap().contains(&secret),
            "stored hashed"
        );
        assert_eq!(t.verify(&secret).unwrap().scopes, ["read"]);
        assert_eq!(t.verify("syt_nope").unwrap_err().0, "auth_failed");
        assert_eq!(
            t.issue("x", "agent", "a", vec!["approve".into()], None, 60)
                .unwrap_err()
                .0,
            "denied"
        );
        assert!(
            t.issue("x", "agent", "a", vec!["read".into()], None, 0)
                .is_err()
        );
        assert!(t.revoke(&id));
        assert_eq!(t.verify(&secret).unwrap_err().1, "token revoked");
        let (_, s2) = t
            .issue("e", "agent", "a", vec!["read".into()], None, 60)
            .unwrap();
        t.items.last_mut().unwrap().expires = now();
        assert_eq!(t.verify(&s2).unwrap_err().1, "token expired");
    }

    #[test]
    fn host_grants_accept_the_longest_saved_destination() {
        let mut tokens = Tokens::default();
        let destination = format!("{}@{}", "u".repeat(64), "h".repeat(255));
        assert_eq!(destination.len(), 320);
        assert!(
            tokens
                .issue_targets(
                    "fixture",
                    "agent",
                    "fixture",
                    vec!["control".into()],
                    (None, None, Some(vec![destination.clone()])),
                    60,
                )
                .is_ok()
        );
        let too_long = format!("{destination}x");
        assert!(
            tokens
                .issue_targets(
                    "fixture",
                    "agent",
                    "fixture",
                    vec!["control".into()],
                    (None, None, Some(vec![too_long])),
                    60,
                )
                .is_err()
        );
    }

    #[test]
    fn a_grant_from_another_policy_revision_or_caller_is_refused() {
        let mut t = Tokens::default();
        let (_, secret) = t
            .issue("p", "agent", "alice", vec!["read".into()], None, 60)
            .unwrap();
        assert_eq!(
            t.items[0].policy_revision,
            Some(crate::policy::POLICY_REVISION)
        );
        assert!(t.verify(&secret).is_ok());
        // A grant that predates the field is accepted; one from another revision is not.
        t.items[0].policy_revision = None;
        assert!(t.verify(&secret).is_ok());
        t.items[0].hosts = Some(vec!["profile/h1".into()]);
        assert_eq!(t.verify(&secret).unwrap_err().0, "auth_failed");
        t.items[0].hosts = None;
        t.items[0].policy_revision = Some(crate::policy::POLICY_REVISION + 1);
        assert_eq!(t.present(&secret, None).unwrap_err().0, "auth_failed");
        t.items[0].policy_revision = Some(9);
        assert_eq!(t.present(&secret, None).unwrap_err().0, "auth_failed");
        t.items[0].policy_revision = Some(crate::policy::POLICY_REVISION);
        assert_eq!(
            t.present(&secret, Some("mallory")).unwrap_err().0,
            "auth_failed"
        );
        assert!(t.present(&secret, Some("alice")).is_ok());
    }

    /// Secret-in-diagnostics check (docs/rust-standards.md): the secret must not appear in the
    /// Debug output of a grant, in any verify error, or in the wire view of a grant.
    #[test]
    fn secret_never_reaches_debug_or_errors() {
        let mut t = Tokens::default();
        let (id, secret) = t
            .issue("phone", "device", "pixel", vec!["read".into()], None, 60)
            .unwrap();
        let grant = t.verify(&secret).unwrap();
        assert!(!format!("{grant:?}").contains(&secret), "Debug of a grant");
        assert!(
            !grant.view().to_string().contains(&secret),
            "view of a grant"
        );
        let wrong = "syt_not-a-real-secret";
        let (_, message) = t.verify(wrong).unwrap_err();
        assert!(
            !message.contains(wrong),
            "error echoes the presented secret"
        );
        assert!(t.revoke(&id));
        let (code, message) = t.verify(&secret).unwrap_err();
        assert!(
            !format!("{code} {message}").contains(&secret),
            "revoked error"
        );
    }

    use crate::sync::LockExt as _;

    fn poison<T: Send>(m: &std::sync::Mutex<T>) {
        std::thread::scope(|sc| {
            let _ = sc
                .spawn(|| {
                    let _g = m.lock().unwrap();
                    panic!("interrupted mutation");
                })
                .join();
        });
        assert!(m.is_poisoned());
    }

    fn tmp_state() -> std::path::PathBuf {
        let d = crate::test_support::root().join(format!(
            "tokp{}-{}",
            std::process::id(),
            random_hex(4).unwrap()
        ));
        std::fs::create_dir_all(&d).unwrap();
        d.join("layout.json")
    }

    #[test]
    fn a_poisoned_token_table_is_validated_against_its_file() {
        let f = tmp_state();
        let rt = crate::runtime::Runtime::with_state(Some(f.clone()));
        let kept = rt
            .tokens()
            .issue("a", "device", "x", vec!["read".into()], None, 600)
            .unwrap();
        let revoked = rt
            .tokens()
            .issue("b", "device", "x", vec!["read".into()], None, 600)
            .unwrap();
        // A grant that exists only in memory (never stored) and a revocation memory knows about.
        rt.tokens().revoke(&revoked.0);
        let file = rt.rx.tokens.locked().file.clone().unwrap();
        let disk_before = std::fs::read(&file).unwrap();
        {
            let mut g = rt.rx.tokens.locked();
            let extra = Grant {
                id: "t999".into(),
                hash: hash("memory-only"),
                ..g.items[0].clone()
            };
            g.items.push(extra);
        }
        poison(&rt.rx.tokens);
        let t = rt.tokens();
        eprintln!(
            "F11 | poisoned token lock | expected only disk-confirmed grants, revocation kept | observed ids={:?}",
            t.items
                .iter()
                .map(|g| (&g.id, g.revoked))
                .collect::<Vec<_>>()
        );
        assert!(
            t.items.iter().all(|g| g.id != "t999"),
            "an unconfirmed grant is dropped"
        );
        assert!(
            t.items
                .iter()
                .find(|g| g.id == kept.0)
                .unwrap()
                .active(now())
        );
        assert!(t.items.iter().find(|g| g.id == revoked.0).unwrap().revoked);
        assert!(t.verify(&kept.1).is_ok());
        drop(t);
        assert!(!rt.rx.tokens.is_poisoned());
        assert_eq!(
            std::fs::read(&file).unwrap(),
            disk_before,
            "validation does not write"
        );
    }

    #[test]
    fn a_poisoned_token_table_with_unreadable_storage_fails_closed() {
        let f = tmp_state();
        let rt = crate::runtime::Runtime::with_state(Some(f));
        let (_, secret) = rt
            .tokens()
            .issue("a", "device", "x", vec!["read".into()], None, 600)
            .unwrap();
        let file = rt.rx.tokens.locked().file.clone().unwrap();
        std::fs::write(&file, b"{ torn").unwrap();
        poison(&rt.rx.tokens);
        let t = rt.tokens();
        assert!(
            t.items.is_empty() && t.verify(&secret).is_err(),
            "nothing authenticates"
        );
        assert!(t.store.frozen.is_some());
        drop(t);
        // The damaged file was set aside whole (not deleted, not overwritten).
        let aside: Vec<_> = std::fs::read_dir(file.parent().unwrap())
            .unwrap()
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().contains(".corrupt-"))
            .collect();
        assert_eq!(aside.len(), 1);
        assert_eq!(std::fs::read(aside[0].path()).unwrap(), b"{ torn");
        let mut t = rt.tokens();
        assert_eq!(
            t.issue("c", "device", "x", vec!["read".into()], None, 60)
                .unwrap_err()
                .0,
            "store_frozen"
        );
    }

    #[test]
    fn a_runtime_with_no_file_empties_a_poisoned_table_and_poisoned_approvals_are_dropped() {
        let rt = crate::runtime::Runtime::new();
        let (_, secret) = rt
            .tokens()
            .issue("a", "device", "x", vec!["read".into()], None, 600)
            .unwrap();
        poison(&rt.rx.tokens);
        poison(&rt.approvals);
        let repaired = rt.repair_poisoned_locks();
        assert!(
            repaired.contains(&"tokens") && repaired.contains(&"approvals"),
            "{repaired:?}"
        );
        assert!(rt.tokens().verify(&secret).is_err());
    }
}
