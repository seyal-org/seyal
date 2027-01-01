//! Where a pane opened on a context is now, and changing it for that pane alone.
//!
//! A `kube.open_pane` shell reads its own front kubeconfig first (`front.rs`). kubectl writes
//! `config use-context` and `set-context --current` into that file, so the file, not the launch
//! record, says where the pane is after a switch in the shell. It is read with the user's own
//! kubectl over exactly the list the pane's KUBECONFIG names (`kubectl config view`: local files,
//! no cluster call), names only, and kept until the file changes.
//!
//! `kube.pane_set` is the window's way to do the same switch: it rewrites that one file, never
//! the user's files and never another pane's, and never types into the pane. A pane with a
//! program in front of its shell keeps what that program started with, so it is refused there.

use std::sync::Arc;

use serde::Deserialize;
use serde_json::{Value, json};

use crate::{
    engine::ShellPhase,
    runtime::{CallResult, Runtime, err, params},
    session::Session,
    sync::LockExt,
};

use super::{MAX_NAME, PaneKube, front, join_paths, namespace_ok};

/// The context a front file selects and the namespace of its entry for it, if it holds one. The
/// file is JSON as Seyal writes it, or the YAML kubectl leaves after `use-context`
/// or `set-context --current`.
pub(super) fn selected(text: &str) -> Option<(String, Option<String>)> {
    if let Ok(v) = serde_json::from_str::<Value>(text) {
        let current = v["current-context"].as_str().filter(|c| !c.is_empty())?;
        let entry = v["contexts"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|c| c["name"] == current);
        let ns = entry.and_then(|c| c["context"]["namespace"].as_str());
        return Some((current.to_owned(), ns.map(str::to_owned)));
    }
    let value = |line: &str, key: &str| {
        let rest = line.trim().strip_prefix("- ").unwrap_or(line.trim());
        let rest = rest.strip_prefix(key)?.strip_prefix(':')?.trim();
        scalar(rest).filter(|v| !v.is_empty())
    };
    let mut current = None;
    let mut in_contexts = false;
    // (name, namespace) of each entry of `contexts:`.
    let mut entries: Vec<(Option<String>, Option<String>)> = Vec::new();
    let mut lines = text.lines().peekable();
    while let Some(line) = lines.next() {
        if !line.starts_with([' ', '-']) {
            // kubectl folds a long name onto indented lines: such a name is not known here, and
            // a pane whose place is not known counts as protected.
            if line.starts_with("current-context:")
                && lines
                    .peek()
                    .is_some_and(|next| next.starts_with([' ', '\t']))
            {
                return None;
            }
            in_contexts = line.trim_end() == "contexts:";
            if let Some(c) = value(line, "current-context") {
                current = Some(c);
            }
            continue;
        }
        if !in_contexts {
            continue;
        }
        if line.starts_with("- ") {
            entries.push((None, None));
        }
        let indent = line.len() - line.trim_start_matches([' ', '-']).len();
        if let Some(last) = entries.last_mut() {
            if indent <= 2
                && let Some(name) = value(line, "name")
            {
                last.0 = Some(name);
            } else if indent >= 4
                && let Some(ns) = value(line, "namespace")
            {
                last.1 = Some(ns);
            }
        }
    }
    let current = current?;
    let namespace = entries
        .into_iter()
        .find(|(name, _)| name.as_deref() == Some(current.as_str()))
        .and_then(|(_, ns)| ns);
    Some((current, namespace))
}

/// The text of one YAML scalar as kubectl writes it: plain, 'single quoted' (`''` is a quote) or
/// "double quoted" (with its backslash escapes). `None` when it cannot be decoded exactly, so a
/// name is never guessed: the place stays unknown and the pane counts as protected.
fn scalar(raw: &str) -> Option<String> {
    let mut chars = raw.chars();
    match chars.next()? {
        '\'' => {
            let mut out = String::new();
            loop {
                match chars.next()? {
                    '\'' if chars.as_str().starts_with('\'') => {
                        chars.next();
                        out.push('\'');
                    }
                    '\'' => break,
                    c => out.push(c),
                }
            }
            comment_only(chars.as_str()).then_some(out)
        }
        '"' => {
            let mut out = String::new();
            loop {
                match chars.next()? {
                    '"' => break,
                    '\\' => out.push(escape(&mut chars)?),
                    c => out.push(c),
                }
            }
            comment_only(chars.as_str()).then_some(out)
        }
        '|' | '>' | '&' | '*' | '!' | '[' | '{' | '%' | '@' | '`' => None,
        _ => {
            let plain = raw.split(" #").next().unwrap_or(raw).trim_end();
            Some(plain.to_owned())
        }
    }
}

/// Nothing but a comment follows a closed quote.
fn comment_only(rest: &str) -> bool {
    let rest = rest.trim();
    rest.is_empty() || rest.starts_with('#')
}

/// One backslash escape of a double-quoted YAML scalar (the backslash is read).
fn escape(chars: &mut std::str::Chars<'_>) -> Option<char> {
    let hex = |chars: &mut std::str::Chars<'_>, n: usize| {
        let digits: String = chars.take(n).collect();
        (digits.len() == n)
            .then(|| {
                u32::from_str_radix(&digits, 16)
                    .ok()
                    .and_then(char::from_u32)
            })
            .flatten()
    };
    Some(match chars.next()? {
        '0' => '\0',
        'a' => '\u{7}',
        'b' => '\u{8}',
        't' | '\t' => '\t',
        'n' => '\n',
        'v' => '\u{b}',
        'f' => '\u{c}',
        'r' => '\r',
        'e' => '\u{1b}',
        ' ' => ' ',
        '"' => '"',
        '/' => '/',
        '\\' => '\\',
        'N' => '\u{85}',
        '_' => '\u{a0}',
        'L' => '\u{2028}',
        'P' => '\u{2029}',
        'x' => hex(chars, 2)?,
        'u' => hex(chars, 4)?,
        'U' => hex(chars, 8)?,
        _ => return None,
    })
}

/// A context and its namespace.
type Place = (String, Option<String>);

/// The most bytes read of a front file (Seyal writes a few hundred).
const MAX_FRONT: u64 = 64 << 10;

/// Where a pane that `kube.open_pane` opened is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum PaneState {
    /// A context and namespace. `moved`: not the one the pane opened on.
    Known {
        context: String,
        namespace: Option<String>,
        moved: bool,
    },
    /// The pane's shell no longer uses its front file, or the file cannot be read: no place is
    /// claimed, and the pane counts as protected until one is known.
    Left,
}

/// Whether the shell in `session` holds the terminal at its prompt: no command is running.
pub(super) fn shell_idle(session: &Session) -> bool {
    let (child, group) = session.pids();
    let (Some(child), Some(group)) = (child, group.and_then(|g| u32::try_from(g).ok())) else {
        return false;
    };
    if group != child {
        return false;
    }
    let Some(program) = crate::platform::process::foreground_executable(group, group) else {
        return false;
    };
    matches!(
        session.process_evidence().0,
        ShellPhase::Prompt | ShellPhase::Completed(_)
    ) && crate::activity::is_shell(super::pane::base(&program))
}

impl Runtime {
    /// The context and namespace the pane's front file selects now. `None` when it cannot be
    /// read or selects nothing. Only that one small file is read: no kubectl is run.
    pub(super) fn front_place(&self, k: &PaneKube) -> Option<(String, Option<String>)> {
        Some(self.front_read(k)?.1)
    }

    /// The same with the bytes it was read from, so a later write can tell the file is unchanged.
    fn front_read(&self, k: &PaneKube) -> Option<(Vec<u8>, Place)> {
        if k.intact() {
            return Some((k.written.clone(), (k.context.clone(), k.namespace.clone())));
        }
        let bytes = crate::private::read_bounded(&k.file, MAX_FRONT).ok()?;
        let place = selected(std::str::from_utf8(&bytes).ok()?)?;
        Some((bytes, place))
    }

    /// Whether the shell of `session` still has a job behind its prompt, stopped or running in
    /// the background, that started with the place the pane has now and keeps it. `None` when the
    /// process table cannot be read: the shell is not asked anything more then. Programs the
    /// person listed in `activity.ignore` do not count.
    fn shell_jobs_left(&self, session: &Session) -> Option<bool> {
        let (Some(shell), front) = session.pids() else {
            return None;
        };
        let table = crate::activity::process_rows()?;
        let ignore = crate::activity::list_setting(self, "activity.ignore");
        let shell = i32::try_from(shell).ok()?;
        Some(
            !crate::activity::Tree::new(&table)
                .background(shell, front, &ignore, 1)
                .is_empty(),
        )
    }

    /// Where `session`'s pane is, when `kube.open_pane` opened it. Reads one small file.
    pub(crate) fn kube_pane_state(&self, session: &str) -> Option<PaneState> {
        let record = self.st.meta.locked().get(session)?.kube.clone()?;
        if self
            .session(session)
            .is_some_and(|s| s.kube_front() == Some(false))
        {
            return Some(PaneState::Left);
        }
        let moved = !record.intact();
        Some(match self.front_place(&record) {
            Some((context, namespace)) => PaneState::Known {
                context,
                namespace,
                moved,
            },
            None => PaneState::Left,
        })
    }

    /// For a pane `kube.open_pane` opened: `Some(context)` where it is now, `None` when that is
    /// not known (see [`PaneState::Left`]). A pane of a pod action (exec, logs, port-forward) is
    /// on the context it was opened for, whatever label that context has now. `None` outside the
    /// `Option` for any other pane.
    pub(crate) fn kube_live_context(&self, session: &str) -> Option<Option<String>> {
        if let Some(job) = self
            .st
            .meta
            .locked()
            .get(session)
            .and_then(|m| m.kube_job.as_ref().map(|j| j.context.clone()))
        {
            return Some(Some(job));
        }
        Some(match self.kube_pane_state(session)? {
            PaneState::Known { context, .. } => Some(context),
            PaneState::Left => None,
        })
    }

    /// `kube.pane_set`: the pane's context and/or namespace, for this pane only.
    pub(super) fn kube_pane_set(self: &Arc<Self>, p: Value) -> CallResult {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Set {
            pane: String,
            context: Option<String>,
            namespace: Option<String>,
        }
        let a: Set = params(p)?;
        if a.context.is_none() && a.namespace.is_none() {
            return Err(err("invalid_params", "name a context or a namespace"));
        }
        if let Some(c) = &a.context
            && (c.is_empty() || c.len() > MAX_NAME || c.contains('\0'))
        {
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
        let (session, pane_id) = {
            let m = self.model.locked();
            let pane = m
                .panes
                .iter()
                .find(|x| x.id == a.pane)
                .ok_or_else(|| err("not_found", format!("no pane {}", a.pane)))?;
            (pane.session.clone(), pane.id.clone())
        };
        // The pane itself first, before any work: a grant without protected targets neither
        // types into a protected pane nor moves it off its cluster, and an agent never moves
        // the pane it runs in away from a protected place (a person is asked nothing more).
        let caller = crate::access::current();
        self.refuse_protected_sessions(&caller, "kube.pane_set", std::slice::from_ref(&session))?;
        self.refuse_leaving_protected(&caller, "kube.pane_set", &session)?;
        let record = self
            .st
            .meta
            .locked()
            .get(&session)
            .and_then(|m| m.kube.clone())
            .ok_or_else(|| {
                err(
                    "invalid_state",
                    "this pane was not opened on a Kubernetes context, so its context cannot be changed; open a new pane on the one you want",
                )
            })?;
        let running = self
            .session(&session)
            .ok_or_else(|| err("invalid_state", "the pane has no running session"))?;
        if running.kube_front() == Some(false) {
            return Err(err(
                "invalid_state",
                "this pane's shell no longer uses the kubeconfig Seyal gave it; open a new pane on the context you want",
            ));
        }
        if !shell_idle(&running) {
            return Err(err(
                "invalid_state",
                "a program is running in this pane and keeps the cluster it started with; open a new pane on the context you want",
            ));
        }
        let (read, now) = self
            .front_read(&record)
            .ok_or_else(|| err("invalid_state", "this pane's current context is not known"))?;
        let context = a.context.clone().unwrap_or_else(|| now.0.clone());
        let (paths, _) = self.kube_paths();
        let view = self.kube_view(&join_paths(&paths), None, usize::MAX)?;
        let ctx = view.context(&context).cloned().ok_or_else(|| {
            err(
                "not_found",
                format!("no context {context} in your kubeconfig"),
            )
        })?;
        ctx.usable()?;
        if a.namespace.is_some() && (ctx.cluster.is_none() || ctx.user.is_none()) {
            return Err(err(
                "invalid_params",
                "a namespace can be chosen only for a context that names its cluster and user",
            ));
        }
        // Moving within the same context keeps its namespace unless one is named; a namespace
        // named for a pane's own context is the only thing that changes.
        let namespace = a.namespace.clone().or_else(|| {
            (a.context.is_none() || a.context.as_deref() == Some(now.0.as_str()))
                .then(|| now.1.clone())
                .flatten()
        });
        self.protected_gate(&caller, "kube.pane_set", &json!({"context": context}))?;
        let written = front::content(&ctx, namespace.as_deref());
        let written = serde_json::to_vec_pretty(&written).map_err(|e| err("io", e.to_string()))?;
        #[cfg(test)]
        between::run(self);
        // The view above ran the user's kubectl, for as long as it took: nothing said before it
        // holds now. Under the serial lock, right before the write, everything is asked again,
        // and any change is a refusal that leaves the file as it is.
        let _serial = front::serial();
        if running.kube_front() == Some(false) {
            return Err(err(
                "invalid_state",
                "this pane's shell no longer uses the kubeconfig Seyal gave it; nothing was changed",
            ));
        }
        if !shell_idle(&running) {
            return Err(err(
                "invalid_state",
                "a program started in this pane meanwhile and keeps the cluster it started with; nothing was changed",
            ));
        }
        let jobs = self.shell_jobs_left(&running);
        if jobs.is_none() && self.session_protection(&session).is_some() {
            return Err(err(
                "invalid_state",
                "Seyal cannot check this protected pane for running jobs; nothing was changed, try again",
            ));
        }
        if jobs == Some(true) {
            return Err(err(
                "invalid_state",
                "this pane's shell has a stopped or background job that keeps the cluster it started with; end it, or open a new pane on the context you want; nothing was changed",
            ));
        }
        if self
            .front_read(&record)
            .is_none_or(|(bytes, _)| bytes != read)
        {
            return Err(err(
                "invalid_state",
                "this pane's kubeconfig changed meanwhile (a switch in its shell); nothing was changed, look at where the pane is and try again",
            ));
        }
        crate::private::write(&record.file, &written)
            .map_err(|e| err("io", format!("could not write the pane's kubeconfig: {e}")))?;
        let shown = namespace.clone().or_else(|| ctx.namespace.clone());
        let environment = crate::remote::environments::for_context(&self.labels(), &ctx.name);
        if let Some(m) = self.st.meta.locked().get_mut(&session) {
            m.kube = Some(PaneKube {
                context: ctx.name.clone(),
                namespace: shown.clone(),
                file: record.file.clone(),
                written,
            });
            m.environment.clone_from(&environment);
        }
        if let Some(r) = self
            .model
            .locked()
            .panes
            .iter_mut()
            .find(|r| r.id == pane_id)
        {
            r.environment.clone_from(&environment);
        }
        self.save_layout();
        if crate::remote::the_person_asks() {
            self.kube_remember(&ctx.name, namespace.as_deref());
        }
        let environment = environment.map(|name| self.label_view(&name));
        Ok(
            json!({"pane": a.pane, "context": ctx.name, "namespace": shown,
            "environment": environment}),
        )
    }
}

/// Test hook: runs once in `kube_pane_set` after the contexts were listed and before the write,
/// where a program can start or the file change.
#[cfg(test)]
pub(super) mod between {
    use std::{cell::RefCell, sync::Arc};

    use crate::runtime::Runtime;

    type Hook = Box<dyn FnOnce(&Arc<Runtime>)>;

    thread_local! {
        static HOOK: RefCell<Option<Hook>> = const { RefCell::new(None) };
    }

    pub(in crate::kube) fn set(hook: impl FnOnce(&Arc<Runtime>) + 'static) {
        HOOK.with(|h| *h.borrow_mut() = Some(Box::new(hook)));
    }

    pub(super) fn run(rt: &Arc<Runtime>) {
        if let Some(hook) = HOOK.with(|h| h.borrow_mut().take()) {
            hook(rt);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::selected;

    #[test]
    fn the_file_seyal_wrote_and_the_one_kubectl_leaves_say_the_same() {
        let json = r#"{"apiVersion":"v1","kind":"Config","current-context":"dev",
            "contexts":[{"name":"dev","context":{"cluster":"c","user":"u","namespace":"team-a"}}]}"#;
        assert_eq!(selected(json), Some(("dev".into(), Some("team-a".into()))));
        let yaml = "apiVersion: v1\ncontexts:\n- context:\n    cluster: c\n    namespace: team-a\n    user: u\n  name: dev\ncurrent-context: dev\nkind: Config\n";
        assert_eq!(selected(yaml), Some(("dev".into(), Some("team-a".into()))));
        // use-context to a context the file does not define: the context, no namespace.
        let moved = yaml.replace("current-context: dev", "current-context: \"prod-eu\"");
        assert_eq!(selected(&moved), Some(("prod-eu".into(), None)));
        // Two entries: the namespace of the selected one, not of a neighbour.
        let two = "contexts:\n- context:\n    cluster: c\n    namespace: a\n    user: u\n  name: one\n- context:\n    cluster: c\n    user: u\n  name: two\ncurrent-context: two\n";
        assert_eq!(selected(two), Some(("two".into(), None)));
        assert_eq!(selected("kind: Config\n"), None);
        // kubectl folds a long name onto the next line: not known, never read as a shorter name.
        assert_eq!(
            selected("current-context: a very long name\n  that goes on\nkind: Config\n"),
            None
        );
        assert_eq!(selected(r#"{"current-context":""}"#), None);
    }
}
