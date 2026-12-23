//! Kubernetes in Connections (CONN-008): the popover's Kubernetes section and the context badge
//! in a pane header.
//!
//! Everything shown is what Core says. The contexts come from `kube.contexts`, asked when the
//! popover opens (Core reads the kubeconfig locally through the person's kubectl; no cluster is
//! called). A pane's context is the one `kube.open_pane` started it on (`kube` in its
//! `panel.state` row), or, while a Kubernetes tool is in front of its shell (`kube_tool` in the
//! row), what `kube.pane_context` answers for that pane, asked once per program. Anything else is
//! no badge, and a tool whose context Core cannot tell is "unknown", never a guess. Nothing here
//! polls, watches or keeps a timer.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::App;
use super::connections::Chip;
use super::connections_list::{Item, Kind, claim};
use super::panels::{PaneRow, plain};

/// The section's caption.
pub(super) const SECTION: &str = "Kubernetes";
/// What the badge says when a Kubernetes tool is in front and its context cannot be told.
pub(super) const UNKNOWN: &str = "unknown";
/// The longest context, cluster or namespace name shown (a Kubernetes name is at most 253).
const NAME: usize = 253;
/// The most reads still unanswered that are remembered as this window's own.
const MAX_QUIET: usize = 64;
/// How long a read may stay unanswered before it is taken as lost (Core gives kubectl 10 s).
const QUIET_WAIT: Duration = Duration::from_secs(15);

/// One context as `kube.contexts` reports it: names only.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Context {
    pub name: String,
    pub cluster: Option<String>,
    pub namespace: Option<String>,
    pub current: bool,
}

/// The context and namespace a pane is on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Place {
    pub context: String,
    pub namespace: Option<String>,
}

/// A `panel.state` row's `kube`: the context the pane was opened on, or `Some(None)` when Core
/// says the pane's kubeconfig was changed since (`{changed: true}`), so the context is not known.
pub(super) fn row_place(value: &Value) -> Option<Option<Place>> {
    if value["changed"] == true {
        return Some(None);
    }
    place_of(value).map(Some)
}

/// Reads a `{context, namespace}` object (a `panel.state` row's `kube`, a `kube.pane_context`
/// answer).
pub(super) fn place_of(value: &Value) -> Option<Place> {
    let name = |value: &Value| {
        value
            .as_str()
            .map(|s| plain(s, NAME))
            .filter(|s| !s.is_empty())
    };
    Some(Place {
        context: name(&value["context"])?,
        namespace: name(&value["namespace"]),
    })
}

/// A pane with a Kubernetes tool in front: the program Core was asked about, and its answer
/// (`None` until it arrives, `Some(None)` when Core says unknown).
struct Seen {
    process: String,
    answer: Option<Option<Place>>,
}

/// What the window keeps about Kubernetes.
#[derive(Default)]
pub(super) struct State {
    pub contexts: Vec<Context>,
    /// Contexts Core left out of its bounded listing.
    pub omitted: u64,
    /// Why the contexts cannot be listed, in Core's words.
    pub problem: Option<String>,
    seen: HashMap<String, Seen>,
}

impl State {
    /// Takes a `kube.contexts` answer. A kubectl that cannot be run is not a problem to show: the
    /// person may not use Kubernetes at all.
    pub(super) fn listed(&mut self, value: &Value) {
        self.contexts.clear();
        self.omitted = 0;
        self.problem = None;
        if let Some(error) = value.get("error") {
            if matches!(
                error["code"].as_str(),
                Some("invalid_state" | "timeout" | "too_large")
            ) {
                let said = plain(error["message"].as_str().unwrap_or(""), 200);
                self.problem = Some(if said.is_empty() {
                    "The kubeconfig could not be read".to_owned()
                } else {
                    said
                });
            }
            return;
        }
        let text = |value: &Value| {
            value
                .as_str()
                .map(|s| plain(s, NAME))
                .filter(|s| !s.is_empty())
        };
        self.contexts = value["contexts"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|c| {
                Some(Context {
                    name: text(&c["name"])?,
                    cluster: text(&c["cluster"]),
                    namespace: text(&c["namespace"]),
                    current: c["current"] == true,
                })
            })
            .collect();
        self.omitted = value["omitted"].as_u64().unwrap_or(0);
    }

    /// Takes a `kube.pane_context` answer for a pane that still has the tool in front.
    fn resolved(&mut self, value: &Value) {
        let Some(seen) = value["pane"]
            .as_str()
            .and_then(|pane| self.seen.get_mut(pane))
        else {
            return;
        };
        seen.answer = Some(
            matches!(
                value["source"].as_str(),
                Some("process_environment" | "open_pane")
            )
            .then(|| place_of(value))
            .flatten(),
        );
    }
}

/// The id of a context's row.
fn row_id(name: &str) -> String {
    format!("context/{name}")
}

/// The context a row's id names.
pub(super) fn context_of(item: &Item) -> Option<&str> {
    item.id
        .as_deref()
        .filter(|_| item.kind == Kind::Context)?
        .strip_prefix("context/")
}

/// What `kube.open_pane` is asked for a row: beside the focused pane, or in a new tab.
pub(super) fn open_call(item: &Item, tab: bool) -> Option<(&'static str, Value)> {
    let context = context_of(item)?;
    Some((
        "kube.open_pane",
        if tab {
            json!({"context": context, "tab": true})
        } else {
            json!({"context": context})
        },
    ))
}

/// The Kubernetes rows, before sections or a search sort them.
pub(super) fn rows(app: &App) -> Vec<Item> {
    let state = &app.conn.kube;
    // A search lists rows without captions, so a context says what it is.
    let searching = !app.query.trim().is_empty();
    let mut all: Vec<Item> = state
        .contexts
        .iter()
        .map(|context| {
            let mut words = Vec::new();
            if searching {
                words.push("Kubernetes context".to_owned());
            }
            words.push(match &context.cluster {
                Some(cluster) => format!("cluster {cluster}"),
                None => "no cluster named".to_owned(),
            });
            if let Some(namespace) = &context.namespace {
                words.push(format!("namespace {namespace}"));
            }
            if context.current {
                words.push("current".to_owned());
            }
            Item {
                kind: Kind::Context,
                id: Some(row_id(&context.name)),
                label: context.name.clone(),
                subtitle: words.join(" \u{b7} "),
                keywords: ["kubernetes".to_owned()]
                    .into_iter()
                    .chain(context.cluster.clone())
                    .chain(context.namespace.clone())
                    .collect(),
                ..Item::default()
            }
        })
        .collect();
    let mut note = |id: &str, label: String, subtitle: String| {
        all.push(Item {
            kind: Kind::Note,
            id: Some(id.to_owned()),
            label,
            subtitle,
            keywords: vec!["kubernetes".to_owned()],
            ..Item::default()
        });
    };
    if state.omitted > 0 {
        note(
            "note/kube-omitted",
            match state.omitted {
                1 => "1 more context is not listed".to_owned(),
                n => format!("{n} more contexts are not listed"),
            },
            "kube.contexts lists the first 300".to_owned(),
        );
    }
    if let Some(problem) = &state.problem {
        note(
            "note/kube-problem",
            "Contexts cannot be listed".to_owned(),
            problem.clone(),
        );
    }
    all
}

/// Moves the Kubernetes rows from `pool` to `out` under their caption.
pub(super) fn section(pool: &mut Vec<Item>, out: &mut Vec<Item>) {
    claim(pool, out, SECTION, |item| {
        matches!(item.kind, Kind::Context | Kind::Note)
    });
}

impl Chip {
    /// A pane header's context badge.
    fn context(place: Option<&Place>) -> Self {
        let label = match place {
            Some(Place {
                context,
                namespace: Some(namespace),
            }) => format!("{context} \u{b7} {namespace}"),
            Some(place) => place.context.clone(),
            None => UNKNOWN.to_owned(),
        };
        Chip {
            label: plain(&label, 96),
            link: None,
            historical: false,
            forwards: 0,
            context: true,
        }
    }
}

impl App {
    /// Asks Core for a local read off the UI thread. The answer comes to
    /// [`App::connection_read_answered`], which shows nothing when the read fails. With no event
    /// loop (a scene, a test) the answer is taken in place.
    pub(super) fn ask_quietly(&mut self, name: &str, params: Value) {
        let now = Instant::now();
        // An old entry stays until its answer or the cap takes it: a late answer must still find
        // its entry, or it would be shown as a failed action.
        if self.conn.quiet.len() >= MAX_QUIET {
            self.conn.quiet.remove(0);
        }
        self.conn.quiet.push((name.to_owned(), now));
        if self.proxy.is_some() {
            self.launch_action(name.to_owned(), params);
            return;
        }
        let reply = self
            .rt
            .call(name, params)
            .unwrap_or_else(|e| json!({"error": {"code": e.code, "message": e.message}}));
        self.connection_read_answered(name, &reply);
    }

    /// An action answered. True when it was one of this window's quiet reads, which the caller
    /// then does not report: a missing kubectl or an empty record is not an error to show.
    pub(super) fn connection_read_answered(&mut self, name: &str, value: &Value) -> bool {
        if name == "kube.open_pane" {
            // The new pane is Core's to place; the layout follows.
            self.request_layout();
            return false;
        }
        let Some(at) = self.conn.quiet.iter().position(|(asked, _)| asked == name) else {
            return false;
        };
        self.conn.quiet.remove(at);
        match name {
            "kube.contexts" => self.conn.kube.listed(value),
            "kube.pane_context" => self.conn.kube.resolved(value),
            "kube.pods" => self.pods_answered(value),
            "activity.remote_list" => self.conn.activity.listed(value),
            _ => return false,
        }
        self.force_dirty = true;
        true
    }

    /// Whether a read of `name` this window asked for is still on its way. The popover's reads
    /// go through one worker, so opening it again does not queue the same read behind itself.
    pub(super) fn awaiting(&self, name: &str) -> bool {
        self.conn
            .quiet
            .iter()
            .any(|(asked, at)| asked == name && at.elapsed() < QUIET_WAIT)
    }

    /// Asks for the contexts when the popover opens.
    pub(super) fn ask_contexts(&mut self) {
        if !self.awaiting("kube.contexts") {
            self.ask_quietly("kube.contexts", json!({}));
        }
    }

    /// Open Pane on a context row: a shell on that context beside the focused pane, or in a new
    /// tab. Core runs the person's kubectl to check the context, so this is not run on the UI
    /// thread when there is an event loop.
    pub(super) fn open_context_pane(&mut self, item: &Item, tab: bool) {
        let Some((name, params)) = open_call(item, tab) else {
            return;
        };
        if self.proxy.is_some() {
            self.launch_action(name.to_owned(), params);
        } else {
            self.action(name, params);
        }
    }

    /// The pane rows changed: asks Core which context a pane is on when a Kubernetes tool has
    /// come to the front of it, once per program, and forgets the answer when the tool has left.
    pub(super) fn kube_rows_changed(&mut self) {
        let front: Vec<(String, String)> = self
            .panels
            .rows
            .iter()
            .filter(|row| row.kube_tool)
            .map(|row| (row.pane.clone(), row.process.clone().unwrap_or_default()))
            .collect();
        self.conn.kube.seen.retain(|pane, seen| {
            front
                .iter()
                .any(|(p, process)| p == pane && *process == seen.process)
        });
        for (pane, process) in front {
            if self.conn.kube.seen.contains_key(&pane) {
                continue;
            }
            self.conn.kube.seen.insert(
                pane.clone(),
                Seen {
                    process,
                    answer: None,
                },
            );
            self.ask_quietly("kube.pane_context", json!({"pane": pane}));
        }
    }

    /// A pane's context badge: `Some(None)` is a context that cannot be told (a Kubernetes tool
    /// Core could not read, or a pane whose kubeconfig was changed since it was opened).
    pub(super) fn pane_context(&self, row: &PaneRow) -> Option<Option<Place>> {
        if row.kube_tool {
            // Until Core answers there is nothing to say.
            return self.conn.kube.seen.get(&row.pane)?.answer.clone();
        }
        row.kube.clone()
    }

    /// What a pane header shows after the title: the host the pane runs on, else its Kubernetes
    /// context when that is known or a Kubernetes tool is in front.
    pub(super) fn header_location(&self, row: Option<&PaneRow>) -> Option<Chip> {
        self.pane_location(row).or_else(|| {
            self.pane_context(row?)
                .map(|place| Chip::context(place.as_ref()))
        })
    }
}

#[cfg(test)]
#[path = "connections_kube_tests.rs"]
mod tests;
