//! The place in a Kubernetes pane's header (G2, G3): a click opens one form to change the
//! pane's cluster or namespace for this pane only, and to label the cluster once for every pane.
//!
//! Everything is a typed Core action: `kube.pane_set` moves the one pane (Core rewrites only that
//! pane's own kubeconfig and types nothing), `kube.label_context` labels the context in the
//! person's config. This file builds the form from what Core listed (`kube.contexts`, the labels
//! of `connections.environments`), turns its answer into those calls, and asks before a
//! protection is removed. Nothing here reaches a cluster: the namespaces offered are the ones
//! already used, and any other can be typed.

use serde_json::{Value, json};

use super::connections_kube::{Context, Place};
use super::form::{Choice, Control, Field, Form};
use super::panels::plain;
use super::{App, Overlay, contains};

/// What the form's submit button is called by; the window turns it into Core calls.
pub(super) const APPLY: &str = "place.apply";
const NOTE: &str = "Only this pane moves. Your kubeconfig file is not changed.";
const STAY: &str = "Stay on this cluster";
const NO_LABEL: &str = "No label";
const MOST_NAMESPACES: usize = 8;
/// What the first-time question is called by (the window turns its answer into a label call).
pub(super) const ASK: &str = "place.ask";
const NOT_NOW: &str = "Not now";

/// One environment label as `connections.environments` lists it.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Label {
    pub name: String,
    pub display: String,
    /// Whether it protects its targets (its own setting, not the window's switch).
    pub protected: bool,
    pub contexts: Vec<String>,
}

/// The labels in a `connections.environments` reply.
pub(super) fn parse_labels(reply: &Value) -> Vec<Label> {
    let text = |v: &Value, max| v.as_str().map(|s| plain(s, max)).filter(|s| !s.is_empty());
    reply["labels"]
        .as_array()
        .into_iter()
        .flatten()
        .take(32)
        .filter_map(|l| {
            let name = text(&l["name"], 64)?;
            Some(Label {
                display: text(&l["display"], 64).unwrap_or_else(|| name.clone()),
                protected: l["label_protected"]
                    .as_bool()
                    .unwrap_or(l["protected"] == true),
                contexts: l["contexts"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|c| c.as_str().map(str::to_owned))
                    .collect(),
                name,
            })
        })
        .collect()
}

/// What the menu is built from.
pub(super) struct Data<'a> {
    pub contexts: &'a [Context],
    pub recent: &'a [(String, Option<String>)],
    pub labels: &'a [Label],
}

impl Data<'_> {
    fn label_of(&self, context: &str) -> Option<&Label> {
        self.labels
            .iter()
            .find(|l| l.contexts.iter().any(|c| c == context))
    }

    /// The namespaces known for `place`'s context: its own, those used there lately, and the
    /// context's default, each once.
    fn namespaces(&self, place: &Place) -> Vec<String> {
        let mut out: Vec<String> = place.namespace.iter().cloned().collect();
        let used = self
            .recent
            .iter()
            .filter(|(c, _)| *c == place.context)
            .filter_map(|(_, ns)| ns.clone());
        let own = self
            .contexts
            .iter()
            .find(|c| c.name == place.context)
            .and_then(|c| c.namespace.clone());
        for ns in used.chain(own) {
            if !out.contains(&ns) {
                out.push(ns);
            }
        }
        out.truncate(MOST_NAMESPACES);
        out
    }
}

/// The menu as one form: the namespace, the other clusters, and what this cluster is.
pub(super) fn menu_form(pane: &str, place: &Place, data: &Data<'_>) -> Form {
    let known = data.namespaces(place);
    let mut namespace = Field::new("namespace", "Namespace", Control::Text);
    namespace.hint = Some("string".to_owned());
    namespace.text = place.namespace.clone().unwrap_or_default();
    namespace.optional = true;
    namespace.placeholder = Some("default".to_owned());
    namespace.help = Some(if known.is_empty() {
        "Type a namespace. Only this pane changes.".to_owned()
    } else {
        format!("Used here: {}.", known.join(", "))
    });

    let mut stay = Choice::new("", STAY);
    stay.detail = Some("Keep the cluster, change the namespace".to_owned());
    let mut clusters = vec![stay];
    for context in data
        .contexts
        .iter()
        .filter(|c| c.name != place.context && c.unusable.is_none())
    {
        let mut choice = Choice::new(context.name.clone(), context.name.clone());
        choice.detail = context.namespace.clone();
        choice.badge = data.label_of(&context.name).map(|l| l.display.clone());
        clusters.push(choice);
    }
    let mut cluster = Field::new("context", "Move this pane to", Control::Pick(clusters));
    cluster.optional = true;

    let current = data.label_of(&place.context);
    let mut choices: Vec<Choice> = data
        .labels
        .iter()
        .map(|l| Choice::new(l.name.clone(), l.display.clone()))
        .collect();
    choices.push(Choice::new("", NO_LABEL));
    let at = current
        .and_then(|l| data.labels.iter().position(|x| x.name == l.name))
        .unwrap_or(choices.len() - 1);
    let mut label = Field::new("label", "This cluster is", Control::Choice(choices));
    label.index = at;

    let mut form = Form::new(
        APPLY,
        "Change Cluster or Namespace",
        "Apply",
        vec![namespace, cluster, label],
    );
    form.description = Some(NOTE.to_owned());
    // What the answer is compared with, and what makes a removed label a question.
    form.preset.insert("pane".into(), json!(pane));
    form.preset
        .insert("from_context".into(), json!(place.context));
    form.preset
        .insert("from_namespace".into(), json!(place.namespace));
    form.preset
        .insert("from_label".into(), json!(current.map(|l| l.name.clone())));
    let protected: Vec<&str> = data
        .labels
        .iter()
        .filter(|l| l.protected)
        .map(|l| l.name.as_str())
        .collect();
    form.preset.insert("protected".into(), json!(protected));
    let shown: std::collections::BTreeMap<&str, &str> = data
        .labels
        .iter()
        .map(|l| (l.name.as_str(), l.display.as_str()))
        .collect();
    form.preset.insert("display".into(), json!(shown));
    form
}

/// The question asked once, the first time a pane is opened on a context that has no label: is
/// it one of the protected kinds? Everything is the labels' own data: the ones that protect come
/// first and are worded as the yes, whatever they are called.
pub(super) fn ask_form(context: &str, labels: &[Label]) -> Form {
    let protecting = labels.iter().filter(|l| l.protected);
    let first = protecting.clone().next();
    // The question opens by itself over a pane someone may be typing in: Return alone sets nothing.
    let mut choices = vec![Choice::new("", NOT_NOW)];
    choices.extend(
        protecting.map(|l| Choice::new(l.name.clone(), format!("Yes, it's {}", l.display))),
    );
    choices.extend(
        labels
            .iter()
            .filter(|l| !l.protected)
            .map(|l| Choice::new(l.name.clone(), l.display.clone())),
    );
    let field = Field::new("label", "This cluster is", Control::Choice(choices));
    let title = match first {
        Some(l) => format!("Is {context} a {} cluster?", l.display),
        None => format!("What kind of cluster is {context}?"),
    };
    let mut form = Form::new(ASK, &title, "Apply", vec![field]);
    form.description = Some(match first {
        Some(l) => format!(
            "If it is, its tabs say {}, big pastes ask first, and agents need your OK. Asked once.",
            l.display
        ),
        None => "Its tabs will show the label. Asked once.".to_owned(),
    });
    form.preset.insert("context".into(), json!(context));
    form
}

/// The label call the first-time question stands for; none for Not now.
pub(super) fn ask_call(values: &Value) -> Option<Value> {
    let context = values["context"].as_str()?;
    let label = values["label"].as_str().filter(|l| !l.is_empty())?;
    Some(json!({"context": context, "environment": label}))
}

/// The Core calls a submitted menu stands for, in the order they run.
#[derive(Debug, PartialEq)]
pub(super) struct Plan {
    /// `kube.pane_set` for this pane.
    pub move_pane: Option<Value>,
    /// `kube.label_context`.
    pub label: Option<Value>,
    /// The label that protects now and would not after: the person is asked first.
    pub lowers: Option<String>,
}

/// What a submitted menu asks for. Nothing changed is an empty plan.
pub(super) fn plan(values: &Value) -> Plan {
    let text = |key: &str| {
        values[key]
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty())
    };
    let from_context = text("from_context").unwrap_or_default();
    let mut move_pane = None;
    let namespace = text("namespace");
    let namespace_changed = namespace != values["from_namespace"].as_str() && namespace.is_some();
    if text("context").is_some() || namespace_changed {
        let mut p = json!({"pane": values["pane"]});
        if let Some(context) = text("context") {
            p["context"] = json!(context);
        }
        if namespace_changed {
            p["namespace"] = json!(namespace);
        }
        move_pane = Some(p);
    }
    let was = values["from_label"].as_str();
    let now = text("label");
    let (mut label, mut lowers) = (None, None);
    if was != now {
        label = Some(json!({"context": from_context, "environment": now}));
        let protects = |name: &str| {
            values["protected"]
                .as_array()
                .into_iter()
                .flatten()
                .any(|p| p == name)
        };
        if let Some(old) = was
            .filter(|w| protects(w))
            .filter(|_| !now.is_some_and(protects))
        {
            lowers = Some(values["display"][old].as_str().unwrap_or(old).to_owned());
        }
    }
    Plan {
        move_pane,
        label,
        lowers,
    }
}

impl App {
    /// A press on a Kubernetes pane's place chip: reads the contexts (off the UI thread), then
    /// opens the menu. `point` is in the pane's coordinates.
    pub(super) fn place_menu_click(&mut self, pane: &str, point: (f32, f32)) -> bool {
        if self.overlay != Overlay::None || !self.place_menu_on(pane) {
            return false;
        }
        let Some(anchor) = self
            .pane_location_rect(pane)
            .filter(|rect| contains(*rect, [point.0, point.1]))
        else {
            return false;
        };
        let _ = anchor;
        self.open_place_menu(pane);
        true
    }

    /// Whether the chip of `pane` opens this menu: a pane whose place Core names.
    pub(super) fn place_menu_on(&self, pane: &str) -> bool {
        self.panels.pane_metadata(pane).is_some_and(|row| {
            matches!(self.pane_context(row), Some(Some(_))) && row.host.is_none()
        })
    }

    /// Asks for the contexts; the menu opens when they arrive.
    pub(super) fn open_place_menu(&mut self, pane: &str) {
        self.conn.kube.place_pane = Some(pane.to_owned());
        self.ask_quietly("kube.contexts", json!({}));
    }

    /// The contexts arrived (or failed): opens the menu that was asked for.
    pub(super) fn place_menu_ready(&mut self) {
        let Some(pane) = self.conn.kube.place_pane.take() else {
            return;
        };
        let Some(place) = self
            .panels
            .pane_metadata(&pane)
            .and_then(|row| self.pane_context(row))
            .flatten()
        else {
            return;
        };
        let labels = self
            .read_answer("connections.environments", json!({}))
            .map(|reply| parse_labels(&reply))
            .unwrap_or_default();
        let kube = &self.conn.kube;
        let mut form = menu_form(
            &pane,
            &place,
            &Data {
                contexts: &kube.contexts,
                recent: &kube.recent,
                labels: &labels,
            },
        );
        if let Some(problem) = &kube.problem {
            form.blocked = Some(problem.clone());
        }
        self.query.clear();
        self.pick = None;
        self.set_overlay(Overlay::Palette);
        self.form = Some(form);
        self.force_dirty = true;
    }

    /// A pane was just opened on a context (`kube.open_pane` answered `value`): when the context
    /// has no label and this window has not asked about it yet, asks once. Asking never covers
    /// another question, and a refusal or an agent's own pane asks nothing.
    pub(super) fn place_first_open(&mut self, value: &Value) {
        let Some(context) = value["context"]
            .as_str()
            .filter(|_| value.get("error").is_none() && value["environment"].is_null())
        else {
            return;
        };
        if self.overlay != Overlay::None || !self.conn.kube.asked.insert(context.to_owned()) {
            return;
        }
        let Some(reply) = self.read_answer("connections.environments", json!({})) else {
            return;
        };
        let labels = parse_labels(&reply);
        if labels.is_empty() {
            return;
        }
        self.query.clear();
        self.pick = None;
        self.set_overlay(Overlay::Palette);
        self.form = Some(ask_form(&plain(context, 253), &labels));
        self.force_dirty = true;
    }

    /// The palette's Change Pane's Kubernetes Context or Namespace: for a pane whose place the
    /// menu knows, the menu itself, so the keyboard reaches what a click on the place does. False
    /// for any other pane, which keeps the generic form.
    pub(super) fn place_menu_from_palette(&mut self, row: &Value) -> bool {
        let Some(pane) = self.place_menu_pane(row) else {
            return false;
        };
        self.open_place_menu(&pane);
        true
    }

    /// The pane the palette's command is for, when its place has the menu: the one the row names,
    /// else the focused one.
    fn place_menu_pane(&self, row: &Value) -> Option<String> {
        let named = row["preset"]["pane"].as_str().map(str::to_owned);
        named
            .or_else(|| (!self.focused.is_empty()).then(|| self.focused.clone()))
            .filter(|pane| self.place_menu_on(pane))
    }

    /// The menu was submitted: the calls it stands for. False for any other action.
    pub(super) fn place_action(&mut self, name: &str, params: &Value) -> bool {
        if name == ASK {
            // Not now (or nothing chosen) is remembered for this context by having asked.
            if let Some(call) = ask_call(params) {
                self.launch_action("kube.label_context".to_owned(), call);
            }
            return true;
        }
        if name != APPLY {
            return false;
        }
        let plan = plan(params);
        if let Some(asked) = plan.move_pane {
            // Kept for the offer of a new pane, should a program be running in this one.
            let context = asked["context"]
                .as_str()
                .or(params["from_context"].as_str())
                .unwrap_or_default();
            self.conn.kube.place_wanted = Some(json!({"context": context,
                "namespace": asked["namespace"].clone(), "tab": true}));
            self.launch_action("kube.pane_set".to_owned(), asked);
        }
        match (plan.label, plan.lowers) {
            (Some(label), Some(old)) => {
                let context = label["context"].as_str().unwrap_or_default().to_owned();
                self.place_lowering_card(&context, &old, label);
            }
            (Some(label), None) => self.launch_action("kube.label_context".to_owned(), label),
            _ => {}
        }
        true
    }

    /// The question a removed or lowered protection keeps: the same words a host's label has.
    fn place_lowering_card(&mut self, context: &str, old: &str, params: Value) {
        use super::confirm::{Confirm, Rich};
        let detail = "It will no longer be protected.".to_owned();
        self.confirm = Some(Confirm {
            title: format!("Remove the {old} label from {context}?"),
            subject: String::new(),
            detail: detail.clone(),
            agents: None,
            action: "kube.label_context".to_owned(),
            params,
            label: "Remove Label".to_owned(),
            focus: 0,
            remember: None,
            dont_ask: false,
            confirm_value: None,
            rich: Some(Rich {
                lead: detail,
                rows: Vec::new(),
                note: None,
                typed: None,
                review: None,
            }),
        });
        self.set_overlay(Overlay::Confirm);
        self.force_dirty = true;
    }

    /// `kube.pane_set` or `kube.label_context` answered. A pane with a program in front says so
    /// and is offered a new pane on the place that was asked for. True when this handled it.
    pub(super) fn place_change_answered(&mut self, name: &str, value: &Value) -> bool {
        if name != "kube.pane_set" {
            return false;
        }
        let said = value["error"]["message"].as_str().unwrap_or_default();
        let Some(wanted) = self
            .conn
            .kube
            .place_wanted
            .take()
            .filter(|_| said.contains("keeps the cluster it started with"))
        else {
            return false;
        };
        use super::confirm::{Confirm, Rich};
        let shown = wanted["context"].as_str().unwrap_or_default();
        let detail = format!("It keeps the cluster it started with. Open a new pane on {shown}?");
        self.confirm = Some(Confirm {
            title: "A program is running in this pane".to_owned(),
            subject: String::new(),
            detail: detail.clone(),
            agents: None,
            action: "kube.open_pane".to_owned(),
            params: wanted,
            label: "Open New Pane".to_owned(),
            focus: 0,
            remember: None,
            dont_ask: false,
            confirm_value: None,
            rich: Some(Rich {
                lead: detail,
                rows: Vec::new(),
                note: None,
                typed: None,
                review: None,
            }),
        });
        self.set_overlay(Overlay::Confirm);
        self.force_dirty = true;
        true
    }
}

#[cfg(test)]
#[path = "place_menu_tests.rs"]
mod tests;
