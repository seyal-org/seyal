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
    /// Set when the choices are the places a pane or tab can move to.
    pub mover: Option<super::move_pick::MovePick>,
    layout_save: Option<layout_save::SaveLayout>,
    duration: Option<super::form::Field>,
    settings: Vec<Form>,
    setting_form: Option<Box<Form>>,
    /// The theme last shown while moving; set once a preview is in force and must be reverted.
    pub previewing: Option<String>,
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
            mover: None,
            layout_save: None,
            duration: None,
            settings: Vec::new(),
            setting_form: None,
            previewing: None,
        })
    }

    /// The picker for moving a pane or tab: one list of every destination.
    pub(super) fn for_move(mover: super::move_pick::MovePick) -> Self {
        let choices = mover
            .entries
            .iter()
            .enumerate()
            .map(|(at, entry)| Choice::new(at.to_string(), entry.title.clone()))
            .collect();
        let mut field =
            super::form::Field::new("destination", "Destination", Control::Pick(choices));
        field.unset = true;
        let form = Form::new("layout.move", &mover.heading(), "Move", vec![field]);
        Self {
            form,
            at: 0,
            can_back: false,
            saved: Saved::default(),
            menu: None,
            previous: None,
            closed: None,
            mover: Some(mover),
            layout_save: None,
            duration: None,
            settings: Vec::new(),
            setting_form: None,
            previewing: None,
        }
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
            mover: None,
            layout_save: None,
            duration: None,
            settings: Vec::new(),
            setting_form: None,
            previewing: None,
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

    /// A menu the window itself lists (a pod's, a run's): Esc closes it instead of going back.
    pub(super) fn for_window_menu(menu: Menu) -> Option<Self> {
        let mut chosen = Self::new(menu.form(), false, Saved::default())?;
        chosen.menu = Some(menu);
        Some(chosen)
    }

    /// The focused agent is preselected in the agent list. The next list receives the selection.
    pub(super) fn for_quiet_alerts(mut form: Form, can_back: bool, saved: Saved) -> Option<Self> {
        if form.action != "agent.snooze" || form.fields.len() != 2 {
            return None;
        }
        let at = form.fields.iter().position(|field| field.key == "for_ms")?;
        let duration = form.fields.remove(at);
        let mut pick = Self::new(form, can_back, saved)?;
        pick.duration = Some(duration);
        Some(pick)
    }

    pub(super) fn quiet_duration(&self, form: &Form, saved: Saved) -> Option<Self> {
        let duration = self.duration.clone()?;
        let agent = form.fields.first()?.picked()?;
        let mut form = form.clone();
        form.preset.insert("agent".to_owned(), json!(agent.value));
        form.title = format!("Quiet Alerts from {}", agent.label);
        form.fields = vec![duration];
        let mut pick = Self::new(form, true, saved)?;
        pick.previous = Some(Box::new(self.clone()));
        Some(pick)
    }

    pub(super) fn for_settings(
        options: Vec<(Choice, Form)>,
        fallback: Form,
        can_back: bool,
        saved: Saved,
    ) -> Option<Self> {
        let (options, settings): (Vec<_>, Vec<_>) = options.into_iter().unzip();
        let mut field = super::form::Field::new("key", "Setting", Control::Pick(options));
        field.unset = true;
        let form = Form::new(
            "settings.set",
            "Change Setting",
            "Choose Setting",
            vec![field],
        );
        let mut pick = Self::new(form, can_back, saved)?;
        pick.settings = settings;
        pick.setting_form = Some(Box::new(fallback));
        Some(pick)
    }

    pub(super) fn setting_form(&self, query: &str) -> Option<Form> {
        let mut form = self.setting_form.as_deref()?.clone();
        form.can_back = true;
        let query = query.trim();
        if query.contains('.')
            && query
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_'))
            && let Some(key) = form.fields.iter_mut().find(|field| field.key == "key")
        {
            key.text = query.into();
            form.focus = form
                .fields
                .iter()
                .position(|field| field.key == "value")
                .unwrap_or(0);
        }
        Some(form)
    }

    pub(super) fn custom_quiet_duration(&self, option: usize) -> Option<Form> {
        if self.form.action != "agent.snooze"
            || self.form.fields[self.at].key != "for_ms"
            || self.choices().get(option)?.value != "custom"
        {
            return None;
        }
        let mut form = self.form.clone();
        form.fields = vec![
            super::form::Field::new(
                "quiet_duration",
                "Duration",
                Control::Number {
                    min: Some(0.001),
                    max: None,
                    integer: false,
                },
            ),
            super::form::Field::new(
                "quiet_unit",
                "Unit",
                Control::Choice(vec![
                    Choice::new("minutes", "Minutes"),
                    Choice::new("seconds", "Seconds"),
                    Choice::new("hours", "Hours"),
                ]),
            ),
        ];
        form.can_back = true;
        Some(form)
    }

    pub(super) fn setting_values(&self, option: usize, saved: Saved) -> Option<Self> {
        let form = self.settings.get(option)?.clone();
        let mut pick = Self::new(form, true, saved)?;
        pick.previous = Some(Box::new(self.clone()));
        Some(pick)
    }

    /// The row `row` of this list stands for, when the list chooses a thing that has a menu.
    /// The actions menu itself has none.
    pub(super) fn subject(&self, row: &Value) -> Option<Subject> {
        if self.menu.is_some() {
            return None;
        }
        if self.closed.is_some() {
            return Some(Subject {
                kind: "closed".into(),
                id: row["name"].as_str()?.to_owned(),
                label: row["title"].as_str().unwrap_or_default().to_owned(),
            });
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
        if self.layout_save.is_some() {
            return "Save Layout, enter a layout name".into();
        }
        if let Some(closed) = &self.closed {
            return closed
                .announcement()
                .unwrap_or_else(|| self.title().to_owned());
        }
        format!("{}, choosing {}", self.title(), with_article(&self.noun()))
    }

    /// The faint text in an empty filter.
    pub(super) fn placeholder(&self) -> String {
        if self.layout_save.is_some() {
            "Enter a layout name".into()
        } else if self.closed.is_some() {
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
        if let Some(save) = &self.layout_save {
            return vec![save.row(query)];
        }
        if let Some(closed) = &self.closed {
            return closed.rows(query);
        }
        if let Some(mover) = &self.mover {
            return mover.rows(query);
        }
        let query = palette::normalize(query);
        // What the choices are: a thing with its own mark in the sidebar (`palette_ui::tile`).
        let thing = self.form.fields[self.at]
            .kind
            .clone()
            .filter(|k| matches!(k.as_str(), "agent" | "tab" | "pane" | "session" | "layout"));
        let mut rows: Vec<Value> = self
            .choices()
            .iter()
            .enumerate()
            .filter(|(_, c)| query.is_empty() || matches(c, &query))
            .map(|(i, c)| {
                let available = c.available();
                let reason = if !available && !c.disabled {
                    Some("This time has passed. Open Quiet Alerts again.")
                } else {
                    c.detail.as_deref()
                };
                json!({
                    "name": c.value,
                    "title": c.label,
                    "description": if available { c.detail.as_deref().unwrap_or("") } else { "" },
                    "badge": c.badge,
                    "swatch": c.swatch,
                    "available": available,
                    "reason": reason,
                    "pick": i,
                    "thing": thing,
                })
            })
            .collect();
        if !query.is_empty() {
            rows.sort_by_key(|r| palette::title_rank(r, &query));
        }
        if self.setting_form.is_some() {
            rows.push(json!({
                "title": "Enter Setting and Value…",
                "description": "Edit a setting by its name.",
                "setting_form": true,
                "available": true,
            }));
            rows.push(json!({
                "title": "Open Settings",
                "description": "Browse other controls and find your configuration file.",
                "settings_window": true,
                "available": true,
            }));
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
    /// The theme to try while the highlight is on choice `option`: only a named theme, never
    /// one of the "follow" modes, which are not colours.
    pub(super) fn theme_to_try(&self, option: usize) -> Option<String> {
        if self.form.action != "theme.apply" || self.menu.is_some() {
            return None;
        }
        let chosen = self.choices().get(option)?;
        (chosen.available()
            && !matches!(chosen.value.as_str(), "app" | "terminal_config" | "shell"))
        .then(|| chosen.value.clone())
    }

    pub(super) fn choose(&self, option: usize) -> Option<Form> {
        let chosen = self.choices().get(option)?;
        if !chosen.available() {
            return None;
        }
        let mut form = self.form.clone();
        let field = &mut form.fields[self.at];
        field.index = option;
        field.unset = false;
        form.validate().then_some(form)
    }
}

mod layout_save {
    use super::*;

    // Core's template names are limited to 128 UTF-8 bytes.
    const MAX_BYTES: usize = 128;

    #[derive(Clone, Debug)]
    pub(super) struct SaveLayout {
        names: std::collections::HashSet<String>,
        suggested: String,
    }

    impl SaveLayout {
        fn has(&self, name: &str) -> bool {
            self.names.contains(name)
        }

        fn unique(&self, name: &str) -> String {
            if !self.has(name) {
                return name.to_owned();
            }
            // Every suffix produces a distinct candidate. The original may itself be one of
            // them after truncation, so try one more candidate than there are saved names.
            let mut number = 2_u64;
            loop {
                let suffix = format!(" {number}");
                let end = name.floor_char_boundary(MAX_BYTES - suffix.len());
                let candidate = format!("{}{suffix}", &name[..end]);
                if !self.has(&candidate) {
                    return candidate;
                }
                number += 1;
            }
        }

        pub(super) fn row(&self, query: &str) -> Value {
            let name = query.trim();
            if name.is_empty() || name.len() > MAX_BYTES {
                return json!({
                    "title": "Save Layout",
                    "available": false,
                    "reason": if name.is_empty() { "enter a layout name" } else { "shorten the layout name" },
                    "pick": 0,
                });
            }
            let saved = self.unique(name);
            let description = if self.has(name) {
                format!(
                    "“{name}” already exists. Saving keeps it and adds “{saved}”; the actions key replaces it."
                )
            } else {
                "Save this tab’s pane positions and sizes for reuse.".into()
            };
            json!({"title": format!("Save as “{saved}”"), "description": description,
                "layout_name": saved, "available": true, "pick": 0})
        }
    }

    #[cfg(test)]
    #[test]
    fn saved_layout_names_are_bounded_and_unique_for_all_byte_lengths() {
        for glyph in ["x", "é", "中", "🦀"] {
            for length in 0..=MAX_BYTES * 2 {
                let name = format!("{} 2", glyph.repeat(length));
                let save = SaveLayout {
                    names: [name.clone()].into(),
                    suggested: String::new(),
                };
                let row = save.row(&name);
                assert_eq!(row["available"], name.len() <= MAX_BYTES);
                if let Some(candidate) = row["layout_name"].as_str() {
                    assert!(candidate.len() <= MAX_BYTES);
                    assert!(!save.has(candidate));
                }
            }
        }
    }

    #[cfg(test)]
    #[test]
    fn a_name_that_exists_is_warned_about_before_saving() {
        let save = SaveLayout {
            names: ["api review".to_owned()].into(),
            suggested: String::new(),
        };
        let row = save.row("api review");
        assert_eq!(row["title"], "Save as \u{201c}api review 2\u{201d}");
        let said = row["description"].as_str().unwrap();
        assert!(said.contains("already exists"), "{said}");
        assert!(said.contains("keeps it"), "{said}");
        assert!(
            !save.row("new one")["description"]
                .as_str()
                .unwrap()
                .contains("exists")
        );
    }

    impl Pick {
        pub(in crate::app) fn for_layout_save(
            form: Form,
            ctx: &crate::app::form_build::Context,
            can_back: bool,
            saved: Saved,
        ) -> Option<Self> {
            let tab = form.preset.get("tab")?.as_str()?;
            if form.fields.len() != 1 || form.fields[0].key != "name" {
                return None;
            }
            let suggested = ctx
                .tabs
                .iter()
                .find(|choice| choice.value == tab)
                .map_or("Layout", |choice| choice.label.trim());
            let suggested = if suggested.is_empty() {
                "Layout"
            } else {
                suggested
            };
            let suggested = suggested[..suggested.floor_char_boundary(MAX_BYTES)].to_owned();
            Some(Self {
                form,
                at: 0,
                can_back,
                saved,
                menu: None,
                previous: None,
                closed: None,
                mover: None,
                layout_save: Some(SaveLayout {
                    names: ctx
                        .layouts
                        .iter()
                        .map(|choice| choice.value.clone())
                        .collect(),
                    suggested,
                }),
                duration: None,
                settings: Vec::new(),
                setting_form: None,
                previewing: None,
            })
        }

        pub(in crate::app) fn initial_query(&self) -> &str {
            self.layout_save
                .as_ref()
                .map_or("", |save| save.suggested.as_str())
        }

        pub(in crate::app) fn saves_layout(&self) -> bool {
            self.layout_save.is_some()
        }

        pub(in crate::app) fn can_replace_layout(&self, query: &str) -> bool {
            self.layout_save
                .as_ref()
                .is_some_and(|save| save.has(query.trim()))
        }

        pub(in crate::app) fn save_layout(&self, row: &Value) -> Option<Form> {
            self.layout_save.as_ref()?;
            let mut form = self.form.clone();
            form.fields.retain(|field| field.key != "name");
            form.preset
                .insert("name".into(), row["layout_name"].as_str()?.into());
            Some(form)
        }

        /// The actions list for a name that already exists. It reuses the existing pick stack.
        pub(in crate::app) fn replace_layout(&self, saved: Saved) -> Option<Self> {
            let name = saved.query.trim();
            if !self.can_replace_layout(name) {
                return None;
            }
            let mut form = self.form.clone();
            form.title = "Replace Saved Layout".into();
            form.preset.insert("create_if_absent".into(), json!(false));
            form.fields = vec![crate::app::form::Field::new(
                "name",
                "Saved layout",
                Control::Pick(vec![Choice::new(name, format!("Replace “{name}”"))]),
            )];
            let mut pick = Self::new(form, true, saved)?;
            pick.previous = Some(Box::new(self.clone()));
            Some(pick)
        }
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
