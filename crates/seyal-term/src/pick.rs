//! Choosing in place: a palette command that needs exactly one choice of something Seyal knows
//! (a pane, a saved layout, one of a few options) shows those choices as a filterable list under
//! a token instead of opening the parameter form. The model is pure (no window, no drawing): the
//! decision, the rows, the filter and what a pick sends are tested directly. The window reuses
//! the palette's own list for the rows.

#[path = "recently_closed/mod.rs"]
pub(in crate::app) mod recently_closed;

use serde_json::{Value, json};

use super::form::{Choice, Control, Form, Kind};
use super::palette;
use super::row_actions::{self, Menu, Subject};

/// What the list under the palette held when the command was chosen, so going back restores it.
#[derive(Clone, Debug, Default)]
pub(super) struct Saved {
    pub query: String,
    pub query_edit: super::text_edit::TextEditState,
    pub rows: Vec<Value>,
    pub selected: usize,
}

#[derive(Clone, Debug)]
pub(super) struct Pick {
    /// The form the pick completes: every other value is already decided.
    form: Form,
    at: usize,
    /// Esc and Backspace on an empty filter return to the command list (the pick was opened from
    /// it); otherwise Esc closes the palette.
    pub can_back: bool,
    pub saved: Saved,
    /// Set when the choices are the actions of a row (⌘K): choosing runs one of them.
    pub menu: Option<Menu>,
    /// The pick the menu was opened from; Esc returns to it.
    pub previous: Option<Box<Pick>>,
    pub closed: Option<recently_closed::RecentlyClosed>,
}

/// Whether `form` is one choice and nothing else: its only field is a required pick or choice.
/// Anything with a free-text or number field, a toggle, a second field, a block or a special
/// form keeps the form, so no action loses a parameter.
pub(super) fn wants(form: &Form) -> bool {
    form.blocked.is_none()
        && form.kind == Kind::Generic
        && form.fields.len() == 1
        && !form.fields[0].optional
        && !form.fields[0].must_be_on
        && matches!(
            form.fields[0].control,
            Control::Pick(_) | Control::Choice(_)
        )
}

/// "a saved layout", "an agent".
fn with_article(noun: &str) -> String {
    let first = noun.chars().next().unwrap_or('x');
    let article = if "aeiou".contains(first) { "an" } else { "a" };
    format!("{article} {noun}")
}

impl Pick {
    /// The pick for `form`, when [`wants`] says it is one choice.
    pub(super) fn new(form: Form, can_back: bool, saved: Saved) -> Option<Self> {
        wants(&form).then_some(Self {
            form,
            at: 0,
            can_back,
            saved,
            menu: None,
            previous: None,
            closed: None,
        })
    }

    pub(super) fn recently_closed(
        list: recently_closed::RecentlyClosed,
        can_back: bool,
        saved: Saved,
    ) -> Self {
        Self {
            form: Form::new(
                recently_closed::REOPEN,
                "Recently Closed",
                "Bring Back",
                vec![super::form::Field::new(
                    "id",
                    "Closed item",
                    Control::Pick(Vec::new()),
                )],
            ),
            at: 0,
            can_back,
            saved,
            menu: None,
            previous: None,
            closed: Some(list),
        }
    }

    /// The actions menu of a row. `saved` is the list the row was in (Esc returns to it) and
    /// `previous` the pick that list was, if it was one.
    pub(super) fn for_menu(menu: Menu, saved: Saved, previous: Option<Pick>) -> Option<Self> {
        let mut chosen = Self::new(menu.form(), true, saved)?;
        chosen.menu = Some(menu);
        chosen.previous = previous.map(Box::new);
        Some(chosen)
    }

    /// The row `row` of this list stands for, when the list chooses a thing that has a menu.
    /// The actions menu itself has none.
    pub(super) fn subject(&self, row: &Value) -> Option<Subject> {
        if self.menu.is_some() {
            return None;
        }
        let field = &self.form.fields[self.at];
        let chosen = self.choices().get(row["pick"].as_u64()? as usize)?;
        Some(Subject {
            kind: field
                .kind
                .clone()
                .filter(|k| row_actions::MENU_KINDS.contains(&k.as_str()))?,
            id: chosen.value.clone(),
            label: chosen.label.clone(),
        })
    }

    pub(super) fn title(&self) -> &str {
        &self.form.title
    }

    /// The thing chosen, as a lowercase noun ("saved layout").
    pub(super) fn noun(&self) -> String {
        self.form.fields[self.at].label.to_lowercase()
    }

    /// Read out with the token: "Open Saved Layout, choosing a saved layout".
    pub(super) fn announcement(&self) -> String {
        if let Some(closed) = &self.closed {
            return closed
                .announcement()
                .unwrap_or_else(|| self.title().to_owned());
        }
        format!("{}, choosing {}", self.title(), with_article(&self.noun()))
    }

    /// The faint text in an empty filter.
    pub(super) fn placeholder(&self) -> String {
        if self.closed.is_some() {
            "Find a closed tab or pane".into()
        } else {
            format!("Find {}\u{2026}", with_article(&self.noun()))
        }
    }

    fn choices(&self) -> &[Choice] {
        self.form.fields[self.at].options()
    }

    /// The rows for `query`: the choices that match, best match first, otherwise in the order
    /// they were given. Each row carries the position of its choice (`pick`); a disabled choice
    /// is a row that is not `available`, with its detail as the reason.
    pub(super) fn rows(&self, query: &str) -> Vec<Value> {
        if let Some(closed) = &self.closed {
            return closed.rows(query);
        }
        let query = palette::normalize(query);
        let mut rows: Vec<Value> = self
            .choices()
            .iter()
            .enumerate()
            .filter(|(_, c)| query.is_empty() || matches(c, &query))
            .map(|(i, c)| {
                json!({
                    "name": c.value,
                    "title": c.label,
                    "description": if c.disabled { "" } else { c.detail.as_deref().unwrap_or("") },
                    "badge": c.badge,
                    "available": !c.disabled,
                    "reason": c.detail,
                    "pick": i,
                })
            })
            .collect();
        if !query.is_empty() {
            rows.sort_by_key(|r| palette::title_rank(r, &query));
        }
        rows
    }

    /// The row to start on: the current thing (the focused pane, tab) when the form knows it,
    /// else the first choice that can be picked.
    pub(super) fn start_at(&self, rows: &[Value]) -> usize {
        let field = &self.form.fields[self.at];
        let current = (!field.unset).then_some(field.index);
        current
            .and_then(|i| {
                rows.iter()
                    .position(|r| r["pick"] == i && r["available"] != false)
            })
            .or_else(|| rows.iter().position(|r| r["available"] != false))
            .unwrap_or(0)
    }

    /// What the list says when no row is shown: nothing exists yet, or nothing matches.
    pub(super) fn empty(&self, query: &str) -> (String, String) {
        if let Some(closed) = &self.closed {
            return closed.empty(query);
        }
        let noun = self.noun();
        let plural = if noun.ends_with('s') {
            noun
        } else {
            format!("{noun}s")
        };
        if self.choices().is_empty() {
            (format!("No {plural} yet"), String::new())
        } else {
            (
                format!("No {plural} match \u{201c}{}\u{201d}", query.trim()),
                "Check the spelling, or try fewer words.".into(),
            )
        }
    }

    /// The form with choice `option` picked, ready to run; `None` for a choice that cannot be
    /// picked (the row says why).
    pub(super) fn choose(&self, option: usize) -> Option<Form> {
        let chosen = self.choices().get(option)?;
        if chosen.disabled {
            return None;
        }
        let mut form = self.form.clone();
        let field = &mut form.fields[self.at];
        field.index = option;
        field.unset = false;
        form.validate().then_some(form)
    }
}

/// Every word of the query is in the label, the value or the detail.
fn matches(choice: &Choice, query: &str) -> bool {
    let text = palette::normalize(&format!(
        "{} {} {}",
        choice.label,
        choice.value,
        choice.detail.as_deref().unwrap_or("")
    ));
    query.split(' ').all(|word| text.contains(word))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::form::Field;

    fn layouts(names: &[&str]) -> Form {
        let choices = names.iter().map(|n| Choice::new(*n, *n)).collect();
        let mut field = Field::new("name", "Saved layout", Control::Pick(choices));
        field.unset = true;
        let mut form = Form::new(
            "layout.template.load",
            "Open Saved Layout",
            "Run",
            vec![field],
        );
        form.preset.insert("tab".into(), json!("t1"));
        form
    }

    fn pick(form: Form) -> Pick {
        Pick::new(form, true, Saved::default()).expect("one choice")
    }

    #[test]
    fn one_required_choice_is_a_pick_and_anything_more_keeps_the_form() {
        assert!(wants(&layouts(&["a"])));
        let mut text = Field::new("note", "Note", Control::Text);
        text.optional = false;
        let mut two = layouts(&["a"]);
        two.fields.push(text);
        assert!(!wants(&two), "a second field keeps the form");
        let mut optional = layouts(&["a"]);
        optional.fields[0].optional = true;
        assert!(!wants(&optional), "an optional choice is not a decision");
        let mut few = layouts(&["a"]);
        few.fields[0].control = Control::Choice(vec![Choice::new("next", "Next")]);
        assert!(wants(&few), "a few options are a pick too");
        let free = Form::new(
            "x",
            "X",
            "Run",
            vec![Field::new("name", "Name", Control::Text)],
        );
        assert!(!wants(&free), "free text keeps the form");
        let mut blocked = layouts(&["a"]);
        blocked.blocked = Some("nothing installed".into());
        assert!(!wants(&blocked));
        let mut start = layouts(&["a"]);
        start.kind = Kind::StartAgent {
            presets: vec![],
            repo: None,
            branch_edited: false,
        };
        assert!(!wants(&start));
        assert!(!wants(&Form::new("x", "X", "Run", vec![])));
    }

    #[test]
    fn typing_filters_by_every_word_and_the_best_title_comes_first() {
        let p = pick(layouts(&["dev server", "review", "server logs"]));
        let titles = |q: &str| -> Vec<String> {
            p.rows(q)
                .iter()
                .map(|r| r["title"].as_str().unwrap().to_owned())
                .collect()
        };
        assert_eq!(titles("").len(), 3);
        assert_eq!(titles("server"), ["server logs", "dev server"]);
        assert_eq!(titles("dev ser"), ["dev server"]);
        assert_eq!(titles("  REV "), ["review"]);
        assert!(titles("zzz").is_empty());
    }

    #[test]
    fn the_current_choice_starts_highlighted_and_an_unset_one_starts_on_the_first_pickable() {
        let mut form = layouts(&["a", "b", "c"]);
        form.fields[0].unset = false;
        form.fields[0].index = 2;
        let p = pick(form);
        assert_eq!(p.start_at(&p.rows("")), 2);
        let mut off = layouts(&["a", "b"]);
        if let Control::Pick(o) = &mut off.fields[0].control {
            o[0].disabled = true;
        }
        let p = pick(off);
        assert_eq!(p.start_at(&p.rows("")), 1);
    }

    #[test]
    fn choosing_sets_the_value_and_a_disabled_row_does_not_run() {
        let mut form = layouts(&["a", "b"]);
        if let Control::Pick(o) = &mut form.fields[0].control {
            o[0].disabled = true;
            o[0].detail = Some("Not installed".into());
            o[1].badge = Some("Ready".into());
        }
        let p = pick(form);
        let rows = p.rows("");
        assert_eq!(rows[0]["available"], false);
        assert_eq!(rows[0]["reason"], "Not installed");
        assert_eq!(rows[1]["badge"], "Ready");
        assert!(p.choose(0).is_none(), "the disabled row stays put");
        let values = p.choose(1).expect("a pickable row runs").values();
        assert_eq!(values["name"], "b");
        assert_eq!(values["tab"], "t1", "values already decided are kept");
        assert!(p.choose(9).is_none());
    }

    #[test]
    fn nothing_to_choose_says_so_in_words() {
        let p = pick(layouts(&[]));
        assert!(p.rows("").is_empty());
        assert_eq!(p.empty("").0, "No saved layouts yet");
        let p = pick(layouts(&["a"]));
        assert_eq!(
            p.empty(" xy ").0,
            "No saved layouts match \u{201c}xy\u{201d}"
        );
    }

    #[test]
    fn the_token_and_the_words_read_as_the_thing_chosen() {
        let p = pick(layouts(&["a"]));
        assert_eq!(
            p.announcement(),
            "Open Saved Layout, choosing a saved layout"
        );
        assert_eq!(p.placeholder(), "Find a saved layout\u{2026}");
        let mut agent = layouts(&["a"]);
        agent.fields[0].label = "Agent".into();
        assert_eq!(
            pick(agent).announcement(),
            "Open Saved Layout, choosing an agent"
        );
    }
}
