//! The settings window's view of Core's registry. Everything here is read from `settings.list`
//! rows (value, default, portable flag and the `presentation` object); the window holds no list of
//! settings, sections, labels or ranges of its own. Pages are cards of rows in the order Core gives.

use serde_json::{Map, Value};

/// The most choices shown as chips; more are a pick list.
const CHIPS_MAX: usize = 5;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::app) enum Ctl {
    Toggle,
    Segmented,
    Tiles,
    Select,
    Slider,
    Swatch,
    ColorWell,
    Font,
    Chips,
    Record,
    File,
    Text,
    /// A record the program writes: shown as text, never edited or reset.
    ReadOnly,
}

impl Ctl {
    fn parse(name: &str) -> Self {
        match name {
            "toggle" => Self::Toggle,
            "segmented" => Self::Segmented,
            "tiles" => Self::Tiles,
            "select" => Self::Select,
            "slider" | "stepper" => Self::Slider,
            "swatch" => Self::Swatch,
            "colorwell" => Self::ColorWell,
            "font" => Self::Font,
            "chips" => Self::Chips,
            "record" => Self::Record,
            "file" => Self::File,
            "readonly" => Self::ReadOnly,
            _ => Self::Text,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(in crate::app) struct Setting {
    pub key: String,
    pub value: Value,
    /// The value as stored; `value` differs for a placement setting (what its control shows).
    pub raw: Value,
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
    /// The control Core declared; `ctl` is what the window draws for it (see `normalize`).
    pub declared: Ctl,
    /// The choices come from this machine (Core's `choices_from`), so they are not a fixed set.
    pub discovered: bool,
    pub options: Vec<(Value, String)>,
    pub unit: String,
    pub section: String,
    pub section_label: String,
    pub section_summary: String,
    pub section_cluster: u8,
    pub section_order: usize,
    /// The titled card of rows this setting sits in.
    pub card: String,
    pub order: usize,
    pub group: Option<(String, String, String)>,
    pub range: Option<(i64, i64)>,
    /// Set in the config file only: shown under Advanced with a button that reveals its key.
    pub file_only: bool,
    /// Shown only while the named setting has one of these values (`None`: always).
    pub applies_when: Option<(String, Vec<Value>)>,
    /// One control over several settings (see `Place`); empty for an ordinary setting.
    pub placement: Vec<Place>,
    /// Not listed on its own: edited through another row, or meant for other clients.
    pub hidden: bool,
    /// Points one step of a length takes on screen (0: shown as stored).
    pub points_per_unit: f32,
}

/// One option of a control that edits several settings, as Core describes it.
#[derive(Clone, Debug, PartialEq)]
pub(in crate::app) struct Place {
    pub id: String,
    pub label: String,
    /// What choosing it writes.
    pub sets: Vec<(String, Value)>,
    /// The states it stands for: any one list whose pairs all hold.
    pub matches: Vec<Vec<(String, Value)>>,
}

impl Setting {
    /// Picks the control the sheet draws: a two-way "on"/"off" choice is a switch like every
    /// other boolean, and a choice of more than three options or of long labels is a compact
    /// popup rather than a wide row of segments.
    fn normalize(&mut self) {
        // Always from what Core declared, so a value that later leaves the options (a config
        // file edit) turns the chips into a pick list that shows it as Custom.
        self.ctl = self.declared;
        // A choice of exactly "on" and "off" is a switch whether Core describes it as segments
        // or as a select (the pack switches); anything else keeps its own control.
        let word = |v: &Value| v.as_str().map(str::to_owned);
        if matches!(self.ctl, Ctl::Segmented | Ctl::Select)
            && self.options.len() == 2
            && self
                .options
                .iter()
                .any(|(v, _)| word(v).as_deref() == Some("on"))
            && self
                .options
                .iter()
                .any(|(v, _)| word(v).as_deref() == Some("off"))
        {
            self.ctl = Ctl::Toggle;
            return;
        }
        // Two to five fixed choices are chips; more are a pick list. A list the machine supplies
        // (shells, sounds, browsers) and a value outside the options (set in the config file,
        // shown as Custom) stay a pick list.
        if matches!(self.ctl, Ctl::Segmented | Ctl::Select)
            && self.options.len() > 1
            && !self.discovered
        {
            let fixed_value =
                self.ctl == Ctl::Segmented || self.options.iter().any(|(v, _)| *v == self.value);
            self.ctl = if self.options.len() <= CHIPS_MAX && fixed_value {
                Ctl::Segmented
            } else {
                Ctl::Select
            };
        }
    }

    /// A switch that is stored as the words "on" and "off".
    pub(super) fn on_off_words(&self) -> bool {
        self.ctl == Ctl::Toggle && !self.options.is_empty()
    }

    pub(super) fn is_on(&self) -> bool {
        self.value == true || self.value == "on"
    }

    /// The value a switch writes when turned `on`.
    pub(super) fn switch_value(&self, on: bool) -> Value {
        if self.on_off_words() {
            Value::String(if on { "on" } else { "off" }.to_owned())
        } else {
            Value::Bool(on)
        }
    }

    /// The key as written in the config file: `[section] name`.
    pub(super) fn file_name(&self) -> String {
        match self.key.split_once('.') {
            Some((section, name)) => format!("[{section}] {name}"),
            None => self.key.clone(),
        }
    }

    /// The control a row draws for this setting, so focus can return to it.
    pub(super) fn control_target(&self) -> super::Target {
        use super::Target;
        let key = self.key.clone();
        if self.file_only {
            // A config-file-only row has no editor, only the button that copies its line.
            return Target::CopyToml(key);
        }
        match self.ctl {
            Ctl::Toggle => Target::Toggle(key),
            Ctl::Segmented | Ctl::Tiles => {
                let at = self.options.iter().position(|(v, _)| *v == self.value);
                Target::Option(key, at.unwrap_or(0))
            }
            Ctl::Select | Ctl::Font => Target::Select(key),
            Ctl::Slider => Target::Slider(key),
            Ctl::Swatch | Ctl::ColorWell => Target::Swatch(key, 0),
            Ctl::Chips => Target::ChipAdd(key),
            Ctl::Record => Target::Record(key),
            Ctl::File => Target::ChooseFile(key),
            Ctl::Text => Target::Text(key),
            Ctl::ReadOnly => Target::Search,
        }
    }

    /// The setting as a line of the config file, for copying: `[section]` then `name = value`.
    pub(super) fn toml(&self) -> String {
        self.toml_line(true)
    }

    /// The `name = value` line, with the `[section]` header above it when asked.
    fn toml_line(&self, header: bool) -> String {
        let (section, name) = self.key.split_once('.').unwrap_or(("", &self.key));
        let value = match &self.value {
            Value::String(s) => format!(
                "\"{}\"",
                s.replace('\\', "\\\\")
                    .replace('"', "\\\"")
                    .replace('\n', "\\n")
            ),
            other => other.to_string(),
        };
        if section.is_empty() || !header {
            format!("{name} = {value}")
        } else {
            format!("[{section}]\n{name} = {value}")
        }
    }

    /// The value for a closed select: a value no option matches (set in the config file, say) is
    /// shown as it is, marked Custom.
    pub(super) fn display_value(&self) -> String {
        let shown = self.display(&self.value);
        if matches!(self.ctl, Ctl::Select)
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
            Value::Number(n) if self.points_per_unit > 0.0 => format!(
                "{} points",
                (n.as_f64().unwrap_or(0.0) * f64::from(self.points_per_unit)).round()
            ),
            Value::Number(n) if self.unit.is_empty() => n.to_string(),
            Value::Number(n) if self.unit == "%" => format!("{n}%"),
            Value::Number(n) if self.unit == "s" && n.as_u64().is_some() => {
                human_seconds(n.as_u64().unwrap_or(0))
            }
            Value::Number(n) => format!("{n} {}", self.unit),
            Value::String(s) if s.is_empty() => "Default".into(),
            Value::String(s) => s.clone(),
            other => other.to_string(),
        }
    }

    /// The members of a comma separated list, trimmed, without empty entries.
    pub(super) fn list(&self) -> Vec<String> {
        self.value
            .as_str()
            .unwrap_or("")
            .split(',')
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty())
            .collect()
    }
}

/// A length of time in whole seconds as a person says it: the largest unit that divides it evenly
/// ("1 hour", "90 seconds").
pub(super) fn human_seconds(secs: u64) -> String {
    let plural = |n: u64, unit: &str| format!("{n} {unit}{}", if n == 1 { "" } else { "s" });
    match secs {
        0 => "0 seconds".to_owned(),
        s if s % 86_400 == 0 => plural(s / 86_400, "day"),
        s if s % 3_600 == 0 => plural(s / 3_600, "hour"),
        s if s % 60 == 0 => plural(s / 60, "minute"),
        s => plural(s, "second"),
    }
}

/// Settings of one section, as the rows the window draws.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Row {
    pub title: String,
    pub help: String,
    /// Indexes into the model's settings; several for a grouped row.
    pub members: Vec<usize>,
}

/// An agent program Seyal found (or did not) on this machine, from `integration.inventory`.
#[derive(Clone, Debug, PartialEq)]
pub(in crate::app) struct Integration {
    pub kind: String,
    pub installed: bool,
    pub path: String,
    pub resume: bool,
    pub hook_snippet: bool,
}

/// One key binding of the Shortcuts page, from `keys.list`.
#[derive(Clone, Debug, PartialEq)]
pub(in crate::app) struct Binding {
    pub chord: String,
    pub action: String,
    pub title: String,
    pub context: String,
}

/// What the page shows beyond the registry: data other actions provide.
#[derive(Clone, Copy, Default)]
pub(super) struct PageData<'a> {
    pub integrations: &'a [Integration],
    pub bindings: &'a [Binding],
    /// Key bindings a file asked for that were not applied (`keys.conflicts` `problems`).
    pub key_problems: &'a [String],
    pub filter: &'a str,
    /// The worker has not answered yet.
    pub loading: bool,
    /// Why the terminal colours do not follow the theme (a deliberate override), if they do not.
    pub theme_override: Option<&'a str>,
    pub homes: Option<&'a Homes>,
}

/// A button of the "Configuration file" card.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::app) enum ConfigAction {
    CopyPath,
    Reload,
    Check,
    ResetAll,
    /// Ends a terminal-colours override: the panes follow the theme again.
    UseThemeColours,
    /// Ends an interface-font override (the window row for it is gone): the system font again.
    UseSystemFont,
    /// `keys.reset`: every key back to Seyal's default, with Undo.
    ResetShortcuts,
    /// `keys.import`: the "Bring your keys" screen.
    BringKeys,
    /// `privacy.export`: settings, layout and history to a file in a folder the person picks.
    ExportData,
    /// `history.clear`, through the same confirmation the palette asks.
    ClearHistory,
    /// `dispatch.policy`: choose who starts queued agent tasks.
    DispatchPolicy,
    /// `privacy.delete`: the palette's form of the kinds of data, then its typed confirmation.
    DeleteData,
}

impl ConfigAction {
    /// A button that destroys something: drawn in the danger role.
    pub(super) fn danger(self) -> bool {
        matches!(self, Self::ClearHistory | Self::DeleteData)
    }
}

/// A row of chips that runs one typed action when a chip is chosen: the homes of commands that
/// used to be typed into the palette.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::app) enum Pick {
    /// `keys.preset`
    ShortcutStyle,
    /// `layout.scheme.set` for the open tab.
    SplitStyle,
}

impl Pick {
    pub(super) fn action(self) -> &'static str {
        match self {
            Self::ShortcutStyle => "keys.preset",
            Self::SplitStyle => "layout.scheme.set",
        }
    }
}

/// The chips of one `Pick` row: the values Core declares for the action's parameter.
#[derive(Clone, Debug, PartialEq)]
pub(in crate::app) struct Choice {
    pub pick: Pick,
    pub title: String,
    pub help: String,
    /// (value Core takes, words shown)
    pub options: Vec<(String, String)>,
    pub current: Option<String>,
}

/// A command that moved into Settings, listed among search results.
#[derive(Clone, Debug, PartialEq)]
pub(in crate::app) struct Found {
    pub title: String,
    /// "Privacy › Your data · what it does"
    pub help: String,
    pub target: super::Target,
    pub section: String,
}

/// An agent program with Seyal's status hook, as `hooks.install` reports it (a dry run).
#[derive(Clone, Debug, PartialEq)]
pub(in crate::app) struct HookState {
    pub kind: String,
    pub connected: bool,
}

/// What the homes of moved commands need beyond the registry's settings.
#[derive(Clone, Debug, Default, PartialEq)]
pub(in crate::app) struct Homes {
    /// The values `keys.preset` declares, and the one in force ("standard" when none).
    pub presets: Vec<String>,
    pub preset: String,
    /// The values `layout.scheme.set` declares, and the open tab's.
    pub schemes: Vec<String>,
    pub scheme: Option<String>,
    /// Agents found that take a status hook.
    pub hooks: Vec<HookState>,
}

#[derive(Clone, Debug, PartialEq)]
pub(super) enum Item {
    /// The bold title over a soft card of rows.
    Card(String),
    Row(Row),
    /// A row with a button that runs an action.
    Action {
        action: ConfigAction,
        title: String,
        help: String,
        button: String,
    },
    /// A row that opens another page.
    Link {
        title: String,
        help: String,
        section: String,
    },
    /// Names of the agent programs found on this machine, and whether the list is still loading.
    Detected(Vec<String>, bool),
    /// The filter field above the bindings.
    KeyLookup,
    BindingFilter,
    Binding(Binding),
    /// A live drawing of the terminal text and cursor settings.
    Preview(Preview),
    /// A line of plain text under the cards.
    Note(String),
    Choice(Choice),
    /// The one Agent status switch with a chip for each agent found, and whether the list is
    /// still loading.
    AgentStatus(Vec<HookState>, bool),
    Found(Found),
}

/// Live previews that sit in a page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Preview {
    /// Font family, size, line height and style.
    Font,
    /// Cursor shape and blink.
    Cursor,
    /// Pane signals (existing sample panes).
    Signals,
}

#[derive(Clone, Debug, Default)]
pub(in crate::app) struct Model {
    pub settings: Vec<Setting>,
}

/// A section of the navigator, in Core's order.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Section {
    pub id: String,
    pub label: String,
    pub summary: String,
    /// Sections of one cluster sit together; a gap separates clusters.
    pub cluster: u8,
}

impl Model {
    /// The fixed, single-setting values that can be picked outside the full Settings window.
    /// Settings with consent, discovery or a compound placement keep their dedicated controls.
    pub(super) fn palette_choices(
        &self,
    ) -> Vec<(super::super::form::Choice, super::super::form::Form)> {
        use crate::app::form::{Choice, Control, Field, Form};
        self.settings
            .iter()
            .enumerate()
            .filter(|(index, setting)| {
                self.applies(*index)
                    && !setting.file_only
                    && !setting.consent
                    && !setting.discovered
                    && setting.placement.is_empty()
            })
            .filter_map(|(_, setting)| {
                let options = match setting.ctl {
                    Ctl::Toggle => vec![
                        (setting.switch_value(true), "On".to_owned()),
                        (setting.switch_value(false), "Off".to_owned()),
                    ],
                    Ctl::Segmented | Ctl::Tiles | Ctl::Select => setting.options.clone(),
                    _ => return None,
                };
                let mut current = None;
                let options: Vec<_> = options
                    .into_iter()
                    .enumerate()
                    .map(|(at, (value, label))| {
                        let mut option = Choice::new(label.as_str(), label.as_str());
                        if value == setting.value {
                            current = Some(at);
                            option.badge = Some("In use".into());
                        }
                        if value == setting.default {
                            option.detail = Some("Default".into());
                        }
                        option.parameter = Some(value);
                        option
                    })
                    .collect();
                if options.is_empty() {
                    return None;
                }
                let mut row = Choice::new(&setting.key, &setting.label);
                row.detail = Some(format!(
                    "{} · Default is {}",
                    setting.section_label,
                    setting.display(&setting.default)
                ));
                let mut value = Field::new("value", "Value", Control::Pick(options));
                value.unset = current.is_none();
                value.index = current.unwrap_or(0);
                let mut form =
                    Form::new("settings.set", &setting.label, "Keep Setting", vec![value]);
                form.preset = Map::from_iter([("key".into(), Value::String(setting.key.clone()))]);
                Some((row, form))
            })
            .collect()
    }

    pub(super) fn parse(rows: &Value) -> Self {
        let mut settings: Vec<Setting> = rows
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(parse_setting)
            .collect();
        settings.sort_by_key(|s| (s.section_order, s.order, s.key.clone()));
        let mut model = Self { settings };
        model.derive_placements();
        model
    }

    /// Gives a placement setting the options and current value its control shows: the option
    /// whose state holds now, and "changed" when any setting it writes is changed. The stored
    /// setting keeps its own value; this is only what the row displays.
    fn derive_placements(&mut self) {
        for i in 0..self.settings.len() {
            if self.settings[i].placement.is_empty() {
                continue;
            }
            let holds = |pairs: &[(String, Value)]| {
                pairs.iter().all(|(k, v)| {
                    self.settings
                        .iter()
                        .find(|s| &s.key == k)
                        .is_some_and(|s| &s.raw == v)
                })
            };
            let current = self.settings[i]
                .placement
                .iter()
                .find(|p| p.matches.iter().any(|m| holds(m)))
                .map(|p| Value::String(p.id.clone()));
            let changed = self.settings[i]
                .placement
                .iter()
                .flat_map(|p| p.sets.iter().map(|(k, _)| k))
                .any(|k| self.settings.iter().any(|s| &s.key == k && s.changed));
            let s = &mut self.settings[i];
            s.options = s
                .placement
                .iter()
                .map(|p| (Value::String(p.id.clone()), p.label.clone()))
                .collect();
            s.value = current.unwrap_or(Value::Null);
            s.changed = changed;
        }
    }

    /// Takes the current values from a list read without presentation. False when the list does
    /// not match the settings this model has (the window was built from another registry).
    pub(super) fn update_values(&mut self, rows: &Value) -> bool {
        let Some(rows) = rows.as_array() else {
            return false;
        };
        let mut seen = 0;
        for row in rows {
            let Some(s) = row["key"]
                .as_str()
                .and_then(|k| self.settings.iter_mut().find(|s| s.key == k))
            else {
                return false;
            };
            s.value = row["value"].clone();
            s.raw = s.value.clone();
            s.normalize();
            s.changed = row["changed"] == true;
            s.portable = row["portable"] == true;
            seen += 1;
        }
        self.derive_placements();
        seen == self.settings.len()
    }

    pub(in crate::app) fn get(&self, key: &str) -> Option<&Setting> {
        self.settings.iter().find(|s| s.key == key)
    }

    /// The config-file text of a row: the setting itself, or every member of its group (one
    /// `[section]` header per run of keys from the same table).
    pub(super) fn row_toml(&self, key: &str) -> Option<String> {
        let s = self.get(key)?;
        let Some((id, ..)) = &s.group else {
            return Some(s.toml());
        };
        let mut members: Vec<&Setting> = self
            .settings
            .iter()
            .filter(|m| m.group.as_ref().map(|g| &g.0) == Some(id))
            .collect();
        members.sort_by_key(|m| m.order);
        let mut out = String::new();
        let mut table = "";
        for m in members {
            let t = m.key.split_once('.').map_or("", |(t, _)| t);
            if t != table || out.is_empty() {
                if !out.is_empty() {
                    out.push('\n');
                }
                if !t.is_empty() {
                    out.push_str(&format!("[{t}]\n"));
                }
                table = t;
            }
            out.push_str(&m.toml_line(false));
            out.push('\n');
        }
        Some(out.trim_end().to_owned())
    }

    pub(super) fn sections(&self) -> Vec<Section> {
        let mut out: Vec<(usize, Section)> = Vec::new();
        for s in &self.settings {
            if !out.iter().any(|(_, x)| x.id == s.section) {
                out.push((
                    s.section_order,
                    Section {
                        id: s.section.clone(),
                        label: s.section_label.clone(),
                        summary: s.section_summary.clone(),
                        cluster: s.section_cluster,
                    },
                ));
            }
        }
        out.sort_by_key(|(order, _)| *order);
        out.into_iter().map(|(_, s)| s).collect()
    }

    /// The items of a page: cards in Core's order, then the data the page adds.
    pub(super) fn section_items(&self, section: &str, data: &PageData) -> Vec<Item> {
        let members: Vec<usize> = (0..self.settings.len())
            .filter(|&i| self.settings[i].section == section)
            .collect();
        let mut cards: Vec<(String, Vec<Row>)> = Vec::new();
        for row in self.rows_of(&members) {
            let card = self.settings[row.members[0]].card.clone();
            match cards.iter_mut().find(|(c, _)| *c == card) {
                Some((_, rows)) => rows.push(row),
                None => cards.push((card, vec![row])),
            }
        }
        let mut items: Vec<Item> = Vec::new();
        if section == "shortcuts" {
            items.push(Item::Card(String::new()));
            items.push(Item::KeyLookup);
            self.shortcut_style_items(data, &mut items);
        }
        for (title, rows) in cards {
            // A card of one row named as the card needs no second heading over it.
            let heading = if rows.len() == 1 && rows[0].title == title {
                String::new()
            } else {
                title.clone()
            };
            items.push(Item::Card(heading));
            for row in rows {
                let key = self.settings[row.members[0]].key.clone();
                items.push(Item::Row(row));
                match key.as_str() {
                    // The agents found on this machine, from the PATH and the detection
                    // manifest, shown under the one integration switch. Per-agent details
                    // (resume, hooks) are in the config file and `integration.inventory`.
                    "mcp.grant" => items.push(Item::Detected(
                        data.integrations
                            .iter()
                            .filter(|i| i.installed)
                            .map(|i| super::draw::integration_name(&i.kind))
                            .collect(),
                        data.loading && data.integrations.is_empty(),
                    )),
                    // The interface font has no row of its own (the terminal font is the one
                    // font a person chooses); a value an older window or the file set is shown
                    // here with a way back, so it never hides.
                    "term.font_family" => {
                        if let Some(font) = self.get("ui.font").filter(|s| s.value != s.default) {
                            items.push(Item::Action {
                                action: ConfigAction::UseSystemFont,
                                title: "Window font".to_owned(),
                                help: format!(
                                    "ui.font is {}, not the system font.",
                                    font.value.as_str().unwrap_or_default()
                                ),
                                button: "Use system font".to_owned(),
                            });
                        }
                    }
                    "term.font_ligatures" => items.push(Item::Preview(Preview::Font)),
                    "term.cursor_blink" => items.push(Item::Preview(Preview::Cursor)),
                    "ui.pane_signals" => items.push(Item::Preview(Preview::Signals)),
                    "mux.cwd_inherit" => items.push(Item::Link {
                        title: "Where new agents split".to_owned(),
                        help:
                            "Panes per tab and the split scheme for new agents live under Agents."
                                .to_owned(),
                        section: "agents".to_owned(),
                    }),
                    _ => {}
                }
            }
            self.card_homes(section, &title, data, &mut items);
            if section == "themes" && title == "Theme" {
                if let Some(why) = data.theme_override {
                    items.push(Item::Action {
                        action: ConfigAction::UseThemeColours,
                        title: "The terminal colours do not follow the theme".to_owned(),
                        help: why.to_owned(),
                        button: "Use theme colours".to_owned(),
                    });
                }
                let pinned = self
                    .settings
                    .iter()
                    .find(|s| s.key == "ui.appearance")
                    .and_then(|s| s.value.as_str());
                let note = match pinned {
                    Some("light") => "Light is pinned until you choose System or Dark.",
                    Some("dark") => "Dark is pinned until you choose System or Light.",
                    _ => "System follows the operating system.",
                };
                items.push(Item::Note(note.to_owned()));
            }
            if section == "general" && title == "Updates" {
                items.push(Item::Card("Configuration file".to_owned()));
                for (action, title, help, button) in [
                    (
                        ConfigAction::CopyPath,
                        "Config file",
                        "Edits made here save to your config file. Copy its location to open it in your editor.",
                        "Copy path",
                    ),
                    (
                        ConfigAction::Reload,
                        "Reload configuration",
                        "Read the file again now. Seyal also notices changes by itself.",
                        "Reload",
                    ),
                    (
                        ConfigAction::Check,
                        "Check for problems",
                        "Lists every entry that was ignored, with its line.",
                        "Check",
                    ),
                    (
                        ConfigAction::ResetAll,
                        "Reset everything",
                        "Shows what would change before it changes anything, and offers Undo.",
                        "Reset all…",
                    ),
                ] {
                    items.push(Item::Action {
                        action,
                        title: title.to_owned(),
                        help: help.to_owned(),
                        button: button.to_owned(),
                    });
                }
            }
        }
        if section == "privacy" {
            items.push(Item::Card("Your data".to_owned()));
            for (action, title, help, button) in [
                (
                    ConfigAction::ExportData,
                    "Export my data",
                    "Settings, layout and history to a file. Secrets are left out.",
                    "Export\u{2026}",
                ),
                (
                    ConfigAction::ClearHistory,
                    "Clear command history",
                    "Deletes recorded command history only.",
                    "Clear\u{2026}",
                ),
                (
                    ConfigAction::DeleteData,
                    "Delete stored data",
                    "Choose the kinds, then confirm. This cannot be undone.",
                    "Delete\u{2026}",
                ),
            ] {
                items.push(Item::Action {
                    action,
                    title: title.to_owned(),
                    help: help.to_owned(),
                    button: button.to_owned(),
                });
            }
        }
        if section == "shortcuts" {
            items.push(Item::Card("Bindings".to_owned()));
            if let Some(first) = data.key_problems.first() {
                let n = data.key_problems.len();
                items.push(Item::Note(if n == 1 {
                    format!("A shortcut from your files was not applied. {first}")
                } else {
                    format!(
                        "{n} shortcuts from your files were not applied. {first} (+{} more)",
                        n - 1
                    )
                }));
            }
            items.push(Item::BindingFilter);
            let q = crate::app::form::fold(crate::app::form::trim_spaces(data.filter));
            let mut shown = 0;
            for b in data.bindings {
                if q.is_empty()
                    || crate::app::form::fold(&b.title).contains(&q)
                    || crate::app::form::fold(&b.chord).contains(&q)
                    || crate::app::form::fold(&b.action).contains(&q)
                {
                    items.push(Item::Binding(b.clone()));
                    shown += 1;
                }
            }
            if shown == 0 {
                items.push(Item::Note(if data.bindings.is_empty() && data.loading {
                    "Loading shortcuts\u{2026}".to_owned()
                } else if data.bindings.is_empty() {
                    "No key bindings were listed.".to_owned()
                } else {
                    format!("No binding matches \u{201c}{}\u{201d}.", data.filter.trim())
                }));
            }
        }
        items
    }

    /// The chips and the reset row of the Shortcuts page's first card.
    fn shortcut_style_items(&self, data: &PageData, items: &mut Vec<Item>) {
        // The row below carries the name; a second heading over it would repeat it.
        items.push(Item::Card(String::new()));
        if let Some(h) = data.homes.filter(|h| !h.presets.is_empty()) {
            items.push(Item::Choice(Choice {
                pick: Pick::ShortcutStyle,
                title: "Shortcut style".to_owned(),
                help: "One choice sets every key. Your own changes stay.".to_owned(),
                options: labelled(&h.presets),
                current: Some(h.preset.clone()),
            }));
        }
        items.push(Item::Action {
            action: ConfigAction::ResetShortcuts,
            title: "Reset shortcuts".to_owned(),
            help: "Back to Seyal's default keys. Undo is offered.".to_owned(),
            button: "Reset".to_owned(),
        });
        items.push(Item::Action {
            action: ConfigAction::BringKeys,
            title: "Bring your keys".to_owned(),
            help: "Use the keys of a tmux file or a TOML file. You see each key first.".to_owned(),
            button: "Choose File…".to_owned(),
        });
    }

    /// Rows that follow a card of the registry on its page: the homes of commands that left the
    /// palette.
    fn card_homes(&self, section: &str, card: &str, data: &PageData, items: &mut Vec<Item>) {
        match (section, card) {
            ("workspaces", "Splits") => {
                if let Some(h) = data.homes.filter(|h| !h.schemes.is_empty()) {
                    items.push(Item::Choice(Choice {
                        pick: Pick::SplitStyle,
                        title: "Split style".to_owned(),
                        help: "How new panes are placed when you split this tab.".to_owned(),
                        options: labelled(&h.schemes),
                        current: h.scheme.clone(),
                    }));
                }
            }
            ("agents", _) if self.get("mcp.grant").is_some_and(|s| s.card == card) => {
                items.push(Item::Card("Agent status".to_owned()));
                items.push(Item::AgentStatus(
                    data.homes.map(|h| h.hooks.clone()).unwrap_or_default(),
                    data.loading,
                ));
                items.push(Item::Card("Queued tasks".to_owned()));
                items.push(Item::Action {
                    action: ConfigAction::DispatchPolicy,
                    title: "Dispatch policy".to_owned(),
                    help: "Choose who starts queued agent tasks.".to_owned(),
                    button: "Choose Policy…".to_owned(),
                });
            }
            _ => {}
        }
    }

    /// Rows for search results given in rank order; a grouped row appears once, at its best match.
    pub(super) fn result_rows(&self, keys: &[String]) -> Vec<Row> {
        let members: Vec<usize> = keys
            .iter()
            .filter_map(|k| self.settings.iter().position(|s| &s.key == k))
            .collect();
        // Each result says where the setting lives, ahead of its help.
        self.rows_of(&members)
            .into_iter()
            .map(|mut row| {
                let s = &self.settings[row.members[0]];
                let path = format!("{} \u{203a} {}", s.section_label, s.card);
                row.help = if row.help.is_empty() {
                    path
                } else {
                    format!("{path} \u{b7} {}", row.help)
                };
                row
            })
            .collect()
    }

    /// Whether the setting matters now: the setting it depends on has one of the values it needs.
    fn applies(&self, i: usize) -> bool {
        if self.settings[i].hidden {
            return false;
        }
        match &self.settings[i].applies_when {
            Some((key, values)) => self
                .settings
                .iter()
                .find(|s| &s.key == key)
                .is_none_or(|s| values.contains(&s.value)),
            None => true,
        }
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
            if !self.applies(i) {
                continue;
            }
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

/// A value Core declares, in the words a form shows for it.
fn labelled(values: &[String]) -> Vec<(String, String)> {
    values
        .iter()
        .map(|v| (v.clone(), crate::app::form_build::humanize(v)))
        .collect()
}

fn pairs(v: &Value) -> Vec<(String, Value)> {
    v.as_array()
        .into_iter()
        .flatten()
        .filter_map(|p| Some((p["key"].as_str()?.to_owned(), p["value"].clone())))
        .collect()
}

fn parse_place(p: &Value) -> Option<Place> {
    Some(Place {
        id: p["id"].as_str()?.to_owned(),
        label: p["label"].as_str()?.to_owned(),
        sets: pairs(&p["sets"]),
        matches: p["matches"]
            .as_array()
            .into_iter()
            .flatten()
            .map(pairs)
            .collect(),
    })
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
    let mut setting = Setting {
        key: row["key"].as_str()?.to_owned(),
        value: row["value"].clone(),
        raw: row["value"].clone(),
        default: row["default"].clone(),
        changed: row["changed"] == true,
        portable: row["portable"] == true,
        consent: p["consent"] == true,
        label: p["label"].as_str()?.to_owned(),
        help: p["help"].as_str().unwrap_or("").to_owned(),
        consequence: p["consequence"].as_str().unwrap_or("").to_owned(),
        ctl: Ctl::parse(p["control"].as_str()?),
        declared: Ctl::parse(p["control"].as_str()?),
        discovered: p["choices_from"].as_str().is_some_and(|v| !v.is_empty()),
        options,
        unit: p["unit"].as_str().unwrap_or("").to_owned(),
        section: p["section"].as_str()?.to_owned(),
        section_label: p["section_label"].as_str().unwrap_or("").to_owned(),
        section_summary: p["section_summary"].as_str().unwrap_or("").to_owned(),
        section_cluster: p["section_cluster"].as_u64().unwrap_or(0) as u8,
        section_order: p["section_order"].as_u64().unwrap_or(99) as usize,
        card: p["card"].as_str().unwrap_or("More").to_owned(),
        order: p["order"].as_u64().unwrap_or(9999) as usize,
        group,
        range: int_range,
        file_only: p["file_only"] == true,
        placement: p["placement"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(parse_place)
            .collect(),
        hidden: p["hidden"] == true,
        points_per_unit: p["points_per_unit"].as_f64().unwrap_or(0.0) as f32,
        applies_when: p["applies_when"]["key"].as_str().map(|k| {
            (
                k.to_owned(),
                p["applies_when"]["values"]
                    .as_array()
                    .cloned()
                    .unwrap_or_default(),
            )
        }),
    };
    setting.normalize();
    Some(setting)
}

#[cfg(test)]
#[test]
fn p08b_shortcuts_has_a_key_lookup_control() {
    let items =
        Model::parse(&serde_json::json!([])).section_items("shortcuts", &PageData::default());
    assert!(items.contains(&Item::KeyLookup));
}
