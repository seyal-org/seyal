//! A preview belongs to the connection that requested it and to one source snapshot.

use super::*;
use std::collections::BTreeMap;

const LEASE_IDLE: Duration = Duration::from_secs(120);

#[derive(Clone, PartialEq, Eq)]
struct Requester {
    connection: Option<String>,
    caller: Caller,
}

impl Requester {
    fn current() -> Self {
        let connection = crate::runtime::state::current_ctx().and_then(|ctx| {
            (ctx["origin"] == "socket")
                .then(|| ctx["client"].as_str().map(str::to_owned))
                .flatten()
        });
        Self {
            connection,
            caller: crate::access::current(),
        }
    }

    fn same_connection(&self, other: &Self) -> bool {
        match (&self.connection, &other.connection) {
            (Some(a), Some(b)) => a == b,
            (None, None) => self.caller == other.caller,
            _ => false,
        }
    }
}

#[derive(Clone)]
pub(super) struct Lease {
    pub(super) tab: Tab,
    pub(super) workspace: String,
    pub(super) width: Width,
    pub(super) lead: Option<String>,
    pub(super) bindings: Vec<(String, String)>,
    templates: BTreeMap<String, u64>,
}

type Agents = HashMap<String, crate::agent::Agent>;

impl Lease {
    pub(super) fn capture(
        model: &Model,
        agents: &Agents,
        tab_id: &str,
        width: Width,
    ) -> Result<Self, ErrorBody> {
        let tab = model.tab_ref(tab_id).map_err(le)?.clone();
        let panes = pane_ids(tab.root.as_ref());
        if panes.is_empty() {
            return Err(err("layout_unavailable", "This tab has no panes yet"));
        }
        let bindings = pane_bindings(model, &panes).ok_or_else(source_changed)?;
        let workspace = workspace_of(model, tab_id)
            .ok_or_else(source_changed)?
            .to_owned();
        Ok(Self {
            tab,
            workspace,
            width,
            lead: resolved_lead(&bindings, agents),
            bindings,
            templates: model
                .templates
                .keys()
                .filter_map(|name| Some((name.clone(), model.template_version(name)?)))
                .collect(),
        })
    }

    pub(super) fn check(&self, model: &Model, agents: &Agents) -> Result<(), ErrorBody> {
        if workspace_of(model, &self.tab.id) != Some(&self.workspace)
            || !model
                .tab_ref(&self.tab.id)
                .is_ok_and(|tab| tab == &self.tab)
        {
            return Err(source_changed());
        }
        let panes = pane_ids(self.tab.root.as_ref());
        let bindings = pane_bindings(model, &panes).ok_or_else(source_changed)?;
        if bindings != self.bindings || resolved_lead(&bindings, agents) != self.lead {
            return Err(source_changed());
        }
        Ok(())
    }

    pub(super) fn check_template(&self, model: &Model, name: &str) -> Result<(), ErrorBody> {
        if self
            .templates
            .get(name)
            .copied()
            .is_some_and(|version| model.template_version(name) == Some(version))
        {
            Ok(())
        } else {
            Err(err(
                "conflict",
                "Reopen Choose a Layout to see the changes to this saved layout.",
            ))
        }
    }
}

fn source_changed() -> ErrorBody {
    err(
        "conflict",
        "Reopen Choose a Layout to see the changes to this tab.",
    )
}

fn pane_bindings(model: &Model, ids: &[String]) -> Option<Vec<(String, String)>> {
    ids.iter()
        .map(|id| {
            let pane = model.panes.iter().find(|pane| &pane.id == id)?;
            Some((id.clone(), pane.session.clone()))
        })
        .collect()
}

fn resolved_lead(bindings: &[(String, String)], agents: &Agents) -> Option<String> {
    Runtime::lead_for_panes(bindings, agents)
        .or_else(|| bindings.first().map(|(pane, _)| pane.clone()))
}

struct Entry {
    requester: Requester,
    lease: Lease,
    expires: Instant,
}

#[derive(Default)]
pub(in crate::runtime) struct Leases(Mutex<HashMap<String, Entry>>);

impl Leases {
    pub(super) fn get(&self, key: &str) -> Result<Lease, ErrorBody> {
        self.with_entry(key, |entry| entry.lease.clone())
    }

    pub(super) fn renew(&self, key: &str) -> Result<(), ErrorBody> {
        self.with_entry(key, |entry| entry.expires = Instant::now() + LEASE_IDLE)
    }

    fn with_entry<T>(&self, key: &str, f: impl FnOnce(&mut Entry) -> T) -> Result<T, ErrorBody> {
        let mut leases = self.0.locked();
        leases.retain(|_, entry| entry.expires > Instant::now());
        leases
            .get_mut(key)
            .filter(|entry| entry.requester == Requester::current())
            .map(f)
            .ok_or_else(|| {
                err(
                    "layout_preview_expired",
                    "Reopen Choose a Layout to start a new preview.",
                )
            })
    }

    pub(super) fn remove(&self, key: &str) {
        let current = Requester::current();
        let mut leases = self.0.locked();
        if leases
            .get(key)
            .is_some_and(|entry| entry.requester == current)
        {
            leases.remove(key);
        }
    }

    pub(super) fn open(&self, lease: Lease) -> Result<String, ErrorBody> {
        let key = crate::private::random_hex(16)
            .map_err(|_| err("unavailable", "Could not open a layout preview"))?;
        let requester = Requester::current();
        let now = Instant::now();
        let mut leases = self.0.locked();
        // The server already bounds live connections. There is no shared chooser quota.
        leases
            .retain(|_, entry| entry.expires > now && !entry.requester.same_connection(&requester));
        leases.insert(
            key.clone(),
            Entry {
                requester,
                lease,
                expires: now + LEASE_IDLE,
            },
        );
        Ok(key)
    }

    fn disconnect(&self, connection: &str) {
        self.0
            .locked()
            .retain(|_, entry| entry.requester.connection.as_deref() != Some(connection));
    }
}

impl Runtime {
    pub(crate) fn release_layout_previews(&self, connection: &str) {
        self.layout_choices.disconnect(connection);
    }

    pub(super) fn check_layout_choice(&self, lease: &Lease) -> Result<Model, ErrorBody> {
        // Agent outcome publication takes these locks in the same order.
        let agents = self.agents.locked();
        let model = self.model.locked();
        lease.check(&model, &agents)?;
        Ok(model.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::state::with_ctx;

    fn fixture() -> (std::sync::Arc<Runtime>, String, String) {
        let rt = Runtime::new();
        let (tab, pane) = {
            let mut model = rt.model.locked();
            let ws = model.create_workspace("lease test").unwrap();
            model.create_tab(&ws, "test tab", "s1").unwrap()
        };
        (rt, tab, pane)
    }

    #[test]
    fn disconnect_releases_only_that_window_and_only_valid_previews_renew() {
        let (rt, tab, _) = fixture();
        let open = || {
            rt.layout_choose(json!({"operation":"open","tab":tab}))
                .unwrap()
        };
        let left = with_ctx(json!({"origin":"socket","client":"left"}), open);
        let right = with_ctx(json!({"origin":"socket","client":"right"}), open);
        let left = left["lease"].as_str().unwrap();
        let right = right["lease"].as_str().unwrap();
        let expiry = |key: &str| rt.layout_choices.0.locked()[key].expires;
        with_ctx(json!({"origin":"socket","client":"right"}), || {
            let before = expiry(right);
            assert_eq!(
                rt.layout_choose(json!({
                    "operation":"preview","lease":right,"saved":"missing",
                }))
                .unwrap_err()
                .code,
                "conflict"
            );
            assert_eq!(expiry(right), before);
            rt.layout_choose(json!({
                "operation":"preview","lease":right,"preset":"one_pane",
            }))
            .unwrap();
            assert!(expiry(right) > before);
        });
        rt.release_layout_previews("left");
        assert!(!rt.layout_choices.0.locked().contains_key(left));
        assert!(rt.layout_choices.0.locked().contains_key(right));
    }

    #[test]
    fn a_new_session_in_the_same_pane_invalidates_preview_and_keep() {
        let (rt, tab, pane) = fixture();
        let open = rt
            .layout_choose(json!({"operation":"open","tab":tab}))
            .unwrap();
        assert_eq!(open["bindings"][&pane], "s1");
        rt.model.locked().panes[0].session = "s2".into();
        for operation in ["preview", "apply"] {
            assert_eq!(
                rt.layout_choose(json!({
                    "operation":operation,"lease":open["lease"],"preset":"one_pane",
                }))
                .unwrap_err()
                .code,
                "conflict"
            );
        }
    }

    #[test]
    fn fresh_tab_preflight_requires_an_authorized_current_lease_and_selection() {
        let (rt, tab, _) = fixture();
        let mut grant = Caller::full();
        grant.token = Some("chooser-grant".into());
        let open = || {
            rt.layout_choose(json!({"operation":"open","tab":tab}))
                .unwrap()
        };
        let restricted = crate::access::with_caller(Some(grant.clone()), open);
        let authorized = open();
        let apply = |lease: &Value| {
            json!({
                "operation":"apply","new_tab":true,"lease":lease,"preset":"one_pane",
            })
        };
        assert_eq!(
            crate::access::with_caller(Some(grant), || {
                rt.preflight_new_layout_tab(&apply(&restricted["lease"]))
            })
            .unwrap_err()
            .code,
            "denied"
        );
        assert_eq!(
            rt.preflight_new_layout_tab(&apply(&json!("missing")))
                .unwrap_err()
                .code,
            "layout_preview_expired"
        );
        assert!(
            !rt.preflight_new_layout_tab(&json!({"operation":"save","new_tab":true}))
                .unwrap()
        );
        let mut malformed = apply(&authorized["lease"]);
        malformed["saved"] = json!("a second selection");
        assert_eq!(
            rt.preflight_new_layout_tab(&malformed).unwrap_err().code,
            "invalid_params"
        );
        assert!(
            rt.preflight_new_layout_tab(&apply(&authorized["lease"]))
                .unwrap()
        );
    }
}
