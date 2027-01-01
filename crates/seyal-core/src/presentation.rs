//! How an action is presented to a person: display title, one-line description, group,
//! visibility and keywords. ADR-0002: presentation is data owned by Core's registry, so the
//! palette, `seyalctl` and MCP read the same answer and no client hardcodes names.
//!
//! Three layers, later wins per field:
//! 1. the shipped catalogue (`action_catalogue.toml`, a documented default);
//! 2. a title generated from the id for an action the catalogue does not list (the last id part is
//!    read as the verb, which is wrong for a noun tail, so those are listed in the catalogue);
//! 3. the user's `[actions."<id>"]` tables in `config.toml` (any of `title`, `description`,
//!    `group`, `visibility`, `keywords`).
//!
//! A bad user entry is ignored, never fatal; the default stays.

use std::{
    collections::BTreeMap,
    path::PathBuf,
    sync::{Arc, LazyLock, Mutex},
    time::SystemTime,
};

use serde_json::{Value, json};
use toml::de::{DeTable, DeValue};

use crate::{runtime::ActionSpec, sync::LockExt};

/// The `config.toml` table that holds per-action overrides.
pub(crate) const USER_TABLE: &str = "actions";
const CATALOGUE: &str = include_str!("action_catalogue.toml");
pub(crate) const VISIBILITIES: [&str; 3] = ["primary", "advanced", "automation"];
const MAX_TITLE: usize = 80;
const MAX_DESCRIPTION: usize = 200;
const MAX_GROUP: usize = 40;
const MAX_KEYWORDS: usize = 16;

/// What approving the action does, in plain words, for the approval card. Only the actions people
/// are commonly asked to approve are listed; the rest fall back to the first sentence of the
/// registry description (`approval_summary`). Not user-overridable: it is Seyal's own statement of
/// what a decision means.
const APPROVAL_SUMMARIES: &[(&str, &str)] = &[
    ("pane.close", "Close a pane and the program running in it."),
    ("pane.close_others", "Close every other pane in this tab."),
    ("pane.terminate", "Stop the program in a pane and close it."),
    ("tab.close", "Close a tab and every pane in it."),
    (
        "tab.close_others",
        "Close every other tab in this workspace.",
    ),
    ("workspace.close", "Close a workspace and everything in it."),
    ("session.close", "End a shell session."),
    (
        "session.send_text",
        "Type text into a session, as if you had typed it.",
    ),
    (
        "session.type_text",
        "Type text into a session, as if you had typed it.",
    ),
    (
        "session.send_key",
        "Press a key in a session, as if you had pressed it.",
    ),
    (
        "pane.broadcast_text",
        "Type the same text into several panes.",
    ),
    (
        "pane.new",
        "Open a new terminal pane, which can run a program.",
    ),
    (
        "agent.start",
        "Start an agent that runs a program on this computer.",
    ),
    (
        "schedule.add",
        "Run an action on a timetable, even when you are away.",
    ),
    (
        "plugin.activate",
        "Turn on a plugin so it can run its commands.",
    ),
    (
        "clipboard.request",
        "Let a program read or write your clipboard.",
    ),
    (
        "checkpoint.restore",
        "Put files back to how they were at a checkpoint.",
    ),
    ("publish.push", "Send your commits to a remote repository."),
    ("publish.commit", "Record your changes as a commit."),
    ("remote.exec", "Run a command on a remote machine."),
    ("job.start", "Start a command as a background job."),
];

/// The plain-language statement of what approving `action` does: the table above, else the first
/// sentence of the registry `description`.
pub(crate) fn approval_summary(action: &str, description: &str) -> String {
    if let Some((_, text)) = APPROVAL_SUMMARIES.iter().find(|(id, _)| *id == action) {
        return (*text).to_owned();
    }
    let end = description
        .char_indices()
        .find(|(i, c)| {
            matches!(c, '.' | ';')
                && description[i + 1..]
                    .chars()
                    .next()
                    .is_none_or(|n| n.is_whitespace())
        })
        .map_or(description.len(), |(i, _)| i + 1);
    let first = description[..end].trim();
    let first = first.strip_suffix(';').unwrap_or(first);
    let first = first.trim_end();
    if first.ends_with('.') || end == description.len() {
        first.to_owned()
    } else {
        format!("{first}.")
    }
}

/// The fields of one entry; absent fields keep the layer below.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Fields {
    title: Option<String>,
    description: Option<String>,
    group: Option<String>,
    visibility: Option<String>,
    keywords: Vec<String>,
    popular: Option<bool>,
    form: Option<String>,
    fields: Vec<String>,
    require: Vec<String>,
    preset: Option<serde_json::Map<String, Value>>,
    variants: Vec<Variant>,
    submit: Option<String>,
    consequence: Option<String>,
    labels: Option<serde_json::Map<String, Value>>,
    hints: Option<serde_json::Map<String, Value>>,
    rows: Vec<RowEntry>,
    settings_home: Option<String>,
    palette_destination: Option<String>,
}

/// A second palette row for the same action with some parameters decided ("Split Pane Down").
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Variant {
    pub title: String,
    pub description: String,
    pub preset: serde_json::Map<String, Value>,
}

/// What a row of one kind can do with this action: an entry of the ⌘K row menu. The row's own
/// identity fills the action's parameter that refers to `kind`; `preset` decides others.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RowEntry {
    pub kind: String,
    /// Place in the menu, lowest first.
    pub rank: i64,
    pub title: String,
    pub description: String,
    pub preset: serde_json::Map<String, Value>,
}

/// What a palette or sidebar row can stand for; each is also a reference `kind` of a parameter.
pub(crate) const ROW_KINDS: [&str; 6] = ["layout", "agent", "tab", "pane", "workspace", "host"];

/// A fully resolved presentation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Presentation {
    pub title: String,
    pub description: String,
    pub group: String,
    pub visibility: String,
    pub keywords: Vec<String>,
    /// Offered as a starting point when the palette has no history to show.
    pub popular: bool,
    /// `run`: a client fills every reference from the current context and runs without asking;
    /// `ask`: it shows a form. Absent: required parameters are asked, optional ones are not.
    pub form: Option<String>,
    /// Optional parameters worth asking, beyond the required ones.
    pub fields: Vec<String>,
    /// Parameters the form must ask although the registry marks them optional.
    pub require: Vec<String>,
    /// Parameter values this row decides (`dir = "right"` for Split Pane).
    pub preset: Option<serde_json::Map<String, Value>>,
    /// Extra rows for the same action with other values decided.
    pub variants: Vec<Variant>,
    /// The verb on the form's primary button ("Add Host"). Shipped words only.
    pub submit: Option<String>,
    /// What confirming does, in a sentence for the confirmation card. Shipped words only.
    pub consequence: Option<String>,
    /// Form labels and placeholders by parameter name, where the generated ones read poorly.
    pub labels: Option<serde_json::Map<String, Value>>,
    pub hints: Option<serde_json::Map<String, Value>>,
    /// The entries of the ⌘K menu of a row of some kind, in menu order. Shipped words only.
    pub rows: Vec<RowEntry>,
    /// Where the Settings window now offers this command: `section:Card title` (the section id
    /// and the heading of the card that holds it). Absent: the command has no home there.
    pub settings_home: Option<String>,
    /// Where a former palette command lives during its transition release.
    pub palette_destination: Option<String>,
    /// Position in the catalogue (unlisted actions sort after every listed one).
    pub order: usize,
    /// False when the action came from the generated fallback.
    pub listed: bool,
}

/// Parameter names of a TOML array (at most eight, each short).
fn names(v: Option<&DeValue<'_>>) -> Vec<String> {
    match v {
        Some(DeValue::Array(a)) => a
            .iter()
            .filter_map(|n| match n.get_ref() {
                DeValue::String(s) if !s.is_empty() && s.len() <= 40 => Some(s.to_string()),
                _ => None,
            })
            .take(8)
            .collect(),
        _ => Vec::new(),
    }
}

/// A table of scalar parameter values as JSON; anything else makes the whole value invalid.
fn preset_of(v: &DeValue<'_>) -> Option<serde_json::Map<String, Value>> {
    let DeValue::Table(t) = v else { return None };
    let mut out = serde_json::Map::new();
    for (k, v) in t.iter() {
        let value = match v.get_ref() {
            DeValue::String(s) => json!(s.as_ref()),
            DeValue::Boolean(b) => json!(b),
            DeValue::Integer(i) => json!(i.to_string().parse::<i64>().ok()?),
            _ => return None,
        };
        out.insert(k.get_ref().as_ref().to_owned(), value);
    }
    (!out.is_empty() && out.len() <= 6).then_some(out)
}

fn entries_of(table: &DeTable<'_>) -> Vec<(String, Fields)> {
    let text = |v: &DeValue<'_>, max: usize| match v {
        DeValue::String(s) if !s.trim().is_empty() && s.chars().count() <= max => {
            Some(s.trim().to_owned())
        }
        _ => None,
    };
    let mut out = Vec::new();
    for (id, value) in table.iter() {
        let DeValue::Table(t) = value.get_ref() else {
            continue;
        };
        let get = |k: &str| t.get(k).map(|v| v.get_ref());
        let mut f = Fields {
            title: get("title").and_then(|v| text(v, MAX_TITLE)),
            description: get("description").and_then(|v| text(v, MAX_DESCRIPTION)),
            group: get("group").and_then(|v| text(v, MAX_GROUP)),
            visibility: get("visibility")
                .and_then(|v| text(v, 16))
                .filter(|v| VISIBILITIES.contains(&v.as_str())),
            keywords: Vec::new(),
            popular: match get("popular") {
                Some(DeValue::Boolean(b)) => Some(*b),
                _ => None,
            },
            form: get("form")
                .and_then(|v| text(v, 8))
                .filter(|v| matches!(v.as_str(), "run" | "ask")),
            fields: names(get("fields")),
            require: names(get("require")),
            preset: get("preset").and_then(preset_of),
            submit: get("submit").and_then(|v| text(v, 24)),
            consequence: get("consequence").and_then(|v| text(v, 240)),
            labels: get("labels").and_then(preset_of),
            hints: get("hints").and_then(preset_of),
            rows: match get("row") {
                Some(DeValue::Array(a)) => a
                    .iter()
                    .filter_map(|v| match v.get_ref() {
                        DeValue::Table(t) => {
                            let word = |k: &str, max: usize| match t.get(k)?.get_ref() {
                                DeValue::String(s) if !s.trim().is_empty() && s.len() <= max => {
                                    Some(s.trim().to_owned())
                                }
                                _ => None,
                            };
                            let kind =
                                word("kind", 16).filter(|k| ROW_KINDS.contains(&k.as_str()))?;
                            Some(RowEntry {
                                kind,
                                rank: match t.get("rank").map(|r| r.get_ref()) {
                                    Some(DeValue::Integer(i)) => {
                                        i.to_string().parse().unwrap_or(i64::MAX)
                                    }
                                    _ => i64::MAX,
                                },
                                title: word("title", 40)?,
                                description: word("description", MAX_DESCRIPTION)
                                    .unwrap_or_default(),
                                preset: match t.get("preset") {
                                    Some(p) => preset_of(p.get_ref())?,
                                    None => serde_json::Map::new(),
                                },
                            })
                        }
                        _ => None,
                    })
                    .take(4)
                    .collect(),
                _ => Vec::new(),
            },
            settings_home: get("settings_home").and_then(|v| text(v, 64)).filter(|v| {
                v.split_once(':')
                    .is_some_and(|(a, b)| !a.is_empty() && !b.is_empty())
            }),
            palette_destination: get("palette_destination").and_then(|v| text(v, 120)),
            variants: match get("variants") {
                Some(DeValue::Array(a)) => a
                    .iter()
                    .filter_map(|v| match v.get_ref() {
                        DeValue::Table(t) => Some(Variant {
                            title: match t.get("title")?.get_ref() {
                                DeValue::String(s) if !s.trim().is_empty() => s.trim().to_owned(),
                                _ => return None,
                            },
                            description: match t.get("description").map(|d| d.get_ref()) {
                                Some(DeValue::String(s)) => s.trim().to_owned(),
                                _ => String::new(),
                            },
                            preset: match t.get("preset") {
                                Some(preset) => preset_of(preset.get_ref())?,
                                None => serde_json::Map::new(),
                            },
                        }),
                        _ => None,
                    })
                    .take(4)
                    .collect(),
                _ => Vec::new(),
            },
        };
        if let Some(DeValue::Array(a)) = get("keywords") {
            f.keywords = a
                .iter()
                .filter_map(|k| text(k.get_ref(), 40))
                .map(|k| k.to_lowercase())
                .take(MAX_KEYWORDS)
                .collect();
        }
        out.push((id.get_ref().as_ref().to_owned(), f));
    }
    out
}

struct Catalogue {
    by_id: BTreeMap<String, (usize, Fields)>,
}

static DEFAULT: LazyLock<Catalogue> = LazyLock::new(|| {
    let entries = DeTable::parse(CATALOGUE)
        .map(|doc| entries_of(doc.get_ref()))
        .unwrap_or_default();
    Catalogue {
        by_id: entries
            .into_iter()
            .enumerate()
            .map(|(i, (id, f))| (id, (i, f)))
            .collect(),
    }
});

/// The ids the shipped catalogue lists, in catalogue order.
#[cfg(test)]
pub(crate) fn catalogue_ids() -> Vec<String> {
    let mut v: Vec<_> = DEFAULT.by_id.iter().collect();
    v.sort_by_key(|(_, (i, _))| *i);
    v.into_iter().map(|(id, _)| id.clone()).collect()
}

type UserEntries = Arc<BTreeMap<String, Fields>>;
type UserCache = Option<(PathBuf, SystemTime, u64, UserEntries)>;
static USER: Mutex<UserCache> = Mutex::new(None);

/// The user's overrides, re-read only when the config file changes.
pub(crate) fn user_overrides() -> UserEntries {
    let Some(path) = crate::userconfig::path() else {
        return Arc::default();
    };
    let Ok(meta) = std::fs::metadata(&path) else {
        *USER.locked() = None;
        return Arc::default();
    };
    let stamp = (
        meta.modified().unwrap_or(SystemTime::UNIX_EPOCH),
        meta.len(),
    );
    if let Some((p, m, l, entries)) = &*USER.locked()
        && *p == path
        && (*m, *l) == stamp
    {
        return entries.clone();
    }
    let entries: UserEntries = Arc::new(read_user_file(&path, meta.len()));
    *USER.locked() = Some((path, stamp.0, stamp.1, entries.clone()));
    entries
}

fn read_user_file(path: &std::path::Path, len: u64) -> BTreeMap<String, Fields> {
    if len > crate::workspace::config::MAX_BYTES as u64 {
        return BTreeMap::new();
    }
    std::fs::read_to_string(path)
        .map(|text| user_entries(&text))
        .unwrap_or_default()
}

/// The `[actions."<id>"]` tables of config text; empty when the file does not parse.
pub(crate) fn user_entries(text: &str) -> BTreeMap<String, Fields> {
    let Ok(doc) = DeTable::parse(text) else {
        return BTreeMap::new();
    };
    match doc.get_ref().get(USER_TABLE).map(|v| v.get_ref()) {
        Some(DeValue::Table(t)) => entries_of(t).into_iter().collect(),
        _ => BTreeMap::new(),
    }
}

fn sentence_case(s: &str) -> String {
    let mut c = s.chars();
    c.next()
        .map(|f| f.to_uppercase().chain(c).collect())
        .unwrap_or_default()
}

/// A title from an id, reading the last part as the verb: `pane.split_auto` reads "Split auto pane".
pub(crate) fn fallback_title(id: &str) -> String {
    let parts: Vec<&str> = id.split('.').collect();
    let words = |s: &str| s.replace('_', " ");
    let verb = words(parts.last().copied().unwrap_or(id));
    let nouns = parts[..parts.len().saturating_sub(1)]
        .iter()
        .map(|p| words(p))
        .collect::<Vec<_>>()
        .join(" ");
    sentence_case(format!("{verb} {nouns}").trim())
}

fn title_case(s: &str) -> String {
    s.split(['_', ' '])
        .filter(|w| !w.is_empty())
        .map(sentence_case)
        .collect::<Vec<_>>()
        .join(" ")
}

/// The user's list when they gave one, else the shipped one.
fn layered<T: Clone>(own: Option<&Vec<T>>, base: Option<&Vec<T>>) -> Vec<T> {
    own.filter(|v| !v.is_empty())
        .or(base)
        .cloned()
        .unwrap_or_default()
}

/// Combines the layers for `spec`. `user` is the user's override table.
pub(crate) fn resolve(spec: &ActionSpec, user: &BTreeMap<String, Fields>) -> Presentation {
    let listed = DEFAULT.by_id.get(spec.name);
    let (order, base) = listed.map_or((usize::MAX, None), |(i, f)| (*i, Some(f)));
    let pick = |own: Option<&String>, base: Option<&String>, fallback: String| {
        own.or(base).cloned().unwrap_or(fallback)
    };
    // A title or description someone wrote into the config file must not be able to disguise an
    // action that approves, answers or administers: those keep the shipped words.
    let u = user
        .get(spec.name)
        .filter(|_| !matches!(spec.scope, "approve" | "admin"));
    let fallback_visibility = if matches!(spec.scope, "read" | "input") {
        "automation"
    } else {
        "advanced"
    };
    let category = spec.name.split('.').next().unwrap_or("");
    let mut keywords = base.map(|f| f.keywords.clone()).unwrap_or_default();
    keywords.extend(u.map(|f| f.keywords.clone()).unwrap_or_default());
    let mut presentation = Presentation {
        title: pick(
            u.and_then(|f| f.title.as_ref()),
            base.and_then(|f| f.title.as_ref()),
            fallback_title(spec.name),
        ),
        description: pick(
            u.and_then(|f| f.description.as_ref()),
            base.and_then(|f| f.description.as_ref()),
            spec.description.to_owned(),
        ),
        group: pick(
            u.and_then(|f| f.group.as_ref()),
            base.and_then(|f| f.group.as_ref()),
            title_case(category),
        ),
        visibility: pick(
            u.and_then(|f| f.visibility.as_ref()),
            base.and_then(|f| f.visibility.as_ref()),
            fallback_visibility.to_owned(),
        ),
        keywords,
        popular: u
            .and_then(|f| f.popular)
            .or_else(|| base.and_then(|f| f.popular))
            .unwrap_or(false),
        form: u
            .and_then(|f| f.form.clone())
            .or_else(|| base.and_then(|f| f.form.clone())),
        fields: layered(u.map(|f| &f.fields), base.map(|f| &f.fields)),
        require: layered(u.map(|f| &f.require), base.map(|f| &f.require)),
        preset: u
            .and_then(|f| f.preset.clone())
            .or_else(|| base.and_then(|f| f.preset.clone())),
        variants: layered(u.map(|f| &f.variants), base.map(|f| &f.variants)),
        submit: base.and_then(|f| f.submit.clone()),
        consequence: base.and_then(|f| f.consequence.clone()),
        labels: base.and_then(|f| f.labels.clone()),
        hints: base.and_then(|f| f.hints.clone()),
        rows: base.map(|f| f.rows.clone()).unwrap_or_default(),
        settings_home: base.and_then(|f| f.settings_home.clone()),
        // Keep the runnable command when its window controls were explicitly configured.
        palette_destination: if u.is_some_and(|f| {
            f.visibility.is_some()
                || f.form.is_some()
                || f.preset.is_some()
                || !f.fields.is_empty()
                || !f.require.is_empty()
                || !f.variants.is_empty()
        }) {
            None
        } else {
            base.and_then(|f| f.palette_destination.clone())
        },
        order,
        listed: base.is_some(),
    };
    // An action that does nothing on this platform is not offered in the palette.
    if spec.name == "power.keep_awake" && !cfg!(target_os = "macos") {
        presentation.visibility = "automation".to_owned();
    }
    presentation
}

/// The presentation of a plugin's action, which no catalogue lists: a title from its id, the
/// plugin's own description, the group "Plugins", advanced.
pub fn for_plugin(name: &str, description: &str) -> Presentation {
    Presentation {
        title: fallback_title(name.rsplit('.').next().unwrap_or(name)),
        description: description.to_owned(),
        group: "Plugins".into(),
        visibility: "advanced".into(),
        keywords: Vec::new(),
        popular: false,
        form: None,
        fields: Vec::new(),
        require: Vec::new(),
        preset: None,
        variants: Vec::new(),
        submit: None,
        consequence: None,
        labels: None,
        hints: None,
        rows: Vec::new(),
        settings_home: None,
        palette_destination: None,
        order: usize::MAX,
        listed: false,
    }
}

const USER_FIELDS: [&str; 11] = [
    "title",
    "description",
    "group",
    "visibility",
    "keywords",
    "popular",
    "form",
    "fields",
    "require",
    "preset",
    "variants",
];

/// What is wrong with the `[actions]` table of a config file: `(field, byte offset, message)`.
/// Each problem is reported and the entry's good fields still apply.
pub(crate) fn user_problems(table: &DeTable<'_>) -> Vec<(String, usize, String)> {
    let mut out = Vec::new();
    for (id, value) in table.iter() {
        let name = id.get_ref().as_ref();
        let at = id.span().start;
        let field = format!("{USER_TABLE}.{name}");
        if !crate::runtime::ACTIONS.iter().any(|a| a.name == name) {
            out.push((field, at, "no action has this id".into()));
            continue;
        }
        let DeValue::Table(t) = value.get_ref() else {
            out.push((field, at, "expected a table of fields".into()));
            continue;
        };
        for (key, v) in t.iter() {
            let k = key.get_ref().as_ref();
            let here = (format!("{field}.{k}"), key.span().start);
            if !USER_FIELDS.contains(&k) {
                out.push((
                    here.0,
                    here.1,
                    format!("unknown field (use one of {USER_FIELDS:?})"),
                ));
            } else if k == "visibility"
                && !matches!(v.get_ref(), DeValue::String(s) if VISIBILITIES.contains(&s.as_ref()))
            {
                out.push((here.0, here.1, format!("expected one of {VISIBILITIES:?}")));
            } else if matches!(k, "title" | "description" | "group")
                && !matches!(v.get_ref(), DeValue::String(s) if !s.trim().is_empty())
            {
                out.push((here.0, here.1, "expected a non-empty string".into()));
            }
        }
    }
    out
}

/// The presentation of `spec` with the user's current overrides.
pub fn of(spec: &ActionSpec) -> Presentation {
    resolve(spec, &user_overrides())
}

impl Presentation {
    /// The additive `presentation` object of an `actions.list` / `actions.search` row. The
    /// row's `id` is the automation name scripts, `seyalctl` and MCP use. `keywords` appear only
    /// when someone set some, which keeps the full listing small.
    pub fn to_json(&self) -> Value {
        self.to_json_for(None)
    }

    /// As [`Self::to_json`], leaving the description out when it is the same words as the row's
    /// own `description` (`raw`), which the reader already has.
    pub fn to_json_for(&self, raw: Option<&str>) -> Value {
        let mut v = json!({"title": self.title, "group": self.group,
            "visibility": self.visibility});
        if raw != Some(self.description.as_str()) {
            v["description"] = json!(self.description);
        }
        if !self.keywords.is_empty() {
            v["keywords"] = json!(self.keywords);
        }
        if self.popular {
            v["popular"] = json!(true);
        }
        if let Some(form) = &self.form {
            v["form"] = json!(form);
        }
        if !self.fields.is_empty() {
            v["fields"] = json!(self.fields);
        }
        if !self.require.is_empty() {
            v["require"] = json!(self.require);
        }
        if let Some(preset) = &self.preset {
            v["preset"] = json!(preset);
        }
        if let Some(submit) = &self.submit {
            v["submit"] = json!(submit);
        }
        if let Some(labels) = &self.labels {
            v["labels"] = json!(labels);
        }
        if let Some(hints) = &self.hints {
            v["hints"] = json!(hints);
        }
        if let Some(consequence) = &self.consequence {
            v["consequence"] = json!(consequence);
        }
        if let Some(home) = &self.settings_home {
            v["settings_home"] = json!(home);
        }
        if let Some(destination) = &self.palette_destination {
            v["palette_destination"] = json!(destination);
        }
        if !self.variants.is_empty() {
            v["variants"] = json!(
                self.variants
                    .iter()
                    .map(|x| json!({"title": x.title, "description": x.description, "preset": x.preset}))
                    .collect::<Vec<_>>()
            );
        }
        v
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::ACTIONS;

    /// The window asks for the whole list with every row's presentation in one metadata frame, a
    /// 1.0.0 window too: when it does not fit, the palette is empty. Keep a margin for the rows
    /// that plugins add at run time.
    #[test]
    fn the_whole_action_list_fits_its_frame_with_room_for_plugins() {
        let rt = crate::runtime::Runtime::new();
        let list = rt
            .call("actions.list", json!({"presentation": true}))
            .unwrap();
        let size = serde_json::to_vec(&list).unwrap().len();
        let limit = seyal_protocol::limits::METADATA_FRAME_BYTES;
        assert!(
            size + 48 * 1024 <= limit,
            "{size} of {limit} bytes: shorten descriptions or what a row repeats"
        );
    }

    fn spec(name: &'static str, scope: &'static str) -> ActionSpec {
        ActionSpec {
            name,
            description: "Technical text",
            scope,
            params: "{}",
        }
    }

    fn spec_of(id: &str) -> &'static ActionSpec {
        crate::runtime::spec_of(id).expect("registered")
    }

    #[test]
    fn every_catalogue_entry_is_complete_and_names_a_real_action() {
        let ids = catalogue_ids();
        assert!(ids.len() > 100, "catalogue parsed: {}", ids.len());
        for id in ids {
            let (_, f) = &DEFAULT.by_id[&id];
            assert!(
                f.title.is_some() && f.description.is_some() && f.group.is_some(),
                "{id} is incomplete"
            );
            assert!(f.visibility.is_some(), "{id} has no valid visibility");
            assert!(
                ACTIONS.iter().any(|a| a.name == id),
                "{id} is not a registered action"
            );
        }
    }

    #[test]
    fn every_primary_entry_reads_as_plain_words_not_a_raw_id() {
        for spec in ACTIONS.iter() {
            let p = resolve(spec, &BTreeMap::new());
            if p.visibility != "primary" {
                continue;
            }
            let id = spec.name;
            assert!(!p.title.trim().is_empty(), "{id} has no title");
            assert!(
                p.title != id && !p.title.contains(['.', '_']),
                "{id}: title {:?} looks like an id",
                p.title
            );
            assert!(
                p.title.chars().next().is_some_and(char::is_uppercase),
                "{id}: title {:?} does not start with a capital",
                p.title
            );
            assert!(
                p.description.split_whitespace().count() >= 3,
                "{id} needs a one-line description"
            );
            assert!(
                !p.description.contains(id),
                "{id}: description shows the raw id"
            );
            assert!(!p.group.trim().is_empty(), "{id} has no group");
        }
    }

    #[test]
    fn unlisted_actions_get_a_generated_title_and_advanced_visibility_and_data_only_ones_automation()
     {
        let p = resolve(&spec("zebra.split_auto", "control"), &BTreeMap::new());
        assert_eq!(p.title, "Split auto zebra");
        assert_eq!(p.group, "Zebra");
        assert_eq!(p.visibility, "advanced");
        assert!(!p.listed);
        assert_eq!(fallback_title("plain"), "Plain");
        // Data-only and low-level input actions are for automation, not the palette.
        assert_eq!(
            resolve(&spec("zebra.list", "read"), &BTreeMap::new()).visibility,
            "automation"
        );
    }

    #[test]
    fn the_user_overrides_single_fields_and_bad_entries_are_ignored() {
        let user = user_entries(
            "[actions.\"pane.split\"]\ntitle = \"Cut Pane\"\nkeywords = [\"Slice\"]\nvisibility = \"nonsense\"\n\
             [actions.\"pane.close\"]\nvisibility = \"advanced\"\ngroup = 4\n",
        );
        let split = resolve(spec_of("pane.split"), &user);
        assert_eq!(split.title, "Cut Pane");
        assert_eq!(
            split.visibility, "primary",
            "invalid value keeps the default"
        );
        assert!(split.keywords.contains(&"slice".to_owned()));
        assert_eq!(
            split.description,
            "Open a new terminal beside the current pane."
        );
        let close = resolve(spec_of("pane.close"), &user);
        assert_eq!(close.visibility, "advanced");
        assert_eq!(close.group, "Panes", "non-string group keeps the default");
        assert!(user_entries("not = [toml").is_empty());
    }

    #[test]
    fn approval_summaries_name_real_actions_and_the_rest_use_the_first_sentence() {
        for (id, text) in APPROVAL_SUMMARIES {
            assert!(
                ACTIONS.iter().any(|a| a.name == *id),
                "{id} is not an action"
            );
            assert!(text.ends_with('.') && text.len() < 80, "{id}: {text}");
        }
        let mut ids: Vec<_> = APPROVAL_SUMMARIES.iter().map(|(id, _)| *id).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), APPROVAL_SUMMARIES.len(), "an id is listed twice");
        assert_eq!(
            approval_summary("pane.close", "Technical text; with detail."),
            "Close a pane and the program running in it."
        );
        assert_eq!(
            approval_summary("x.unlisted", "Does a thing; see more. Then another."),
            "Does a thing."
        );
        assert_eq!(
            approval_summary("x.unlisted", "Reads v1.2 of it. Then more."),
            "Reads v1.2 of it."
        );
        assert_eq!(approval_summary("x.unlisted", "No stop"), "No stop");
    }
}
