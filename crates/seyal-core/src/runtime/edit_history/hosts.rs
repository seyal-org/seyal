use std::cell::RefCell;

use crate::remote::{environments, profile::Profile};

use super::*;

#[derive(Clone, Copy)]
enum Kind {
    Add,
    Edit,
    Delete,
}

pub(super) struct Snapshot {
    kind: Kind,
    before: Option<Profile>,
}

impl Snapshot {
    pub(super) fn before(rt: &Runtime, method: &str, params: &Value) -> Option<Self> {
        let kind = match method {
            "host.add" => Kind::Add,
            "host.edit" => Kind::Edit,
            "host.remove" => Kind::Delete,
            _ => return None,
        };
        let before = match kind {
            Kind::Add => None,
            _ => {
                let id = params["host_id"].as_str()?;
                Some(read_host(rt, |p| p.id == id)?)
            }
        };
        Some(Self { kind, before })
    }

    pub(super) fn inverse(self, rt: &Runtime, reply: &Value) -> Option<Change> {
        let expected = match self.kind {
            Kind::Add => {
                let id = reply["host_id"].as_str()?;
                Some(read_host(rt, |profile| profile.id == id)?)
            }
            Kind::Edit => {
                let id = &self.before.as_ref()?.id;
                Some(read_host(rt, |profile| profile.id == *id)?)
            }
            Kind::Delete => None,
        };
        if expected == self.before {
            return None;
        }
        let uid = expected.as_ref().or(self.before.as_ref())?.uid.clone();
        Some(Change {
            kind: self.kind,
            uid,
            expected,
            restore: self.before,
        })
    }
}

#[derive(Clone)]
pub(super) struct Change {
    kind: Kind,
    uid: String,
    expected: Option<Profile>,
    restore: Option<Profile>,
}

fn read_host(rt: &Runtime, matches: impl FnMut(&&Profile) -> bool) -> Option<Profile> {
    let state = rt.rx_if_started()?;
    let hosts = state.hosts.locked();
    hosts
        .profiles
        .iter()
        .find(matches)
        .cloned()
        .map(history_fields)
}

fn history_fields(mut profile: Profile) -> Profile {
    // Core's use of a profile can update recency independently of an edit.
    profile.last_opened_ms = None;
    profile
}

thread_local! {
    static REPLAY: RefCell<Option<Change>> = const { RefCell::new(None) };
}

struct ReplayGuard(Option<Change>);

impl Drop for ReplayGuard {
    fn drop(&mut self) {
        REPLAY.with(|scope| scope.replace(self.0.take()));
    }
}

fn profile_params(profile: &Profile) -> Value {
    json!({
        "label": profile.label,
        "host": profile.host,
        "user": profile.user,
        "port": profile.port,
        "identity_file": profile.identity_file,
        "proxy_jump": profile.proxy_jump,
        "forward_agent": profile.forward_agent,
        "keepalive_secs": profile.keepalive_secs,
        "managed_control": profile.managed_control,
        "group": profile.group,
        "tags": profile.tags,
        "favorite": profile.favorite,
        "environment": profile.environment,
        "identities_only": profile.identities_only,
        "upload_dir": profile.upload_dir,
    })
}

impl Change {
    pub(super) fn label(&self) -> &'static str {
        match self.kind {
            Kind::Add => "Add Saved Host",
            Kind::Edit => "Edit Saved Host",
            Kind::Delete => "Delete Saved Host",
        }
    }

    pub(super) fn apply(mut self, rt: &Arc<Runtime>) -> Result<Self, ErrorBody> {
        let current = read_host(rt, |profile| profile.uid == self.uid);
        if !same_settings(current.as_ref(), self.expected.as_ref()) {
            return Err(stale("The saved host"));
        }
        let (method, params) = match (current, &self.restore) {
            (Some(current), Some(restore)) => {
                let mut params = profile_params(restore);
                params["host_id"] = current.id.into();
                ("host.edit", params)
            }
            (None, Some(restore)) => ("host.add", profile_params(restore)),
            (Some(current), None) => ("host.remove", json!({"host_id": current.id})),
            (None, None) => return Err(stale("The saved host")),
        };
        let _replay = ReplayGuard(REPLAY.with(|scope| scope.replace(Some(self.clone()))));
        rt.call(method, params)?;
        std::mem::swap(&mut self.expected, &mut self.restore);
        Ok(self)
    }
}

fn same_settings(a: Option<&Profile>, b: Option<&Profile>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => {
            let mut a = history_fields(a.clone());
            let b = history_fields(b.clone());
            // A restored profile is given a fresh short id; grants to the old id stay inert.
            a.id = b.id.clone();
            a == b
        }
        (None, None) => true,
        _ => false,
    }
}

impl Runtime {
    /// Called inside each saved-host mutation, under the existing edit lock except for removal,
    /// whose ordinary path first disconnects before updating the store.
    pub(crate) fn apply_saved_host_history(
        &self,
        old: Option<&Profile>,
        new: Option<&mut Profile>,
    ) -> Result<(), ErrorBody> {
        REPLAY.with(|scope| {
            let replay = scope.borrow();
            let Some(change) = replay.as_ref() else { return Ok(()) };
            if !same_settings(old, change.expected.as_ref()) {
                return Err(stale("The saved host"));
            }
            let Some((new, restore)) = new.zip(change.restore.as_ref()) else { return Ok(()) };
            let labels = self.labels();
            let protected = |profile: &Profile| {
                environments::for_host(&labels, profile.environment.as_deref(), profile.group.as_deref())
                    .is_some_and(|name| labels.iter().any(|label| label.name == name && label.protected))
            };
            if old.is_some_and(protected) && !protected(new) {
                return Err(err("denied", "This edit would remove the saved host's protection. Review the host in Connections and change its environment directly."));
            }
            if old.is_some_and(|old| !old.forward_agent) && new.forward_agent {
                return Err(err("denied", "This edit would turn on agent forwarding, which always asks first. Turn it on in the saved host's More options."));
            }
            if old.is_none() {
                // Restore the logical profile, including imported SSH metadata and saved forward
                // rules. Keep the new short id allocated by host.add so old grants cannot revive.
                new.uid = restore.uid.clone();
                new.ssh_alias = restore.ssh_alias.clone();
                new.source = restore.source.clone();
                new.forward_rules = restore.forward_rules.clone();
                new.extra = restore.extra.clone();
            }
            new.validate().map_err(|why| err("invalid_params", why))
        })
    }
}
