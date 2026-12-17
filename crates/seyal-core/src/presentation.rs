//! How an action is presented to a person: display title, one-line description, group,
//! visibility and keywords. ADR-0002: presentation is data owned by Core's registry, so the
//! palette, `seyalctl` and MCP read the same answer and no client hardcodes names.
//!
//! Three layers, later wins per field:
//! 1. the shipped catalogue (`action_catalogue.toml`, a documented default);
//! 2. a verb-first title generated from the id for an action the catalogue does not list;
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
const VISIBILITIES: [&str; 3] = ["primary", "advanced", "automation"];
const MAX_TITLE: usize = 80;
const MAX_DESCRIPTION: usize = 200;
const MAX_GROUP: usize = 40;
const MAX_KEYWORDS: usize = 16;

/// The fields of one entry; absent fields keep the layer below.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Fields {
    title: Option<String>,
    description: Option<String>,
    group: Option<String>,
    visibility: Option<String>,
    keywords: Vec<String>,
}

/// A fully resolved presentation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Presentation {
    pub title: String,
    pub description: String,
    pub group: String,
    pub visibility: String,
    pub keywords: Vec<String>,
    /// Position in the catalogue (unlisted actions sort after every listed one).
    pub order: usize,
    /// False when the action came from the generated fallback.
    pub listed: bool,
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

/// A verb-first title from an id: `pane.split_auto` reads "Split auto pane".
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

/// Combines the layers for `spec`. `user` is the user's override table.
pub(crate) fn resolve(spec: &ActionSpec, user: &BTreeMap<String, Fields>) -> Presentation {
    let listed = DEFAULT.by_id.get(spec.name);
    let (order, base) = listed.map_or((usize::MAX, None), |(i, f)| (*i, Some(f)));
    let pick = |own: Option<&String>, base: Option<&String>, fallback: String| {
        own.or(base).cloned().unwrap_or(fallback)
    };
    let u = user.get(spec.name);
    let fallback_visibility = if matches!(spec.scope, "read" | "input") {
        "automation"
    } else {
        "advanced"
    };
    let category = spec.name.split('.').next().unwrap_or("");
    let mut keywords = base.map(|f| f.keywords.clone()).unwrap_or_default();
    keywords.extend(u.map(|f| f.keywords.clone()).unwrap_or_default());
    Presentation {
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
        order,
        listed: base.is_some(),
    }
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
        let mut v = json!({"title": self.title, "description": self.description,
            "group": self.group, "visibility": self.visibility});
        if !self.keywords.is_empty() {
            v["keywords"] = json!(self.keywords);
        }
        v
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::ACTIONS;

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
    fn unlisted_actions_get_a_verb_first_title_and_advanced_visibility() {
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
}
