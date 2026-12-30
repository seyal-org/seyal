//! Event-hook plugins. A plugin is data: a manifest of `event -> argv` hooks. Staging never
//! runs anything; activation needs an approved request (a person said yes to this exact
//! manifest). Hooks run without a shell, with a timeout and a concurrency cap.

pub mod compat;
pub mod context;
pub(crate) mod directory;
pub(crate) mod focus;
pub mod links;
pub mod market;
pub(crate) mod state;

use crate::sync::LockExt;
use std::{sync::Arc, time::Duration};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{
    proto::Event,
    requests::Status,
    runtime::{CallResult, Runtime, err, params},
};

/// The one plugin kind this core runs: programs the person's own account runs (tier 2).
pub const KIND_COMMAND: &str = "command";

/// The manifest JSON Schema, published with the crate; a test keeps it in step with `Manifest`.
pub const MANIFEST_SCHEMA: &str = include_str!("../schemas/plugin-manifest.schema.json");

/// Most startup hooks one plugin may declare.
const MAX_STARTUP: usize = 8;
const MAX_STARTUP_TIMEOUT: u64 = 60_000;

const HOOK_TIMEOUT: Duration = Duration::from_secs(10);

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Hook {
    /// Event kind, or a prefix ending in `*` (e.g. `agent.*`).
    pub event: String,
    pub argv: Vec<String>,
}

/// A command run once each time the plugin is activated (never at boot: a restart starts with no
/// plugin active). Run as argv, no shell, after approval. A failure is logged and blocks nothing.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct StartupHook {
    pub argv: Vec<String>,
    /// Defaults to the event-hook timeout; at most 60 s.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout_ms: Option<u64>,
}

/// An action a plugin adds to the registry as `plugin.<name>.<action>`. Run as argv, no shell.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PluginAction {
    pub name: String,
    pub description: String,
    pub argv: Vec<String>,
    /// `read`, `input` or `control` (never `approve`). The action needs at least `task`, whatever
    /// is declared here: it runs the plugin's program.
    #[serde(default = "control")]
    pub scope: String,
    pub timeout_ms: Option<u64>,
}

/// A TUI the plugin offers to open in a pane (`plugin.pane`). Run as argv in a real PTY.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PaneEntry {
    pub name: String,
    pub description: String,
    pub argv: Vec<String>,
}

fn control() -> String {
    "control".into()
}

fn one() -> u32 {
    1
}

/// A plugin manifest. `events` is accepted for `hooks` and `entrypoints` for `panes`.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Manifest {
    pub name: String,
    pub version: String,
    /// Declared plugin kind (reserved, see `docs/design/plugin-kinds.md`). Absent means
    /// `command`, today's shape; any other value is refused as `incompatible` until that kind
    /// exists, never half-read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    /// Manifest schema version (reserved). Absent means 1; a newer one is refused as
    /// `incompatible`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub schema_version: Option<u32>,
    /// Operating systems the plugin supports (`macos`, `linux`, `windows`, `any`); empty = any.
    #[serde(default)]
    pub platforms: Vec<String>,
    /// Oldest core version (`x.y.z`) the plugin works with.
    #[serde(default)]
    pub min_core: Option<String>,
    /// Declared permissions (`read`, `input`, `control`, `events`, `panes`). When present they
    /// must cover everything the manifest uses; when absent they are derived.
    #[serde(default)]
    pub permissions: Vec<String>,
    #[serde(default, alias = "events")]
    pub hooks: Vec<Hook>,
    /// Commands run once per activation, after approval, in order.
    #[serde(default)]
    pub startup: Vec<StartupHook>,
    /// URL pattern to typed action mappings, data only (`plugin.resolve_link`).
    #[serde(default)]
    pub link_handlers: Vec<links::LinkHandler>,
    #[serde(default)]
    pub actions: Vec<PluginAction>,
    #[serde(default, alias = "entrypoints")]
    pub panes: Vec<PaneEntry>,
    /// Version of the plugin's own state layout; see `migrate`.
    #[serde(default = "one")]
    pub state_version: u32,
    /// Absolute argv run (in the state directory, no shell) when stored state is older than
    /// `state_version`. It gets `SEYAL_STATE_FROM` and `SEYAL_STATE_TO`.
    #[serde(default)]
    pub migrate: Vec<String>,
}

pub struct Staged {
    pub manifest: Manifest,
    pub request: String,
    pub active: bool,
}

/// The most plugins staged at once (active or not); staging a new revision of one replaces it.
pub const MAX_STAGED: usize = 64;

#[derive(Default)]
pub struct Plugins {
    pub items: Vec<Staged>,
}

fn matches(pattern: &str, kind: &str) -> bool {
    pattern
        .strip_suffix('*')
        .map_or(pattern == kind, |p| kind.starts_with(p))
}

/// Whether `n` is an acceptable plugin name.
pub(crate) fn validate_name(n: &str) -> bool {
    !n.is_empty()
        && n.len() <= 64
        && n.chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

fn parse_ver(v: &str) -> Option<[u64; 3]> {
    let mut it = v.split('.');
    let mut out = [0u64; 3];
    for o in &mut out {
        *o = it.next()?.parse().ok()?;
    }
    it.next().is_none().then_some(out)
}

/// Permissions the manifest's contents need.
pub fn required_permissions(m: &Manifest) -> Vec<String> {
    let mut v: Vec<String> = m.actions.iter().map(|a| a.scope.clone()).collect();
    if !m.hooks.is_empty() || !m.startup.is_empty() {
        v.push("events".into());
    }
    if !m.panes.is_empty() {
        v.push("panes".into());
    }
    v.sort();
    v.dedup();
    v
}

/// Compatibility and permission checks; the error code is `incompatible` or `invalid_params`.
fn check_compat(m: &Manifest) -> Result<(), (&'static str, String)> {
    if let Some(k) = m.kind.as_deref()
        && k != KIND_COMMAND
    {
        return Err((
            "incompatible",
            format!("plugin kind {k:?} is not supported by this core; only {KIND_COMMAND:?}"),
        ));
    }
    match m.schema_version {
        None | Some(1) => {}
        Some(0) => return Err(("invalid_params", "schema_version must be at least 1".into())),
        Some(v) => {
            return Err((
                "incompatible",
                format!("manifest schema_version {v} is newer than this core understands (1)"),
            ));
        }
    }
    let os = std::env::consts::OS;
    for p in &m.platforms {
        if !matches!(p.as_str(), "macos" | "linux" | "windows" | "any") {
            return Err(("invalid_params", format!("unknown platform {p}")));
        }
    }
    if !m.platforms.is_empty() && !m.platforms.iter().any(|p| p == "any" || p == os) {
        return Err((
            "incompatible",
            format!("plugin supports {:?}; this host is {os}", m.platforms),
        ));
    }
    if let Some(min) = &m.min_core {
        let need =
            parse_ver(min).ok_or(("invalid_params", "min_core must be x.y.z".to_string()))?;
        let have = parse_ver(env!("CARGO_PKG_VERSION")).unwrap_or([0; 3]);
        if need > have {
            return Err((
                "incompatible",
                format!(
                    "plugin needs core {min}; this is {}",
                    env!("CARGO_PKG_VERSION")
                ),
            ));
        }
    }
    for p in &m.permissions {
        if !matches!(
            p.as_str(),
            "read" | "input" | "control" | "events" | "panes"
        ) {
            return Err(("invalid_params", format!("unknown permission {p}")));
        }
    }
    if !m.permissions.is_empty()
        && let Some(missing) = required_permissions(m)
            .into_iter()
            .find(|r| !m.permissions.contains(r))
    {
        return Err((
            "invalid_params",
            format!("manifest uses {missing} but does not declare that permission"),
        ));
    }
    if m.state_version == 0 || m.state_version > 1_000_000 {
        return Err(("invalid_params", "state_version must be 1..1000000".into()));
    }
    if !m.migrate.is_empty() && !std::path::Path::new(&m.migrate[0]).is_absolute() {
        return Err(("invalid_params", "migrate argv[0] must be absolute".into()));
    }
    Ok(())
}

fn validate(m: &Manifest) -> Result<(), (&'static str, String)> {
    check_compat(m)?;
    validate_shape(m).map_err(|e| ("invalid_params", e))
}

fn validate_shape(m: &Manifest) -> Result<(), String> {
    if m.name.is_empty()
        || m.name.len() > 64
        || !m
            .name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        return Err("name must be [A-Za-z0-9_-]{1,64}".into());
    }
    if m.hooks.len() > 32
        || m.actions.len() > 32
        || m.panes.len() > 32
        || m.startup.len() > MAX_STARTUP
        || (m.hooks.is_empty()
            && m.startup.is_empty()
            && m.link_handlers.is_empty()
            && m.actions.is_empty()
            && m.panes.is_empty())
    {
        return Err("1..32 hooks, actions and/or panes required".into());
    }
    for e in &m.panes {
        let ok = !e.name.is_empty()
            && e.name.len() <= 32
            && e.name
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
            && !e.argv.is_empty()
            && std::path::Path::new(&e.argv[0]).is_absolute();
        if !ok {
            return Err("each pane needs a [a-z0-9_] name and an absolute argv[0]".into());
        }
    }
    for a in &m.actions {
        let ok_name = !a.name.is_empty()
            && a.name.len() <= 32
            && a.name
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_');
        if !ok_name
            || a.argv.is_empty()
            || !std::path::Path::new(&a.argv[0]).is_absolute()
            || !matches!(a.scope.as_str(), "read" | "input" | "control")
        {
            return Err(
                "each action needs a [a-z0-9_] name, an absolute argv[0] and scope read|input|control".into(),
            );
        }
    }
    links::validate(&m.link_handlers).map_err(String::from)?;
    for h in &m.startup {
        if h.argv.is_empty() || !std::path::Path::new(&h.argv[0]).is_absolute() {
            return Err("each startup hook needs an absolute argv[0]".into());
        }
    }
    for h in &m.hooks {
        if h.event.is_empty()
            || h.argv.is_empty()
            || !std::path::Path::new(&h.argv[0]).is_absolute()
        {
            return Err("each hook needs an event and an absolute argv[0]".into());
        }
    }
    // What an approver reads must be what is there: nothing in the manifest may carry a control
    // character (a newline or escape could forge a line of the review), and sizes are bounded.
    let plain = |what: &str, s: &str, max: usize| -> Result<(), String> {
        if s.chars().count() > max
            || s.chars()
                .any(|c| c.is_control() || crate::runtime::scripting::is_invisible(c))
        {
            return Err(format!(
                "{what} must be at most {max} characters, without control, zero-width or bidirectional characters"
            ));
        }
        Ok(())
    };
    if m.version.is_empty() {
        return Err("version is required".into());
    }
    plain("version", &m.version, 32)?;
    for p in &m.platforms {
        plain("platform", p, 16)?;
    }
    if let Some(v) = &m.min_core {
        plain("min_core", v, 32)?;
    }
    let argv_ok = |what: &str, argv: &[String]| -> Result<(), String> {
        if argv.len() > 64 {
            return Err(format!("{what}: at most 64 arguments"));
        }
        argv.iter().try_for_each(|a| plain(what, a, 1024))
    };
    for h in &m.startup {
        argv_ok("startup argv", &h.argv)?;
    }
    for h in &m.hooks {
        plain("hook event", &h.event, 128)?;
        argv_ok("hook argv", &h.argv)?;
    }
    for a in &m.actions {
        plain("action description", &a.description, 200)?;
        argv_ok("action argv", &a.argv)?;
    }
    for e in &m.panes {
        plain("pane description", &e.description, 200)?;
        argv_ok("pane argv", &e.argv)?;
    }
    argv_ok("migrate argv", &m.migrate)?;
    Ok(())
}

/// The text an approver reads before a plugin may run: every hook, action and migration (the things
/// that execute) first, each argument shown escaped so no value can forge a line, then the panes.
/// Nothing is cut silently: panes that do not fit are counted and named as unlisted, and a manifest
/// whose executing entries alone do not fit is refused rather than shown in part.
pub(crate) fn approval_detail(m: &Manifest) -> Result<String, String> {
    let cap = crate::requests::MAX_DETAIL;
    let mut lines = vec![format!(
        "permissions: {}; platforms: {}",
        required_permissions(m).join(","),
        if m.platforms.is_empty() {
            "any".to_string()
        } else {
            m.platforms.join(",")
        }
    )];
    if !m.migrate.is_empty() {
        lines.push(format!("migrate (runs on activation) -> {:?}", m.migrate));
    }
    lines.extend(
        m.startup
            .iter()
            .map(|h| format!("startup (runs on each activation) -> {:?}", h.argv)),
    );
    lines.extend(m.link_handlers.iter().map(|h| {
        format!(
            "link handler {:?} -> action {:?} params {}",
            h.pattern,
            h.action,
            serde_json::to_string(&h.params).unwrap_or_default()
        )
    }));
    lines.extend(
        m.hooks
            .iter()
            .map(|h| format!("hook {:?} -> {:?}", h.event, h.argv)),
    );
    lines.extend(m.actions.iter().map(|x| {
        format!(
            "action plugin.{}.{} [{}] -> {:?}",
            m.name, x.name, x.scope, x.argv
        )
    }));
    let mut used: usize = lines.iter().map(|l| l.chars().count() + 1).sum();
    if used > cap.saturating_sub(200) {
        return Err("the hooks, actions and migration are too large to review in one approval; split the plugin".into());
    }
    let mut shown = 0;
    for p in &m.panes {
        let l = format!("pane {} -> {:?}", p.name, p.argv);
        let n = l.chars().count() + 1;
        if used + n > cap.saturating_sub(200) {
            break;
        }
        used += n;
        lines.push(l);
        shown += 1;
    }
    if shown < m.panes.len() {
        lines.push(format!(
            "... {} more pane entries are NOT listed here; plugin.list shows them",
            m.panes.len() - shown
        ));
    }
    Ok(lines.join("\n"))
}

/// Runs matching hooks for `ev` on background threads.
pub fn dispatch(rt: &Runtime, ev: &Event) {
    let hooks: Vec<(String, Hook)> = {
        let p = rt.px().table.locked();
        p.items
            .iter()
            .filter(|s| s.active)
            .flat_map(|s| {
                s.manifest
                    .hooks
                    .iter()
                    .map(|h| (s.manifest.name.clone(), h))
            })
            .filter(|(_, h)| matches(&h.event, &ev.kind))
            .map(|(n, h)| (n, h.clone()))
            .collect()
    };
    for (name, h) in hooks {
        // A plugin never sees events about itself: a hook that calls back into the daemon
        // (activation, its own actions) would otherwise feed itself.
        if ev.kind.starts_with("plugin.")
            && ["plugin", "name"]
                .iter()
                .any(|k| ev.data[*k].as_str() == Some(name.as_str()))
        {
            continue;
        }
        let host = rt.px().host.clone();
        // Counted in before the gate is charged and before the thread starts, so shutdown cannot
        // miss a hook and a refused hook costs the plugin nothing; once shutdown has begun no hook
        // starts.
        let Ok(admission) = rt.life.admit() else {
            continue;
        };
        if let Err(why) = host.admit_hook(&name, &ev.kind) {
            // Bounded: excess hooks are dropped, never queued; one log line per window.
            let _ = why;
            continue;
        }
        let body = serde_json::to_vec(ev).unwrap_or_default();
        let env = context::from_value(&ev.data);
        let event = ev.kind.clone();
        crate::runtime::lifecycle::spawn_tracked_in(&rt.life, move || {
            let _scope = admission.enter();
            // A panic or failure here ends only this hook run.
            let ok = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                host.run_hook(&name, ("hook", &event), &h.argv, &body, HOOK_TIMEOUT, &env)
            }))
            .unwrap_or(false);
            host.finish_hook(&name, ok);
        });
    }
}

/// Runs a plugin's startup hooks once, in order, on one tracked thread. Each goes through the same
/// admission as an event hook (counted in before it starts, bounded, rate and breaker); a refused
/// or failed one is logged and the next still runs. Nothing here can fail the activation.
fn run_startup(rt: &Arc<Runtime>, name: &str) {
    let (hooks, request): (Vec<StartupHook>, String) = {
        let pl = rt.px().table.locked();
        pl.items
            .iter()
            .find(|s| s.active && s.manifest.name == name)
            .map(|s| (s.manifest.startup.clone(), s.request.clone()))
            .unwrap_or_default()
    };
    if hooks.is_empty() {
        return;
    }
    let Ok(admission) = rt.life.admit() else {
        return;
    };
    let name = name.to_string();
    let body = json!({"kind": "plugin.startup", "data": {"plugin": name}}).to_string();
    let rt2 = rt.clone();
    crate::runtime::lifecycle::spawn_tracked_in(&rt.life, move || {
        let _scope = admission.enter();
        let host = rt2.px().host.clone();
        for h in hooks {
            // The plugin can be disabled, removed or unlinked while its startup hooks run: stop at
            // once rather than keep starting them. A linked plugin that has lost its link, or a
            // plugin no longer active, or active as another revision (approved by another
            // request), is no longer runnable; an inline (directory-less) plugin
            // runs its approved argv, so it is runnable while still active even though unlinked.
            let active = rt2
                .px()
                .table
                .locked()
                .items
                .iter()
                .any(|s| s.active && s.manifest.name == name && s.request == request);
            if !active || !(host.is_linked(&name) || host.is_inline(&name)) {
                break;
            }
            if host.admit_hook(&name, "plugin.startup").is_err() {
                continue;
            }
            let t = h.timeout_ms.map_or(HOOK_TIMEOUT, |ms| {
                Duration::from_millis(ms.min(MAX_STARTUP_TIMEOUT))
            });
            let ok = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                host.run_hook(
                    &name,
                    ("startup", "plugin.startup"),
                    &h.argv,
                    body.as_bytes(),
                    t,
                    &[],
                )
            }))
            .unwrap_or(false);
            host.finish_hook(&name, ok);
        }
    });
}

#[derive(Deserialize)]
struct Stage {
    manifest: Manifest,
}
#[derive(Deserialize)]
struct Name {
    name: String,
}

impl Runtime {
    pub(crate) fn plugin_call(self: &Arc<Self>, method: &str, p: Value) -> CallResult {
        match method {
            "plugin.stage" => {
                let a: Stage = params(p)?;
                validate(&a.manifest).map_err(|(c, e)| err(c, e))?;
                // Refused before the approval request exists: a full store changes nothing.
                let full = |pl: &Plugins| pl.items.len() >= MAX_STAGED && !pl.items.iter().any(|s| s.manifest.name == a.manifest.name);
                let refused = || err("busy", format!("{MAX_STAGED} plugins are staged; remove one first"));
                if full(&self.px().table.locked()) {
                    return Err(refused());
                }
                let detail = approval_detail(&a.manifest).map_err(|e| err("invalid_params", e))?;
                let review = self.approval_review("plugin.activate", &json!({"name": a.manifest.name}), None);
                let req = self.request_create_reviewed(json!({"kind":"approve","title":format!("Activate plugin {} {}", a.manifest.name, a.manifest.version),"detail":detail,"timeout_ms":3_600_000}), review)?;
                let request = req["id"]
                    .as_str()
                    .ok_or_else(|| err("internal", "request.create returned no id"))?
                    .to_string();
                let mut pl = self.px().table.locked();
                // Another stage may have filled the store while the request was made: checked
                // again under the lock, and the request withdrawn, so the cap is never passed.
                if full(&pl) {
                    drop(pl);
                    crate::events::sched::withdraw_request(self, Some(&request));
                    return Err(refused());
                }
                // A new revision replaces any earlier staged one and starts inactive.
                let was_active = pl.items.iter().any(|s| s.active && s.manifest.name == a.manifest.name);
                pl.items.retain(|s| s.manifest.name != a.manifest.name);
                pl.items.push(Staged { manifest: a.manifest.clone(), request: request.clone(), active: false });
                // What an earlier revision was activated as says nothing about this one: a run
                // of it still waiting to start is refused.
                self.px().host.forget_inline(&a.manifest.name);
                drop(pl);
                if was_active {
                    self.emit("plugin.deactivated", json!({"name": a.manifest.name, "reason": "restaged"}));
                }
                self.emit("plugin.approval_needed", json!({"name": a.manifest.name, "version": a.manifest.version, "request": request}));
                Ok(json!({"name": a.manifest.name, "request": request, "active": false}))
            }
            "plugin.activate" => {
                let a: Name = params(p)?;
                let approved_request = |pl: &Plugins| -> Result<(Manifest, String), crate::proto::ErrorBody> {
                    let s = pl.items.iter().find(|s| s.manifest.name == a.name).ok_or_else(|| err("not_found", format!("no plugin {}", a.name)))?;
                    let approved = self.requests.locked().items.get(&s.request).is_some_and(|r| r.status == Status::Answered && r.answer == Some(json!(true)));
                    if !approved {
                        return Err(err("not_approved", format!("request {} has not been approved", s.request)));
                    }
                    Ok((s.manifest.clone(), s.request.clone()))
                };
                let (manifest, request) = approved_request(&self.px().table.locked())?;
                let linked = self.px().host.is_linked(&a.name);
                // Bytes first: a plugin whose files changed since review neither migrates nor runs.
                self.px().host.verify(&a.name).map_err(|(c, m)| err(c, m))?;
                // Migrating stored state runs plugin code, so it happens only after approval and
                // outside the plugin lock; a failure leaves the plugin inactive.
                let migrated = self.px().host.migrate_state(&manifest).map_err(|e| err("migration_failed", e))?;
                // Re-check under the lock against the same approved request, so a concurrent
                // re-stage cannot slip unapproved hooks in.
                let mut pl = self.px().table.locked();
                let (_, again) = approved_request(&pl)?;
                if again != request {
                    return Err(err("conflict", "the plugin was re-staged during activation"));
                }
                let mut started = false;
                if let Some(s) = pl.items.iter_mut().find(|s| s.manifest.name == a.name && !s.active) {
                    // How it runs (from its verified copy, or as an inline plugin) is recorded
                    // before it shows as active, under the same lock: nothing sees it active and
                    // is told it is neither.
                    let host = &self.px().host;
                    host.note_activated(&a.name);
                    // A linked plugin unlinked meanwhile must not become an inline one, which
                    // would run its program from the directory.
                    if linked && host.is_inline(&a.name) {
                        host.forget_inline(&a.name);
                        return Err(err("conflict", "the plugin was unlinked during activation"));
                    }
                    s.active = true;
                    started = true;
                }
                drop(pl);
                // Asked again while it runs: nothing to record or announce.
                if started {
                    self.emit("plugin.activated", json!({"name": a.name}));
                    run_startup(self, &a.name);
                }
                Ok(json!({"name": a.name, "migrated": migrated.map(|(f, t)| json!({"from": f, "to": t}))}))
            }
            "plugin.list" => crate::paging::listing(self.px().table.locked().items.iter().map(|s| json!({"name": s.manifest.name, "version": s.manifest.version, "active": s.active, "request": s.request, "hooks": s.manifest.hooks, "startup": s.manifest.startup, "link_handlers": s.manifest.link_handlers, "actions": s.manifest.actions, "panes": s.manifest.panes, "platforms": s.manifest.platforms, "permissions": required_permissions(&s.manifest), "state_version": s.manifest.state_version})).collect(), if p.is_null() { crate::paging::Page::default() } else { params(p)? }),
            "plugin.remove" => {
                let a: Name = params(p)?;
                let mut pl = self.px().table.locked();
                let was_active = pl.items.iter().any(|s| s.active && s.manifest.name == a.name);
                let n = pl.items.len();
                pl.items.retain(|s| s.manifest.name != a.name);
                if pl.items.len() == n {
                    return Err(err("not_found", format!("no plugin {}", a.name)));
                }
                self.px().host.forget_inline(&a.name);
                drop(pl);
                if was_active {
                    self.emit("plugin.deactivated", json!({"name": a.name, "reason": "removed"}));
                }
                self.emit("plugin.removed", json!({"name": a.name, "via": "remove"}));
                Ok(Value::Null)
            }
            other => Err(err("unknown_method", format!("no action {other}"))),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn patterns_and_validation() {
        assert!(
            matches("agent.*", "agent.state")
                && matches("a.b", "a.b")
                && !matches("a.b", "a.bc")
                && !matches("agent.*", "session.x")
        );
        let ok: Manifest = serde_json::from_value(
            json!({"name":"x","version":"1","hooks":[{"event":"a.*","argv":["/bin/true"]}]}),
        )
        .unwrap();
        assert!(validate(&ok).is_ok());
        let mut rel = ok.clone();
        rel.hooks[0].argv[0] = "true".into();
        assert!(
            validate(&rel).is_err(),
            "relative program paths are refused"
        );
        let mut bad = ok;
        bad.name = "../x".into();
        assert!(validate(&bad).is_err());
    }

    fn schema() -> Value {
        serde_json::from_str(MANIFEST_SCHEMA).expect("the published schema is JSON")
    }

    fn keys(v: &Value) -> std::collections::BTreeSet<String> {
        v.as_object().unwrap().keys().cloned().collect()
    }

    /// Every field the parser knows, filled in.
    fn full() -> Manifest {
        serde_json::from_value(json!({
            "name": "all", "version": "1", "kind": "command", "schema_version": 1,
            "platforms": ["any"], "min_core": "0.1.0", "permissions": ["read"],
            "hooks": [{"event": "a", "argv": ["/bin/true"]}],
            "startup": [{"argv": ["/bin/true"], "timeout_ms": 5}],
            "link_handlers": [{"pattern": "https://a/*", "action": "pane.split", "params": {"pane": "{url}"}}],
            "actions": [{"name": "x", "description": "d", "argv": ["/bin/true"], "scope": "read", "timeout_ms": 5}],
            "panes": [{"name": "p", "description": "d", "argv": ["/bin/true"]}],
            "state_version": 1, "migrate": ["/bin/true"]
        }))
        .unwrap()
    }

    #[test]
    fn the_published_schema_matches_the_parser() {
        let (schema, m) = (schema(), serde_json::to_value(full()).unwrap());
        // Aliases are accepted on input and never produced.
        let mut props = keys(&schema["properties"]);
        for alias in ["events", "entrypoints"] {
            assert!(props.remove(alias), "alias {alias} is documented");
        }
        assert_eq!(props, keys(&m), "schema properties differ from Manifest");
        for (def, at) in [
            ("hook", "hooks"),
            ("startup", "startup"),
            ("link_handler", "link_handlers"),
            ("action", "actions"),
            ("pane", "panes"),
        ] {
            assert_eq!(
                keys(&schema["$defs"][def]["properties"]),
                keys(&m[at][0]),
                "schema {def} differs from the parser"
            );
        }
        // Required means: the parser refuses the manifest without it, and accepts without the rest.
        let required: Vec<&str> = schema["required"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(Value::as_str)
            .collect();
        let minimal = json!({"name": "m", "version": "1"});
        assert!(serde_json::from_value::<Manifest>(minimal.clone()).is_ok());
        for k in &required {
            let mut v = minimal.clone();
            v.as_object_mut().unwrap().remove(*k);
            assert!(
                serde_json::from_value::<Manifest>(v).is_err(),
                "{k} is required"
            );
        }
        assert_eq!(required.len(), 2);
        assert_eq!(schema["additionalProperties"], true);
    }

    #[test]
    fn the_shipped_examples_validate_and_unknown_fields_are_tolerated() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("schemas/examples");
        let props = keys(&schema()["properties"]);
        let mut n = 0;
        for e in std::fs::read_dir(dir).unwrap().flatten() {
            let v: Value =
                serde_json::from_str(&std::fs::read_to_string(e.path()).unwrap()).unwrap();
            let m: Manifest = serde_json::from_value(v.clone()).unwrap();
            validate(&m).unwrap_or_else(|(c, e2)| panic!("{}: {c} {e2}", e.path().display()));
            // Every known property of the example is declared by the schema.
            let known = keys(&serde_json::to_value(&m).unwrap());
            assert!(known.is_subset(&props), "{:?}", e.path());
            n += 1;
        }
        assert!(n >= 1);
        // A field this core does not know is ignored, not an error.
        let m: Manifest = serde_json::from_value(json!({"name": "x", "version": "1",
            "hooks": [{"event": "a", "argv": ["/bin/true"], "later": 1}], "from_the_future": [1]}))
        .unwrap();
        assert!(validate(&m).is_ok());
    }

    #[test]
    fn kind_and_schema_version_are_reserved() {
        let base = || json!({"name": "x", "version": "1", "hooks": [{"event": "a", "argv": ["/bin/true"]}]});
        let with = |k: &str, v: Value| {
            let mut b = base();
            b[k] = v;
            validate(&serde_json::from_value(b).unwrap())
        };
        assert!(validate(&serde_json::from_value(base()).unwrap()).is_ok());
        assert!(with("kind", json!("command")).is_ok());
        assert!(with("schema_version", json!(1)).is_ok());
        for kind in ["data", "status", "whatever"] {
            assert_eq!(with("kind", json!(kind)).unwrap_err().0, "incompatible");
        }
        assert_eq!(
            with("schema_version", json!(2)).unwrap_err().0,
            "incompatible"
        );
        assert_eq!(
            with("schema_version", json!(0)).unwrap_err().0,
            "invalid_params"
        );
        // A wrong type for a known field invalidates the manifest.
        assert!(
            serde_json::from_value::<Manifest>(json!({"name": "x", "version": "1", "kind": 3}))
                .is_err()
        );
    }

    #[test]
    fn the_approval_card_lists_startup_hooks_and_they_need_the_events_permission() {
        let m: Manifest = serde_json::from_value(json!({"name": "s", "version": "1",
            "startup": [{"argv": ["/bin/echo", "go"]}]}))
        .unwrap();
        assert!(validate(&m).is_ok());
        assert_eq!(required_permissions(&m), vec!["events".to_string()]);
        let card = approval_detail(&m).unwrap();
        assert!(
            card.contains("startup (runs on each activation) -> [\"/bin/echo\", \"go\"]"),
            "{card}"
        );
        let mut rel = m.clone();
        rel.startup[0].argv[0] = "echo".into();
        assert!(validate(&rel).is_err(), "a relative program is refused");
        let mut many = m;
        many.startup = vec![many.startup[0].clone(); MAX_STARTUP + 1];
        assert!(validate(&many).is_err());
    }

    /// An inline plugin is never seen active without being runnable, a new revision is not
    /// runnable until it is approved and activated, and a removed one is not runnable.
    #[cfg(feature = "runtime")]
    #[test]
    fn an_active_inline_plugin_is_always_recorded_as_one() {
        use std::sync::atomic::{AtomicBool, Ordering};
        let rt = Runtime::new();
        let manifest = json!({"name": "p", "version": "1",
            "panes": [{"name": "w", "description": "w", "argv": ["/bin/true"]}]});
        let stage = || {
            rt.call("plugin.stage", json!({"manifest": manifest}))
                .unwrap()
        };
        let (stop, gap) = (AtomicBool::new(false), AtomicBool::new(false));
        /// Stops the watching thread however the test ends.
        struct Stop<'a>(&'a AtomicBool);
        impl Drop for Stop<'_> {
            fn drop(&mut self) {
                self.0.store(true, Ordering::Relaxed);
            }
        }
        std::thread::scope(|sc| {
            sc.spawn(|| {
                while !stop.load(Ordering::Relaxed) {
                    // Not a waiting lock: the watcher must look the moment the lock is free.
                    if let Ok(pl) = rt.px().table.try_lock()
                        && pl.items.iter().any(|s| s.active)
                        && !rt.px().host.is_inline("p")
                    {
                        gap.store(true, Ordering::Relaxed);
                    }
                    std::hint::spin_loop();
                }
            });
            let _stop = Stop(&stop);
            for _ in 0..400 {
                let request = stage()["request"].clone();
                assert!(!rt.px().host.is_inline("p"), "staged again: not yet");
                rt.call("request.answer", json!({"id": request, "approve": true}))
                    .unwrap();
                rt.call("plugin.activate", json!({"name": "p"})).unwrap();
                assert!(rt.px().host.is_inline("p"));
            }
        });
        assert!(!gap.load(Ordering::Relaxed), "active but not runnable");
        rt.call("plugin.remove", json!({"name": "p"})).unwrap();
        assert!(!rt.px().host.is_inline("p"));
    }
}
