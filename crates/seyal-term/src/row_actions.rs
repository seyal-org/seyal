//! The actions menu of a highlighted row (⌘K), as a pure model. Core lists what a row of a kind
//! can do (`actions.search {row: kind}`, from the registry and the catalogue); this turns that
//! reply into the choices of a pick list and into the action to run for a chosen one. Nothing
//! here names an action: every item, its words and its parameters are Core's.

use serde_json::{Map, Value, json};

use super::form::{Choice, Control, Field, Form};
use super::palette_rows;

/// The most characters of a row's name in the menu's token: a long name never pushes the filter
/// out of the field.
pub(super) const MAX_LABEL: usize = 24;

/// The kinds of row Core has a menu for (its `row` catalogue entries); a pick list of any other
/// kind (a folder, a session) shows no menu hint. A test asks Core for each.
pub(super) const MENU_KINDS: [&str; 6] = ["layout", "agent", "tab", "pane", "workspace", "host"];

/// What the menu is about: the highlighted row.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Subject {
    /// A reference kind: layout, agent, tab, pane or workspace.
    pub kind: String,
    /// The row's identity as Core knows it (a layout's name, an agent's name, a tab's id).
    pub id: String,
    /// What the row shows.
    pub label: String,
}

/// One thing the row can do: a typed action with the values the row and the item decide.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Item {
    pub action: String,
    pub title: String,
    pub description: String,
    /// The action's row from Core, with its `args` for the form of what is not decided here.
    pub core: Value,
    /// The parameters decided: the row's own reference and the item's preset.
    pub preset: Map<String, Value>,
    /// The action destroys something: it asks before it runs.
    pub destructive: bool,
    /// Why it cannot run now, when it cannot.
    pub unavailable: Option<String>,
    /// The window's own item (`panel_ctl/row_menu.rs`): the same one the right-click menu lists.
    pub own: Option<super::panels::SidebarMenuAction>,
}

/// The menu: the row and what it can do, in menu order.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Menu {
    pub subject: Subject,
    pub items: Vec<Item>,
}

impl Menu {
    /// The items in Core's `actions.search {row}` reply. A result without the `row` part, or
    /// without a parameter to fill, is not an item: a client lists only what Core described.
    pub(super) fn from_reply(subject: Subject, reply: &Value) -> Self {
        let items = reply["results"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|r| {
                let row = r["row"].as_object()?;
                let param = row.get("param")?.as_str()?;
                let mut preset = row
                    .get("preset")
                    .and_then(Value::as_object)
                    .cloned()
                    .unwrap_or_default();
                preset.insert(param.to_owned(), json!(subject.id));
                let text = |k: &str| row.get(k).and_then(Value::as_str).unwrap_or("");
                let unavailable = (r["available"] == false).then(|| {
                    r["unavailable_reason"]
                        .as_str()
                        .unwrap_or("Not available now")
                        .to_owned()
                });
                Some(Item {
                    action: r["name"].as_str()?.to_owned(),
                    title: text("title").to_owned(),
                    description: text("description").to_owned(),
                    core: r.clone(),
                    preset,
                    destructive: row.get("destructive") == Some(&json!(true)),
                    unavailable,
                    own: None,
                })
            })
            .filter(|i| !i.title.is_empty())
            .collect();
        let mut items: Vec<Item> = items;
        // Core's menus do not list the moves (a window of the last release would take the tab
        // away unasked): this window adds them, and they open the move picker.
        let (action, title, description, at) = match subject.kind.as_str() {
            "tab" => (
                "tab.move",
                "Move into Another Tab\u{2026}",
                "Move the tab beside a pane, into another tab or to a workspace.",
                1,
            ),
            "pane" => (
                "pane.move",
                "Move Pane\u{2026}",
                "Move the pane to a new tab, beside a pane or into another tab.",
                0,
            ),
            _ => ("", "", "", 0),
        };
        if !action.is_empty() && !items.iter().any(|item| item.action == action) {
            items.insert(
                at.min(items.len()),
                Item {
                    action: action.into(),
                    title: title.into(),
                    description: description.into(),
                    core: json!({"name": action, "available": true}),
                    preset: Map::new(),
                    destructive: false,
                    unavailable: None,
                    own: None,
                },
            );
        }
        Self { subject, items }
    }

    /// The menu as the one-choice form a pick list shows: each item a choice, its description
    /// under it, an item that cannot run now disabled with the reason.
    pub(super) fn form(&self) -> Form {
        let choices = self
            .items
            .iter()
            .enumerate()
            .map(|(i, item)| {
                let mut c = Choice::new(i.to_string(), item.title.clone());
                c.disabled = item.unavailable.is_some();
                c.detail = item
                    .unavailable
                    .clone()
                    .or_else(|| Some(item.description.clone()).filter(|d| !d.is_empty()));
                c
            })
            .collect();
        let mut field = Field::new("action", "Action", Control::Pick(choices));
        field.unset = true;
        let label: String = self.subject.label.chars().take(MAX_LABEL).collect();
        let ellipsis = if self.subject.label.chars().count() > MAX_LABEL {
            "\u{2026}"
        } else {
            ""
        };
        Form::new(
            "row.actions",
            &format!("Actions for {label}{ellipsis}"),
            "Run",
            vec![field],
        )
    }

    /// The item the choice at `option` stands for, when it can run.
    pub(super) fn item(&self, option: usize) -> Option<&Item> {
        self.items.get(option).filter(|i| i.unavailable.is_none())
    }
}

impl Item {
    /// The row `form_build::generic` reads: the action's own row from Core, with this item's
    /// words and the values it has decided, so only what is still open is asked.
    pub(super) fn form_row(&self) -> Value {
        let mut row = self.core.clone();
        row["title"] = json!(self.title);
        row["description"] = json!(self.description);
        row["preset"] = Value::Object(self.preset.clone());
        let shown = &self.core["presentation"];
        for key in ["labels", "hints", "submit", "fields", "require"] {
            if row[key].is_null() {
                row[key] = shown[key].clone();
            }
        }
        row
    }
}

/// What a row of the palette's own list stands for, when it stands for a thing: a jump to a tab.
/// Rows that are commands have no menu here.
pub(super) fn subject_of_list_row(row: &Value) -> Option<Subject> {
    let tab = row["tab"].as_object()?;
    let id = tab.get("id")?.as_str()?;
    let label = row["title"]
        .as_str()
        .or_else(|| tab.get("title").and_then(Value::as_str))
        .unwrap_or(id);
    Some(Subject {
        kind: "tab".into(),
        id: id.to_owned(),
        label: label.to_owned(),
    })
}

/// `palette.actions_key` as set (empty: the platform's own).
pub(super) fn actions_key(set: &str, mac: bool) -> String {
    match set.trim() {
        "" if mac => palette_rows::DEFAULT_ACTIONS_KEY_MAC,
        "" => palette_rows::DEFAULT_ACTIONS_KEY,
        chord => chord,
    }
    .to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use seyal_core::runtime::Runtime;

    #[test]
    fn core_has_a_menu_for_each_kind_listed_here() {
        let rt = Runtime::new();
        for kind in MENU_KINDS {
            let reply = rt
                .call("actions.search", json!({"row": kind}))
                .unwrap_or_else(|e| panic!("{kind}: {}", e.message));
            assert!(!reply["results"].as_array().unwrap().is_empty(), "{kind}");
        }
    }

    fn subject() -> Subject {
        Subject {
            kind: "layout".into(),
            id: "review-old".into(),
            label: "review-old".into(),
        }
    }

    fn reply() -> Value {
        json!({"results": [
            {"name": "layout.template.load", "available": false,
             "unavailable_reason": "needs a tab", "args": [],
             "row": {"kind": "layout", "title": "Replace This Tab", "description": "Apply it.",
                     "param": "name", "preset": {}, "destructive": false}},
            {"name": "layout.template.delete", "available": true,
             "row": {"kind": "layout", "title": "Delete Layout", "description": "Remove it.",
                     "param": "name", "preset": {}, "destructive": true}},
            {"name": "plain.row", "available": true},
        ]})
    }

    #[test]
    fn items_are_what_core_described_and_the_row_fills_its_own_parameter() {
        let menu = Menu::from_reply(subject(), &reply());
        assert_eq!(
            menu.items.len(),
            2,
            "a result without a row part is no item"
        );
        let delete = &menu.items[1];
        assert_eq!(delete.action, "layout.template.delete");
        assert_eq!(delete.preset["name"], "review-old", "no typing of the name");
        assert!(delete.destructive);
        assert_eq!(delete.form_row()["preset"]["name"], "review-old");
        assert_eq!(delete.form_row()["title"], "Delete Layout");
    }

    #[test]
    fn the_form_lists_every_item_and_disables_what_cannot_run() {
        let menu = Menu::from_reply(subject(), &reply());
        let form = menu.form();
        assert_eq!(form.title, "Actions for review-old");
        let options = form.fields[0].options();
        assert_eq!(options.len(), 2);
        assert!(options[0].disabled);
        assert_eq!(options[0].detail.as_deref(), Some("needs a tab"));
        assert!(!options[1].disabled);
        assert_eq!(options[1].detail.as_deref(), Some("Remove it."));
        assert!(menu.item(0).is_none(), "it says why instead of running");
        assert_eq!(menu.item(1).unwrap().title, "Delete Layout");
        assert!(menu.item(9).is_none());
    }

    #[test]
    fn a_long_name_is_cut_in_the_token_and_a_tab_row_is_a_subject() {
        let mut long = subject();
        long.label = "a".repeat(40);
        let title = Menu::from_reply(long, &reply()).form().title;
        assert_eq!(title.chars().count(), "Actions for ".len() + MAX_LABEL + 1);
        assert!(title.ends_with('\u{2026}'));
        let row = json!({"title": "api", "tab": {"id": "t3"}});
        let s = subject_of_list_row(&row).unwrap();
        assert_eq!(
            (s.kind.as_str(), s.id.as_str(), s.label.as_str()),
            ("tab", "t3", "api")
        );
        assert!(subject_of_list_row(&json!({"name": "pane.split"})).is_none());
    }

    #[test]
    fn the_key_is_the_one_set_or_the_platforms_own() {
        assert_eq!(actions_key("", true), "cmd+k");
        assert_eq!(actions_key(" ", false), "ctrl+k");
        assert_eq!(actions_key("ctrl+shift+k", true), "ctrl+shift+k");
    }
}
