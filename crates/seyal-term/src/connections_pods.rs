//! The words and calls of a Kubernetes context's pods (CONN-009), for the Kubernetes page: how a
//! pod reads in a line, and the Shell, Logs and Forward actions of one pod. The page asks for the
//! pods (`cx/kube_page.rs`); only names and counts are ever read.

use serde_json::{Map, Value, json};

use super::App;
use super::appearance::Status;
use super::form::{Control, Field, Form, Kind as FormKind};
use super::panels::plain;

/// The most pods shown (Core keeps at most 300).
const MAX_ROWS: usize = 300;
/// The form actions this view owns: never sent to Core, handled by [`App::pods_form_run`].
const FORWARD_FORM: &str = "kube.port_forward";

/// What a pod row offers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Act {
    Shell,
    Logs,
    Forward,
}

/// The actions every pod row offers, the first being what Enter runs.
pub(super) const ACTS: [Act; 3] = [Act::Shell, Act::Logs, Act::Forward];

impl Act {
    pub(super) fn label(self) -> &'static str {
        match self {
            Act::Shell => "Shell",
            Act::Logs => "Logs",
            Act::Forward => "Forward\u{2026}",
        }
    }

    /// The key that runs it on the pod with the keyboard.
    pub(super) fn key(self) -> char {
        match self {
            Act::Shell => 'S',
            Act::Logs => 'L',
            Act::Forward => 'F',
        }
    }

    /// The button's words: its name and its key.
    pub(super) fn shown(self) -> String {
        format!("{} {}", self.label(), self.key())
    }
}

/// One pod an action is for.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct Row {
    pub name: String,
}

/// The context and namespace whose pods are shown.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct View {
    pub context: String,
    pub namespace: String,
}

// ---------------------------------------------------------------- reading the answer

/// A Kubernetes namespace: a DNS label (RFC 1123), as Core checks it. Lowercase letters, digits
/// and `-`, at most 63, not starting or ending with `-`.
pub(super) fn namespace_ok(ns: &str) -> bool {
    let b = ns.as_bytes();
    !b.is_empty()
        && b.len() <= 63
        && b.iter()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'-')
        && b[0] != b'-'
        && b[b.len() - 1] != b'-'
}

/// Days since 1970-01-01 of a civil date (proleptic Gregorian).
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// Seconds since the epoch of an RFC 3339 UTC timestamp (`2026-12-20T10:30:00Z`, as kubectl
/// prints `creationTimestamp`). `None` for anything else.
pub(super) fn unix_of(stamp: &str) -> Option<i64> {
    let b = stamp.as_bytes();
    if b.len() < 20 || !stamp.ends_with('Z') || !stamp.is_ascii() {
        return None;
    }
    let num = |from: usize, to: usize| stamp.get(from..to)?.parse::<i64>().ok();
    if b[4] != b'-' || b[7] != b'-' || b[10] != b'T' || b[13] != b':' || b[16] != b':' {
        return None;
    }
    let (m, d, h, min, s) = (
        num(5, 7)?,
        num(8, 10)?,
        num(11, 13)?,
        num(14, 16)?,
        num(17, 19)?,
    );
    if !(1..=12).contains(&m) || !(1..=31).contains(&d) || h > 23 || min > 59 || s > 60 {
        return None;
    }
    Some(days_from_civil(num(0, 4)?, m, d) * 86_400 + h * 3600 + min * 60 + s)
}

/// How old a pod created at `created` is at `now` (Unix seconds), in kubectl's short form: the
/// largest whole unit of `s`, `m`, `h` and `d`. A time in the future is `0s`.
pub(super) fn age(created: &str, now: i64) -> Option<String> {
    let secs = (now - unix_of(created)?).max(0);
    Some(match secs {
        0..=59 => format!("{secs}s"),
        60..=3599 => format!("{}m", secs / 60),
        3600..=86_399 => format!("{}h", secs / 3600),
        _ => format!("{}d", secs / 86_400),
    })
}

/// How a pod's status is told in the status colours: Running, Succeeded and Completed are calm,
/// a pod still on its way (Pending, ContainerCreating, PodInitializing, `Init:` steps,
/// Terminating) needs a look, everything else is an error. The word is always shown too.
pub(super) fn status_of(word: &str) -> Status {
    match word {
        "Running" | "Succeeded" | "Completed" => Status::Succeeded,
        "Pending" | "ContainerCreating" | "PodInitializing" | "Terminating" => {
            Status::AwaitingInput
        }
        w if w.starts_with("Init:") && !w.contains("Error") && !w.contains("BackOff") => {
            Status::AwaitingInput
        }
        _ => Status::Failed,
    }
}

// ---------------------------------------------------------------- the page's words

/// One pod as the Kubernetes page shows it: the status, and the rest of its line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct PageRow {
    pub name: String,
    /// The name shown is the pod's own; a cleaned one is never put in a command.
    pub usable: bool,
    pub status: String,
    pub rest: String,
    /// The state in plain words (`Keeps crashing`); [`Self::status`] stays Kubernetes' own.
    pub word: String,
    /// What goes with the plain word (`14 restarts in 3 hours`).
    pub detail: String,
    /// The pod is in trouble: its state is one of the failing ones.
    pub problem: bool,
}

/// A pod's state in plain words, and what goes with it, for a reader who does not know the
/// names Kubernetes gives them. A state this does not know is told as it is.
fn plain_state(
    status: &str,
    ready: Option<&str>,
    restarts: u64,
    age: Option<&str>,
) -> (String, String) {
    let restarts_words = match restarts {
        0 => None,
        1 => Some("1 restart".to_owned()),
        n => Some(format!("{n} restarts")),
    };
    let join =
        |parts: Vec<Option<String>>| parts.into_iter().flatten().collect::<Vec<_>>().join(", ");
    let since = |prefix: &str| age.map(|a| format!("{prefix}{a}"));
    let (word, detail) = match status {
        "Running" => (
            "Running",
            join(vec![
                ready.map(|r| format!("{} ready", r.replace('/', " of "))),
                restarts_words,
                age.map(str::to_owned),
            ]),
        ),
        "Completed" | "Succeeded" => ("Finished", join(vec![age.map(|a| format!("{a} ago"))])),
        "CrashLoopBackOff" => (
            "Keeps crashing",
            match (restarts_words, age) {
                (Some(r), Some(a)) => format!("{r} in {a}"),
                (Some(r), None) => r,
                (None, Some(a)) => format!("for {a}"),
                (None, None) => String::new(),
            },
        ),
        "Pending" | "ContainerCreating" | "PodInitializing" => {
            ("Starting", join(vec![since("for ")]))
        }
        w if w.starts_with("Init:") && !w.contains("Error") && !w.contains("BackOff") => {
            ("Starting", join(vec![since("for ")]))
        }
        "Terminating" => ("Stopping", join(vec![since("for ")])),
        "ImagePullBackOff" | "ErrImagePull" => (
            "Cannot get its image",
            join(vec![restarts_words, age.map(str::to_owned)]),
        ),
        "OOMKilled" => (
            "Ran out of memory",
            join(vec![restarts_words, age.map(str::to_owned)]),
        ),
        "Error" | "Failed" => (
            "Stopped with an error",
            join(vec![restarts_words, age.map(|a| format!("{a} ago"))]),
        ),
        other => (other, join(vec![restarts_words, age.map(str::to_owned)])),
    };
    (word.to_owned(), detail)
}

/// The plain line of a pod: its state word, then what goes with it.
pub(super) fn state_line(row: &PageRow) -> String {
    if row.detail.is_empty() {
        row.word.clone()
    } else {
        format!("{} {}", row.word, row.detail)
    }
}

/// An age in the page's words: `5 days`, `3 hours`, `12 min`.
fn age_words(short: &str) -> String {
    let (n, unit) = short.split_at(short.len().saturating_sub(1));
    let one = n == "1";
    match unit {
        "d" => format!("{n} day{}", if one { "" } else { "s" }),
        "h" => format!("{n} hour{}", if one { "" } else { "s" }),
        "m" => format!("{n} min"),
        _ => format!("{n} sec"),
    }
}

/// The rows of a `kube.pods` answer for the page, and how many Core left out.
pub(super) fn page_rows(value: &Value, now: i64) -> (Vec<PageRow>, u64) {
    let rows = value["pods"]
        .as_array()
        .into_iter()
        .flatten()
        .take(MAX_ROWS)
        .filter_map(|pod| {
            let name = plain(pod["name"].as_str()?, 255);
            if name.is_empty() || name.chars().count() > 253 {
                return None;
            }
            let status = plain(pod["status"].as_str().unwrap_or("Unknown"), 48);
            let restarts = pod["restarts"].as_u64().unwrap_or(0);
            let failed = status_of(&status) == Status::Failed;
            let done = matches!(status.as_str(), "Completed" | "Succeeded");
            let mut parts = Vec::new();
            // A pod that keeps failing says how often; a finished one is not "ready".
            if !done
                && !(failed && restarts > 0)
                && let Some(ready) = pod["ready"].as_str()
            {
                parts.push(format!("{} ready", plain(ready, 16).replace('/', " of ")));
            }
            match restarts {
                0 => {}
                1 => parts.push("1 restart".to_owned()),
                n => parts.push(format!("{n} restarts")),
            }
            if let Some(age) = pod["created"].as_str().and_then(|c| age(c, now)) {
                parts.push(age_words(&age));
            }
            let created = pod["created"].as_str().and_then(|c| age(c, now));
            let (word, detail) = plain_state(
                &status,
                pod["ready"].as_str().map(|r| plain(r, 16)).as_deref(),
                restarts,
                created.as_deref().map(age_words).as_deref(),
            );
            Some(PageRow {
                usable: crate::app::panels::intact(pod, &["name"]),
                name,
                problem: failed,
                word,
                detail,
                status,
                rest: parts.join(" \u{b7} "),
            })
        })
        .collect();
    (rows, value["omitted"].as_u64().unwrap_or(0))
}

// ---------------------------------------------------------------- forms

fn ports_ok(ports: &[&str]) -> bool {
    let port = |p: &str| {
        p.bytes().all(|c| c.is_ascii_digit())
            && p.parse::<u32>().is_ok_and(|n| (1..=65_535).contains(&n))
    };
    !ports.is_empty()
        && ports.len() <= 8
        && ports.iter().all(|p| match p.split_once(':') {
            Some((local, remote)) => port(local) && port(remote),
            None => port(p),
        })
}

/// The Forward form of one pod: `kube.port_forward` with the view's context and namespace.
pub(super) fn forward_form(view: &View, pod: &str) -> Form {
    let mut ports = Field::new("ports", "Ports", Control::Text);
    ports.placeholder = Some("8080:80".into());
    ports.help = Some(
        "local:remote, or one port for both. Separate several with spaces. Listens on this machine only."
            .into(),
    );
    let mut form = Form::new(
        FORWARD_FORM,
        &format!("Forward {pod}"),
        "Forward",
        vec![ports],
    );
    form.description = Some(
        "Opens a pane running kubectl port-forward. The forward ends when the pane closes.".into(),
    );
    form.kind = FormKind::Pods;
    form.preset = Map::from_iter([
        ("context".to_owned(), json!(view.context)),
        ("namespace".to_owned(), json!(view.namespace)),
        ("target".to_owned(), json!(format!("pod/{pod}"))),
    ]);
    form
}

/// What `kube.exec_pane`, `kube.logs_pane` and `kube.port_forward`'s Shell and Logs are asked
/// for a pod: the view's context and namespace, in a new tab or beside the focused pane.
pub(super) fn pane_call(
    view: &View,
    row: &Row,
    act: Act,
    tab: bool,
) -> Option<(&'static str, Value)> {
    let mut params = json!({
        "context": view.context, "namespace": view.namespace, "pod": row.name,
    });
    let name = match act {
        Act::Shell => "kube.exec_pane",
        Act::Logs => {
            params["follow"] = json!(true);
            "kube.logs_pane"
        }
        Act::Forward => return None,
    };
    if tab {
        params["tab"] = json!(true);
    }
    Some((name, params))
}

// ---------------------------------------------------------------- the app side

impl App {
    /// Runs the submitted Forward form of a pod. A bad value stays on its field; nothing is
    /// asked.
    pub(super) fn pods_form_run(&mut self, form: Form) {
        let text = form
            .fields
            .iter()
            .find(|f| f.key == "ports")
            .map_or("", |f| f.text.trim());
        let ports: Vec<&str> = text.split_whitespace().collect();
        if !ports_ok(&ports) {
            if let Some(open) = self.form.as_mut() {
                if let Some(field) = open.fields.first_mut() {
                    field.error = Some("Use local:remote or one port, 1 to 65535.".to_owned());
                }
                open.focus = 0;
            }
            self.force_dirty = true;
            return;
        }
        // The context, namespace and pod are the form's preset.
        let mut params = Value::Object(form.preset.clone());
        params["ports"] = json!(ports);
        self.form = None;
        self.set_overlay(super::Overlay::None);
        if self.proxy.is_some() {
            self.launch_action(FORWARD_FORM.to_owned(), params);
        } else {
            self.action(FORWARD_FORM, params);
        }
        self.force_dirty = true;
    }

    /// Cancelling or going back from the Forward form returns to what was under it. True when
    /// it was that form.
    pub(super) fn leave_pods_form(&mut self) -> bool {
        if self.form.as_ref().is_none_or(|f| f.kind != FormKind::Pods) {
            return false;
        }
        self.form = None;
        self.set_overlay(super::Overlay::None);
        true
    }
}

#[cfg(test)]
#[path = "connections_pods_tests.rs"]
mod tests;
