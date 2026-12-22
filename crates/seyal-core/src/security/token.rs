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
const EXPIRY_GRACE_SECS: u64 = 86_400;
const MAX_INACTIVE_HISTORY: usize = 256;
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

/// Internal ownership for grants that runtime lifecycle code may retire.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "session", rename_all = "snake_case")]
pub(crate) enum Origin {
    User,
    Pane(String),
}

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
    /// Runtime ownership marker. `None` is an older unmarked record and is never deleted as a
    /// pane credential; ambiguous legacy pane-shaped records require reissue at authentication.
    #[serde(default)]
    pub(crate) origin: Option<Origin>,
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
            "revoked": self.revoked, "active": self.authenticatable(now()),
            "usable": self.authenticatable(now()),
            "unusable_reason": self.unusable_reason(now())})
    }
    pub fn active(&self, at: u64) -> bool {
        !self.revoked && at < self.expires
    }

    /// Whether a stored grant can authenticate or continue owning work on this revision.
    pub(crate) fn authenticatable(&self, at: u64) -> bool {
        self.active(at)
            && self
                .policy_revision
                .is_none_or(|revision| revision == crate::policy::POLICY_REVISION)
            && !(self.origin.is_none() && legacy_pane_shape(self))
    }

    pub(crate) fn unusable_reason(&self, at: u64) -> Option<&'static str> {
        if self.revoked {
            Some("revoked")
        } else if at >= self.expires {
            Some("expired")
        } else if self
            .policy_revision
            .is_some_and(|revision| revision != crate::policy::POLICY_REVISION)
        {
            Some("policy_revision")
        } else if self.origin.is_none() && legacy_pane_shape(self) {
            Some("ambiguous_legacy_pane")
        } else {
            None
        }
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
    /// Fault seam for the table's writes (tests only; `None` writes normally).
    pub inject: Option<std::sync::Arc<dyn crate::private::Inject + Send + Sync>>,
}

/// On-disk schema of tokens.json (0 was the bare array).
pub const STORE_SCHEMA: u32 = 2;

#[derive(Clone, Debug, Serialize, Deserialize)]
struct StoredTokens {
    #[serde(default)]
    next: u64,
    items: Vec<Grant>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum StoredPayload {
    Current(StoredTokens),
    Legacy(Vec<Grant>),
}

impl Tokens {
    pub fn load(file: Option<PathBuf>) -> Tokens {
        let (payload, store) = match &file {
            Some(f) => {
                crate::store_schema::open_as::<StoredPayload>(f, STORE_SCHEMA, &|_, payload| {
                    Some(payload)
                })
            }
            None => (None, Default::default()),
        };
        let (items, persisted_next) = match payload {
            Some(StoredPayload::Current(stored)) => (stored.items, stored.next),
            Some(StoredPayload::Legacy(items)) => (items, 0),
            None => (Vec::new(), 0),
        };
        let rows_next = items
            .iter()
            .filter_map(|g| g.id.strip_prefix('t')?.parse::<u64>().ok())
            .max()
            .unwrap_or(0);
        let next = persisted_next.max(rows_next);
        Tokens {
            items,
            next,
            file,
            store,
            owned: Default::default(),
            inject: None,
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
        let v = serde_json::to_value(StoredTokens {
            next: self.next,
            items: self.items.clone(),
        })
        .map_err(|e| ("internal".to_string(), e.to_string()))?;
        let r = match &self.inject {
            Some(i) => crate::store_schema::write_with(f, STORE_SCHEMA, &v, i.as_ref()),
            None => crate::store_schema::write(f, STORE_SCHEMA, &v),
        };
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
        if self.commit().is_err() {
            self.fail_closed();
        }
    }

    /// After a narrowing change could not be saved: if the file on disk still holds a broader
    /// table (a grant that memory has revoked, used or removed), sets it aside so a restart finds
    /// no grants instead of reviving that one. Renaming needs no new data blocks, so it can work
    /// where the write failed (disk full). The in-memory table stays the truth: the retry writes
    /// it whole. If the rename fails too, the reply already says the change is not durable.
    fn fail_closed(&mut self) {
        let Some(f) = self.file.clone() else { return };
        if self.store.frozen.is_some() || !self.disk_is_broader(&f) {
            return;
        }
        if let Ok(aside) = crate::private::set_aside(&f, "revoke-pending") {
            self.store.quarantined = Some(aside);
        }
    }

    /// True when the stored table could authenticate something memory no longer allows. A missing
    /// or unparseable file cannot (the next load starts empty or quarantines it).
    fn disk_is_broader(&self, f: &std::path::Path) -> bool {
        let bytes = match crate::private::read_bounded(f, crate::store_schema::MAX_STATE_BYTES) {
            Ok(b) => b,
            Err(e) => return e.kind() != std::io::ErrorKind::NotFound,
        };
        let Ok(doc) = serde_json::from_slice::<serde_json::Value>(&bytes) else {
            return false;
        };
        let data = doc.get("data").unwrap_or(&doc);
        let rows = data.get("items").unwrap_or(data);
        let Some(rows) = rows.as_array() else {
            return false;
        };
        rows.iter().any(|d| {
            let flag = |v: &serde_json::Value, k: &str| v.get(k).and_then(|x| x.as_bool()) == Some(true);
            let Some(id) = d.get("id").and_then(|x| x.as_str()) else {
                return false;
            };
            match self.items.iter().find(|m| m.id == id) {
                // Gone from memory: only a live row matters (history pruning drops old ones).
                None => {
                    !flag(d, "revoked")
                        && d.get("expires").and_then(|x| x.as_u64()).is_some_and(|e| e > now())
                }
                Some(m) => (m.revoked && !flag(d, "revoked")) || (m.used && !flag(d, "used")),
            }
        })
    }

    /// Persists the table after a lifecycle transaction has released its other locks.
    pub(crate) fn save_current(&mut self) {
        self.save();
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
        self.issue_with_origin(
            label,
            kind,
            subject,
            scopes,
            targets,
            ttl_secs,
            extras,
            Some(Origin::User),
        )
    }

    /// Issues a runtime-owned credential for one pane session.
    pub fn issue_pane(
        &mut self,
        label: &str,
        subject: &str,
        scopes: Vec<String>,
        targets: Targets,
        ttl_secs: u64,
        session: &str,
    ) -> Result<(String, String), (String, String)> {
        self.issue_with_origin(
            label,
            "agent",
            subject,
            scopes,
            targets,
            ttl_secs,
            Extras::default(),
            Some(Origin::Pane(session.to_string())),
        )
    }

    /// Retains inactive history through the expiry grace and bounds ordinary history separately
    /// from exact ambiguous legacy rows, which have their own finite migration allowance.
    fn retain_history(&mut self, at: u64) {
        self.items
            .retain(|g| at < g.expires.saturating_add(EXPIRY_GRACE_SECS));
        let mut inactive: Vec<(u64, String)> = self
            .items
            .iter()
            .filter(|g| {
                !g.authenticatable(at) && g.unusable_reason(at) != Some("ambiguous_legacy_pane")
            })
            .map(|g| {
                (
                    g.id.strip_prefix('t')
                        .and_then(|id| id.parse().ok())
                        .unwrap_or(u64::MAX),
                    g.id.clone(),
                )
            })
            .collect();
        inactive.sort_by_key(|(number, _)| *number);
        let evict = inactive
            .iter()
            .take(inactive.len().saturating_sub(MAX_INACTIVE_HISTORY))
            .map(|(_, id)| id.as_str())
            .collect::<std::collections::HashSet<_>>();
        self.items.retain(|g| !evict.contains(g.id.as_str()));
    }

    #[allow(
        clippy::too_many_arguments,
        reason = "one grant, every bound and owner named"
    )]
    fn issue_with_origin(
        &mut self,
        label: &str,
        kind: &str,
        subject: &str,
        scopes: Vec<String>,
        targets: Targets,
        ttl_secs: u64,
        extras: Extras,
        origin: Option<Origin>,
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
        for (what, l) in [
            ("sessions", &sessions),
            ("panes", &panes),
            ("hosts", &hosts),
        ] {
            if l.as_ref().is_some_and(|s| {
                s.is_empty() || s.len() > 64 || s.iter().any(|x| x.is_empty() || x.len() > 128)
            }) {
                return bad(&format!("{what} must list 1..64 ids when given"));
            }
        }
        let at = now();
        let secret = format!(
            "syt_{}",
            random_hex(32).map_err(|e| ("internal".to_string(), e.to_string()))?
        );
        let original_items = self.items.clone();
        let original_next = self.next;
        self.retain_history(at);
        let usable = self.items.iter().filter(|g| g.authenticatable(at)).count();
        if usable >= MAX_TOKENS {
            self.items = original_items;
            return Err(("busy".into(), "too many tokens; revoke some".into()));
        }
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
            origin,
        });
        // A grant that cannot be stored would vanish at restart: refuse it instead of issuing a
        // secret the caller believes is durable.
        if let Err(e) = self.commit() {
            self.items = original_items;
            self.next = original_next;
            return Err(e);
        }
        Ok((id, secret))
    }

    pub fn revoke(&mut self, id: &str) -> bool {
        let Some(g) = self.items.iter_mut().find(|g| g.id == id) else {
            return false;
        };
        g.revoked = true;
        self.retain_history(now());
        self.save();
        true
    }

    /// Whether `id` is known and has been revoked.
    pub(crate) fn is_revoked(&self, id: &str) -> bool {
        self.items.iter().any(|g| g.id == id && g.revoked)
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

    /// Retires only runtime-issued credentials owned by `session`.
    pub fn remove_pane_session(&mut self, session: &str) -> usize {
        self.remove_pane_sessions(&[session.to_string()])
    }

    /// Retires pane credentials for several sessions with one durable store rewrite.
    pub fn remove_pane_sessions(&mut self, sessions: &[String]) -> usize {
        let n = self.remove_pane_sessions_in_memory(sessions);
        if n > 0 {
            self.save();
        }
        n
    }

    /// Retires pane credentials in memory; lifecycle callers persist after releasing session locks.
    pub(crate) fn remove_pane_sessions_in_memory(&mut self, sessions: &[String]) -> usize {
        let sessions: std::collections::HashSet<&str> =
            sessions.iter().map(String::as_str).collect();
        let before = self.items.len();
        self.items
            .retain(|g| !matches!(&g.origin, Some(Origin::Pane(owner)) if sessions.contains(owner.as_str())));
        before - self.items.len()
    }

    /// Removes one pane credential created for a start that failed before publication.
    pub fn remove_pane_credential(&mut self, session: &str, secret: &str) -> usize {
        let secret_hash = hash(secret);
        let before = self.items.len();
        self.items.retain(|g| {
            !matches!(&g.origin, Some(Origin::Pane(owner)) if owner == session)
                || g.hash != secret_hash
        });
        let n = before - self.items.len();
        if n > 0 {
            self.save();
        }
        n
    }

    /// Keeps the credential just published and retires older pane credentials for its session.
    pub fn replace_pane_credentials(&mut self, session: &str, keep_secret: Option<&str>) -> usize {
        let n = self.replace_pane_credentials_in_memory(session, keep_secret);
        if n > 0 {
            self.save();
        }
        n
    }

    /// Replaces pane credentials in memory without doing disk I/O under a lifecycle lock.
    pub(crate) fn replace_pane_credentials_in_memory(
        &mut self,
        session: &str,
        keep_secret: Option<&str>,
    ) -> usize {
        let keep_hash = keep_secret.map(hash);
        let before = self.items.len();
        self.items.retain(|g| {
            !matches!(&g.origin, Some(Origin::Pane(owner)) if owner == session)
                || keep_hash.as_ref().is_some_and(|hash| hash == &g.hash)
        });
        before - self.items.len()
    }

    /// Retires pane credentials whose sessions are not live during startup.
    pub fn remove_stale_pane_sessions(
        &mut self,
        live: &std::collections::HashSet<String>,
    ) -> usize {
        let before = self.items.len();
        self.items.retain(
            |g| !matches!(&g.origin, Some(Origin::Pane(session)) if !live.contains(session)),
        );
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
            self.retain_history(now());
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
            Some(g)
                if g.policy_revision
                    .is_some_and(|r| r != crate::policy::POLICY_REVISION) =>
            {
                denied("token was issued under another policy revision; issue a new one")
            }
            Some(g) if subject.is_some_and(|s| s != g.subject) => {
                denied("token belongs to a different caller")
            }
            Some(g) if g.single_use && g.used => denied("single-use token already used"),
            Some(g) if g.origin.is_none() && legacy_pane_shape(g) => {
                denied("legacy pane credential must be reissued by restarting its session")
            }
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

fn legacy_pane_shape(g: &Grant) -> bool {
    let Some(session) = g.subject.strip_prefix("pane-session:") else {
        return false;
    };
    if !numbered_id(session, 's') {
        return false;
    }
    let singleton = vec![session.to_string()];
    let scopes = if g.panes.is_some() {
        vec!["input".to_string(), "read".to_string(), "spawn".to_string()]
    } else {
        vec!["input".to_string(), "read".to_string()]
    };
    let label_matches = match &g.panes {
        None => g.label == format!("session {session}"),
        Some(panes) if panes.len() == 1 && numbered_id(&panes[0], 'p') => {
            g.label == format!("pane {}", panes[0])
        }
        Some(_) => false,
    };
    g.kind == "agent"
        && label_matches
        && g.sessions.as_ref() == Some(&singleton)
        && g.scopes == scopes
        && g.hosts.is_none()
        && g.profile.is_none()
        && g.actions.is_none()
        && !g.single_use
        && !g.used
}

fn numbered_id(value: &str, prefix: char) -> bool {
    value.strip_prefix(prefix).is_some_and(|digits| {
        !digits.is_empty()
            && digits.bytes().all(|byte| byte.is_ascii_digit())
            && digits.parse::<u64>().is_ok_and(|number| number > 0)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sync::LockExt as _;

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
    fn pane_retirement_preserves_user_grants_with_the_same_subject() {
        let file = tmp_state();
        let rt = crate::runtime::Runtime::with_state(Some(file.clone()));
        let subject = "pane-session:s7";
        let user = rt
            .call(
                "token.issue",
                json!({"label": "User grant", "kind": "agent", "subject": subject,
                    "scopes": ["read"], "sessions": ["s7"], "ttl_secs": 600}),
            )
            .unwrap();
        let mut tokens = rt.tokens();
        let pane = tokens
            .issue_pane(
                "pane p7",
                subject,
                vec!["read".into(), "input".into(), "spawn".into()],
                (Some(vec!["s7".into()]), Some(vec!["p7".into()]), None),
                600,
                "s7",
            )
            .unwrap();

        assert_eq!(tokens.remove_pane_session("s7"), 1);
        assert!(tokens.verify(user["token"].as_str().unwrap()).is_ok());
        assert_eq!(tokens.verify(&pane.1).unwrap_err().0, "auth_failed");
        drop(tokens);

        let pane = rt
            .tokens()
            .issue_pane(
                "pane p7",
                subject,
                vec!["read".into(), "input".into(), "spawn".into()],
                (Some(vec!["s7".into()]), Some(vec!["p7".into()]), None),
                600,
                "s7",
            )
            .unwrap();
        rt.end_session("s7");
        assert!(rt.tokens().verify(user["token"].as_str().unwrap()).is_ok());
        assert!(rt.tokens().verify(&pane.1).is_err());
        let _ = rt.shutdown(std::time::Duration::from_secs(1));

        let restarted = crate::runtime::Runtime::with_state(Some(file));
        assert!(
            restarted
                .tokens()
                .verify(user["token"].as_str().unwrap())
                .is_ok()
        );
        let _ = restarted.shutdown(std::time::Duration::from_secs(1));
    }

    #[test]
    fn failed_replacement_removes_only_its_new_pane_credential() {
        let mut tokens = Tokens::default();
        let targets = (Some(vec!["s10".into()]), Some(vec!["p10".into()]), None);
        let old = tokens
            .issue_pane(
                "pane p10",
                "pane-session:s10",
                vec!["read".into(), "input".into(), "spawn".into()],
                targets.clone(),
                600,
                "s10",
            )
            .unwrap();
        let failed = tokens
            .issue_pane(
                "pane p10",
                "pane-session:s10",
                vec!["read".into(), "input".into(), "spawn".into()],
                targets.clone(),
                600,
                "s10",
            )
            .unwrap();
        assert_eq!(tokens.remove_pane_credential("s10", &failed.1), 1);
        assert!(tokens.verify(&old.1).is_ok());
        assert!(tokens.verify(&failed.1).is_err());

        let published = tokens
            .issue_pane(
                "pane p10",
                "pane-session:s10",
                vec!["read".into(), "input".into(), "spawn".into()],
                targets,
                600,
                "s10",
            )
            .unwrap();
        assert_eq!(
            tokens.replace_pane_credentials("s10", Some(&published.1)),
            1
        );
        assert!(tokens.verify(&old.1).is_err());
        assert!(tokens.verify(&published.1).is_ok());
    }

    #[test]
    fn ambiguous_legacy_pane_shape_requires_reissue_and_is_preserved() {
        let mut tokens = Tokens::default();
        let (_, secret) = tokens
            .issue_targets(
                "session s8",
                "agent",
                "pane-session:s8",
                vec!["read".into(), "input".into()],
                (Some(vec!["s8".into()]), None, None),
                600,
            )
            .unwrap();
        tokens.items[0].origin = None;
        let (_, ordinary) = tokens
            .issue(
                "ordinary",
                "agent",
                "pane-session:ordinary",
                vec!["read".into()],
                None,
                600,
            )
            .unwrap();
        tokens.items[1].origin = None;
        let (_, attached_with_session_label) = tokens
            .issue_targets(
                "session s8",
                "agent",
                "pane-session:s8",
                vec!["read".into(), "input".into(), "spawn".into()],
                (Some(vec!["s8".into()]), Some(vec!["p8".into()]), None),
                600,
            )
            .unwrap();
        tokens.items[2].origin = None;

        assert_eq!(tokens.verify(&secret).unwrap_err().0, "auth_failed");
        assert_eq!(tokens.remove_pane_session("s8"), 0);
        assert_eq!(tokens.remove_stale_pane_sessions(&Default::default()), 0);
        assert!(tokens.verify(&ordinary).is_ok());
        assert!(tokens.verify(&attached_with_session_label).is_ok());
        assert_eq!(tokens.items.len(), 3);

        let arbitrary_session = Grant {
            id: "t900".into(),
            label: "session unusual".into(),
            kind: "agent".into(),
            subject: "pane-session:ordinary".into(),
            scopes: vec!["input".into(), "read".into()],
            sessions: Some(vec!["ordinary".into()]),
            panes: None,
            hosts: None,
            expires: now() + 600,
            revoked: false,
            hash: hash("arbitrary"),
            profile: None,
            actions: None,
            single_use: false,
            used: false,
            policy_revision: Some(crate::policy::POLICY_REVISION),
            origin: None,
        };
        assert!(!legacy_pane_shape(&arbitrary_session));

        let rt = crate::runtime::Runtime::new();
        let old_shape = rt
            .call(
                "token.issue",
                json!({"label": "session s9", "kind": "agent", "subject": "pane-session:s9",
                    "scopes": ["read", "input"], "sessions": ["s9"], "ttl_secs": 600}),
            )
            .unwrap();
        let old_id = old_shape["token_id"].as_str().unwrap().to_string();
        rt.tokens().items[0].origin = None;
        assert!(!rt.token_active(&old_id));
        let _ = rt.shutdown(std::time::Duration::from_secs(1));
    }

    #[test]
    fn legacy_and_policy_mismatched_rows_are_visible_but_do_not_consume_issuance_slots() {
        let mut tokens = Tokens::default();
        let at = now();
        let mut legacy = Grant {
            id: "t1".into(),
            label: "session s1".into(),
            kind: "agent".into(),
            subject: "pane-session:s1".into(),
            scopes: vec!["input".into(), "read".into()],
            sessions: Some(vec!["s1".into()]),
            panes: None,
            hosts: None,
            expires: at + 10_000,
            revoked: false,
            hash: hash("legacy"),
            profile: None,
            actions: None,
            single_use: false,
            used: false,
            policy_revision: Some(crate::policy::POLICY_REVISION),
            origin: None,
        };
        tokens.items.push(legacy.clone());
        for i in 2..=MAX_TOKENS {
            legacy.id = format!("t{i}");
            legacy.subject = format!("user-{i}");
            legacy.label = format!("user grant {i}");
            legacy.hash = hash(&format!("user-{i}"));
            legacy.policy_revision = Some(crate::policy::POLICY_REVISION + 1);
            legacy.origin = Some(Origin::User);
            tokens.items.push(legacy.clone());
        }
        tokens.next = MAX_TOKENS as u64;
        let before = tokens.items.clone();
        let (issued, _) = tokens
            .issue("fresh", "device", "fresh", vec!["read".into()], None, 600)
            .unwrap();
        assert_eq!(tokens.items.len(), MAX_TOKENS + 1);
        assert!(
            tokens
                .items
                .iter()
                .take(MAX_TOKENS)
                .zip(before)
                .all(|(a, b)| a.id == b.id && a.hash == b.hash)
        );
        assert!(
            tokens
                .items
                .iter()
                .find(|g| g.id == issued)
                .unwrap()
                .authenticatable(at)
        );
        assert_eq!(
            tokens.items[0].unusable_reason(at),
            Some("ambiguous_legacy_pane")
        );
        assert_eq!(tokens.items[1].unusable_reason(at), Some("policy_revision"));
    }

    #[test]
    fn revoke_frees_a_usable_slot_and_failed_issue_restores_the_original_table() {
        let mut tokens = Tokens::default();
        let mut first = String::new();
        for i in 0..MAX_TOKENS {
            let (id, _) = tokens
                .issue(
                    &format!("grant {i}"),
                    "device",
                    &format!("user-{i}"),
                    vec!["read".into()],
                    None,
                    600,
                )
                .unwrap();
            if i == 0 {
                first = id;
            }
        }
        let dir = crate::test_support::unique_dir("token-revoked-history");
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("tokens.json");
        tokens.file = Some(file.clone());
        tokens.commit().unwrap();
        assert!(tokens.revoke(&first));
        let (replacement, _) = tokens
            .issue(
                "replacement",
                "device",
                "replacement",
                vec!["read".into()],
                None,
                600,
            )
            .unwrap();
        assert_eq!(tokens.items.len(), MAX_TOKENS + 1);
        assert!(tokens.items.iter().any(|g| g.id == first && g.revoked));
        assert!(
            tokens
                .items
                .iter()
                .any(|g| g.id == replacement && g.authenticatable(now()))
        );
        let reloaded = Tokens::load(Some(file.clone()));
        assert!(reloaded.items.iter().any(|g| g.id == first && g.revoked));
        assert!(
            reloaded
                .items
                .iter()
                .any(|g| g.id == replacement && g.authenticatable(now()))
        );
        let _ = crate::test_support::remove_own(&dir);

        let mut failed = Tokens::default();
        let (id, _) = failed
            .issue(
                "existing",
                "device",
                "existing",
                vec!["read".into()],
                None,
                600,
            )
            .unwrap();
        let old_next = failed.next;
        failed.items[0].revoked = true;
        let old_table = serde_json::to_value(&failed.items).unwrap();
        let dir = crate::test_support::unique_dir("token-issue-failure");
        std::fs::create_dir_all(&dir).unwrap();
        failed.file = Some(dir.clone()); // writing over a directory fails atomically
        assert!(
            failed
                .issue("new", "device", "new", vec!["read".into()], None, 600)
                .is_err()
        );
        assert_eq!(failed.next, old_next);
        assert_eq!(failed.items[0].id, id);
        assert_eq!(serde_json::to_value(&failed.items).unwrap(), old_table);
        let _ = crate::test_support::remove_own(&dir);
    }

    #[test]
    fn inactive_history_is_capped_by_evicting_the_oldest_token_id() {
        let mut tokens = Tokens::default();
        let (_, _) = tokens
            .issue("seed", "device", "seed", vec!["read".into()], None, 600)
            .unwrap();
        let seed = tokens.items[0].clone();
        tokens.items.clear();
        for i in 1..=MAX_INACTIVE_HISTORY + 1 {
            let mut inactive = seed.clone();
            inactive.id = format!("t{i}");
            inactive.subject = format!("inactive-{i}");
            inactive.revoked = true;
            tokens.items.push(inactive);
        }
        let mut ambiguous = seed;
        ambiguous.id = "legacy-pane".into();
        ambiguous.label = "session s1".into();
        ambiguous.kind = "agent".into();
        ambiguous.subject = "pane-session:s1".into();
        ambiguous.scopes = vec!["input".into(), "read".into()];
        ambiguous.sessions = Some(vec!["s1".into()]);
        ambiguous.origin = None;
        tokens.items.push(ambiguous);
        tokens.next = (MAX_INACTIVE_HISTORY + 1) as u64;

        tokens
            .issue("fresh", "device", "fresh", vec!["read".into()], None, 600)
            .unwrap();

        assert_eq!(
            tokens
                .items
                .iter()
                .filter(|g| !g.authenticatable(now())
                    && g.unusable_reason(now()) != Some("ambiguous_legacy_pane"))
                .count(),
            MAX_INACTIVE_HISTORY
        );
        assert!(!tokens.items.iter().any(|g| g.id == "t1"));
        assert!(tokens.items.iter().any(|g| g.id == "t2" && g.revoked));
        assert!(
            tokens.items.iter().any(|g| g.id == "legacy-pane"
                && g.unusable_reason(now()) == Some("ambiguous_legacy_pane"))
        );
    }

    #[test]
    fn schema_two_migrates_full_legacy_rows_and_old_reader_freezes_without_rewriting() {
        let dir = crate::test_support::unique_dir("token-schema-two");
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("tokens.json");
        let mut rows = Vec::new();
        for i in 1..=MAX_TOKENS {
            rows.push(Grant {
                id: format!("t{i}"),
                label: format!("session s{i}"),
                kind: "agent".into(),
                subject: format!("pane-session:s{i}"),
                scopes: vec!["input".into(), "read".into()],
                sessions: Some(vec![format!("s{i}")]),
                panes: None,
                hosts: None,
                expires: now() + 600,
                revoked: false,
                hash: hash(&format!("legacy-{i}")),
                profile: None,
                actions: None,
                single_use: false,
                used: false,
                policy_revision: Some(crate::policy::POLICY_REVISION),
                origin: None,
            });
        }
        std::fs::write(
            &file,
            serde_json::to_vec(&json!({"store_schema": 1, "data": rows})).unwrap(),
        )
        .unwrap();
        let mut loaded = Tokens::load(Some(file.clone()));
        assert_eq!(loaded.store.migrated_from, Some(1));
        let (id, _) = loaded
            .issue(
                "replacement",
                "device",
                "replacement",
                vec!["read".into()],
                None,
                600,
            )
            .unwrap();
        assert_eq!(loaded.items.len(), MAX_TOKENS + 1);
        assert_eq!(
            loaded
                .items
                .iter()
                .filter(|g| g.unusable_reason(now()) == Some("ambiguous_legacy_pane"))
                .count(),
            MAX_TOKENS
        );
        assert_eq!(loaded.items.last().unwrap().id, id);
        let bytes = std::fs::read(&file).unwrap();
        let (_, old_status) = crate::store_schema::open_as::<Vec<Grant>>(&file, 1, &|_, p| Some(p));
        assert_eq!(old_status.found, Some(2));
        assert!(old_status.frozen.is_some());
        assert_eq!(std::fs::read(&file).unwrap(), bytes);
        drop(loaded);
        let restarted = Tokens::load(Some(file.clone()));
        assert_eq!(restarted.items.len(), MAX_TOKENS + 1);
        assert_eq!(
            restarted.items[0].view()["unusable_reason"],
            "ambiguous_legacy_pane"
        );
        let _ = crate::test_support::remove_own(&dir);
    }

    #[test]
    fn pruned_highest_token_id_survives_reload_and_is_never_reissued() {
        let dir = crate::test_support::unique_dir("token-high-water");
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("tokens.json");
        let mut tokens = Tokens::load(Some(file.clone()));
        let (first, _) = tokens
            .issue("first", "device", "first", vec!["read".into()], None, 600)
            .unwrap();
        assert_eq!(first, "t1");
        let (second, _) = tokens
            .issue("second", "device", "second", vec!["read".into()], None, 600)
            .unwrap();
        assert_eq!(second, "t2");
        tokens.items[1].expires = 0;
        tokens.items[1].revoked = true;
        tokens.retain_history(now());
        tokens.commit().unwrap();
        let stored: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
        assert_eq!(stored["data"]["next"], 2);
        assert_eq!(stored["data"]["items"].as_array().unwrap().len(), 1);
        assert_eq!(stored["data"]["items"][0]["id"], first);

        let mut reloaded = Tokens::load(Some(file.clone()));
        assert_eq!(reloaded.next, 2);
        let (third, _) = reloaded
            .issue("third", "device", "third", vec!["read".into()], None, 600)
            .unwrap();
        assert_eq!(third, "t3");
        let _ = crate::test_support::remove_own(&dir);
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
        t.items[0].policy_revision = Some(crate::policy::POLICY_REVISION + 1);
        assert_eq!(t.present(&secret, None).unwrap_err().0, "auth_failed");
        t.items[0].policy_revision = Some(crate::policy::POLICY_REVISION);
        assert_eq!(
            t.present(&secret, Some("mallory")).unwrap_err().0,
            "auth_failed"
        );
        assert!(t.present(&secret, Some("alice")).is_ok());
    }

    #[test]
    fn a_presented_single_use_grant_remains_valid_for_its_bound_connection() {
        let mut tokens = Tokens::default();
        let (id, secret) = tokens
            .issue_with(
                "once",
                "agent",
                "caller",
                vec!["read".into()],
                (None, None, None),
                600,
                Extras {
                    single_use: true,
                    ..Default::default()
                },
            )
            .unwrap();
        tokens.present(&secret, None).unwrap();
        assert!(tokens.items[0].used);
        assert_eq!(tokens.items[0].id, id);
        assert!(tokens.items[0].authenticatable(now()));
        assert_eq!(tokens.verify(&secret).unwrap_err().0, "auth_failed");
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

    fn poison_ranked<T: Send>(m: &crate::lockrank::Ranked<T>) {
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
        poison_ranked(&rt.rx.tokens);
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
        poison_ranked(&rt.rx.tokens);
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
        poison_ranked(&rt.rx.tokens);
        poison(&rt.approvals);
        let repaired = rt.repair_poisoned_locks();
        assert!(
            repaired.contains(&"tokens") && repaired.contains(&"approvals"),
            "{repaired:?}"
        );
        assert!(rt.tokens().verify(&secret).is_err());
    }

    #[test]
    fn real_session_start_revalidates_a_poisoned_token_against_disk() {
        let rt = crate::runtime::Runtime::with_state(Some(tmp_state()));
        let issued = rt
            .call(
                "token.issue",
                json!({"label": "grant", "kind": "agent", "subject": "owner",
                    "scopes": ["read", "task", "control"], "ttl_secs": 600}),
            )
            .unwrap();
        let id = issued["token_id"].as_str().unwrap().to_string();
        let pid = std::sync::Arc::new(std::sync::Mutex::new(None));
        let mut caller = crate::access::Caller::full();
        caller.scopes = vec!["read".into(), "task".into(), "control".into()];
        caller.token = Some(id);
        *rt.session_start_checkpoint.lock().unwrap() = Some(std::sync::Arc::new({
            let pid = std::sync::Arc::clone(&pid);
            move |rt, point, child_pid| {
                if point != crate::runtime::SessionStartCheckpoint::ProcessStarted {
                    return;
                }
                *pid.lock().unwrap() = child_pid;
                let file = rt.rx.tokens.locked().file.clone().unwrap();
                let mut disk = Tokens::load(Some(file));
                assert_eq!(disk.remove_subject("owner"), 1);
                poison_ranked(&rt.rx.tokens);
            }
        }));
        let cursor = rt.last_seq();
        let error = crate::access::with_caller(Some(caller), || {
            rt.call(
                "session.create",
                json!({"argv": ["/bin/sh", "-c", "exec sleep 30"]}),
            )
            .unwrap_err()
        });
        assert_eq!(error.code, "denied");
        assert!(rt.tokens().items.is_empty());
        assert!(rt.sessions.locked().is_empty());
        assert!(rt.st.meta.locked().is_empty());
        assert!(
            rt.events_after(cursor, std::time::Duration::ZERO)
                .is_empty()
        );
        let pid = pid.lock().unwrap().expect("session child pid");
        let until = std::time::Instant::now() + std::time::Duration::from_secs(3);
        while crate::platform::sys::exists(pid) {
            assert!(std::time::Instant::now() < until, "child was not reaped");
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let _ = rt.shutdown(std::time::Duration::from_secs(1));
    }
}
