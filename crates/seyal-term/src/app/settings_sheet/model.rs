//! The settings window's view of Core's registry. Everything here is read from `settings.list`
//! rows (value, default, portable flag and the `presentation` object); the window holds no list of
//! settings, sections, labels or ranges of its own.

use serde_json::Value;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::app) enum Ctl {
    Toggle,
    Segmented,
    Select,
    Stepper,
    Swatch,
    Font,
    Text,
    /// A record the program writes: shown as text, never edited or reset.
    ReadOnly,
}

impl Ctl {
    fn parse(name: &str) -> Self {
        match name {
            "toggle" => Self::Toggle,
            "segmented" => Self::Segmented,
            "select" => Self::Select,
            "stepper" => Self::Stepper,
            "swatch" => Self::Swatch,
            "font" => Self::Font,
            "readonly" => Self::ReadOnly,
            _ => Self::Text,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(in crate::app) struct Setting {
    pub key: String,
    pub value: Value,
    pub default: Value,
    pub changed: bool,
    /// Saved to the TOML config file when changed from here.
    pub portable: bool,
    /// A consent key: turning it on needs an explicit confirmation.
    pub consent: bool,
    pub label: String,
    pub help: String,
    /// What turning a consent setting on means, in plain words (may be empty).
    pub consequence: String,
    pub ctl: Ctl,
    pub options: Vec<(Value, String)>,
    pub unit: String,
    pub section: String,
    pub section_label: String,
    pub section_order: usize,
    pub order: usize,
    pub group: Option<(String, String, String)>,
    pub range: Option<(i64, i64)>,
}

impl Setting {
    /// The key as written in the config file: `[section] name`.
    pub(super) fn file_name(&self) -> String {
        match self.key.split_once('.') {
            Some((section, name)) => format!("[{section}] {name}"),
            None => self.key.clone(),
        }
    }

    /// The key's prefix, which groups the Advanced section.
    pub(super) fn prefix(&self) -> &str {
        self.key.split('.').next().unwrap_or("")
    }

    /// The value for a closed select: a value no option matches (set in the config file, say) is
    /// shown as it is, marked Custom.
    pub(super) fn display_value(&self) -> String {
        let shown = self.display(&self.value);
        if self.ctl == Ctl::Select
            && !self.options.is_empty()
            && !self.options.iter().any(|(v, _)| *v == self.value)
        {
            format!("Custom: {shown}")
        } else {
            shown
        }
    }

    /// The value as a person reads it: an option's label, a number with its unit, or the text.
    pub(super) fn display(&self, value: &Value) -> String {
        if let Some((_, label)) = self.options.iter().find(|(v, _)| v == value) {
            return label.clone();
        }
        match value {
            Value::Bool(true) => "On".into(),
            Value::Bool(false) => "Off".into(),
            Value::Number(n) if self.unit.is_empty() => n.to_string(),
            Value::Number(n) if self.unit == "%" => format!("{n}%"),
            Value::Number(n) => format!("{n} {}", self.unit),
            Value::String(s) if s.is_empty() => "Default".into(),
            Value::String(s) => s.clone(),
            other => other.to_string(),
        }
    }
}

/// The heading over a group of Advanced settings, in words: the key's first part.
pub(super) fn topic_title(prefix: &str) -> String {
    match prefix {
        "activity" => "Background activity",
        "agent" | "agents" => "Agents",
        "browser" => "Agent browser",
        "confirm" => "Confirmations",
        "core" => "Background service",
        "integrations" => "Agent tools",
        "jobs" => "Jobs",
        "keys" => "Keyboard",
        "layout" | "mux" => "Panes and layout",
        "mcp" => "Tool server",
        "notify" => "Alerts",
        "palette" => "Command palette",
        "quit" => "Quitting",
        "remote" => "Remote hosts",
        "shell" => "Shell",
        "term" | "terminal" => "Terminal",
        "timeline" => "History",
        "ui" => "Interface",
        "update" => "Updates",
        "clipboard" => "Clipboard",
        other => {
            let mut c = other.chars();
            return c
                .next()
                .map(|f| f.to_uppercase().chain(c).collect())
                .unwrap_or_default();
        }
    }
    .to_owned()
}

/// Settings of one section, as the rows the window draws.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Row {
    pub title: String,
    pub help: String,
    /// Indexes into the model's settings; several for a grouped row.
    pub members: Vec<usize>,
}

#[derive(Clone, Debug, PartialEq)]
pub(super) enum Item {
    Heading(String),
    Row(Row),
    /// A key chord and the action it runs (Keyboard section, read only).
    Binding(String, String),
    /// A line of plain text under the rows.
    Note(String),
}

#[derive(Clone, Debug, Default)]
pub(in crate::app) struct Model {
    pub settings: Vec<Setting>,
}

/// `(id, label)` of every section that has settings, in Core's order.
pub(super) type Section = (String, String);

impl Model {
    pub(super) fn parse(rows: &Value) -> Self {
        let mut settings: Vec<Setting> = rows
            .as_array()
            .into_iter()
            .flatten()
            .filter(|row| row["presentation"]["file_only"] != true)
            .filter_map(parse_setting)
            .collect();
        settings.sort_by_key(|s| (s.section_order, s.order, s.key.clone()));
        Self { settings }
    }

    pub(super) fn get(&self, key: &str) -> Option<&Setting> {
        self.settings.iter().find(|s| s.key == key)
    }

    pub(super) fn sections(&self) -> Vec<Section> {
        let mut out: Vec<(usize, Section)> = Vec::new();
        for s in &self.settings {
            if !out.iter().any(|(_, (id, _))| *id == s.section) {
                out.push((
                    s.section_order,
                    (s.section.clone(), s.section_label.clone()),
                ));
            }
        }
        out.sort_by_key(|(order, _)| *order);
        out.into_iter().map(|(_, s)| s).collect()
    }

    /// Rows of a section. Advanced is grouped under a heading per key prefix.
    pub(super) fn section_items(&self, section: &str) -> Vec<Item> {
        let members: Vec<usize> = (0..self.settings.len())
            .filter(|&i| self.settings[i].section == section)
            .collect();
        if section == "advanced" {
            let mut members = members;
            members.sort_by_cached_key(|&i| {
                let s = &self.settings[i];
                (topic_title(s.prefix()), s.key.clone())
            });
            let mut items = Vec::new();
            let mut last = String::new();
            for i in members {
                let s = &self.settings[i];
                let topic = topic_title(s.prefix());
                if topic != last {
                    items.push(Item::Heading(topic.clone()));
                    last = topic;
                }
                items.push(Item::Row(self.single(i)));
            }
            return items;
        }
        self.rows_of(&members).into_iter().map(Item::Row).collect()
    }

    /// Rows for search results given in rank order; a grouped row appears once, at its best match.
    pub(super) fn result_rows(&self, keys: &[String]) -> Vec<Row> {
        let members: Vec<usize> = keys
            .iter()
            .filter_map(|k| self.settings.iter().position(|s| &s.key == k))
            .collect();
        self.rows_of(&members)
    }

    fn single(&self, i: usize) -> Row {
        let s = &self.settings[i];
        Row {
            title: s.label.clone(),
            help: s.help.clone(),
            members: vec![i],
        }
    }

    /// Rows in the given order; settings of one group collapse into the row of its first member.
    fn rows_of(&self, members: &[usize]) -> Vec<Row> {
        let mut rows: Vec<Row> = Vec::new();
        for &i in members {
            match &self.settings[i].group {
                Some((id, title, help)) => {
                    if rows.iter().any(|r| {
                        r.members.first().is_some_and(|&m| {
                            self.settings[m].group.as_ref().map(|g| &g.0) == Some(id)
                        })
                    }) {
                        continue;
                    }
                    let mut all: Vec<usize> = (0..self.settings.len())
                        .filter(|&j| self.settings[j].group.as_ref().map(|g| &g.0) == Some(id))
                        .collect();
                    all.sort_by_key(|&j| self.settings[j].order);
                    rows.push(Row {
                        title: title.clone(),
                        help: help.clone(),
                        members: all,
                    });
                }
                None => rows.push(self.single(i)),
            }
        }
        rows
    }
}

fn parse_setting(row: &Value) -> Option<Setting> {
    let p = &row["presentation"];
    let int_range = row["type"]["int"]
        .as_array()
        .and_then(|a| Some((a.first()?.as_i64()?, a.get(1)?.as_i64()?)));
    let options = p["options"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|o| Some((o["value"].clone(), o["label"].as_str()?.to_owned())))
        .collect();
    let group = p["group"].as_object().map(|g| {
        (
            g["id"].as_str().unwrap_or("").to_owned(),
            g["label"].as_str().unwrap_or("").to_owned(),
            g["help"].as_str().unwrap_or("").to_owned(),
        )
    });
    Some(Setting {
        key: row["key"].as_str()?.to_owned(),
        value: row["value"].clone(),
        default: row["default"].clone(),
        changed: row["changed"] == true,
        portable: row["portable"] == true,
        consent: p["consent"] == true,
        label: p["label"].as_str()?.to_owned(),
        help: p["help"].as_str().unwrap_or("").to_owned(),
        consequence: p["consequence"].as_str().unwrap_or("").to_owned(),
        ctl: Ctl::parse(p["control"].as_str()?),
        options,
        unit: p["unit"].as_str().unwrap_or("").to_owned(),
        section: p["section"].as_str()?.to_owned(),
        section_label: p["section_label"].as_str().unwrap_or("").to_owned(),
        section_order: p["section_order"].as_u64().unwrap_or(99) as usize,
        order: p["order"].as_u64().unwrap_or(9999) as usize,
        group,
        range: int_range,
    })
}
