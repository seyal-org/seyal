//! The request card (approvals and questions): what it says, what it may offer, and where each
//! part sits. Pure logic over the `request.list` item, so it is unit-tested without a window.
//!
//! Two kinds of text meet here and are never mixed. Seyal's own facts (who asked, what changes,
//! the target, the risk and what it means) come from Core's `review` object. What the agent said
//! (its title, detail and name) is shown under its own label and can neither lower the risk nor
//! stand in for the review. Every character shown is printable ASCII (see `approval::escape`),
//! laid out at an upper bound of any glyph's width, so no row is ever cut; a card that does not
//! fit the window cannot be allowed (it can still be denied or set aside).

use std::collections::BTreeSet;

use serde_json::{Value, json};

use super::approval::{self, escape};

/// Risk as Core rated it. `Unrated` is any unknown or missing rating: never treated as safe.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Risk {
    Low,
    Medium,
    High,
    Unrated,
}

impl Risk {
    fn parse(text: Option<&str>) -> Self {
        match text {
            Some("low") => Self::Low,
            Some("medium") => Self::Medium,
            Some("high") => Self::High,
            _ => Self::Unrated,
        }
    }

    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Low => "Low",
            Self::Medium => "Medium",
            Self::High => "High",
            Self::Unrated => "Unrated",
        }
    }
}

/// An unattended schedule or subscription the approval would set running.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Unattended {
    pub kind: String,
    pub name: String,
    pub every_ms: Option<u64>,
    pub at_ms: Option<u64>,
    pub events: Vec<String>,
    pub remove_action: String,
}

/// What Core says about an approval.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Facts {
    pub asker: String,
    /// The pane Core verified as the asker, when there is one.
    pub asker_pane: Option<String>,
    pub action: String,
    pub summary: Option<String>,
    pub consequence: String,
    pub targets: Vec<String>,
    pub risk: Risk,
    /// Whether the registry row (effect) backs the risk and summary.
    pub rated: bool,
    /// The typed call that records an allow when answering the request is not enough.
    pub approve_via: Option<(String, Value)>,
    pub unattended: Option<Unattended>,
    pub params: String,
}

#[derive(Clone, Debug, PartialEq)]
pub(super) enum Kind {
    /// An approval. `None`: the request has no Core review, so it is only text from the agent.
    Approve(Option<Box<Facts>>),
    Pick,
    Multi {
        min: usize,
        max: usize,
    },
    Prompt(Schema),
    Unknown(String),
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Schema {
    pub ty: String,
    pub min: Option<f64>,
    pub max: Option<f64>,
    pub min_len: Option<usize>,
    pub max_len: Option<usize>,
    pub pattern: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Card {
    pub id: String,
    pub kind: Kind,
    /// What the agent said about itself and the request. Untrusted text.
    pub title: String,
    pub detail: String,
    pub agent: String,
    pub requester: String,
    pub return_pane: Option<String>,
    pub items: Vec<(String, String)>,
    pub expires_in_ms: Option<u64>,
}

fn text(value: &Value, key: &str) -> String {
    value[key].as_str().unwrap_or("").to_owned()
}

fn facts(review: &Value) -> Option<Facts> {
    if review["version"].as_u64() != Some(1) {
        return None;
    }
    let asked = &review["asked_by"];
    let (asker, asker_pane) = match asked["kind"].as_str() {
        Some("pane") => (
            asked["label"]
                .as_str()
                .or_else(|| asked["pane"].as_str())
                .unwrap_or("a terminal pane")
                .to_owned(),
            asked["pane"].as_str().map(str::to_owned),
        ),
        Some("client") => (
            format!("client {}", asked["client"].as_str().unwrap_or("?")),
            None,
        ),
        _ => ("an unknown caller".to_owned(), None),
    };
    let targets = review["targets"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|t| {
            let id = t["id"].as_str().unwrap_or("");
            match t["label"].as_str().filter(|l| !l.is_empty() && *l != id) {
                Some(label) => format!(
                    "{} {} ({id})",
                    t["kind"].as_str().unwrap_or("target"),
                    label
                ),
                None => format!("{} {id}", t["kind"].as_str().unwrap_or("target")),
            }
        })
        .collect();
    // Only the one typed action Core names for schedules is ever called from a card.
    let approve_via = review["approve_via"]
        .as_object()
        .filter(|via| via.get("action").and_then(Value::as_str) == Some("schedule.approve"))
        .and_then(|via| {
            via.get("params")
                .filter(|p| p["id"].as_str().is_some())
                .map(|p| ("schedule.approve".to_owned(), p.clone()))
        });
    let unattended = review["unattended"].as_object().map(|u| Unattended {
        kind: u
            .get("kind")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned(),
        name: u
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned(),
        every_ms: u.get("every_ms").and_then(Value::as_u64),
        at_ms: u.get("at_ms").and_then(Value::as_u64),
        events: u
            .get("events")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|e| e.as_str().map(str::to_owned))
            .collect(),
        remove_action: u
            .get("remove_action")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned(),
    });
    Some(Facts {
        asker,
        asker_pane,
        action: text(review, "action"),
        summary: review["summary"].as_str().map(str::to_owned),
        consequence: text(review, "consequence"),
        targets,
        risk: Risk::parse(review["risk"].as_str()),
        rated: review["effect"].as_str().is_some(),
        approve_via,
        unattended,
        params: text(review, "params"),
    })
}

fn schema(value: &Value) -> Schema {
    Schema {
        ty: value["type"].as_str().unwrap_or("string").to_owned(),
        min: value["min"].as_f64(),
        max: value["max"].as_f64(),
        min_len: value["min_len"].as_u64().map(|n| n as usize),
        max_len: value["max_len"].as_u64().map(|n| n as usize),
        pattern: value["pattern"].as_str().map(str::to_owned),
    }
}

impl Card {
    pub(super) fn from_request(request: &Value) -> Self {
        let kind = match request["kind"].as_str().unwrap_or("") {
            "approve" => Kind::Approve(facts(&request["review"]).map(Box::new)),
            "pick" => Kind::Pick,
            "multi" => {
                let count = request["items"].as_array().map_or(0, Vec::len);
                Kind::Multi {
                    min: request["min"].as_u64().map_or(1, |n| n as usize),
                    max: request["max"].as_u64().map_or(count, |n| n as usize),
                }
            }
            "prompt" => Kind::Prompt(schema(&request["schema"])),
            other => Kind::Unknown(other.to_owned()),
        };
        // `items` carry labels; an older service sends only `options` (ids), shown as they are.
        let items = request["items"]
            .as_array()
            .map(|items| {
                items
                    .iter()
                    .map(|i| {
                        let id = i["id"].as_str().unwrap_or("").to_owned();
                        let label = i["label"].as_str().filter(|l| !l.is_empty()).unwrap_or(&id);
                        (id.clone(), label.to_owned())
                    })
                    .collect()
            })
            .or_else(|| {
                request["options"].as_array().map(|options| {
                    options
                        .iter()
                        .filter_map(|o| o.as_str())
                        .map(|o| (o.to_owned(), o.to_owned()))
                        .collect()
                })
            })
            .unwrap_or_default();
        Self {
            id: text(request, "id"),
            kind,
            title: request["title"].as_str().unwrap_or("Request").to_owned(),
            detail: text(request, "detail"),
            agent: text(request, "agent"),
            requester: text(request, "requester"),
            return_pane: request["return_pane"].as_str().map(str::to_owned),
            items,
            expires_in_ms: request["expires_in_ms"].as_u64(),
        }
    }

    pub(super) fn facts(&self) -> Option<&Facts> {
        match &self.kind {
            Kind::Approve(facts) => facts.as_deref(),
            _ => None,
        }
    }

    /// Whether the card may offer Allow at all: Core described it, rated it, and named a risk.
    /// A plain approval with no review is the agent's own text, not an authorization card.
    pub(super) fn allow_offered(&self) -> bool {
        self.facts().is_some_and(|f| {
            f.rated
                && f.risk != Risk::Unrated
                && f.summary.is_some()
                && (f.approve_via.is_some() || f.unattended.is_none())
        })
    }

    /// The typed call an Allow makes, and the one a Deny makes.
    pub(super) fn allow_call(&self) -> Option<(String, Value)> {
        let f = self.facts().filter(|_| self.allow_offered())?;
        Some(match &f.approve_via {
            Some((action, params)) => (action.clone(), params.clone()),
            None => (
                "request.answer".to_owned(),
                json!({"id": self.id, "approve": true}),
            ),
        })
    }

    pub(super) fn deny_call(&self) -> (String, Value) {
        (
            "request.answer".to_owned(),
            json!({"id": self.id, "approve": false}),
        )
    }

    /// The pane "Open pane" goes to: the verified asker for an approval, the pane the question
    /// was asked from otherwise.
    pub(super) fn pane(&self) -> Option<String> {
        match &self.kind {
            Kind::Approve(Some(f)) => f.asker_pane.clone(),
            Kind::Approve(None) => self.return_pane.clone(),
            _ => self.return_pane.clone(),
        }
    }

    /// One line saying what the request is, in Seyal's words where Core described it.
    pub(super) fn headline(&self) -> String {
        match &self.kind {
            Kind::Approve(Some(f)) => match &f.unattended {
                // The name is the agent's own word: it is shown as a labelled field, not here.
                Some(u) => format!(
                    "Run an unattended {} {}?",
                    if u.kind == "subscription" {
                        "subscription"
                    } else {
                        "schedule"
                    },
                    match (u.every_ms, u.at_ms) {
                        (Some(e), _) => every_words(e),
                        (None, Some(_)) => "once".to_owned(),
                        _ => "when its trigger fires".to_owned(),
                    }
                ),
                // The registry's description can run to several clauses; the headline is the
                // first, and the whole description is under "What changes".
                None => match &f.summary {
                    Some(s) => {
                        let first = s.split([';', '.']).next().unwrap_or(s).trim();
                        format!("{first}?")
                    }
                    None => "Run an action Seyal cannot describe?".to_owned(),
                },
            },
            Kind::Approve(None) => "A request Seyal has no safety review for".to_owned(),
            Kind::Unknown(_) => "A request Seyal cannot show".to_owned(),
            _ => self.title.clone(),
        }
    }

    pub(super) fn allow_label(&self) -> &'static str {
        match self.facts().and_then(|f| f.unattended.as_ref()) {
            Some(u) if u.kind == "subscription" => "Allow subscription",
            Some(_) => "Allow schedule",
            None => "Allow once",
        }
    }

    pub(super) fn kicker(&self) -> &'static str {
        match &self.kind {
            Kind::Approve(Some(f)) => match f.unattended.as_ref().map(|u| u.kind.as_str()) {
                Some("subscription") => "UNATTENDED SUBSCRIPTION",
                Some(_) => "UNATTENDED SCHEDULE",
                None => "APPROVAL NEEDED",
            },
            Kind::Approve(None) => "A REQUEST WITHOUT A SAFETY REVIEW",
            Kind::Pick => "CHOOSE ONE",
            Kind::Multi { .. } => "CHOOSE SEVERAL",
            Kind::Prompt(_) => "TYPE AN ANSWER",
            Kind::Unknown(_) => "A REQUEST SEYAL CANNOT SHOW",
        }
    }
}

/// `3:07`, or `1 h 05 min` past an hour. Rounds up so the last second reads `0:01`, not `0:00`.
pub(super) fn countdown(ms: u64) -> String {
    let secs = ms.div_ceil(1000);
    if secs >= 3600 {
        format!("{} h {:02} min", secs / 3600, secs % 3600 / 60)
    } else {
        format!("{}:{:02}", secs / 60, secs % 60)
    }
}

/// A repeat interval in words.
pub(super) fn every_words(ms: u64) -> String {
    let unit = |n: u64, one: &str, many: &str| {
        if n == 1 {
            format!("every {one}")
        } else {
            format!("every {n} {many}")
        }
    };
    match ms {
        m if m % 86_400_000 == 0 => unit(m / 86_400_000, "day", "days"),
        m if m % 3_600_000 == 0 => unit(m / 3_600_000, "hour", "hours"),
        m if m % 60_000 == 0 => unit(m / 60_000, "minute", "minutes"),
        m => unit(m.div_ceil(1000), "second", "seconds"),
    }
}

/// How often an unattended item runs, in words. `now_ms` is the Unix time in milliseconds.
pub(super) fn frequency(u: &Unattended, now_ms: u64) -> String {
    match (u.every_ms, u.at_ms) {
        (Some(every), _) => format!("Runs {}, even when you are away.", every_words(every)),
        (None, Some(at)) if at > now_ms => format!(
            "Runs once, in {}, even if you are away.",
            countdown(at - now_ms)
        ),
        (None, Some(_)) => "Runs once, at a time that has passed.".to_owned(),
        _ if !u.events.is_empty() => format!(
            "Runs each time one of these happens: {}.",
            u.events.join(", ")
        ),
        _ => "Runs whenever its trigger fires.".to_owned(),
    }
}

/// Why what was typed cannot be sent yet, in words for the person typing.
#[derive(Debug, PartialEq)]
pub(super) struct Invalid(pub String);

/// What a person types for a prompt, checked against the request's schema before Send. Core
/// checks again; this only keeps an answer Core would refuse from being sent. `Ok` holds the JSON
/// value to send.
pub(super) fn check_prompt(schema: &Schema, input: &str) -> Result<Value, Invalid> {
    let count = input.chars().count();
    match schema.ty.as_str() {
        "integer" | "number" => {
            let n: f64 = input
                .trim()
                .parse()
                .map_err(|_| Invalid("Type a number.".into()))?;
            if schema.ty == "integer" && n.fract() != 0.0 {
                return Err(Invalid("Type a whole number.".into()));
            }
            if let Some(min) = schema.min.filter(|m| n < *m) {
                return Err(Invalid(format!("Use {min} or more.")));
            }
            if let Some(max) = schema.max.filter(|m| n > *m) {
                return Err(Invalid(format!("Use {max} or less.")));
            }
            Ok(if schema.ty == "integer" {
                json!(n as i64)
            } else {
                json!(n)
            })
        }
        "boolean" => match input.trim().to_ascii_lowercase().as_str() {
            "true" | "yes" => Ok(json!(true)),
            "false" | "no" => Ok(json!(false)),
            _ => Err(Invalid("Type yes or no.".into())),
        },
        _ => {
            if count == 0 && schema.min_len.is_none_or(|m| m == 0) && schema.pattern.is_none() {
                // An empty answer is a real answer only when nothing says it is not.
                return Ok(json!(""));
            }
            if let Some(min) = schema.min_len.filter(|m| count < *m) {
                return Err(Invalid(format!(
                    "Use at least {min} characters ({count} so far)."
                )));
            }
            if let Some(max) = schema.max_len.filter(|m| count > *m) {
                return Err(Invalid(format!(
                    "Use at most {max} characters ({count} so far)."
                )));
            }
            if let Some(pattern) = &schema.pattern {
                match regex::Regex::new(pattern) {
                    Ok(re) if !re.is_match(input) => {
                        return Err(Invalid("That does not match the format asked for.".into()));
                    }
                    Err(_) => return Err(Invalid("The request's format is not valid.".into())),
                    Ok(_) => {}
                }
            }
            Ok(json!(input))
        }
    }
}

/// One line telling what the schema asks for, shown above the field.
pub(super) fn prompt_hint(schema: &Schema) -> String {
    let mut parts = Vec::new();
    match schema.ty.as_str() {
        "integer" => parts.push("A whole number.".to_owned()),
        "number" => parts.push("A number.".to_owned()),
        "boolean" => parts.push("Yes or no.".to_owned()),
        _ => {}
    }
    match (schema.min, schema.max) {
        (Some(a), Some(b)) => parts.push(format!("Between {a} and {b}.")),
        (Some(a), None) => parts.push(format!("{a} or more.")),
        (None, Some(b)) => parts.push(format!("{b} or less.")),
        _ => {}
    }
    match (schema.min_len, schema.max_len) {
        (Some(a), Some(b)) => parts.push(format!("{a} to {b} characters.")),
        (Some(a), None) => parts.push(format!("At least {a} characters.")),
        (None, Some(b)) => parts.push(format!("Up to {b} characters.")),
        _ => {}
    }
    if schema.pattern.is_some() {
        parts.push("Must match the format the request asks for.".to_owned());
    }
    parts.join(" ")
}

/// The live count line for a multiple choice: "Choose 1 to 3. 2 chosen".
pub(super) fn multi_status(min: usize, max: usize, chosen: usize) -> String {
    let range = if min == max {
        format!("Choose {min}.")
    } else {
        format!("Choose {min} to {max}.")
    };
    format!("{range} {chosen} chosen")
}

pub(super) fn multi_valid(min: usize, max: usize, chosen: usize) -> bool {
    (min..=max).contains(&chosen)
}

/// The label on the multiple choice's send button: "Send 2 choices".
pub(super) fn send_label(chosen: usize) -> String {
    format!("Send {chosen} choice{}", if chosen == 1 { "" } else { "s" })
}

/// Wraps `text` into rows no wider than `width` px at text size `size`, escaping
/// everything that is not printable ASCII. Wraps at spaces when it can; a word wider than a row
/// is split. Blank lines are kept. Nothing is dropped.
pub(super) fn wrap(text: &str, width: f32, size: f32) -> Vec<String> {
    let mut rows = Vec::new();
    for line in text.split('\n') {
        let escaped: Vec<String> = line
            .chars()
            .map(|c| escape(c).unwrap_or_else(|| c.to_string()))
            .collect();
        // Pieces are one escaped character each; an escape (`<U+XXXX>`) is never split.
        let px = |piece: &str| {
            piece
                .chars()
                .map(|c| approval::char_px(c, size))
                .sum::<f32>()
        };
        let mut row: Vec<&str> = Vec::new();
        let mut row_px = 0.0f32;
        let mut last_space: Option<usize> = None;
        for piece in &escaped {
            let len = px(piece);
            if row_px + len > width && !row.is_empty() {
                let cut = last_space.map_or(row.len(), |i| i + 1);
                rows.push(row[..cut].concat().trim_end().to_owned());
                row = row[cut..].to_vec();
                row_px = row.iter().map(|p| px(p)).sum();
                last_space = row.iter().rposition(|p| *p == " ");
            }
            if *piece == " " {
                last_space = Some(row.len());
            }
            row.push(piece);
            row_px += len;
        }
        rows.push(row.concat());
    }
    rows
}

/// Which options a multiple choice holds, as ids in listed order.
pub(super) fn chosen_ids(items: &[(String, String)], checked: &BTreeSet<usize>) -> Vec<String> {
    checked
        .iter()
        .filter_map(|i| items.get(*i))
        .map(|(id, _)| id.clone())
        .collect()
}

/// The registry's description up to its first clause, or all of it when `full`. The registry text
/// can run to a paragraph of options; the card leads with what happens and keeps the rest under
/// the exact details.
pub(super) fn first_clause(summary: &str, full: bool) -> String {
    if full {
        return summary.to_owned();
    }
    let first = summary.split([';', '.']).next().unwrap_or(summary).trim();
    if first.is_empty() {
        summary.to_owned()
    } else {
        first.to_owned()
    }
}

#[cfg(test)]
#[path = "request_card_tests.rs"]
mod tests;
