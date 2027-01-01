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
pub(crate) const PANE_SUBJECT_PREFIX: &str = "pane-session:";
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
    /// Live pane sizing can recognize the person who opened this pane across a handoff.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(crate) person_opened_pane: bool,
    /// CONN-004: may reach protected targets; set only by `token.issue {protected:true}`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub protected: bool,
    /// CONN-012: when set, only these Kubernetes contexts may be targeted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kube_contexts: Option<Vec<String>>,
    /// CONN-012: when set, the only action families (`crate::policy_table::FAMILIES`) allowed on
    /// host and context targets; `None` is every family (what a grant that predates this meant).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub families: Option<Vec<String>>,
}

/// What a grant is limited to beyond scopes and targets.
#[derive(Clone, Debug, Default)]
pub struct Extras {
    pub profile: Option<String>,
    pub actions: Option<Vec<String>>,
    pub single_use: bool,
    pub protected: bool,
    pub kube_contexts: Option<Vec<String>>,
    pub families: Option<Vec<String>>,
}

/// A grant's hosts as listed: one made before passwords were refused may hold one.
fn shown_hosts(hosts: &Option<Vec<String>>) -> Option<Vec<String>> {
    let shown = |all: &Vec<String>| {
        all.iter()
            .map(|h| crate::redact::mask_user_info(h))
            .collect()
    };
    hosts.as_ref().map(shown)
}

impl Grant {
    pub fn view(&self) -> Value {
        json!({"token_id": self.id, "label": self.label, "kind": self.kind, "subject": self.subject,
            "scopes": self.scopes, "sessions": self.sessions, "panes": self.panes, "hosts": shown_hosts(&self.hosts), "expires": self.expires,
            "profile": self.profile, "actions": self.actions, "single_use": self.single_use, "used": self.used,
            "policy_revision": self.policy_revision, "protected": self.protected,
            "kube_contexts": self.kube_contexts, "families": self.families,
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
    /// Live work started under each token ID (cold restart does not retain ownership).
    pub owned: std::collections::HashMap<String, Vec<Owned>>,
    pub(crate) remote: super::held::Held,
    /// Fault seam for the table's writes (tests only; `None` writes normally).
    pub inject: Option<std::sync::Arc<dyn crate::private::Inject + Send + Sync>>,
    /// Per-grant effect gates are process-local and never written to the token store.
    pub(crate) effect_gates:
        std::collections::HashMap<String, std::sync::Weak<std::sync::Mutex<()>>>,
}

impl Tokens {
    pub(crate) fn effect_gate(&mut self, id: &str) -> std::sync::Arc<std::sync::Mutex<()>> {
        if let Some(gate) = self.effect_gates.get(id).and_then(std::sync::Weak::upgrade) {
            return gate;
        }
        self.effect_gates.retain(|_, gate| gate.strong_count() > 0);
        let gate = std::sync::Arc::new(std::sync::Mutex::new(()));
        self.effect_gates
            .insert(id.to_owned(), std::sync::Arc::downgrade(&gate));
        gate
    }
}

/// On-disk schema of tokens.json (0 was the bare array; 3 added `kube_contexts` and `families`,
/// which default to "no limit", so migrating 2 to 3 changes nothing; a build that only knows 2
/// opens a 3 empty and read-only and never overwrites it).
pub const STORE_SCHEMA: u32 = 3;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) struct StoredTokens {
    #[serde(default)]
    pub(super) next: u64,
    pub(super) items: Vec<Grant>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum StoredPayload {
    Current(StoredTokens),
    Legacy(Vec<Grant>),
}

/// Match the exact durable grant rows without sending their stored hashes or scopes over the wire.
#[derive(Deserialize, Eq, PartialEq, Serialize)]
#[serde(transparent)]
pub(crate) struct PaneGrantHandoff(Vec<PaneGrantReceipt>);

#[derive(Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(deny_unknown_fields)]
struct PaneGrantReceipt {
    id: String,
    fingerprint: String,
}

fn handoff_grants_error() -> crate::proto::ErrorBody {
    crate::runtime::err(
        "handoff_failed",
        "the pane token store could not be safely transferred",
    )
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
            ..Default::default()
        }
    }

    /// Opens the current schema for live adoption only. A tentative successor must not migrate,
    /// sweep temporary files or quarantine malformed state before owning the public socket.
    pub(crate) fn load_tentative(file: Option<PathBuf>) -> Result<Self, crate::proto::ErrorBody> {
        #[derive(Deserialize)]
        struct Envelope {
            store_schema: u32,
            data: StoredTokens,
        }
        let (stored, found) = match &file {
            Some(path) => match crate::private::read_bounded(path, crate::private::MAX_STATE_BYTES)
            {
                Ok(bytes) => {
                    let env: Envelope =
                        serde_json::from_slice(&bytes).map_err(|_| handoff_grants_error())?;
                    if env.store_schema != STORE_SCHEMA {
                        return Err(handoff_grants_error());
                    }
                    (Some(env.data), Some(STORE_SCHEMA))
                }
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => (None, None),
                Err(_) => return Err(handoff_grants_error()),
            },
            None => (None, None),
        };
        let (items, next) = stored
            .map(|data| (data.items, data.next))
            .unwrap_or_default();
        let mut ids = std::collections::HashSet::new();
        if items.iter().any(|item| {
            !ids.insert(item.id.as_str())
                || item
                    .id
                    .strip_prefix('t')
                    .and_then(|n| n.parse::<u64>().ok())
                    .is_none_or(|id| id == 0 || id > next)
        }) {
            return Err(handoff_grants_error());
        }
        Ok(Self {
            items,
            next,
            file,
            store: crate::store_schema::StoreStatus {
                schema: STORE_SCHEMA,
                found,
                ..Default::default()
            },
            ..Default::default()
        })
    }

    /// Produce receipts only for exact session/pane pairs the predecessor is transferring.
    /// The in-memory authority and independently read durable file must agree.
    pub(crate) fn snapshot_pane_handoff(
        &self,
        bindings: &[(String, Option<String>)],
    ) -> Result<PaneGrantHandoff, crate::proto::ErrorBody> {
        if !self.durable() || self.store.quarantined.is_some() {
            return Err(handoff_grants_error());
        }
        let expected = self.pane_handoff_receipts(bindings)?;
        let disk = Self::load_tentative(self.file.clone())?;
        if disk.pane_handoff_receipts(bindings)? != expected {
            return Err(handoff_grants_error());
        }
        Ok(expected)
    }

    /// A successor accepts no pane authority until its loaded rows exactly match the incumbent
    /// receipts, including revocations and scope. An old grant is never minted again.
    pub(crate) fn validate_pane_handoff(
        &self,
        expected: &PaneGrantHandoff,
        bindings: &[(String, Option<String>)],
    ) -> Result<(), crate::proto::ErrorBody> {
        if self.snapshot_pane_handoff(bindings)? == *expected {
            Ok(())
        } else {
            Err(handoff_grants_error())
        }
    }

    /// Check the active durable identity of an owner without transferring its credentials.
    pub(crate) fn handoff_owner_fingerprint(&self, id: &str) -> Option<String> {
        let grant = self.items.iter().find(|grant| grant.id == id)?;
        if !grant.authenticatable(now()) {
            return None;
        }
        serde_json::to_string(grant)
            .ok()
            .map(|encoded| hash(&encoded))
    }

    fn pane_handoff_receipts(
        &self,
        bindings: &[(String, Option<String>)],
    ) -> Result<PaneGrantHandoff, crate::proto::ErrorBody> {
        let mut sessions = std::collections::HashMap::new();
        let mut panes = std::collections::HashSet::new();
        for (session, pane) in bindings {
            if !numbered_id(session, 's')
                || pane
                    .as_ref()
                    .is_some_and(|p| !numbered_id(p, 'p') || !panes.insert(p))
                || sessions.insert(session, pane).is_some()
            {
                return Err(handoff_grants_error());
            }
        }
        let mut receipts = Vec::new();
        for grant in &self.items {
            let Some(Origin::Pane(session)) = &grant.origin else {
                continue;
            };
            let Some(pane) = sessions.get(session) else {
                continue;
            };
            let matching_pane = match (&grant.panes, pane.as_deref()) {
                (None, None) => true,
                (Some(panes), Some(pane)) => panes.as_slice() == [pane],
                _ => false,
            };
            if !matching_pane
                || !legacy_pane_shape(grant)
                || grant.subject.strip_prefix("pane-session:") != Some(session.as_str())
            {
                return Err(handoff_grants_error());
            }
            let encoded = serde_json::to_string(grant).map_err(|_| handoff_grants_error())?;
            receipts.push(PaneGrantReceipt {
                id: grant.id.clone(),
                fingerprint: hash(&encoded),
            });
        }
        receipts.sort_unstable();
        Ok(PaneGrantHandoff(receipts))
    }

    /// Saves after a change that only ever narrows access (revoke, use, removal): the change
    /// stays in effect in memory even if the disk refuses it. See [`Tokens::durable`].
    fn save(&mut self) {
        let _ = self.commit().map_err(|_| self.fail_closed());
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
            (Origin::User, false),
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
        self.issue_pane_with_placement(label, subject, scopes, targets, ttl_secs, session, false)
    }

    #[allow(
        clippy::too_many_arguments,
        reason = "pane credential bounds and its sizing provenance"
    )]
    pub(crate) fn issue_pane_with_placement(
        &mut self,
        label: &str,
        subject: &str,
        scopes: Vec<String>,
        targets: Targets,
        ttl_secs: u64,
        session: &str,
        person_opened_pane: bool,
    ) -> Result<(String, String), (String, String)> {
        self.issue_with_origin(
            label,
            "agent",
            subject,
            scopes,
            targets,
            ttl_secs,
            Extras::default(),
            (Origin::Pane(session.to_string()), person_opened_pane),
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
        (origin, person_opened_pane): (Origin, bool),
    ) -> Result<(String, String), (String, String)> {
        self.refuse_if_handed_off()
            .map_err(|e| (e.code, e.message))?;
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
            ("kube_contexts", &extras.kube_contexts),
            ("families", &extras.families),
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
            origin: Some(origin),
            person_opened_pane,
            protected: extras.protected,
            kube_contexts: extras.kube_contexts,
            families: extras.families,
        });
        // A grant that cannot be stored would vanish at restart: refuse it instead of issuing a
        // secret the caller believes is durable.
        if let Err(((code, msg), landed)) = self.write_current() {
            self.items = original_items;
            if !landed {
                self.next = original_next;
                return Err((code, msg));
            }
            // The file already holds the refused grant: write the previous table back over it (or,
            // if that fails too, set the broader file aside) so a restart cannot bring it back.
            // `next` stays advanced, so this process never gives the refused id to another grant.
            let aside = self.store.quarantined.clone();
            self.save();
            let disk = if self.durable() {
                "the previous table was restored"
            } else if self.store.quarantined != aside {
                "the file holding it was set aside, so a restart starts with no grants"
            } else {
                "restoring the previous table is not confirmed and is retried"
            };
            return Err((
                code,
                format!(
                    "the token store could not confirm the new grant durable; it was refused and {disk} (no secret was issued, so retrying is safe)"
                ),
            ));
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

    /// The grant holding this secret hash, every grant compared in constant time.
    fn find_hash(&self, h: &str) -> Option<&Grant> {
        let eq = |g: &&Grant| crate::private::ct_eq(g.hash.as_bytes(), h.as_bytes());
        self.items
            .iter()
            .fold(None, |f, g| if eq(&g) { Some(g) } else { f })
    }

    fn check(&self, secret: &str, subject: Option<&str>) -> Result<&Grant, (String, String)> {
        let h = hash(secret);
        let denied = |m: &str| Err(("auth_failed".to_string(), m.to_string()));
        match self.find_hash(&h) {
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
        let g = self.check(secret, subject)?.clone();
        if g.single_use {
            // Not burnt: the use could not be recorded, and the successor still accepts it once.
            self.refuse_if_handed_off()
                .map_err(|e| (e.code, e.message))?;
        }
        // The matched grant's own stored hash: nothing a caller supplied is compared here.
        if g.single_use
            && let Some(m) = self.items.iter_mut().find(|x| x.hash == g.hash)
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
        && g.kube_contexts.is_none()
        && g.families.is_none()
        && g.profile.is_none()
        && g.actions.is_none()
        && !g.single_use
        && !g.used
        && !g.protected
}

fn numbered_id(value: &str, prefix: char) -> bool {
    value.strip_prefix(prefix).is_some_and(|digits| {
        !digits.is_empty()
            && digits.bytes().all(|byte| byte.is_ascii_digit())
            && digits.parse::<u64>().is_ok_and(|number| number > 0)
    })
}

#[cfg(test)]
#[path = "token_tests.rs"]
mod tests;
