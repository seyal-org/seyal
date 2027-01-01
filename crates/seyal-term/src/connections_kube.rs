//! Kubernetes outside the Connections view (CONN-008): the context badge in a pane header, and
//! reading a `kube.contexts` answer.
//!
//! Everything shown is what Core says. A pane's context is the one `kube.open_pane` started it on
//! (`kube` in its `panel.state` row), or, while a Kubernetes tool is in front of its shell
//! (`kube_tool` in the row), what `kube.pane_context` answers for that pane, asked once per
//! program. Anything else is no badge, and a tool whose context Core cannot tell is "unknown",
//! never a guess. Nothing here polls, watches or keeps a timer.

use std::collections::HashMap;

use serde_json::{Value, json};

use super::App;
use super::connections::Chip;
use super::panels::{PaneRow, plain};

/// What the badge says when a Kubernetes tool is in front and its context cannot be told.
pub(super) const UNKNOWN: &str = "unknown";
/// The longest context, cluster or namespace name shown (a Kubernetes name is at most 253).
const NAME: usize = 253;
/// The most reads still unanswered that are remembered as this window's own.
const MAX_QUIET: usize = 64;

/// One context as `kube.contexts` reports it: names only.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Context {
    pub name: String,
    pub cluster: Option<String>,
    pub namespace: Option<String>,
    pub current: bool,
    /// Why nothing may be opened or read on it, in Core's words.
    pub unusable: Option<String>,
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

/// What a row says about the pane's Kubernetes place. Core's `place` (where a shell's own switch
/// left the pane) wins over the launch record, which says only that something changed.
pub(super) fn row_kube(row: &Value) -> Option<Option<Place>> {
    place_of(&row["place"])
        .map(Some)
        .or_else(|| row_place(&row["kube"]))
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
    /// The contexts and namespaces `kube.open_pane` opened lately, newest first.
    pub recent: Vec<(String, Option<String>)>,
    /// Why the contexts cannot be listed, in Core's words.
    pub problem: Option<String>,
    seen: HashMap<String, Seen>,
    /// The pane whose place menu waits for the contexts (`place_menu.rs`).
    pub place_pane: Option<String>,
    /// The contexts this window asked about once already (`place_menu.rs`): each is asked a
    /// single time, whatever the answer, so Not now is remembered for it.
    pub asked: std::collections::HashSet<String>,
    /// Where the last change of a pane was meant to put it, for the offer of a new pane there.
    pub place_wanted: Option<Value>,
}

impl State {
    /// Takes a `kube.contexts` answer. A kubectl that cannot be run is not a problem to show: the
    /// person may not use Kubernetes at all.
    pub(super) fn listed(&mut self, value: &Value) {
        self.contexts.clear();
        self.recent.clear();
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
                let changed = !super::panels::intact(c, &["name", "cluster", "namespace"]);
                Some(Context {
                    name: text(&c["name"])?,
                    cluster: text(&c["cluster"]),
                    namespace: text(&c["namespace"]),
                    current: c["current"] == true,
                    unusable: c["unusable"]
                        .as_str()
                        .map(|why| plain(why, 200))
                        .or_else(|| changed.then(|| super::panels::UNSHOWN.to_owned())),
                })
            })
            .collect();
        self.omitted = value["omitted"].as_u64().unwrap_or(0);
        self.recent = value["recent"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|item| Some((text(&item["context"])?, text(&item["namespace"]))))
            .collect();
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
        // An old entry stays until its answer or the cap takes it: a late answer must still find
        // its entry, or it would be shown as a failed action.
        if self.conn.quiet.len() >= MAX_QUIET {
            self.conn.quiet.remove(0);
        }
        self.conn.quiet.push(name.to_owned());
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
            self.place_first_open(value);
            return false;
        }
        if name == "kube.pane_set" || name == "kube.label_context" {
            self.request_layout();
            return self.place_change_answered(name, value);
        }
        let Some(at) = self.conn.quiet.iter().position(|asked| asked == name) else {
            return false;
        };
        self.conn.quiet.remove(at);
        match name {
            "kube.pane_context" => self.conn.kube.resolved(value),
            "kube.contexts" => {
                self.conn.kube.listed(value);
                self.place_menu_ready();
            }
            _ => return false,
        }
        self.force_dirty = true;
        true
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
