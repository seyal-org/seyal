//! `remote.reopen_session`: the Reconnect of a pane whose `ssh` to a saved host has ended. The same
//! host is opened again in the same pane, under the old output (as plain text) and a line saying
//! when. Nothing is typed into the new shell and nothing is run again.
//!
//! A person's action only: it names a pane, not a host, so no grant can be checked against it.

use std::sync::Arc;

use serde::Deserialize;
use serde_json::{Value, json};

use super::{environments, profile::Profile, ssh};
use crate::runtime::state::{PaneOrigin, SessMeta};
use crate::runtime::{CallResult, Runtime, err};
use crate::sync::LockExt;

impl Runtime {
    /// What a session opened on the saved host `prof` carries.
    pub(crate) fn saved_host_meta(&self, prof: &Profile) -> SessMeta {
        let endpoint = ssh::destination(prof);
        let port_route = prof
            .port
            .map_or_else(|| "ssh-config".to_string(), |port| port.to_string());
        SessMeta {
            host: Some(endpoint.clone()),
            pane_origin: Some(PaneOrigin {
                pack: "remote",
                id: prof.id.clone(),
                label: prof.label.clone(),
                route: format!(
                    "{}|{}|{}|{}",
                    prof.id,
                    endpoint,
                    port_route,
                    prof.proxy_jump.as_deref().unwrap_or("")
                ),
            }),
            environment: environments::for_host(
                &self.labels(),
                prof.environment.as_deref(),
                prof.group.as_deref(),
            ),
            ..Default::default()
        }
    }

    pub(crate) fn stamp_closed_host_opened(&self, id: &str) {
        self.stamp_opened(id);
    }

    pub(crate) fn closed_host_profile(&self, id: &str) -> Result<Profile, crate::proto::ErrorBody> {
        let profile = self.host(id).map_err(|error| {
            if error.code == "not_found" {
                err("not_found", "The saved host is missing from Connections.")
            } else {
                error
            }
        })?;
        profile
            .validate()
            .map_err(|why| err("invalid_params", why))?;
        Ok(profile)
    }

    pub(super) fn remote_reopen_session(self: &Arc<Self>, p: Value) -> CallResult {
        // Authority comes before anything is read.
        let c = crate::access::current();
        if c.token.is_some() || c.remote_grant.is_some() || c.approved_for.is_some() {
            return Err(err(
                "denied",
                "remote.reopen_session reconnects a pane for the person at the window; a grant cannot run it",
            ));
        }
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Reopen {
            pane: String,
        }
        let a: Reopen = crate::runtime::params(p)?;
        let old = self
            .pane_session(&a.pane)
            .ok_or_else(|| err("not_found", format!("no pane {}", a.pane)))?;
        let host_id = self
            .remote_origin(&old)
            .ok_or_else(|| err("invalid_params", "this pane was not opened on a saved host"))?;
        if c.hosts.as_ref().is_some_and(|h| !h.contains(&host_id)) {
            return Err(err("missing_scope", "this caller may not use that host"));
        }
        // Keeps a live handoff out, and a second reconnect of the same pane.
        let _handoff = self.origin_handoff.try_lock().map_err(|_| {
            err(
                "busy",
                "saved-host pane startup overlaps live handoff; retry when handoff finishes",
            )
        })?;
        if !self.get(&old)?.exit_recorded() {
            return Err(err("invalid_params", "its program is still running"));
        }
        let prof = self.host(&host_id)?;
        prof.validate().map_err(|e| err("invalid_params", e))?;
        if self.pane_session(&a.pane).as_ref() != Some(&old) {
            return Err(err("busy", "the pane changed; look again"));
        }
        let meta = self.saved_host_meta(&prof);
        let endpoint = ssh::destination(&prof);
        // census: remote.reopen_session
        let argv = ssh::pane_argv(&prof);
        let (session, restored) = self.reopen_in_pane(&a.pane, &old, &argv, meta)?;
        self.stamp_opened(&prof.id);
        self.emit(
            "remote.session_opened",
            json!({"session": session, "pane": a.pane, "host_id": prof.id, "label": prof.label,
                "endpoint": endpoint}),
        );
        Ok(
            json!({"session": session, "pane": a.pane, "host_id": prof.id, "label": prof.label,
            "restored_lines": restored}),
        )
    }

    /// The saved host a session was opened on.
    pub(super) fn remote_origin(&self, session: &str) -> Option<String> {
        let meta = self.st.meta.locked();
        let origin = meta.get(session)?.pane_origin.as_ref()?;
        (origin.pack == "remote").then(|| origin.id.clone())
    }
}
