//! What the workflows list holds, read from `workflow.list` and shown as Core sorted it:
//! pinned first, then this project, then only this Mac. Nothing here runs or saves anything.

use crate::app::panels::local_time::{stamp_at, zone_offset};
use serde_json::Value;

/// One saved workflow as `workflow.list` describes it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::app) struct Item {
    pub id: String,
    /// The project folder the definition lives in; `None` for one kept on this Mac.
    pub project: Option<String>,
    pub name: String,
    pub pinned: bool,
    pub key: Option<String>,
    pub steps: u64,
    pub prompts: u64,
    /// What it asks for: each name and kind, as `workflow.list` gives them.
    pub asks: Vec<(String, String)>,
    pub in_project: bool,
    pub revision: String,
    /// A project file nobody has looked at since it last changed.
    pub needs_review: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Section {
    Pinned,
    Project,
    Mac,
}

impl Section {
    pub(super) fn title(self) -> &'static str {
        match self {
            Section::Pinned => "Pinned",
            Section::Project => "This project",
            Section::Mac => "Only on this Mac",
        }
    }
}

impl Item {
    pub(super) fn read(value: &Value) -> Option<Self> {
        Some(Self {
            id: value["id"].as_str()?.to_owned(),
            project: value["project"].as_str().map(str::to_owned),
            name: value["name"].as_str()?.to_owned(),
            pinned: value["pinned"] == true,
            key: value["key"].as_str().map(str::to_owned),
            steps: value["step_count"].as_u64()?,
            prompts: value["prompt_count"].as_u64().unwrap_or(0),
            asks: value["prompts"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|p| {
                    Some((
                        crate::app::text_safe::clean(p["name"].as_str()?),
                        p["kind"].as_str()?.to_owned(),
                    ))
                })
                .collect(),
            in_project: value["place"] == "project",
            revision: value["revision"].as_str()?.to_owned(),
            needs_review: value["needs_review"] == true,
        })
    }

    pub(super) fn section(&self) -> Section {
        if self.pinned {
            Section::Pinned
        } else if self.in_project {
            Section::Project
        } else {
            Section::Mac
        }
    }

    /// The second line of the row: what it asks and how long it is.
    pub(super) fn summary(&self) -> String {
        let steps = if self.steps == 1 {
            "1 step".to_owned()
        } else {
            format!("{} steps", self.steps)
        };
        match self.asking() {
            Some(asking) => format!("{asking}. {steps}"),
            None => steps,
        }
    }

    /// What it asks, in a sentence (`None` when it asks nothing): the names of its values, "to
    /// confirm" for a yes or no alone, and a word on what Seyal does for a place that may be
    /// production.
    fn asking(&self) -> Option<String> {
        if self.prompts == 0 {
            return None;
        }
        if self.asks.is_empty() {
            return Some(if self.prompts == 1 {
                "Asks for 1 value".to_owned()
            } else {
                format!("Asks for {} values", self.prompts)
            });
        }
        if self.asks.iter().all(|(_, kind)| kind == "yes_no") {
            return Some("Asks to confirm".to_owned());
        }
        let names: Vec<&str> = self.asks.iter().map(|(name, _)| name.as_str()).collect();
        let list = match names.as_slice() {
            [one] => (*one).to_owned(),
            [init @ .., last] => format!("{} and {last}", init.join(", ")),
            [] => String::new(),
        };
        let place = |kind: &str| matches!(kind, "server" | "cluster" | "pod");
        let mut line = format!("Asks for {list}");
        if self.asks.iter().all(|(_, kind)| place(kind)) {
            line.push_str(", from lists");
        }
        if self
            .asks
            .iter()
            .any(|(_, kind)| matches!(kind.as_str(), "server" | "cluster"))
        {
            line.push_str(". Seyal asks again on prod");
        }
        Some(line)
    }

    /// Whether Return may run it at once: it asks nothing and nobody has to look at it first.
    pub(super) fn runs_at_once(&self) -> bool {
        self.prompts == 0 && !self.needs_review
    }

    /// The parameters that name it to every `workflow.*` action.
    pub(super) fn selector(&self) -> Value {
        let mut value = serde_json::json!({"id": self.id});
        if let Some(project) = &self.project {
            value["project"] = Value::String(project.clone());
        }
        value
    }
}

/// One line of the list: a section header or the item at this index.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Line {
    Header(Section),
    Row(usize),
}

/// The lines of `items` (already in Core's order), a header before each section that has some.
pub(super) fn lines(items: &[Item]) -> Vec<Line> {
    let mut out = Vec::with_capacity(items.len() + 3);
    let mut last = None;
    for (index, item) in items.iter().enumerate() {
        let section = item.section();
        if last != Some(section) {
            out.push(Line::Header(section));
            last = Some(section);
        }
        out.push(Line::Row(index));
    }
    out
}

/// The same workflow with its pin turned over, as the source `workflow.save` takes: only the
/// top-level `pinned` line changes, so comments and unknown fields stay.
pub(super) fn with_pin(source: &str, pinned: bool) -> String {
    let line = format!("pinned = {pinned}");
    let mut out = Vec::new();
    let mut done = false;
    let mut in_table = false;
    for row in source.lines() {
        let trimmed = row.trim_start();
        if trimmed.starts_with('[') {
            in_table = true;
        }
        if !in_table
            && !done
            && trimmed.starts_with("pinned")
            && trimmed[6..].trim_start().starts_with('=')
        {
            out.push(line.clone());
            done = true;
            continue;
        }
        out.push(row.to_owned());
    }
    if !done {
        // Before the first table, after the top-level fields.
        let at = out
            .iter()
            .position(|row| row.trim_start().starts_with('['))
            .unwrap_or(out.len());
        out.insert(at, line);
    }
    let mut text = out.join("\n");
    if source.ends_with('\n') {
        text.push('\n');
    }
    text
}

/// When a workflow last ran, as the list says it: today with the time, Yesterday, the weekday
/// within the last week, else the date. `zone` is the local zone's offset east of UTC, in seconds.
pub(super) fn last_run_words(now_ms: u64, then_ms: u64, zone: i64) -> Option<String> {
    if then_ms == 0 {
        return None;
    }
    let (now, then) = (stamp_at(now_ms, zone), stamp_at(then_ms, zone));
    Some(match now.day - then.day {
        ..=0 => format!("Last run today, {}", then.clock()),
        1 => "Last run yesterday".to_owned(),
        2..=6 => {
            const DAYS: [&str; 7] = [
                "Thursday",
                "Friday",
                "Saturday",
                "Sunday",
                "Monday",
                "Tuesday",
                "Wednesday",
            ];
            format!("Last run {}", DAYS[then.day.rem_euclid(7) as usize])
        }
        _ => format!("Last run {}", then.date()),
    })
}

/// The zone of the person's clock at `ms`.
pub(super) fn zone_now(ms: u64) -> i64 {
    zone_offset(ms).unwrap_or(0)
}

/// The name of a project folder: its last part.
pub(super) fn project_name(path: &str) -> String {
    std::path::Path::new(path)
        .file_name()
        .and_then(|name| name.to_str())
        .map_or_else(String::new, crate::app::text_safe::clean)
}
