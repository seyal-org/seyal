//! Pod actions (CONN-009, #454): list pods, and open a pane that runs the user's `kubectl` to
//! exec into a pod, follow its logs or forward a port.
//!
//! Nothing here calls a cluster unless a person or a granted agent asked for exactly that:
//! `kube.pods` runs one `kubectl get pods`, and the three pane actions start a pane whose only
//! process is the user's kubectl with an explicit `--context` and `--namespace` (no shell in
//! between, so nothing else runs). Seyal keeps no connection, process or timer of its own: a
//! port forward lives exactly as long as its pane, and a pane that ends (closed, the grant that
//! opened it revoked, kubectl exiting) ends it. `forward.list` lists it from the pane's launch
//! record, next to the ssh forwards.

use std::{path::PathBuf, process::Stdio, sync::Arc, time::Duration, time::Instant};

use serde::Deserialize;
use serde_json::{Value, json};

use super::{Context, MAX_NAME, View, join_paths, namespace_ok};
use crate::{
    proto::ErrorBody,
    runtime::{CallResult, Runtime, err, params},
    sync::LockExt,
};

/// How long a kubectl list may take, and the request timeout it is given.
const LIST_TIMEOUT: Duration = Duration::from_secs(20);
pub(super) const LIST_REQUEST_TIMEOUT: &str = "--request-timeout=15s";
/// The most kubectl output kept.
const LIST_OUTPUT_CAP: usize = 8 << 20;
/// The most pods returned: with names at their caps the reply stays inside a metadata frame.
pub(crate) const MAX_PODS: usize = 300;
/// The most container names kept for a pod.
pub(crate) const MAX_CONTAINERS: usize = 8;
/// Longest label selector, command argument and error line accepted.
const MAX_SELECTOR: usize = 512;
const MAX_ARG: usize = 1024;
const MAX_COMMAND_ARGS: usize = 16;
/// Most ports one forward pane carries.
const MAX_PORTS: usize = 8;
/// Lines of log shown first when the caller gives no `tail`, and the most it may ask for.
const DEFAULT_TAIL: u32 = 200;
const MAX_TAIL: u32 = 100_000;

/// What a pod pane does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JobKind {
    Exec,
    Logs,
    Forward,
}

impl JobKind {
    pub fn word(self) -> &'static str {
        match self {
            JobKind::Exec => "exec",
            JobKind::Logs => "logs",
            JobKind::Forward => "port_forward",
        }
    }
}

/// Launch record of a pane `kube.exec_pane`, `kube.logs_pane` or `kube.port_forward` started
/// (kept in the session's metadata, so it ends with the session).
#[derive(Clone, Debug)]
pub struct PaneJob {
    pub kind: JobKind,
    pub context: String,
    pub namespace: String,
    /// What it works on: `pod/<name>`, `service/<name>`, `deployment/<name>` or a selector.
    pub target: String,
    /// For a forward: the `local:remote` pairs.
    pub ports: Vec<(u16, u16)>,
    pub pane: String,
    /// The grant's token id, or `person`.
    pub opened_by: String,
    pub started: Instant,
}

impl PaneJob {
    /// The id `forward.list` shows and `forward.close` takes for a forward pane.
    pub fn forward_id(session: &str) -> String {
        format!("kube:{session}")
    }

    /// How a forward pane appears next to the ssh forwards in `forward.list`.
    pub fn forward_view(&self, session: &str) -> Value {
        let listen: Vec<String> = self
            .ports
            .iter()
            .map(|(l, _)| format!("127.0.0.1:{l}"))
            .collect();
        let remote: Vec<String> = self.ports.iter().map(|(_, r)| r.to_string()).collect();
        json!({
            "forward_id": Self::forward_id(session), "host_id": null, "kind": "kube",
            "listen": listen.join(", "), "target": format!("{}:{}", self.target, remote.join(",")),
            "exposed": false, "age_ms": self.started.elapsed().as_millis() as u64,
            "owner": "pane", "socket": null, "state": "open", "rule_id": null,
            "opened_by": self.opened_by, "context": self.context, "namespace": self.namespace,
            "pane": self.pane, "session": session,
        })
    }
}

/// A DNS label (RFC 1123): lowercase letters, digits and `-`, at most 63, not starting or ending
/// with `-`.
fn dns_label(s: &str) -> bool {
    namespace_ok(s)
}

/// A DNS subdomain (RFC 1123), the form of a pod, service or deployment name: labels joined by
/// `.`, at most 253 characters.
fn dns_subdomain(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= MAX_NAME
        && s.split('.').all(|l| {
            !l.is_empty() && l.len() <= 63 && {
                let b = l.as_bytes();
                b.iter()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'-')
                    && b[0] != b'-'
                    && b[b.len() - 1] != b'-'
            }
        })
}

/// A label selector: the characters kubectl's selector grammar uses, nothing that would make it
/// an option, bounded.
fn selector_ok(s: &str) -> bool {
    !s.trim().is_empty()
        && s.len() <= MAX_SELECTOR
        && !s.starts_with('-')
        && s.bytes().all(|c| {
            c.is_ascii_alphanumeric()
                || matches!(
                    c,
                    b'-' | b'_' | b'.' | b'/' | b'=' | b'!' | b',' | b'(' | b')' | b' '
                )
        })
}

/// `pod/<name>`, or a bare pod name, or one of the other workload kinds kubectl takes for
/// `exec`, `logs` and `port-forward`.
fn parse_target(s: &str) -> Result<String, ErrorBody> {
    let (kind, name) = match s.split_once('/') {
        Some((k, n)) => (k, n),
        None => ("pod", s),
    };
    let kind = match kind {
        "pod" => "pod",
        "svc" | "service" => "service",
        "deploy" | "deployment" => "deployment",
        _ => {
            return Err(err(
                "invalid_params",
                "target is a pod name, or pod/<name>, service/<name> or deployment/<name>",
            ));
        }
    };
    if !dns_subdomain(name) {
        return Err(err(
            "invalid_params",
            "a pod, service or deployment name is lowercase letters, digits, - and . (at most 253)",
        ));
    }
    Ok(format!("{kind}/{name}"))
}

/// `8080:80` (local:remote) or `80` (the same port on both sides). A random local port (`:80`)
/// is refused: Seyal could not say what to open.
fn parse_ports(p: &Value) -> Result<Vec<(u16, u16)>, ErrorBody> {
    let bad = || {
        err(
            "invalid_params",
            "ports are numbers 1-65535 as `80` or `8080:80` (local:remote), at most 8",
        )
    };
    let list = p.as_array().ok_or_else(bad)?;
    if list.is_empty() || list.len() > MAX_PORTS {
        return Err(bad());
    }
    let one = |n: &str| n.parse::<u16>().ok().filter(|n| *n != 0);
    let mut out: Vec<(u16, u16)> = Vec::new();
    for item in list {
        let text = match item {
            Value::String(s) => s.clone(),
            Value::Number(n) => n.to_string(),
            _ => return Err(bad()),
        };
        let pair = match text.split_once(':') {
            Some((l, r)) => one(l).zip(one(r)),
            None => one(&text).map(|n| (n, n)),
        };
        let pair = pair.ok_or_else(bad)?;
        if out.iter().any(|(l, _)| *l == pair.0) {
            return Err(err(
                "invalid_params",
                format!("local port {} is listed twice", pair.0),
            ));
        }
        out.push(pair);
    }
    Ok(out)
}

fn text_param(p: &Value, key: &str) -> Option<String> {
    p[key].as_str().map(str::to_owned).filter(|s| !s.is_empty())
}

/// The exact argument list a pod action runs, kubectl first, for the pane and for the record.
pub(crate) struct Plan {
    pub target: String,
    pub ports: Vec<(u16, u16)>,
    /// The program, then its arguments.
    pub argv: Vec<String>,
}

fn base_args(tool: &str, context: &str, namespace: &str) -> Vec<String> {
    vec![
        tool.to_owned(),
        "--context".into(),
        context.to_owned(),
        "--namespace".into(),
        namespace.to_owned(),
    ]
}

/// Checks a pod action's parameters (everything but the context's existence) and builds its
/// command. `namespace` is the one to use: the caller's, else the context's own.
pub(crate) fn plan(
    kind: JobKind,
    p: &Value,
    tool: &str,
    context: &str,
    namespace: &str,
    default_shell: &[String],
) -> Result<Plan, ErrorBody> {
    let mut argv = base_args(tool, context, namespace);
    let container = text_param(p, "container");
    if let Some(c) = &container
        && !dns_label(c)
    {
        return Err(err(
            "invalid_params",
            "container is a name of lowercase letters, digits and - (at most 63)",
        ));
    }
    let mut ports = Vec::new();
    let target;
    match kind {
        JobKind::Exec => {
            target = parse_target(
                &text_param(p, "pod")
                    .ok_or_else(|| err("invalid_params", "kube.exec_pane needs pod"))?,
            )?;
            argv.extend(["exec".into(), "-it".into(), target.clone()]);
            if let Some(c) = container {
                argv.extend(["-c".into(), c]);
            }
            argv.push("--".into());
            let command: Vec<String> = match p["command"].as_array() {
                Some(list) => {
                    let out: Option<Vec<String>> =
                        list.iter().map(|v| v.as_str().map(str::to_owned)).collect();
                    out.filter(|c| {
                        !c.is_empty()
                            && c.len() <= MAX_COMMAND_ARGS
                            && c.iter()
                                .all(|a| !a.is_empty() && a.len() <= MAX_ARG && !a.contains('\0'))
                    })
                    .ok_or_else(|| {
                        err(
                            "invalid_params",
                            "command is a list of 1-16 non-empty strings",
                        )
                    })?
                }
                None if p["command"].is_null() => default_shell.to_vec(),
                None => {
                    return Err(err("invalid_params", "command is a list of strings"));
                }
            };
            argv.extend(command);
        }
        JobKind::Logs => {
            let pod = text_param(p, "pod");
            let selector = text_param(p, "selector");
            let follow = p["follow"].as_bool().unwrap_or(false);
            let tail = match p["tail"].as_u64() {
                None if p["tail"].is_null() => DEFAULT_TAIL,
                Some(n) if n <= u64::from(MAX_TAIL) => n as u32,
                _ => {
                    return Err(err(
                        "invalid_params",
                        format!("tail is a number of lines, at most {MAX_TAIL}"),
                    ));
                }
            };
            argv.push("logs".into());
            if follow {
                argv.push("--follow".into());
            }
            argv.push(format!("--tail={tail}"));
            if let Some(c) = container {
                argv.extend(["-c".into(), c]);
            }
            match (pod, selector) {
                (Some(pod), None) => {
                    target = parse_target(&pod)?;
                    argv.push(target.clone());
                }
                (None, Some(sel)) => {
                    if !selector_ok(&sel) {
                        return Err(err(
                            "invalid_params",
                            "selector is a label selector such as app=web,tier=api (at most 512)",
                        ));
                    }
                    argv.push(format!("--selector={sel}"));
                    target = format!("selector {sel}");
                }
                _ => {
                    return Err(err(
                        "invalid_params",
                        "kube.logs_pane needs exactly one of pod or selector",
                    ));
                }
            }
        }
        JobKind::Forward => {
            if container.is_some() {
                return Err(err(
                    "invalid_params",
                    "kube.port_forward has no container: a forward goes to the pod",
                ));
            }
            target = parse_target(
                &text_param(p, "target")
                    .ok_or_else(|| err("invalid_params", "kube.port_forward needs target"))?,
            )?;
            ports = parse_ports(&p["ports"])?;
            // Only this machine: never a port other machines can reach.
            argv.extend(["port-forward".into(), "--address=127.0.0.1".into()]);
            argv.push(target.clone());
            argv.extend(ports.iter().map(|(l, r)| format!("{l}:{r}")));
        }
    }
    Ok(Plan {
        target,
        ports,
        argv,
    })
}

/// The exact `kubectl get pods` argument list (program first), for the run and the record.
fn pods_argv(tool: &str, context: &str, namespace: &str, selector: Option<&str>) -> Vec<String> {
    let mut a = base_args(tool, context, namespace);
    a.extend(["get", "pods", "-o", "json", LIST_REQUEST_TIMEOUT].map(String::from));
    if let Some(sel) = selector {
        a.push(format!("--selector={sel}"));
    }
    a
}

/// A command as the record and the reply show it: arguments joined, quoted where a space needs it.
pub(crate) fn display(argv: &[String]) -> String {
    argv.iter()
        .map(|a| {
            if a.is_empty()
                || a.bytes()
                    .any(|c| !(c.is_ascii_alphanumeric() || b"-_./=:@+,".contains(&c)))
            {
                format!("'{}'", a.replace('\'', "'\\''"))
            } else {
                a.clone()
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// Run a read-only kubectl list with the chosen kubeconfig and no stdin.
pub(super) fn list_output(
    tool: &str,
    args: &[String],
    paths: &[PathBuf],
) -> Result<crate::childenv::Finished, ErrorBody> {
    let mut command = crate::childenv::command(tool);
    command
        .args(args)
        .env("KUBECONFIG", join_paths(paths))
        .env("KUBERC", "off")
        .stdin(Stdio::null());
    crate::childenv::clean(&mut command);
    crate::childenv::run_output(command, LIST_TIMEOUT, LIST_OUTPUT_CAP).map_err(|e| {
        err(
            "unavailable",
            format!("could not run {tool} (set kube.kubectl_path): {e}"),
        )
    })
}

/// One pod, names and counts only.
#[derive(Debug, PartialEq)]
pub(crate) struct Pod {
    pub name: String,
    pub status: String,
    pub ready: String,
    pub restarts: u64,
    pub created: Option<String>,
    pub node: Option<String>,
    pub containers: Vec<String>,
}

/// What Seyal keeps of `kubectl get pods -o json`: at most `limit` pods, the rest counted. Only
/// the keys named below are deserialized, so environment values and the other contents of a
/// pod spec are skipped without being kept.
pub(crate) fn parse_pods(bytes: &[u8], limit: usize) -> Option<(Vec<Pod>, usize)> {
    #[derive(Deserialize)]
    struct List {
        #[serde(default)]
        items: Vec<Item>,
    }
    #[derive(Deserialize)]
    struct Item {
        #[serde(default)]
        metadata: Meta,
        #[serde(default)]
        spec: Spec,
        #[serde(default)]
        status: Status,
    }
    #[derive(Deserialize, Default)]
    struct Meta {
        #[serde(default)]
        name: String,
        #[serde(rename = "creationTimestamp", default)]
        created: Option<String>,
    }
    #[derive(Deserialize, Default)]
    struct Spec {
        #[serde(rename = "nodeName", default)]
        node: Option<String>,
        #[serde(default)]
        containers: Vec<Named>,
    }
    #[derive(Deserialize)]
    struct Named {
        #[serde(default)]
        name: String,
    }
    #[derive(Deserialize, Default)]
    struct Status {
        #[serde(default)]
        phase: Option<String>,
        #[serde(default)]
        reason: Option<String>,
        #[serde(rename = "containerStatuses", default)]
        containers: Vec<CStatus>,
    }
    #[derive(Deserialize)]
    struct CStatus {
        #[serde(default)]
        ready: bool,
        #[serde(rename = "restartCount", default)]
        restarts: u64,
        #[serde(default)]
        state: State,
    }
    #[derive(Deserialize, Default)]
    struct State {
        #[serde(default)]
        waiting: Option<Why>,
        #[serde(default)]
        terminated: Option<Why>,
    }
    #[derive(Deserialize)]
    struct Why {
        #[serde(default)]
        reason: Option<String>,
    }
    let list: List = serde_json::from_slice(bytes).ok()?;
    let total = list.items.len();
    let word = |s: Option<String>| {
        s.filter(|s| !s.is_empty() && s.len() <= 63 && !s.chars().any(char::is_control))
    };
    let pods: Vec<Pod> = list
        .items
        .into_iter()
        .filter(|i| dns_subdomain(&i.metadata.name))
        .take(limit)
        .map(|i| {
            let total = i.spec.containers.len();
            let ready = i.status.containers.iter().filter(|c| c.ready).count();
            // What kubectl's own listing says: a stuck container's reason over the phase.
            let stuck = i.status.containers.iter().find_map(|c| {
                word(c.state.waiting.as_ref().and_then(|w| w.reason.clone()))
                    .or_else(|| word(c.state.terminated.as_ref().and_then(|w| w.reason.clone())))
            });
            let status = word(i.status.reason)
                .or(stuck)
                .or_else(|| word(i.status.phase))
                .unwrap_or_else(|| "Unknown".into());
            Pod {
                name: i.metadata.name,
                status,
                ready: format!("{ready}/{total}"),
                restarts: i.status.containers.iter().map(|c| c.restarts).sum(),
                created: i.metadata.created.filter(|c| c.len() <= 40),
                node: i.spec.node.filter(|n| dns_subdomain(n)),
                containers: i
                    .spec
                    .containers
                    .into_iter()
                    .map(|c| c.name)
                    .filter(|n| dns_label(n))
                    .take(MAX_CONTAINERS)
                    .collect(),
            }
        })
        .collect();
    let omitted = total - pods.len().min(total);
    Some((pods, omitted))
}

/// The `kube.pods` reply.
pub(crate) fn pods_reply(
    context: &str,
    namespace: &str,
    selector: Option<&str>,
    pods: &[Pod],
    omitted: usize,
) -> Value {
    json!({
        "context": context, "namespace": namespace, "selector": selector,
        "pods": pods.iter().map(|p| json!({
            "name": p.name, "status": p.status, "ready": p.ready, "restarts": p.restarts,
            "created": p.created, "node": p.node, "containers": p.containers,
        })).collect::<Vec<_>>(),
        "omitted": omitted,
    })
}

/// What `activity.remote_list` shows as the command of a pod action: the exact kubectl run, or
/// what would have run when the call was refused before it started.
pub(crate) fn audit_command(rt: &Runtime, m: &str, p: &Value, r: &CallResult) -> String {
    if let Ok(v) = r
        && let Some(c) = v["command"].as_str()
    {
        return c.to_owned();
    }
    let kind = match m {
        "kube.exec_pane" => JobKind::Exec,
        "kube.logs_pane" => JobKind::Logs,
        "kube.port_forward" => JobKind::Forward,
        "kube.namespaces" => {
            let tool = rt.kubectl_tool();
            let argv = super::namespaces::argv(&tool, p["context"].as_str().unwrap_or(""));
            return display(&argv);
        }
        _ => {
            // kube.pods, refused before it ran: the namespace may be missing from the call.
            let tool = rt.kubectl_tool();
            let a = pods_argv(
                &tool,
                p["context"].as_str().unwrap_or(""),
                p["namespace"].as_str().unwrap_or("(default)"),
                p["selector"].as_str(),
            );
            return display(&a);
        }
    };
    let tool = rt.kubectl_tool();
    let shell = rt.exec_shell();
    let context = p["context"].as_str().unwrap_or("");
    let namespace = p["namespace"].as_str().unwrap_or("");
    match plan(kind, p, &tool, context, namespace, &shell) {
        Ok(plan) => display(&plan.argv),
        Err(_) => format!("{m} (refused before anything ran)"),
    }
}

impl Runtime {
    /// The `kube.kubectl_path` setting, `kubectl` when empty.
    pub(crate) fn kubectl_tool(&self) -> String {
        let tool = self.setting_str("kube.kubectl_path");
        if tool.trim().is_empty() {
            "kubectl".to_owned()
        } else {
            tool.trim().to_owned()
        }
    }

    /// The command `kube.exec_pane` runs when the caller names none: the `kube.exec_shell`
    /// setting, split on spaces (no shell expands it), `sh` when empty.
    pub(crate) fn exec_shell(&self) -> Vec<String> {
        let raw = self.setting_str("kube.exec_shell");
        let words: Vec<String> = raw.split_whitespace().map(str::to_owned).collect();
        if words.is_empty() {
            vec!["sh".to_owned()]
        } else {
            words
        }
    }

    /// The caller's context and namespace, checked against the kubeconfig (local files only).
    /// The namespace is the caller's, else the context's own, else `default`.
    pub(super) fn kube_scope(
        &self,
        p: &Value,
    ) -> Result<(Context, String, View, Vec<std::path::PathBuf>), ErrorBody> {
        let context = text_param(p, "context")
            .filter(|c| c.len() <= MAX_NAME && !c.contains('\0'))
            .ok_or_else(|| {
                err(
                    "invalid_params",
                    "context must name a context, at most 253 bytes",
                )
            })?;
        if let Some(ns) = text_param(p, "namespace")
            && !namespace_ok(&ns)
        {
            return Err(err(
                "invalid_params",
                "namespace must be a Kubernetes namespace name (lowercase letters, digits and -, at most 63)",
            ));
        }
        let (paths, _) = self.kube_paths();
        let view = self.kube_view(&join_paths(&paths), None, usize::MAX)?;
        let ctx = view.context(&context).cloned().ok_or_else(|| {
            err(
                "not_found",
                format!("no context {context} in your kubeconfig"),
            )
        })?;
        ctx.usable()?;
        let namespace = text_param(p, "namespace")
            .or_else(|| ctx.namespace.clone())
            .unwrap_or_else(|| "default".to_owned());
        Ok((ctx, namespace, view, paths))
    }

    pub(super) fn kube_pods(self: &Arc<Self>, p: Value) -> CallResult {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Args {
            // Read by `kube_scope` from the same value.
            #[serde(rename = "context")]
            _context: String,
            #[serde(rename = "namespace")]
            _namespace: Option<String>,
            selector: Option<String>,
        }
        let a: Args = params(p.clone())?;
        if let Some(sel) = &a.selector
            && !selector_ok(sel)
        {
            return Err(err(
                "invalid_params",
                "selector is a label selector such as app=web,tier=api (at most 512)",
            ));
        }
        let (ctx, namespace, _view, paths) = self.kube_scope(&p)?;
        let tool = self.kubectl_tool();
        let argv = pods_argv(&tool, &ctx.name, &namespace, a.selector.as_deref());
        // A person or a granted agent asked for exactly this list.
        let ran = list_output(&tool, &argv[1..], &paths)?;
        if ran.timed_out {
            return Err(err(
                "timeout",
                format!("{tool} get pods did not finish in time"),
            ));
        }
        if !ran.complete {
            return Err(err(
                "too_large",
                format!("{tool} get pods said too much: narrow it with a selector"),
            ));
        }
        if ran.code != Some(0) {
            let text = String::from_utf8_lossy(&ran.stderr);
            let first = text.lines().find(|l| !l.trim().is_empty()).unwrap_or("");
            let first = crate::platform::clip(first.trim(), 300);
            return Err(err(
                "remote_failed",
                format!("{tool} could not list pods: {first}"),
            ));
        }
        let (pods, omitted) = parse_pods(&ran.stdout, MAX_PODS).ok_or_else(|| {
            err(
                "invalid_state",
                format!("{tool} get pods gave an answer Seyal does not understand"),
            )
        })?;
        let mut out = pods_reply(&ctx.name, &namespace, a.selector.as_deref(), &pods, omitted);
        out["command"] = json!(display(&argv));
        // When the cluster answered, on this machine's clock: the list only ages from here.
        out["as_of"] = json!(crate::runtime::local_time());
        Ok(out)
    }

    /// `kube.exec_pane`, `kube.logs_pane` and `kube.port_forward`.
    pub(super) fn kube_job_pane(self: &Arc<Self>, kind: JobKind, p: Value) -> CallResult {
        let dir = match p["dir"].as_str() {
            None | Some("right") => "right",
            Some("down") => "down",
            Some(_) => return Err(err("invalid_params", "dir must be right or down")),
        };
        let tab = match &p["tab"] {
            Value::Null => false,
            Value::Bool(b) => *b,
            _ => return Err(err("invalid_params", "tab is true or false")),
        };
        let (ctx, namespace, _view, paths) = self.kube_scope(&p)?;
        let tool = self.kubectl_tool();
        let plan = plan(kind, &p, &tool, &ctx.name, &namespace, &self.exec_shell())?;
        let kubeconfig = join_paths(&paths)
            .to_str()
            .map(str::to_owned)
            .ok_or_else(|| err("invalid_params", "kubeconfig paths must be UTF-8"))?;
        // Held until the pane's record is set, like `kube.open_pane`: a live handoff checks for
        // these panes under the same guard.
        let _handoff = self.origin_handoff.try_lock().map_err(|_| {
            err(
                "busy",
                "a Kubernetes pane cannot start during a live handoff; retry when it finishes",
            )
        })?;
        self.refuse_layout_if_handed_off()?;
        let made = self.kube_spawn(dir, tab, &kubeconfig, Some(&plan.argv))?;
        if crate::agents::lifecycle::placement_refused(&made) {
            return Ok(made);
        }
        let pane = made["pane"].as_str().unwrap_or_default().to_owned();
        let session = made["session"].as_str().unwrap_or_default().to_owned();
        let opened_by = Self::grant_token().unwrap_or_else(|| "person".to_owned());
        let record = PaneJob {
            kind,
            context: ctx.name.clone(),
            namespace: namespace.clone(),
            target: plan.target.clone(),
            ports: plan.ports.clone(),
            pane: pane.clone(),
            opened_by,
            started: Instant::now(),
        };
        let environment = self.kube_note_pane(&session, &pane, &ctx.name, |m| {
            m.kube_job = Some(record);
        });
        if self.session(&session).is_none() {
            if let Some(m) = self.st.meta.locked().get_mut(&session) {
                m.kube_job = None;
            }
            return Err(err("not_found", "the new pane ended before it started"));
        }
        crate::access::as_pane_opener(|| self.call(super::PANE_FOCUS, json!({"pane": pane})))?;
        let mut out = json!({
            "pane": pane, "session": session, "kind": kind.word(), "context": ctx.name,
            "namespace": namespace, "target": plan.target, "command": display(&plan.argv),
            "environment": environment,
        });
        if let Some(placement) = made.get("placement") {
            out["placement"] = placement.clone();
        }
        if kind == JobKind::Forward {
            out["forward_id"] = json!(PaneJob::forward_id(&session));
            out["listen"] = json!(
                plan.ports
                    .iter()
                    .map(|(l, _)| format!("127.0.0.1:{l}"))
                    .collect::<Vec<_>>()
            );
        }
        Ok(out)
    }

    /// The Kubernetes forwards in `forward.list`: one per live forward pane.
    pub(crate) fn kube_forward_views(&self) -> Vec<Value> {
        let jobs: Vec<(String, PaneJob)> = self
            .st
            .meta
            .locked()
            .iter()
            .filter_map(|(s, m)| {
                let j = m.kube_job.clone()?;
                (j.kind == JobKind::Forward).then(|| (s.clone(), j))
            })
            .collect();
        let sessions = self.sessions.locked();
        let mut out: Vec<(Instant, Value)> = jobs
            .into_iter()
            .filter(|(s, _)| sessions.get(s).is_some_and(|x| !x.snapshot().exited))
            .map(|(s, j)| (j.started, j.forward_view(&s)))
            .collect();
        out.sort_by_key(|(t, _)| *t);
        out.into_iter().map(|(_, v)| v).collect()
    }

    /// `forward.close` of a `kube:<session>` id: closes the forward's pane, which ends kubectl.
    pub(crate) fn kube_forward_close(self: &Arc<Self>, id: &str) -> CallResult {
        let session = id
            .strip_prefix("kube:")
            .ok_or_else(|| err("not_found", format!("no forward {id}")))?;
        let job = self
            .st
            .meta
            .locked()
            .get(session)
            .and_then(|m| m.kube_job.clone())
            .filter(|j| j.kind == JobKind::Forward)
            .ok_or_else(|| err("not_found", format!("no forward {id}")))?;
        // The person or grant asked to close this forward: that is the confirmation.
        self.call("pane.close", json!({"pane": job.pane, "confirm": true}))?;
        Ok(Value::Null)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shell() -> Vec<String> {
        vec!["sh".into()]
    }

    #[test]
    fn exec_runs_kubectl_with_an_explicit_context_and_namespace() {
        let p = json!({"context": "dev", "pod": "web-0", "container": "app"});
        let plan = plan(JobKind::Exec, &p, "kubectl", "dev", "team-a", &shell()).unwrap();
        assert_eq!(
            display(&plan.argv),
            "kubectl --context dev --namespace team-a exec -it pod/web-0 -c app -- sh"
        );
        let p = json!({"pod": "web-0", "command": ["ls", "-la", "/a b"]});
        let plan = super::plan(JobKind::Exec, &p, "kubectl", "dev", "team-a", &shell()).unwrap();
        assert_eq!(plan.argv.last().map(String::as_str), Some("/a b"));
        assert!(display(&plan.argv).ends_with("-- ls -la '/a b'"));
    }

    #[test]
    fn logs_take_a_pod_or_a_selector_never_both() {
        let one = |p: Value| plan(JobKind::Logs, &p, "k", "c", "n", &shell());
        let a = one(json!({"pod": "web-0", "follow": true, "tail": 50})).unwrap();
        assert_eq!(
            display(&a.argv),
            "k --context c --namespace n logs --follow --tail=50 pod/web-0"
        );
        let b = one(json!({"selector": "app=web,tier in (a,b)"})).unwrap();
        assert!(display(&b.argv).contains("'--selector=app=web,tier in (a,b)'"));
        assert!(one(json!({"pod": "a", "selector": "x=y"})).is_err());
        assert!(one(json!({})).is_err());
        assert!(one(json!({"selector": "-n other"})).is_err());
        assert!(one(json!({"pod": "a", "tail": 1_000_000})).is_err());
    }

    #[test]
    fn a_forward_binds_this_machine_only_and_lists_its_ports() {
        let p = json!({"target": "svc/db", "ports": ["5433:5432", 8080]});
        let plan = plan(JobKind::Forward, &p, "k", "c", "n", &shell()).unwrap();
        assert_eq!(
            display(&plan.argv),
            "k --context c --namespace n port-forward --address=127.0.0.1 service/db 5433:5432 8080:8080"
        );
        assert_eq!(plan.ports, [(5433, 5432), (8080, 8080)]);
        for bad in [
            json!({"target": "db", "ports": []}),
            json!({"target": "db", "ports": [":80"]}),
            json!({"target": "db", "ports": ["0"]}),
            json!({"target": "db", "ports": ["70000"]}),
            json!({"target": "db", "ports": ["80", "80:81"]}),
            json!({"target": "Pod/x", "ports": ["80"]}),
            json!({"target": "node/x", "ports": ["80"]}),
            json!({"target": "-x", "ports": ["80"]}),
            json!({"target": "db", "ports": ["80"], "container": "c"}),
        ] {
            assert!(
                super::plan(JobKind::Forward, &bad, "k", "c", "n", &shell()).is_err(),
                "{bad}"
            );
        }
    }

    #[test]
    fn names_never_start_an_option() {
        for bad in ["-x", "--all", "a b", "A", "", "a/b/c", "a;b"] {
            assert!(
                plan(JobKind::Exec, &json!({"pod": bad}), "k", "c", "n", &shell()).is_err(),
                "{bad}"
            );
        }
        assert!(
            plan(
                JobKind::Exec,
                &json!({"pod": "a", "container": "-c"}),
                "k",
                "c",
                "n",
                &shell()
            )
            .is_err()
        );
    }

    #[test]
    fn only_names_and_counts_are_kept_of_a_pod_list() {
        let out = br#"{"items":[
          {"metadata":{"name":"web-0","creationTimestamp":"2026-12-01T10:00:00Z","annotations":{"a":"CANARY"}},
           "spec":{"nodeName":"n1","containers":[{"name":"app","env":[{"name":"S","value":"CANARY"}]},{"name":"side"}]},
           "status":{"phase":"Running","containerStatuses":[{"ready":true,"restartCount":2,"state":{"running":{}}},
             {"ready":false,"restartCount":1,"state":{"waiting":{"reason":"CrashLoopBackOff"}}}]}},
          {"metadata":{"name":"job-1"},"spec":{"containers":[{"name":"c"}]},"status":{"phase":"Succeeded"}},
          {"metadata":{"name":"BAD NAME"}}]}"#;
        let (pods, omitted) = parse_pods(out, 10).unwrap();
        assert_eq!(omitted, 1);
        assert_eq!(pods[0].name, "web-0");
        assert_eq!(pods[0].status, "CrashLoopBackOff");
        assert_eq!(pods[0].ready, "1/2");
        assert_eq!(pods[0].restarts, 3);
        assert_eq!(pods[0].containers, ["app", "side"]);
        assert_eq!(pods[1].status, "Succeeded");
        assert_eq!(pods[1].ready, "0/1");
        assert!(!format!("{pods:?}").contains("CANARY"));
        let (one, rest) = parse_pods(out, 1).unwrap();
        assert_eq!((one.len(), rest), (1, 2));
        assert!(parse_pods(b"nope", 10).is_none());
    }

    /// The largest listing fits the metadata frame its reply class gives it.
    #[test]
    fn the_largest_pod_list_fits_its_frame() {
        let long = "n".repeat(MAX_NAME);
        let pod = Pod {
            name: long.clone(),
            status: "s".repeat(63),
            ready: "99/99".into(),
            restarts: u64::MAX,
            created: Some("c".repeat(40)),
            node: Some(long.clone()),
            containers: vec!["c".repeat(63); MAX_CONTAINERS],
        };
        let pods: Vec<Pod> = (0..MAX_PODS)
            .map(|_| Pod {
                name: pod.name.clone(),
                status: pod.status.clone(),
                ready: pod.ready.clone(),
                restarts: pod.restarts,
                created: pod.created.clone(),
                node: pod.node.clone(),
                containers: pod.containers.clone(),
            })
            .collect();
        let reply = pods_reply(
            &long,
            &long,
            Some(&"s".repeat(MAX_SELECTOR)),
            &pods,
            usize::MAX,
        )
        .to_string();
        assert_eq!(
            seyal_protocol::limits::reply_class("kube.pods"),
            seyal_protocol::limits::FrameClass::Metadata
        );
        assert!(
            reply.len() + 4096 < seyal_protocol::limits::METADATA_FRAME_BYTES,
            "{} bytes",
            reply.len()
        );
    }
}
