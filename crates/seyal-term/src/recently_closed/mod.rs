//! A Recently Closed query and the service's description of what each close can bring back.

use serde_json::{Value, json};
use std::time::{Duration, Instant};

use crate::app::{palette, text_safe};

pub(in crate::app) const LIST: &str = "closed.list";
pub(in crate::app) const REOPEN: &str = "closed.reopen";
pub(in crate::app) const REOPEN_LAST: &str = "closed.reopen_last";

const MAX_ITEMS: usize = 128;

#[derive(Clone, Debug)]
pub(in crate::app) enum RecentlyClosed {
    Loading,
    Failed(String),
    Ready(Vec<Item>),
}

#[derive(Clone, Debug)]
pub(in crate::app) struct Item {
    id: String,
    title: String,
    subtitle: String,
    restore: &'static str,
    icon: &'static str,
    live_until: Option<Instant>,
    sessions: Vec<String>,
    reconnect: bool,
    unavailable: Option<String>,
}

fn age(milliseconds: u64) -> String {
    let minutes = milliseconds / 60_000;
    match minutes {
        0 => "Closed just now".into(),
        1 => "Closed 1 minute ago".into(),
        2..60 => format!("Closed {minutes} minutes ago"),
        60..120 => "Closed 1 hour ago".into(),
        120..1440 => format!("Closed {} hours ago", minutes / 60),
        1440..2880 => "Closed yesterday".into(),
        _ => format!("Closed {} days ago", minutes / 1440),
    }
}

fn text(value: &Value) -> Option<String> {
    value
        .as_str()
        .map(|word| {
            let clean = text_safe::clean(word);
            let one_line = clean.split_whitespace().collect::<Vec<_>>().join(" ");
            one_line.chars().take(512).collect::<String>()
        })
        .filter(|word| !word.is_empty())
}

impl Item {
    fn from_value(value: &Value, now_ms: u64) -> Option<Self> {
        let id = value["id"]
            .as_str()
            .map(str::to_owned)
            .or_else(|| value["id"].as_u64().map(|id| id.to_string()))?;
        let pane = &value["panes"][0];
        let pane_count = value["pane_count"].as_u64().unwrap_or(1);
        let reconnect = value["reconnect_required"] == true || value["restore"] == "connects again";
        let restore = value["restore"].as_str();
        let (restore, icon) = match restore {
            Some("as it was") => ("Comes back as it was", "terminal"),
            Some("its conversation") => ("Continues its conversation", "agent"),
            Some("connects again") => ("Connects again", "host"),
            Some("its layout") if reconnect => ("Restores layout and reconnects", "layout"),
            Some("its layout") => ("Restores its layout", "layout"),
            Some("same layout, new shells") => ("Same layout, new shells", "layout"),
            Some("a new shell") if pane_count > 1 => ("Same layout, new shells", "layout"),
            Some("a new shell") if pane["cwd"].is_string() => {
                ("New shell in the same folder", "terminal")
            }
            Some("a new shell") => ("New shell", "terminal"),
            _ => ("Restore unavailable", "terminal"),
        };
        let qualifier = if pane_count > 1 {
            Some(format!("{pane_count} panes"))
        } else {
            text(&pane["saved_host_label"])
                .or_else(|| text(&pane["agent_name"]))
                .or_else(|| text(&pane["cwd"]))
        };
        let age = value["closed_at_ms"]
            .as_u64()
            .map(|at| age(now_ms.saturating_sub(at)));
        let subtitle = [qualifier, age]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join(" · ");
        let unavailable = text(&value["unavailable"])
            .or_else(|| text(&value["reason"]))
            .or_else(|| {
                (value["available"] == false || restore == "Restore unavailable")
                    .then(|| "This item can’t be brought back right now.".to_owned())
            });
        Some(Self {
            id,
            title: text(&value["name"]).unwrap_or_else(|| {
                if value["kind"] == "tab" {
                    "Tab".into()
                } else {
                    "Pane".into()
                }
            }),
            subtitle,
            restore,
            icon,
            live_until: value["live_remaining_secs"]
                .as_u64()
                .filter(|secs| *secs > 0)
                .and_then(|secs| Instant::now().checked_add(Duration::from_secs(secs))),
            sessions: value["panes"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|pane| pane["session"].as_str().map(str::to_owned))
                .collect(),
            reconnect,
            unavailable,
        })
    }
}

impl RecentlyClosed {
    pub(in crate::app) fn from_reply(reply: Value, now_ms: u64) -> Self {
        let Some(values) = reply["items"].as_array() else {
            return Self::Failed(
                text(&reply["error"]["message"])
                    .or_else(|| text(&reply["error"]))
                    .unwrap_or_else(|| "Open Recently Closed again to retry.".into()),
            );
        };
        Self::Ready(
            values
                .iter()
                .take(MAX_ITEMS)
                .filter_map(|value| Item::from_value(value, now_ms))
                .collect(),
        )
    }

    pub(in crate::app) fn rows(&self, query: &str) -> Vec<Value> {
        let Self::Ready(items) = self else {
            return Vec::new();
        };
        let query = palette::normalize(query);
        let matches = |item: &&Item| {
            let words = palette::normalize(&format!(
                "{} {} {}",
                item.title, item.subtitle, item.restore
            ));
            query.split_whitespace().all(|word| words.contains(word))
        };
        let live = items
            .iter()
            .filter(matches)
            .filter(|item| item.live_until.is_some());
        let now = Instant::now();
        let section = self
            .deadline()
            .map_or_else(String::new, |deadline| live_section(deadline, now));
        let ended = items
            .iter()
            .filter(matches)
            .filter(|item| item.live_until.is_none());
        live.map(|item| (item, section.as_str()))
            .chain(ended.map(|item| (item, "Ended")))
            .map(|(item, section)| Self::row(item, section))
            .collect()
    }

    fn row(item: &Item, section: &str) -> Value {
        json!({
            "closed_row": true,
            "name": item.id,
            "title": item.title,
            "description": item.subtitle,
            "section": section,
            "badge": item.unavailable.is_none().then_some(item.restore),
            "icon": item.icon,
            "available": item.unavailable.is_none(),
            "reason": item.unavailable,
            "reconnect": item.reconnect,
            "closed_live": item.live_until.is_some(),
        })
    }

    pub(in crate::app) fn showing_live_session(&self, id: &str) -> bool {
        let Self::Ready(items) = self else {
            return false;
        };
        items
            .iter()
            .any(|item| item.live_until.is_some() && item.sessions.iter().any(|sid| sid == id))
    }

    fn deadline(&self) -> Option<Instant> {
        let Self::Ready(items) = self else {
            return None;
        };
        items.iter().filter_map(|item| item.live_until).min()
    }

    pub(in crate::app) fn announcement(&self) -> Option<String> {
        if matches!(self, Self::Ready(items) if !items.is_empty()) {
            return None;
        }
        let (title, detail) = self.empty("");
        Some(if detail.is_empty() {
            title
        } else {
            format!("{title}. {detail}")
        })
    }

    fn reopen_choices(&self) -> impl Iterator<Item = Value> + '_ {
        let items = match self {
            Self::Ready(items) => items.as_slice(),
            _ => &[],
        };
        items.iter().map(|item| Self::row(item, ""))
    }

    pub(in crate::app) fn empty(&self, query: &str) -> (String, String) {
        match self {
            Self::Loading => ("Loading Recently Closed…".into(), String::new()),
            Self::Failed(reason) => ("Couldn’t load Recently Closed".into(), reason.clone()),
            Self::Ready(items) if items.is_empty() => {
                ("No recently closed tabs or panes".into(), String::new())
            }
            Self::Ready(_) => (
                format!("No closed items match “{}”", query.trim()),
                "Check the spelling, or try fewer words.".into(),
            ),
        }
    }

    pub(in crate::app) fn action(&self, row: &Value) -> Option<Value> {
        let Self::Ready(items) = self else {
            return None;
        };
        let id = row["name"].as_str()?;
        items
            .iter()
            .find(|item| item.id == id && item.unavailable.is_none())?;
        Some(json!({"id": id}))
    }
}

fn live_section(deadline: Instant, now: Instant) -> String {
    let secs = deadline
        .saturating_duration_since(now)
        .as_millis()
        .div_ceil(1000);
    let unit = if secs == 1 { "second" } else { "seconds" };
    format!("Still running, {secs} {unit} left")
}

pub(in crate::app) mod draw;
mod flow;
pub(in crate::app) use flow::reopen_last;
#[cfg(feature = "embedded")]
pub(in crate::app) mod scenes;
#[cfg(test)]
mod tests;
