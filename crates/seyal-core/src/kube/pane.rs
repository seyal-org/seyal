//! `kube.pane_context`: which context a pane is on, resolved only when asked.
//!
//! In order:
//! 1. A program from `kube.tools` holds the pane's terminal and its start environment can be read
//!    (same user; see `platform::process::environment`): the context is what that program uses,
//!    from its KUBECONFIG (or its HOME's `~/.kube/config`) and the `kube.context_env` variables,
//!    read through kubectl. This also covers a startup file that exported another KUBECONFIG.
//! 2. The pane was started by `kube.open_pane` and its front file is as Seyal wrote it: the
//!    context it was started on. (kubectl writes `config use-context` and `set-context
//!    --current` into that file; after that the record is not trusted.) It also needs the
//!    pane's shell to have reported its KUBECONFIG unchanged (see [`report_holds`]).
//! 3. Otherwise `unknown`.
//!
//! Per-command flags (such as `--context`) are not read: the answer is the pane's context, the one
//! a plain command there uses.

use std::{ffi::OsString, path::PathBuf, sync::Arc};

use serde::Deserialize;
use serde_json::{Value, json};

use crate::{
    engine::ShellPhase,
    runtime::{CallResult, Runtime, err, params},
    session::Session,
    sync::LockExt,
};

use super::{PaneKube, list_setting};

/// Most `kube.context_env` names honoured.
const MAX_CONTEXT_VARS: usize = 16;

pub(super) fn base(program: &str) -> &str {
    program.rsplit('/').next().unwrap_or(program)
}

pub(super) fn is_tool(program: &str, tools: &[String]) -> bool {
    tools.iter().any(|tool| base(tool) == base(program))
}

/// Whether what a pane's shell last reported about KUBECONFIG still says where a command typed
/// now would go. It does only if the shell said "unchanged", and either that shell holds the
/// terminal at its prompt or a `kube.tools` program does. Anything else in front (another shell,
/// a script, a remote or privilege-changing program, a program in the shell's place) is not
/// known to use the same KUBECONFIG, so it does not hold.
pub(super) fn report_holds(session: &Session, tools: &[String]) -> bool {
    if session.kube_front() != Some(true) {
        return false;
    }
    let (child, group) = session.pids();
    let (Some(child), Some(group)) = (child, group.and_then(|g| u32::try_from(g).ok())) else {
        return false;
    };
    let Some(program) = crate::platform::process::foreground_executable(group, group) else {
        return false;
    };
    if group != child {
        return is_tool(&program, tools);
    }
    // A command the shell is still running (also one that replaced it, or one that stopped its
    // prompt hooks) has not been followed by a new report. A shell that took this one's place
    // may print its own prompt marks, so the phase alone is not enough.
    session.kube_fresh()
        && matches!(
            session.process_evidence().0,
            ShellPhase::Prompt | ShellPhase::Completed(_)
        )
        && crate::activity::is_shell(base(&program))
}

pub(super) fn pane_context(rt: &Arc<Runtime>, p: Value) -> CallResult {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Ask {
        pane: String,
    }
    let a: Ask = params(p)?;
    let session = rt
        .model
        .locked()
        .panes
        .iter()
        .find(|x| x.id == a.pane)
        .map(|x| x.session.clone())
        .ok_or_else(|| err("not_found", format!("no pane {}", a.pane)))?;
    let launched: Option<PaneKube> = rt
        .st
        .meta
        .locked()
        .get(&session)
        .and_then(|m| m.kube.clone());
    // A front file kubectl has rewritten no longer says where the pane is. Read with no lock held.
    let launched = launched.filter(PaneKube::intact);
    let unknown = |reason: &str| {
        json!({"pane": a.pane, "context": null, "namespace": null, "source": "unknown",
            "reason": reason})
    };
    let from_launch = |k: &PaneKube, program: Option<&str>| {
        json!({"pane": a.pane, "context": k.context, "namespace": k.namespace,
            "source": "open_pane", "program": program})
    };
    let Some(s) = rt.session(&session) else {
        return Ok(unknown("the pane has no running session"));
    };
    let (child, group) = s.pids();
    let program = group
        .filter(|g| u32::try_from(*g).ok() != child)
        .and_then(|g| u32::try_from(g).ok())
        .and_then(|g| Some((g, crate::platform::process::foreground_executable(g, g)?)));
    let tools = list_setting(&rt.setting_str("kube.tools"));
    let launched = launched.filter(|_| report_holds(&s, &tools));
    let tool = program.filter(|(_, name)| is_tool(name, &tools));
    let Some((pid, name)) = tool else {
        return Ok(match &launched {
            Some(k) => from_launch(k, None),
            None => unknown("no Kubernetes tool is in front of the pane's shell"),
        });
    };
    let vars: Vec<String> = list_setting(&rt.setting_str("kube.context_env"))
        .into_iter()
        .filter(|v| crate::layout_api::env_name_ok(v))
        .take(MAX_CONTEXT_VARS)
        .collect();
    let mut names = vec!["KUBECONFIG", "HOME"];
    names.extend(vars.iter().map(String::as_str));
    let Some(env) = crate::platform::process::environment(pid, &names) else {
        return Ok(match &launched {
            Some(k) => from_launch(k, Some(&name)),
            None => unknown("the program's environment cannot be read"),
        });
    };
    // Still the same program (its pid was not reused while it was read).
    if crate::platform::process::foreground_executable(pid, pid).as_deref() != Some(name.as_str()) {
        return Ok(match &launched {
            Some(k) => from_launch(k, None),
            None => unknown("the program changed while it was read"),
        });
    }
    let get = |n: &str| {
        env.iter()
            .find(|(k, _)| k == n)
            .map(|(_, v)| v.as_str())
            .filter(|v| !v.is_empty())
    };
    let home = get("HOME");
    let kubeconfig: OsString = match get("KUBECONFIG") {
        Some(list) => list.into(),
        None => match home {
            Some(h) => PathBuf::from(h).join(".kube").join("config").into(),
            None => return Ok(unknown("the program has neither KUBECONFIG nor HOME")),
        },
    };
    let view = match rt.kube_view(&kubeconfig, home, usize::MAX) {
        Ok(v) => v,
        Err(e) => {
            return Ok(unknown(&format!(
                "its kubeconfig cannot be read: {}",
                e.message
            )));
        }
    };
    let named = vars.iter().find_map(|v| get(v).map(|c| (v.as_str(), c)));
    let (context, basis) = match named {
        Some((var, c)) => (c.to_owned(), var.to_owned()),
        None => match view.current.clone() {
            Some(c) => (c, "current-context".to_owned()),
            None => return Ok(unknown("its kubeconfig sets no current context")),
        },
    };
    let found = view.context(&context);
    if let Some(why) = found.and_then(|c| c.unusable) {
        return Ok(unknown(&format!("its context cannot be used: {why}")));
    }
    let namespace = found.and_then(|c| c.namespace.clone());
    Ok(
        json!({"pane": a.pane, "context": context, "namespace": namespace,
        "source": "process_environment", "program": name, "basis": basis}),
    )
}
