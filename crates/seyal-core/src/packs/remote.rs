//! The Remote pack: saved hosts, ssh masters, forwards, remote execution and files, composed
//! views and the ssh service generator. Its state is one [`State`] loaded on the first remote
//! action (or when `core.health` asks for its store); an unused pack holds nothing, starts no
//! thread and runs no ssh process.
//!
//! ## Standing work at boot
//! None. Saved hosts are profiles only: ssh masters and forwards live in memory and are never
//! restored, so nothing here has to start before the first action. A saved-host pane restores as
//! a plain local pane that keeps its label (`session.list` names it as `previous_host`); nothing
//! reconnects, with this pack on or off.
//!
//! ## Connections
//! `kube.*`, `sshkey.*`, `connections.environments`, `activity.remote_*` and the saved forward
//! rules belong to this pack (`owners.rs`). `kube.*` is served from [`RemotePack::call`]; the
//! rest is part of the host actions (`remote::hosts::handles`). Which machines a grant reached
//! (`grants-there.json`) and the saved hosts with their forward rules (`hosts.json`) are this
//! pack's files; `remote-activity.jsonl` is its record of what ran on other machines.
//!
//! ## Handoff
//! Open masters, forwards and running remote operations are reported by `live_objects`. They do
//! not block a live handoff, exactly as before packs existed (`handoff_blockers` stays empty): a
//! live saved-host pane already refuses a handoff in `persistence/live.rs`.

use std::{
    path::PathBuf,
    sync::{Arc, Mutex, OnceLock},
};

use super::ctx::PackRunCtx;
use serde_json::{Value, json};

use super::{
    Owner,
    hooks::{BroadcastGroup, PackHooks, StoreStatus},
    owner_of,
    store_files::RemoteData,
};
use crate::{
    remote::hosts::{Conn, State, exit_master},
    runtime::{CallResult, Runtime, err, more_store::Pack, state::PaneOrigin},
    sync::LockExt,
};

pub(crate) struct RemotePack {
    dir: Option<PathBuf>,
    state: OnceLock<State>,
    /// A freeze asked for before the state was loaded, applied when it is. Held while the state
    /// is loaded and while a freeze is recorded, so a handoff during the load is not missed.
    freeze: Mutex<Option<String>>,
    /// `more/remote.json`, the composed items. Opened at start with the other `more/` files.
    file: Arc<Pack<RemoteData>>,
}

impl RemotePack {
    pub(crate) fn new(dir: Option<PathBuf>, file: Arc<Pack<RemoteData>>) -> Self {
        RemotePack {
            dir,
            state: OnceLock::new(),
            freeze: Mutex::default(),
            file,
        }
    }

    /// The remote state, loaded now if this is the first use.
    pub(crate) fn state(&self) -> &State {
        if let Some(s) = self.state.get() {
            return s;
        }
        let why = self.freeze.locked();
        self.state
            .get_or_init(|| State::new(self.dir.clone(), why.as_deref()))
    }

    /// The remote state if something already loaded it. Never loads it.
    fn started(&self) -> Option<&State> {
        self.state.get()
    }

    /// The state for work the core owes the other machines whatever runs now: telling a machine
    /// that a grant which worked there has ended. Loaded only when the file that remembers such
    /// machines exists, and never while the pack is off, so an unused pack still holds nothing.
    fn for_grants(&self, on: bool) -> Option<&State> {
        if let Some(s) = self.started() {
            return Some(s);
        }
        let file = self.dir.as_ref()?.join(crate::remote::grants::FILE);
        (on && file.exists()).then(|| self.state())
    }
}

impl Runtime {
    /// The Remote pack's state. Only remote code calls this; the pack gate keeps it from running
    /// while the pack is off.
    #[allow(
        clippy::expect_used,
        reason = "`builtin` registers the pack when the runtime is built"
    )]
    pub(crate) fn rx(&self) -> &State {
        self.packs
            .typed::<RemotePack>("remote")
            .expect("the remote pack is registered")
            .state()
    }

    /// Remote's `more/` file, reached without loading the pack's state.
    #[expect(
        clippy::expect_used,
        reason = "`builtin` registers the pack when the runtime is built"
    )]
    pub(crate) fn remote_file(&self) -> &Pack<RemoteData> {
        &self
            .packs
            .typed::<RemotePack>("remote")
            .expect("the remote pack is registered")
            .file
    }

    /// The Remote pack's directory, known without loading its state (`None` for an in-memory
    /// runtime).
    pub(crate) fn rx_dir(&self) -> Option<std::path::PathBuf> {
        self.packs.typed::<RemotePack>("remote")?.dir.clone()
    }

    /// The Remote pack's state if it was ever used (the core's own bookkeeping asks this and must
    /// not load it).
    pub(crate) fn rx_if_started(&self) -> Option<&State> {
        self.packs.typed::<RemotePack>("remote")?.started()
    }

    /// The state when the core has work to do on other machines for ended grants (see
    /// [`RemotePack::for_grants`]); `None` when there is nothing to tell and nothing started.
    pub(crate) fn rx_for_grants(&self) -> Option<&State> {
        let on = self.pack_state("remote") != crate::packs::PackState::Off;
        self.packs.typed::<RemotePack>("remote")?.for_grants(on)
    }
}

/// "port 2222, jump from SSH config": what tells two saved hosts with one label apart, read from a
/// pane's route (profile id, endpoint, port, jump).
fn route_detail(route: &str) -> Option<String> {
    let mut fields = route.splitn(4, '|');
    let _id = fields.next();
    let _endpoint = fields.next();
    let (port, jump) = fields.next().zip(fields.next())?;
    Some(format!(
        "port {port}, jump {}",
        if jump.is_empty() {
            "from SSH config"
        } else {
            jump
        }
    ))
}

impl PackHooks for RemotePack {
    fn id(&self) -> &'static str {
        "remote"
    }

    fn handles(&self, action: &str) -> bool {
        matches!(owner_of(action), Some(Owner::Pack("remote")))
    }

    fn call(&self, ctx: &PackRunCtx, action: &str, params: Value) -> CallResult {
        let rt = ctx.as_runtime_arc();
        use crate::remote::{hosts, modes};
        if matches!(
            action,
            "remote.exec" | "remote.read_file" | "remote.write_file" | "remote.session"
        ) {
            return rt.remote_call(action, params);
        }
        if hosts::handles(action) {
            return rt.remote_ext_call(action, params);
        }
        if crate::kube::handles(action) {
            return rt.kube_call(action, params);
        }
        modes::call(rt, action, params)
            .unwrap_or_else(|| Err(err("unknown_method", format!("no action {action}"))))
    }

    fn health(&self) -> Option<Value> {
        // Reports only what is loaded: asking never opens an off or unused pack's store.
        let s = self.started()?;
        Some(json!(if s.hosts.is_poisoned() {
            "poisoned"
        } else if s.hosts_frozen.locked().is_some() {
            "frozen"
        } else {
            "ok"
        }))
    }

    fn retry_saves(&self) {
        if let Some(s) = self.started() {
            s.retry_save();
        }
    }

    fn freeze(&self, reason: &str) {
        let mut g = self.freeze.locked();
        g.get_or_insert_with(|| reason.into());
        if let Some(s) = self.started() {
            s.freeze(reason);
        }
    }

    fn thaw(&self, reason: &str) {
        let mut g = self.freeze.locked();
        if g.as_deref() == Some(reason) {
            *g = None;
        }
        if let Some(s) = self.started() {
            s.thaw(reason);
        }
    }

    fn repair(&self) -> Vec<&'static str> {
        self.started().map_or_else(Vec::new, State::repair)
    }

    fn store_status(&self) -> StoreStatus {
        // `core.health` asks for the store, so it is loaded here (reads hosts.json, nothing more).
        let s = self.state();
        let poisoned = s.hosts.is_poisoned();
        let frozen = s
            .hosts_frozen
            .locked()
            .clone()
            .or_else(|| poisoned.then(|| crate::runtime::POISONED.to_string()));
        StoreStatus {
            poisoned: if poisoned { vec!["hosts"] } else { vec![] },
            frozen: frozen
                .map(|why| ("hosts", why))
                .into_iter()
                // Which machines this daemon's grants reached (told when a grant ends).
                .chain(
                    s.reached
                        .locked()
                        .store
                        .frozen
                        .clone()
                        .map(|why| ("grants_there", why)),
                )
                .collect(),
            failing: s
                .hosts_write_error
                .locked()
                .clone()
                .map(|e| ("hosts", e))
                .into_iter()
                .collect(),
        }
    }

    fn take_dropped_changes(&self) -> Vec<(&'static str, String)> {
        use std::sync::atomic::Ordering::SeqCst;
        let Some(s) = self.started() else {
            return Vec::new();
        };
        if s.hosts_drop[0].load(SeqCst)
            && !s.hosts_drop[1].swap(true, SeqCst)
            && let Some(why) = s.hosts_frozen.locked().clone().or_else(|| {
                s.hosts
                    .is_poisoned()
                    .then(|| crate::runtime::POISONED.to_string())
            })
        {
            return vec![("hosts", why)];
        }
        Vec::new()
    }

    fn broadcast_target(&self, origin: &PaneOrigin, host: Option<&str>) -> Option<BroadcastGroup> {
        (origin.pack == "remote").then(|| {
            (
                format!("saved|{}", origin.route),
                (
                    format!("{} [{}]", origin.label, host.unwrap_or("saved route")),
                    route_detail(&origin.route),
                ),
            )
        })
    }

    fn live_objects(&self) -> Vec<Value> {
        let Some(s) = self.started() else {
            return Vec::new();
        };
        let mut out: Vec<Value> = s
            .hosts
            .locked()
            .conns
            .iter()
            .filter(|(_, c)| matches!(c, Conn::Up(_)))
            .map(|(id, _)| json!({"kind": "ssh_master", "id": id}))
            .collect();
        out.sort_by_key(|v| v["id"].as_str().map(str::to_owned));
        out.extend(
            s.fwd
                .locked()
                .items
                .iter()
                .map(|f| json!({"kind": "forward", "id": f.id, "host_id": f.host_id})),
        );
        out.extend(
            s.ops
                .locked()
                .iter()
                .filter(|(_, op)| op.state == "started")
                .map(|((_, host, key), _)| json!({"kind": "remote_operation", "id": format!("{host}/{key}")})),
        );
        out
    }

    /// Ends every ssh master (which ends the forwards riding on it) and forgets the forwards.
    /// A remote operation already running finishes or times out on its own deadline.
    fn shutdown(&self) {
        let Some(s) = self.started() else {
            return;
        };
        let up: Vec<_> = {
            let h = s.hosts.locked();
            h.profiles
                .iter()
                .filter(|p| matches!(h.conns.get(&p.id), Some(Conn::Up(_))))
                .cloned()
                .collect()
        };
        for p in &up {
            if let Ok(Some(c)) = s.ctl_path(p) {
                let _ = exit_master(p, &c);
                let _ = std::fs::remove_file(c);
            }
        }
        {
            let mut h = s.hosts.locked();
            for p in &up {
                h.conns.insert(p.id.clone(), Conn::Down);
            }
        }
        for f in std::mem::take(&mut s.fwd.locked().items) {
            if let Some(socket) = &f.socket {
                let _ = std::fs::remove_file(socket);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_is_loaded_until_the_first_remote_action() {
        let d = std::env::temp_dir().join(format!("sypr-unit-{}", std::process::id()));
        let _ = crate::test_support::remove_own(&d);
        std::fs::create_dir_all(&d).unwrap();
        let rt = Runtime::with_state(Some(d.join("layout.json")));
        assert!(rt.rx_if_started().is_none());
        rt.call("packs.list", serde_json::json!({})).unwrap();
        assert!(rt.rx_if_started().is_none(), "packs.list must not load it");
        rt.call("host.list", serde_json::json!({})).unwrap();
        assert!(rt.rx_if_started().is_some());
        let _ = crate::test_support::remove_own(&d);
    }

    #[test]
    fn broadcast_detail_tells_same_label_port_and_jump_routes_apart() {
        for (route, want) in [
            ("h1|me@b|ssh-config|jump-a", "port ssh-config, jump jump-a"),
            ("h2|me@b|2222|jump-a", "port 2222, jump jump-a"),
            ("h3|me@b|2222|jump-b", "port 2222, jump jump-b"),
            ("h4|me@b|2222|", "port 2222, jump from SSH config"),
            ("h5|me@b|2222|none", "port 2222, jump none"),
        ] {
            assert_eq!(route_detail(route).as_deref(), Some(want), "{route}");
        }
        assert_eq!(route_detail("h1"), None);
    }
}
