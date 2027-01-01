//! Kubernetes contexts (CONN-008): list the user's contexts, open a pane on one, and say which
//! context a pane is on.
//!
//! Seyal parses no kubeconfig itself and never reads credentials: it runs the user's own
//! `kubectl config view -o json` (setting `kube.kubectl_path`), which merges the files, reads
//! only local files, runs no auth plugin and calls no cluster, and keeps only names from its
//! answer (contexts, cluster and user names, namespaces, the current context). The clusters and
//! users sections, which hold servers, certificates, tokens and auth-plugin arguments, are never
//! looked at, returned, logged or stored.
//!
//! `kube.open_pane` never changes the user's kubeconfig: the pane's shell starts with
//! `KUBECONFIG=<front file>:<the user's files>`, where the front file (0600, in the state
//! directory) holds only `current-context` and, for a namespace, a context entry naming the
//! user's own cluster and user. kubectl takes the first file's current context and the first
//! file's entry for a name, so the pane gets that context while the global current context and
//! every other pane stay as they are. See `front.rs` for the file's lifetime.
//!
//! A pane's context is resolved only when asked (`kube.pane_context`): no file watch, timer or
//! poll. It is known for a pane `kube.open_pane` started, or when a program from `kube.tools` is
//! in front of the pane's shell and its start environment can be read (`pane.rs`); otherwise it
//! is `unknown`, never a guess.

mod front;
mod jobs;
mod label;
mod namespaces;
mod pane;
mod place;
#[cfg(test)]
mod place_tests;
mod recent;

pub(crate) use jobs::audit_command;
pub(crate) use jobs::{JobKind, PaneJob};

use std::{
    ffi::OsString,
    path::{Path, PathBuf},
    process::Stdio,
    sync::Arc,
    time::Duration,
};

use serde::Deserialize;
use serde_json::{Value, json};

use crate::{
    proto::ErrorBody,
    runtime::{ActionSpec, CallResult, Runtime, err, params},
    session::Session,
    sync::LockExt,
};

pub(crate) const SPECS: &[ActionSpec] = &[
    ActionSpec {
        name: "kube.contexts",
        description: "Kubernetes contexts from your kubeconfig files: each one's cluster, user name and default namespace, and the current context. Read locally with your kubectl (`kubectl config view`); only names are kept and no cluster is called",
        scope: "read",
        params: "{}",
    },
    ActionSpec {
        name: "kube.open_pane",
        description: "Open a shell pane on a Kubernetes context (and optionally namespace) without changing your kubeconfig or its current context: the pane gets its own KUBECONFIG that selects the context. Splits the focused pane (dir right|down) or opens a tab",
        scope: "control",
        params: "{context, namespace?, dir?:right|down, tab?:bool}",
    },
    ActionSpec {
        name: "kube.pane_context",
        description: "The Kubernetes context and namespace a pane is on, and how that is known (open_pane, process_environment), or unknown. Resolved when asked; nothing is watched",
        scope: "read",
        params: "{pane}",
    },
    ActionSpec {
        name: "kube.pane_set",
        description: "Change the Kubernetes context and/or namespace of one pane that kube.open_pane opened, for that pane only: its own kubeconfig file is rewritten, the other panes and your kubeconfig files are not touched, and nothing is typed into the pane. Refused while a program is in front of the pane's shell, and to a grant without protected targets when the pane is on a protected place",
        scope: "control",
        params: "{pane, context?, namespace?}",
    },
    ActionSpec {
        name: "kube.label_context",
        description: "Give a Kubernetes context an environment label (for example prod), or remove its label with environment null. It is written once to the [environments.<label>] tables of your config file, so every pane on that context and every later session shows it. Writes your config file, so it needs scope approve; taking a protected label off, or moving the context to one that does not protect, is a person's decision and is refused to a token or an agent",
        scope: "approve",
        params: "{context, environment?|null}",
    },
    ActionSpec {
        name: "kube.namespaces",
        description: "List namespace names on a Kubernetes context. Runs your kubectl (`get namespaces`) once, when called: this reaches the cluster and is recorded in the remote activity record. The result is bounded",
        scope: "read",
        params: "{context}",
    },
    ActionSpec {
        name: "kube.pods",
        description: "List the pods of a namespace on a Kubernetes context, with status, ready containers, restarts, age and node. Runs your kubectl (`get pods`) once, when called: this reaches the cluster, and the call is recorded in the remote activity record. Output is bounded; narrow it with a label selector",
        scope: "read",
        params: "{context, namespace?, selector?}",
    },
    ActionSpec {
        name: "kube.exec_pane",
        description: "Open a pane running `kubectl exec -it` in a pod, with an explicit --context and --namespace. The default command is your kube.exec_shell setting; pass command to run another. Splits the focused pane (dir right|down) or opens a tab. Recorded in the remote activity record; a protected context needs a grant that includes protected targets",
        scope: "control",
        params: "{context, namespace?, pod, container?, command?:[string], dir?:right|down, tab?:bool}",
    },
    ActionSpec {
        name: "kube.logs_pane",
        description: "Open a pane running `kubectl logs` for a pod or a label selector, with an explicit --context and --namespace, following the log when follow is true. Shows the last tail lines first (default 200). Recorded in the remote activity record; a protected context needs a grant that includes protected targets",
        scope: "control",
        params: "{context, namespace?, pod?, selector?, container?, follow?:bool, tail?:int, dir?:right|down, tab?:bool}",
    },
    ActionSpec {
        name: "kube.port_forward",
        description: "Open a pane running `kubectl port-forward` to a pod, service or deployment (target `pod/<name>`, `service/<name>` or `deployment/<name>`; a bare name is a pod), on this machine's loopback only. ports are `local:remote` or `port`. The forward lives exactly as long as its pane: closing the pane, forward.close or revoking the grant that opened it ends it. It is listed in forward.list next to ssh forwards. Recorded in the remote activity record; a protected context needs a grant that includes protected targets",
        scope: "control",
        params: "{context, namespace?, target, ports:[string|int], dir?:right|down, tab?:bool}",
    },
];

pub(crate) fn handles(m: &str) -> bool {
    SPECS.iter().any(|s| s.name == m)
}

/// Launch record of a pane `kube.open_pane` started (kept in the session's metadata).
#[derive(Clone, Debug)]
pub struct PaneKube {
    pub context: String,
    pub namespace: Option<String>,
    /// The pane's front kubeconfig, removed when the session ends.
    pub file: PathBuf,
    /// What Seyal wrote there. Once the file differs (kubectl changed the pane's context or
    /// namespace in it), the record no longer says where the pane is.
    pub written: Vec<u8>,
}

impl PaneKube {
    /// Whether the pane's front file is still as written, so the record still holds.
    pub(crate) fn intact(&self) -> bool {
        front::intact(&self.file, &self.written)
    }
}

/// What `panel.state` says about Kubernetes for each pane row, read once per reply: the launch
/// records (each checked against its front file) and the `kube.tools` list. Nothing here runs
/// kubectl.
pub(crate) struct PanelView {
    /// `None`: the pane's front file was changed since, so its context is not known.
    launched: std::collections::HashMap<String, Option<(String, Option<String>)>>,
    /// Panes whose front file was rewritten by kubectl (or `kube.pane_set`) since they opened:
    /// the place the file selects now, read once per change.
    moved: std::collections::HashMap<String, (String, Option<String>)>,
    /// Panes of the pod actions: what each does, on which context and namespace.
    jobs: std::collections::HashMap<String, (JobKind, String, String)>,
    tools: Vec<String>,
}

impl PanelView {
    /// Whether the pane is known to have left the context it was opened on: its front file was
    /// changed, or its shell said KUBECONFIG no longer starts with it. A program in front of an
    /// unchanged shell is not that.
    pub(crate) fn left_context(&self, session: &str, running: Option<&Session>) -> bool {
        self.launched.get(session).is_some_and(|place| {
            (place.is_none() && !self.moved.contains_key(session))
                || running.is_some_and(|s| s.kube_front() == Some(false))
        })
    }

    /// Adds `kube` (the context and namespace `kube.open_pane` started the pane on) and
    /// `kube_tool` (a `kube.tools` program holds the pane's terminal: `front` is its process
    /// group when that is not the pane's own command) to a row. The program is found as
    /// `kube.pane_context` finds it, so a client that asks for a row with `kube_tool` is asking
    /// about the same program.
    ///
    /// The launch record is shown only while the pane's shell report holds for what is in
    /// front of it now (see `pane::report_holds`), and only with the shell itself in front: a
    /// tool may use another kubeconfig, and only `kube.pane_context` reads which.
    pub(crate) fn mark(
        &self,
        row: &mut Value,
        session: &str,
        front: Option<u32>,
        running: Option<&Session>,
    ) {
        if let Some((kind, context, namespace)) = self.jobs.get(session) {
            row["kube"] = json!({"context": context, "namespace": namespace});
            row["kube_job"] = json!(kind.word());
        }
        match self.launched.get(session) {
            Some(Some((context, namespace)))
                if running.is_some_and(|s| pane::report_holds(s, &[])) =>
            {
                row["kube"] = json!({"context": context, "namespace": namespace});
            }
            // The shell has not reported yet (just opened, or it has no integration): no badge
            // rather than one that says the context changed.
            Some(_) if running.is_some_and(|s| s.kube_front().is_none()) => {}
            Some(_) => {
                row["kube"] = json!({"changed": true});
                // The pane was switched in its shell: the file says where it is now.
                if let Some((context, namespace)) = self.moved.get(session)
                    && running.is_some_and(|s| pane::report_holds(s, &[]))
                {
                    row["place"] = json!({"context": context, "namespace": namespace});
                }
            }
            None => {}
        }
        if self.tools.is_empty() {
            return;
        }
        let program = front.and_then(|g| crate::platform::process::foreground_executable(g, g));
        if program.is_some_and(|name| {
            self.tools
                .iter()
                .any(|t| pane::base(t) == pane::base(&name))
        }) {
            row["kube_tool"] = json!(true);
        }
    }
}

/// Removes the front file of a session that ended (see `Runtime::end_session`).
pub(crate) fn session_ended(k: &PaneKube) {
    front::remove(&k.file);
}

/// How long one `kubectl config view` may take (it reads local files only).
const KUBECTL_TIMEOUT: Duration = Duration::from_secs(10);
/// The most output kept from it.
const KUBECTL_OUTPUT_CAP: usize = 8 << 20;
/// The most contexts returned: with names at the length cap, the reply stays inside a metadata
/// frame (512 KiB).
const MAX_CONTEXTS: usize = 300;
/// Longest context, cluster, user or namespace name kept (a Kubernetes object name's limit).
const MAX_NAME: usize = 253;
/// Most kubeconfig files read (a longer list is cut here, as is a path over the system limit).
const MAX_PATHS: usize = 64;
const MAX_PATH_BYTES: usize = 1024;
/// Longest error line passed on from kubectl.
const MAX_ERROR: usize = 300;

/// One context: names only.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Context {
    pub name: String,
    pub cluster: Option<String>,
    pub user: Option<String>,
    pub namespace: Option<String>,
    /// Why nothing may be opened or read on it: one of its names is over [`MAX_NAME`]. Using it
    /// without that name would silently take another cluster, user or namespace.
    pub unusable: Option<&'static str>,
}

impl Context {
    /// Refuses a context that cannot be used as written.
    fn usable(&self) -> Result<(), crate::proto::ErrorBody> {
        match self.unusable {
            None => Ok(()),
            Some(why) => Err(err(
                "invalid_params",
                format!("context {} cannot be used: {why}", self.name),
            )),
        }
    }
}

/// What Seyal keeps of `kubectl config view -o json`.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct View {
    pub current: Option<String>,
    pub contexts: Vec<Context>,
    /// Contexts left out: beyond the count cap.
    pub omitted: usize,
}

impl View {
    /// The context called `name`, a usable one first.
    fn context(&self, name: &str) -> Option<&Context> {
        let named = || self.contexts.iter().filter(|c| c.name == name);
        named()
            .find(|c| c.unusable.is_none())
            .or_else(|| named().next())
    }
}

/// Reads the names out of kubectl's JSON, at most `limit` contexts (the rest counted in
/// `omitted`). The `clusters` and `users` sections are not touched.
pub(crate) fn parse_view(bytes: &[u8], limit: usize) -> Option<View> {
    #[derive(Deserialize)]
    struct Raw {
        #[serde(default)]
        contexts: Option<Vec<RawNamed>>,
        #[serde(rename = "current-context", default)]
        current: Option<String>,
    }
    #[derive(Deserialize)]
    struct RawNamed {
        name: String,
        #[serde(default)]
        context: Option<RawContext>,
    }
    #[derive(Deserialize)]
    struct RawContext {
        cluster: Option<String>,
        user: Option<String>,
        namespace: Option<String>,
    }
    let name = |s: Option<String>| s.filter(|s| !s.is_empty() && s.len() <= MAX_NAME);
    // Only the keys above are deserialized: serde skips the rest without keeping it.
    let raw: Raw = serde_json::from_slice(bytes).ok()?;
    let all = raw.contexts.unwrap_or_default();
    let total = all.iter().filter(|c| !c.name.is_empty()).count();
    let contexts: Vec<Context> = all
        .into_iter()
        .filter(|c| !c.name.is_empty())
        .take(limit)
        .map(|c| {
            let ctx = c.context;
            let (cluster, user, namespace) = ctx
                .map(|x| (x.cluster, x.user, x.namespace))
                .unwrap_or_default();
            let over = |s: &Option<String>| s.as_ref().is_some_and(|s| s.len() > MAX_NAME);
            let unusable = if c.name.len() > MAX_NAME {
                Some("its name is over 253 bytes")
            } else if over(&cluster) {
                Some("its cluster name is over 253 bytes")
            } else if over(&user) {
                Some("its user name is over 253 bytes")
            } else if over(&namespace) {
                Some("its namespace is over 253 bytes")
            } else {
                None
            };
            Context {
                name: shown(c.name),
                cluster: name(cluster),
                user: name(user),
                namespace: name(namespace),
                unusable,
            }
        })
        .collect();
    Some(View {
        current: name(raw.current),
        omitted: total - contexts.len(),
        contexts,
    })
}

/// A context's name as listed. One over the limit is cut for display only: its context is
/// unusable, so the cut name never reaches kubectl.
fn shown(mut name: String) -> String {
    if name.len() > MAX_NAME {
        let mut end = MAX_NAME - '\u{2026}'.len_utf8();
        while !name.is_char_boundary(end) {
            end -= 1;
        }
        name.truncate(end);
        name.push('\u{2026}');
    }
    name
}

/// Where the kubeconfig list came from.
#[derive(Clone, Copy)]
enum Source {
    Setting,
    Environment,
    Default,
}

impl Source {
    fn name(self) -> &'static str {
        match self {
            Source::Setting => "setting",
            Source::Environment => "environment",
            Source::Default => "default",
        }
    }
}

/// A `:`-separated path list, `~/` expanded against `home`, empty entries dropped.
fn split_paths(list: &str, home: Option<&Path>) -> Vec<PathBuf> {
    list.split(':')
        .map(str::trim)
        .filter(|p| !p.is_empty() && p.len() <= MAX_PATH_BYTES)
        .take(MAX_PATHS)
        .filter_map(|p| match p.strip_prefix("~/") {
            Some(rest) => home.map(|h| h.join(rest)),
            None => Some(PathBuf::from(p)),
        })
        .collect()
}

/// The paths joined as a KUBECONFIG value.
fn join_paths(paths: &[PathBuf]) -> OsString {
    let mut out = OsString::new();
    for (i, p) in paths.iter().enumerate() {
        if i > 0 {
            out.push(":");
        }
        out.push(p);
    }
    out
}

/// Comma-separated or JSON array of names; whitespace trimmed, empties dropped.
fn list_setting(raw: &str) -> Vec<String> {
    let list: Vec<String> =
        serde_json::from_str(raw).unwrap_or_else(|_| raw.split(',').map(str::to_owned).collect());
    list.into_iter()
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
        .collect()
}

impl Runtime {
    pub(crate) fn is_kube_tool(&self, program: &str) -> bool {
        pane::is_tool(program, &list_setting(&self.setting_str("kube.tools")))
    }
}

fn home() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .filter(|h| !h.is_empty())
        .map(PathBuf::from)
}

/// A Kubernetes namespace: a DNS label (RFC 1123), at most 63 characters.
fn namespace_ok(ns: &str) -> bool {
    let b = ns.as_bytes();
    !b.is_empty()
        && b.len() <= 63
        && b.iter()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'-')
        && b[0] != b'-'
        && b[b.len() - 1] != b'-'
}

/// The `kube.contexts` reply.
fn contexts_reply(
    view: &View,
    paths: &[PathBuf],
    source: Source,
    recent: &[recent::Item],
) -> Value {
    let missing: Vec<&PathBuf> = paths.iter().filter(|p| !p.exists()).collect();
    json!({
        "current_context": view.current,
        "contexts": view.contexts.iter().map(|c| {
            let mut row = json!({
                "name": c.name, "cluster": c.cluster, "user": c.user,
                "namespace": c.namespace,
                "current": view.current.as_deref() == Some(c.name.as_str()),
            });
            if let Some(why) = c.unusable {
                row["unusable"] = json!(why);
            }
            row
        }).collect::<Vec<_>>(),
        "unusable": view.contexts.iter().filter(|c| c.unusable.is_some()).count(),
        "kubeconfig": paths,
        "kubeconfig_source": source.name(),
        "missing": missing,
        "omitted": view.omitted,
        "recent": recent,
    })
}

pub(crate) use crate::remote::grant_reach::{PANE_FOCUS, PANE_SPLIT, PANE_TAB};

impl Runtime {
    pub(crate) fn kube_call(self: &Arc<Self>, m: &str, p: Value) -> CallResult {
        match m {
            "kube.contexts" => {
                #[derive(Deserialize)]
                #[serde(deny_unknown_fields)]
                struct None_ {}
                let _: None_ = params(p)?;
                let (paths, source) = self.kube_paths();
                let view = self.kube_view(&join_paths(&paths), None, MAX_CONTEXTS)?;
                let recent = self.kube_recent(&view);
                Ok(contexts_reply(&view, &paths, source, &recent))
            }
            "kube.open_pane" => self.kube_open_pane(p),
            "kube.pane_set" => self.kube_pane_set(p),
            "kube.label_context" => self.kube_label_context(p),
            "kube.pane_context" => pane::pane_context(self, p),
            "kube.namespaces" | "kube.pods" | "kube.exec_pane" | "kube.logs_pane"
            | "kube.port_forward" => {
                // One record per call (#451), whether it ran or was refused.
                let r = match m {
                    "kube.namespaces" => self.kube_namespaces(p.clone()),
                    "kube.pods" => self.kube_pods(p.clone()),
                    "kube.exec_pane" => self.kube_job_pane(JobKind::Exec, p.clone()),
                    "kube.logs_pane" => self.kube_job_pane(JobKind::Logs, p.clone()),
                    _ => self.kube_job_pane(JobKind::Forward, p.clone()),
                };
                let command = audit_command(self, m, &p, &r);
                self.audit_remote_command(m, &p, None, &r, Some(command));
                r
            }
            other => Err(err("unknown_method", format!("no action {other}"))),
        }
    }

    /// The Kubernetes part of `panel.state` (see [`PanelView`]).
    pub(crate) fn kube_panel_view(&self) -> PanelView {
        let records: Vec<(String, PaneKube)> = self
            .st
            .meta
            .locked()
            .iter()
            .filter_map(|(session, m)| Some((session.clone(), m.kube.clone()?)))
            .collect();
        // Read outside the lock: one small private file per pane opened on a context.
        let mut moved = std::collections::HashMap::new();
        let launched = records
            .into_iter()
            .map(|(session, k)| {
                let place = if k.intact() {
                    Some((k.context, k.namespace))
                } else {
                    if let Some(now) = self.front_place(&k) {
                        moved.insert(session.clone(), now);
                    }
                    None
                };
                (session, place)
            })
            .collect();
        let jobs = self
            .st
            .meta
            .locked()
            .iter()
            .filter_map(|(s, m)| {
                let j = m.kube_job.as_ref()?;
                Some((s.clone(), (j.kind, j.context.clone(), j.namespace.clone())))
            })
            .collect();
        PanelView {
            jobs,
            launched,
            moved,
            tools: list_setting(&self.setting_str("kube.tools")),
        }
    }

    /// The user's kubeconfig files: the `kube.kubeconfig` setting, else Core's KUBECONFIG, else
    /// `~/.kube/config`.
    fn kube_paths(&self) -> (Vec<PathBuf>, Source) {
        let home = home();
        let set = split_paths(&self.setting_str("kube.kubeconfig"), home.as_deref());
        if !set.is_empty() {
            return (set, Source::Setting);
        }
        let env = std::env::var("KUBECONFIG").unwrap_or_default();
        let env = split_paths(&env, None);
        if !env.is_empty() {
            return (env, Source::Environment);
        }
        let default = home
            .map(|h| vec![h.join(".kube").join("config")])
            .unwrap_or_default();
        (default, Source::Default)
    }

    /// Runs `kubectl config view -o json` with `kubeconfig` as KUBECONFIG (and `home` as HOME
    /// when given) and keeps the names. Local files only: no cluster call, no auth plugin.
    fn kube_view(
        &self,
        kubeconfig: &OsString,
        home: Option<&str>,
        limit: usize,
    ) -> Result<View, ErrorBody> {
        let tool = self.kubectl_tool();
        let mut c = crate::childenv::command(&tool);
        c.args(["config", "view", "-o", "json"])
            .env("KUBECONFIG", kubeconfig)
            // No user preferences file: the same answer whatever the caller's kuberc says.
            .env("KUBERC", "off")
            .stdin(Stdio::null());
        if let Some(h) = home {
            c.env("HOME", h);
        }
        crate::childenv::clean(&mut c);
        let ran =
            crate::childenv::run_output(c, KUBECTL_TIMEOUT, KUBECTL_OUTPUT_CAP).map_err(|e| {
                err(
                    "unavailable",
                    format!("could not run {tool} (set kube.kubectl_path): {e}"),
                )
            })?;
        if ran.timed_out {
            return Err(err(
                "timeout",
                format!("{tool} config view did not finish in time"),
            ));
        }
        if !ran.complete {
            return Err(err(
                "too_large",
                format!("{tool} config view said too much"),
            ));
        }
        if ran.code != Some(0) {
            let text = String::from_utf8_lossy(&ran.stderr);
            let first = text.lines().find(|l| !l.trim().is_empty()).unwrap_or("");
            let first = crate::platform::clip(first.trim(), MAX_ERROR);
            return Err(err(
                "invalid_state",
                format!("{tool} could not read the kubeconfig: {first}"),
            ));
        }
        parse_view(&ran.stdout, limit).ok_or_else(|| {
            err(
                "invalid_state",
                format!("{tool} config view gave an answer Seyal does not understand"),
            )
        })
    }

    fn kube_open_pane(self: &Arc<Self>, p: Value) -> CallResult {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Open {
            context: String,
            namespace: Option<String>,
            dir: Option<String>,
            #[serde(default)]
            tab: bool,
        }
        let a: Open = params(p)?;
        if a.context.is_empty() || a.context.len() > MAX_NAME || a.context.contains('\0') {
            return Err(err(
                "invalid_params",
                "context must name a context, at most 253 bytes",
            ));
        }
        if let Some(ns) = &a.namespace
            && !namespace_ok(ns)
        {
            return Err(err(
                "invalid_params",
                "namespace must be a Kubernetes namespace name (lowercase letters, digits and -, at most 63)",
            ));
        }
        let dir = match a.dir.as_deref() {
            None | Some("right") => "right",
            Some("down") => "down",
            Some(_) => return Err(err("invalid_params", "dir must be right or down")),
        };
        let (paths, _) = self.kube_paths();
        let view = self.kube_view(&join_paths(&paths), None, usize::MAX)?;
        let ctx = view.context(&a.context).cloned().ok_or_else(|| {
            err(
                "not_found",
                format!("no context {} in your kubeconfig", a.context),
            )
        })?;
        ctx.usable()?;
        if a.namespace.is_some() && (ctx.cluster.is_none() || ctx.user.is_none()) {
            return Err(err(
                "invalid_params",
                "a namespace can be chosen only for a context that names its cluster and user",
            ));
        }
        let dir_path = self
            .st
            .dir
            .as_ref()
            .map(|d| d.join("kube"))
            .ok_or_else(|| err("unsupported", "kube.open_pane needs a state directory"))?;
        // Held until the pane's record is set, like a saved-host pane's start: a live handoff
        // checks for Kubernetes panes under the same guard, so it cannot pass between the spawn
        // and the record and leave a live shell whose front file the successor does not know.
        let _handoff = self.origin_handoff.try_lock().map_err(|_| {
            err(
                "busy",
                "a Kubernetes context pane cannot start during a live handoff; retry when it finishes",
            )
        })?;
        self.refuse_layout_if_handed_off()?;
        // One open at a time: the sweep must not take a file whose session is still starting.
        let _serial = front::serial();
        let live = self
            .st
            .meta
            .locked()
            .values()
            .filter_map(|m| m.kube.as_ref().map(|k| k.file.clone()))
            .collect();
        front::sweep(&dir_path, &live);
        let (file, written) = front::write(&dir_path, &ctx, a.namespace.as_deref())
            .map_err(|e| err("io", format!("could not write the pane's kubeconfig: {e}")))?;
        let kubeconfig = join_paths(
            &std::iter::once(file.clone())
                .chain(paths)
                .collect::<Vec<_>>(),
        );
        let Some(kubeconfig) = kubeconfig.to_str().map(str::to_owned) else {
            front::remove(&file);
            return Err(err("invalid_params", "kubeconfig paths must be UTF-8"));
        };
        let made = match self.kube_spawn(dir, a.tab, &kubeconfig, None) {
            Ok(made) => made,
            Err(e) => {
                front::remove(&file);
                return Err(e);
            }
        };
        if crate::agents::lifecycle::placement_refused(&made) {
            front::remove(&file);
            return Ok(made);
        }
        let pane = made["pane"].as_str().unwrap_or_default().to_owned();
        let session = made["session"].as_str().unwrap_or_default().to_owned();
        let record = PaneKube {
            context: ctx.name.clone(),
            // The namespace the pane uses: the chosen one, else the context's own default.
            namespace: a.namespace.clone().or_else(|| ctx.namespace.clone()),
            file: file.clone(),
            written,
        };
        // Record first, then check the session is still there, with no lock held across both
        // (`end_session` takes the sessions lock before this one). A session that ended
        // meanwhile either took the record and the file with it, or ended before the record was
        // made: then both are dropped here.
        let environment = self.kube_note_pane(&session, &pane, &ctx.name, |m| {
            m.kube = Some(record);
        });
        if self.session(&session).is_none() {
            if let Some(m) = self.st.meta.locked().get_mut(&session) {
                m.kube = None;
            }
            front::remove(&file);
            return Err(err("not_found", "the new pane ended before it started"));
        }
        crate::access::as_pane_opener(|| self.call(PANE_FOCUS, json!({"pane": pane})))?;
        // Recent is the person's own list, as for typed ssh: an agent's opens are not in it.
        if crate::remote::the_person_asks() {
            self.kube_remember(&ctx.name, a.namespace.as_deref());
        }
        let mut out = json!({"pane": pane, "session": session, "context": ctx.name,
            "namespace": a.namespace.or(ctx.namespace), "kubeconfig_front": file,
            "environment": environment});
        if let Some(placement) = made.get("placement") {
            out["placement"] = placement.clone();
        }
        Ok(out)
    }

    /// Sets a Kubernetes pane's launch record (`set`) on its session and, CONN-004, the label of
    /// its context on the session and the pane (kept for restore). Returns the label.
    fn kube_note_pane(
        &self,
        session: &str,
        pane: &str,
        context: &str,
        set: impl FnOnce(&mut crate::runtime::state::SessMeta),
    ) -> Option<String> {
        let environment = crate::remote::environments::for_context(&self.labels(), context);
        if let Some(m) = self.st.meta.locked().get_mut(session) {
            set(m);
            m.environment.clone_from(&environment);
        }
        if environment.is_some() {
            if let Some(r) = self.model.locked().panes.iter_mut().find(|r| r.id == pane) {
                r.environment.clone_from(&environment);
            }
            self.save_layout();
        }
        environment
    }

    /// Splits the focused pane of the active tab, or opens a tab (also when there is no pane),
    /// with the pane's KUBECONFIG. The caller then focuses the new pane ([`PANE_FOCUS`]); one
    /// that may not is refused here, before any pane is made.
    fn kube_spawn(
        self: &Arc<Self>,
        dir: &str,
        tab: bool,
        kubeconfig: &str,
        argv: Option<&[String]>,
    ) -> CallResult {
        crate::access::as_pane_opener(|| self.kube_spawn_steps(dir, tab, kubeconfig, argv))
    }

    fn kube_spawn_steps(
        self: &Arc<Self>,
        dir: &str,
        tab: bool,
        kubeconfig: &str,
        argv: Option<&[String]>,
    ) -> CallResult {
        self.gate(&crate::access::current(), PANE_FOCUS, &json!({"pane": ""}))?;
        let mut env = json!({"KUBECONFIG": kubeconfig});
        // A shell pane reports at each prompt whether this file is still the first one.
        if argv.is_none() {
            env["SEYAL_KUBE_FRONT"] = json!(kubeconfig.split(':').next().unwrap_or_default());
        }
        let (workspace, focus) = {
            let m = self.model.locked();
            let ws = m.workspaces.get(m.active_workspace);
            let focus = ws
                .and_then(|w| w.tabs.get(w.active_tab))
                .and_then(|t| t.focus.clone());
            (ws.map(|w| w.id.clone()), focus)
        };
        match (focus, tab) {
            (Some(pane), false) => {
                let mut a = json!({"pane": pane, "dir": dir, "env": env});
                if let Some(argv) = argv {
                    a["argv"] = json!(argv);
                }
                self.call(PANE_SPLIT, a)
            }
            _ => {
                let workspace = match workspace {
                    Some(w) => w,
                    None => self.call("workspace.create", json!({"name": "main"}))?["workspace"]
                        .as_str()
                        .unwrap_or_default()
                        .to_owned(),
                };
                let mut a = json!({"workspace": workspace, "env": env});
                if let Some(argv) = argv {
                    a["argv"] = json!(argv);
                }
                self.call(PANE_TAB, a)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_names_are_read_from_kubectl_output() {
        let out = br#"{"kind":"Config","clusters":[{"name":"c","cluster":{"server":"https://x","certificate-authority-data":"DATA+OMITTED"}}],
            "users":[{"name":"u","user":{"exec":{"command":"x","args":["CANARY"],"env":[{"name":"S","value":"CANARY"}]}}}],
            "contexts":[{"name":"dev","context":{"cluster":"c","user":"u","namespace":"a"}},{"name":"bare","context":{}},{"name":""}],
            "current-context":"dev"}"#;
        let v = parse_view(out, usize::MAX).unwrap();
        assert_eq!(v.current.as_deref(), Some("dev"));
        assert_eq!(
            v.contexts,
            [
                Context {
                    name: "dev".into(),
                    cluster: Some("c".into()),
                    user: Some("u".into()),
                    namespace: Some("a".into()),
                    unusable: None
                },
                Context {
                    name: "bare".into(),
                    cluster: None,
                    user: None,
                    namespace: None,
                    unusable: None
                },
            ]
        );
        assert!(!format!("{v:?}").contains("CANARY"));
        let empty = parse_view(br#"{"contexts":null,"current-context":""}"#, 10).unwrap();
        assert_eq!(empty, View::default());
        assert!(parse_view(b"not json", 10).is_none());
        let capped = parse_view(out, 1).unwrap();
        assert_eq!((capped.contexts.len(), capped.omitted), (1, 1));
    }

    /// The largest listing (every context and name at its cap) fits the metadata frame its reply
    /// class gives it.
    #[test]
    fn the_reply_still_fits_its_frame() {
        let long = "n".repeat(MAX_NAME);
        let view = View {
            current: Some(long.clone()),
            contexts: (0..MAX_CONTEXTS)
                .map(|_| Context {
                    name: long.clone(),
                    cluster: Some(long.clone()),
                    user: Some(long.clone()),
                    namespace: Some(long.clone()),
                    unusable: Some("its namespace is over 253 bytes"),
                })
                .collect(),
            omitted: usize::MAX,
        };
        let paths: Vec<PathBuf> = (0..MAX_PATHS)
            .map(|_| PathBuf::from("p".repeat(MAX_PATH_BYTES)))
            .collect();
        let recent = recent::largest(&long);
        let reply = contexts_reply(&view, &paths, Source::Setting, &recent).to_string();
        assert_eq!(
            seyal_protocol::limits::reply_class("kube.contexts"),
            seyal_protocol::limits::FrameClass::Metadata
        );
        // The frame also carries the response envelope: keep a margin.
        assert!(
            reply.len() + 4096 < seyal_protocol::limits::METADATA_FRAME_BYTES,
            "{} bytes",
            reply.len()
        );
    }

    #[test]
    fn paths_split_like_kubeconfig() {
        let home = Path::new("/h");
        assert_eq!(
            split_paths(" ~/a: /b ::", Some(home)),
            [PathBuf::from("/h/a"), PathBuf::from("/b")]
        );
        assert!(split_paths("~/a", None).is_empty());
        assert_eq!(
            join_paths(&[PathBuf::from("/a"), PathBuf::from("/b")]),
            "/a:/b"
        );
        assert_eq!(list_setting("kubectl, k9s,,"), ["kubectl", "k9s"]);
        assert_eq!(list_setting(r#"["oc"]"#), ["oc"]);
    }

    /// A live handoff holds the guard while it checks for Kubernetes panes: an open that would
    /// start a pane meanwhile is refused before anything is written or spawned.
    #[test]
    fn open_pane_waits_for_no_handoff() {
        use std::os::unix::fs::PermissionsExt;
        let d = crate::test_support::unique_dir("kube-handoff");
        std::fs::create_dir_all(d.join("state")).unwrap();
        let kubectl = d.join("kubectl");
        std::fs::write(
            &kubectl,
            "#!/bin/sh\necho '{\"contexts\":[{\"name\":\"dev\",\"context\":{}}],\"current-context\":\"dev\"}'\n",
        )
        .unwrap();
        std::fs::set_permissions(&kubectl, std::fs::Permissions::from_mode(0o755)).unwrap();
        let rt = Runtime::with_state(Some(d.join("state").join("layout.json")));
        rt.call(
            "settings.set",
            json!({"key": "kube.kubectl_path", "value": kubectl.to_str().unwrap()}),
        )
        .unwrap();
        let held = rt.origin_handoff.lock().unwrap();
        let e = rt
            .call("kube.open_pane", json!({"context": "dev"}))
            .unwrap_err();
        assert_eq!(e.code, "busy", "{}", e.message);
        assert!(!d.join("state").join("kube").exists(), "nothing written");
        drop(held);
        let _ = crate::test_support::remove_own(&d);
    }

    #[test]
    fn namespaces_are_dns_labels() {
        for ok in ["a", "team-a", "x1"] {
            assert!(namespace_ok(ok), "{ok}");
        }
        for bad in ["", "-a", "a-", "A", "a_b", "a/b", &"a".repeat(64)] {
            assert!(!namespace_ok(bad), "{bad}");
        }
    }
}
