//! The parameter step as a form: one labelled control per parameter instead of typed raw ids.
//! The model is pure (no drawing, no window) so every control, the focus order and the
//! validation are tested directly. The schema comes from Core (`args` on an action row: name,
//! type, choices, and `kind` for references and folders); nothing here names an action.

use serde_json::{Map, Value, json};

/// One option of a choice or a picker.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Choice {
    pub value: String,
    pub label: String,
    /// A second line or trailing text (a version, a path).
    pub detail: Option<String>,
    /// A short state shown at the right edge ("Ready", "Not installed").
    pub badge: Option<String>,
    /// Cannot be picked; the reason is in `detail`.
    pub disabled: bool,
}

impl Choice {
    pub(super) fn new(value: impl Into<String>, label: impl Into<String>) -> Self {
        Self {
            value: value.into(),
            label: label.into(),
            detail: None,
            badge: None,
            disabled: false,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(super) enum Control {
    /// Free text.
    Text,
    /// Preserved multiline text with a UTF-8 byte limit and a bounded visible row count.
    Multiline {
        max_bytes: usize,
        rows: usize,
    },
    /// A number, with a stepper. `integer` rounds the step and refuses fractions.
    Number {
        min: Option<f64>,
        max: Option<f64>,
        integer: bool,
    },
    Toggle,
    /// A few options side by side; Left and Right change it.
    Choice(Vec<Choice>),
    /// Rows of live things (panes, tabs, workspaces, agents); Up and Down change it.
    Pick(Vec<Choice>),
    /// A folder: a text field with a Choose… button.
    Folder,
    /// A repository folder: the text field and Choose… of a folder, with the repositories Core
    /// knows listed under it. Up and Down move through the list; typing or choosing a folder
    /// names any other.
    Repository(Vec<Choice>),
    /// A read-only line of a result (its text is the value).
    Value,
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Field {
    pub key: String,
    pub label: String,
    pub help: Option<String>,
    /// Faint text in an empty text box saying what to type.
    pub placeholder: Option<String>,
    pub optional: bool,
    pub control: Control,
    /// Text, number and folder value.
    pub text: String,
    /// Byte position in the field. An untouched field starts at the end of its value.
    caret: Option<usize>,
    pub on: bool,
    /// Selected option of a choice or picker.
    pub index: usize,
    pub error: Option<String>,
    /// How an array or object text is read back.
    pub hint: Option<String>,
    /// A switch that must be on before the form can run (a consent).
    pub must_be_on: bool,
    /// A picker with nothing chosen yet: the person must choose, nothing is pre-selected.
    pub unset: bool,
    /// The first row of a long list that is drawn. Drawing moves it only as far as needed to
    /// keep the chosen row in view (it is read and kept by the layout, hence the cell).
    pub window: std::cell::Cell<usize>,
    /// The person scrolled the list with the wheel: the window stays put, the chosen row may
    /// be out of it, until the next key or click chooses a row.
    pub browsing: bool,
    /// What the parameter refers to (`layout`, `agent`, `tab`, ...), as Core declares it.
    pub kind: Option<String>,
}

impl Field {
    pub(super) fn new(key: &str, label: &str, control: Control) -> Self {
        Self {
            key: key.into(),
            label: label.into(),
            help: None,
            placeholder: None,
            optional: false,
            control,
            text: String::new(),
            caret: None,
            on: false,
            index: 0,
            unset: false,
            kind: None,
            error: None,
            hint: None,
            must_be_on: false,
            window: std::cell::Cell::new(0),
            browsing: false,
        }
    }

    pub(super) fn options(&self) -> &[Choice] {
        match &self.control {
            Control::Choice(o) | Control::Pick(o) | Control::Repository(o) => o,
            _ => &[],
        }
    }

    fn accepts_text(&self) -> bool {
        matches!(
            self.control,
            Control::Text
                | Control::Multiline { .. }
                | Control::Number { .. }
                | Control::Folder
                | Control::Repository(_)
        )
    }

    pub(super) fn caret(&self) -> usize {
        self.text
            .floor_char_boundary(self.caret.unwrap_or(self.text.len()).min(self.text.len()))
    }

    fn move_caret(&mut self, key: &FormKey, selected: bool) -> bool {
        let at = self.caret();
        let multiline = matches!(self.control, Control::Multiline { .. });
        let line_start = if multiline {
            self.text[..at].rfind('\n').map_or(0, |index| index + 1)
        } else {
            0
        };
        let line_end = if multiline {
            self.text[at..]
                .find('\n')
                .map_or(self.text.len(), |index| at + index)
        } else {
            self.text.len()
        };
        let to = match key {
            FormKey::Home => line_start,
            FormKey::End => line_end,
            FormKey::Left if selected => 0,
            FormKey::Right if selected => self.text.len(),
            FormKey::Left => self.text[..at]
                .char_indices()
                .next_back()
                .map_or(0, |(i, _)| i),
            FormKey::Right => at + self.text[at..].chars().next().map_or(0, char::len_utf8),
            FormKey::Up | FormKey::Down if multiline => {
                let column = self.text[line_start..at].chars().count();
                let target_start = if matches!(key, FormKey::Up) {
                    line_start
                        .checked_sub(1)
                        .map(|before| self.text[..before].rfind('\n').map_or(0, |index| index + 1))
                } else {
                    (line_end < self.text.len()).then_some(line_end + 1)
                };
                let Some(target_start) = target_start else {
                    return false;
                };
                let target_end = self.text[target_start..]
                    .find('\n')
                    .map_or(self.text.len(), |index| target_start + index);
                target_start
                    + self.text[target_start..target_end]
                        .char_indices()
                        .nth(column)
                        .map_or(target_end - target_start, |(index, _)| index)
            }
            _ => return false,
        };
        self.caret = Some(to);
        true
    }

    fn insert(&mut self, text: &str) {
        let at = self.caret();
        self.text.insert_str(at, text);
        self.caret = Some(at + text.len());
    }

    fn insert_checked(&mut self, text: &str) -> bool {
        if let Control::Multiline { max_bytes, .. } = self.control
            && self.text.len().saturating_add(text.len()) > max_bytes
        {
            self.error = Some(format!("This field is limited to {max_bytes} UTF-8 bytes."));
            return false;
        }
        self.insert(text);
        true
    }

    /// The listed repository the text names, if it names one.
    pub(super) fn repository_at(&self) -> Option<usize> {
        let typed = self.text.trim();
        match &self.control {
            Control::Repository(list) => list.iter().position(|c| c.value == typed),
            _ => None,
        }
    }

    /// The selected option's value, when it can be picked.
    pub(super) fn picked(&self) -> Option<&Choice> {
        self.options()
            .get(self.index)
            .filter(|c| !c.disabled && !self.unset)
    }
}

/// What a key did to the form; the window acts on it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Outcome {
    Nothing,
    Changed,
    Cancel,
    /// Go back to the list the form was opened from.
    Back,
    Submit,
    /// Open a folder chooser for the field at this index.
    ChooseFolder(usize),
}

/// A key, independent of the windowing library.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum FormKey {
    Text(String),
    /// Clipboard or composed text for the focused field, taken whole or not at all.
    Paste(String),
    /// Select everything in the focused field.
    SelectAll,
    Backspace,
    Left,
    Right,
    Home,
    End,
    Up,
    Down,
    Tab,
    BackTab,
    Space,
    Enter,
    /// ⌥⏎: run, opening beside the focused pane instead of in a new tab, where the form offers it.
    AltEnter,
    Escape,
}

/// What the form does when it runs.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Kind {
    /// Runs the action with the field values.
    Generic,
    /// Starts an agent on a task: `presets` is Core's `agent.presets` answer, kept so the
    /// permission choices follow the chosen agent; `repo` is the folder when Core confirmed it is
    /// in a git repository; `branch_edited` stops the branch name following the task.
    StartAgent {
        presets: Vec<Value>,
        repo: Option<String>,
        branch_edited: bool,
    },
    /// A person-reviewed handoff to a newly started agent in another folder.
    Handover,
    /// Removes a worktree: its `name` choices follow the chosen repository. Each entry is a
    /// repository path and the worktrees Core reported for it.
    RemoveWorktree { by_repo: Vec<(String, Vec<Choice>)> },
    /// The result of creating a worktree; Run opens it in a tab and Cancel is "Done".
    Created,
    /// A form of the Connections Pods view (`connections_pods.rs`): it checks its own values and
    /// Cancel returns to the view.
    Pods,
    /// The sentence that saves a port forward (`cx/forward_form.rs`).
    Forward(Box<super::cx::forward_form::Sheet>),
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Form {
    pub action: String,
    pub title: String,
    /// One line under the title saying what the action does.
    pub description: Option<String>,
    pub submit: String,
    pub fields: Vec<Field>,
    /// Field index, then Cancel, then the submit button.
    pub focus: usize,
    /// Values already decided (the current pane, a placement).
    pub preset: Map<String, Value>,
    pub kind: Kind,
    /// Why the form cannot run at all (no installed agent).
    pub blocked: Option<String>,
    /// The action asks for `confirm`: the confirmation card runs it, not this form.
    pub confirm: bool,
    /// Esc steps back to the list (the form was opened from it); otherwise Esc cancels.
    pub can_back: bool,
    /// Focus is on the Choose... button of the focused folder field.
    pub on_choose: bool,
    /// The whole text of the focused field is selected: typing replaces it.
    pub selected: bool,
    /// The action is running; the form stays up, with what was typed, until Core answers.
    pub busy: bool,
    /// The label of the button that leaves the form.
    pub cancel: String,
    /// Wheel distance (points) not yet worth a whole row.
    pub wheel: f32,
    /// Run with ⌥⏎: open beside the focused pane rather than in a new tab.
    pub split: bool,
    /// A second way to run the form, a button between Cancel and the submit button.
    pub also: Option<String>,
}

/// The most a paste adds to one field.
const MAX_PASTE: usize = 1024;
/// Several lines in a field that connects.
pub(crate) const PASTE_ONE: &str = "Paste one command at a time";
/// Several lines in any other field.
pub(crate) const PASTE_LINE: &str = "Paste one line at a time";
/// A paste into a number field that holds anything else.
pub(crate) const PASTE_NUMBER: &str = "Paste a number only";
/// Why a line that would be run or saved is not taken: cleaning it would change it.
pub(crate) const UNSHOWN_TEXT: &str = "It holds characters that cannot be shown";
pub(crate) const TOO_LONG_PASTE: &str =
    "Too long for this field (1024 characters). Nothing was added.";

/// The one line `text` stands for where it is run or saved: trailing newlines go, a line ending
/// in a backslash joins the next, and `None` when any further line says something.
pub(super) fn one_line(text: &str) -> Option<String> {
    // Typed text, a space included, is what it is.
    if !text.contains(['\n', '\r']) {
        return Some(text.to_owned());
    }
    let joined = text.replace("\r\n", "\n").replace("\\\n", "");
    let mut lines = joined
        .split(['\n', '\r'])
        .filter(|line| !line.trim().is_empty());
    let first = lines.next().unwrap_or("");
    lines.next().is_none().then(|| first.to_owned())
}

/// `text` as the one line a field whose Return can open or run something takes, else why it is
/// not taken. Nothing in it is changed or left out: several lines, and a line that cleaning
/// would change, are refused whole. Newlines go and joined lines join as in [`one_line`].
pub(crate) fn field_line(text: &str) -> Result<String, &'static str> {
    let line = one_line(text).ok_or(PASTE_LINE)?;
    if crate::app::text_safe::needs_clean(&line) {
        return Err(UNSHOWN_TEXT);
    }
    Ok(line)
}

/// [`field_line`] for a field that connects, which speaks of commands.
pub(crate) fn connection_line(text: &str) -> Result<String, &'static str> {
    field_line(text).map_err(|why| if why == PASTE_LINE { PASTE_ONE } else { why })
}

/// Whether the form of `action` says where to connect or what to save about it.
fn connects(action: &str) -> bool {
    ["host.", "remote.", "forward.", "key.", "token.", "kube."]
        .iter()
        .any(|family| action.starts_with(family))
}

/// `text` without the plain spaces at its ends. Any other space character is part of what was
/// typed.
pub(crate) fn trim_spaces(text: &str) -> &str {
    text.trim_matches(' ')
}

/// `text` as a typed query and a row are compared: lower case in any script, except that a
/// letter beyond ASCII whose lower case is or holds an ASCII one (the Kelvin sign, a dotted
/// capital I) stays itself, so it is only ever equal to itself. Words are then parted by plain
/// spaces only, and any other space is a character like any other.
pub(crate) fn fold(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if folds_to_ascii(c) {
            out.push(c);
        } else if c == 'ς' {
            // The small sigma at the end of a word is the letter it is anywhere else.
            out.push('σ');
        } else {
            out.extend(c.to_lowercase());
        }
    }
    out
}

fn folds_to_ascii(c: char) -> bool {
    !c.is_ascii() && c.to_lowercase().any(|l| l.is_ascii())
}

/// Whether a row ranked by Core's own search stays listed for `query`. Core folds and parts
/// words its own way: where that could differ, this window's comparison has to find it too.
pub(crate) fn also_found(row: &serde_json::Value, query: &str) -> bool {
    let differs = |c: char| !c.is_ascii() && (c.is_whitespace() || folds_to_ascii(c));
    if !query.chars().any(differs) {
        return true;
    }
    let fields = row.as_object().into_iter().flatten();
    let words: Vec<&str> = fields.filter_map(|(_, value)| value.as_str()).collect();
    let words = fold(&words.join(" "));
    fold(trim_spaces(query))
        .split(' ')
        .all(|word| words.contains(word))
}

/// The first line of `text`, at most `max` characters (never cut inside a character), with
/// control and bidirectional-override characters dropped so a paste cannot hide or reorder what
/// the field shows.
pub(super) fn clean_line(text: &str, max: usize) -> String {
    text.lines()
        .next()
        .unwrap_or("")
        .chars()
        .filter(|c| {
            !c.is_control()
                && !matches!(
                    *c,
                    '\u{200e}' | '\u{200f}' | '\u{061c}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'
                )
        })
        .take(max)
        .collect()
}

/// Keeps ordinary multiline spacing while removing control and bidi formatting characters.
pub(super) fn clean_multiline(text: &str) -> String {
    text.replace("\r\n", "\n")
        .replace('\r', "\n")
        .chars()
        .filter(|character| {
            *character == '\n' || *character == '\t' || !super::text_safe::risky(*character)
        })
        .collect()
}

fn is_blank(text: &str) -> bool {
    text.trim().is_empty()
}

impl Form {
    pub(super) fn new(action: &str, title: &str, submit: &str, fields: Vec<Field>) -> Self {
        Self {
            action: action.into(),
            title: title.into(),
            description: None,
            submit: submit.into(),
            fields,
            focus: 0,
            preset: Map::new(),
            kind: Kind::Generic,
            blocked: None,
            confirm: false,
            can_back: false,
            on_choose: false,
            selected: false,
            busy: false,
            cancel: "Cancel".into(),
            wheel: 0.0,
            split: false,
            also: None,
        }
    }

    pub(super) fn cancel_stop(&self) -> usize {
        self.fields.len()
    }

    pub(super) fn also_stop(&self) -> Option<usize> {
        self.also.as_ref().map(|_| self.fields.len() + 1)
    }

    pub(super) fn submit_stop(&self) -> usize {
        self.fields.len() + 1 + usize::from(self.also.is_some())
    }

    /// The second button was chosen (`plain`) or another way of running the form.
    pub(super) fn choose_also(&mut self, plain: bool) {
        if let Kind::Forward(sheet) = &mut self.kind {
            sheet.plain = plain;
        }
    }

    fn folder_at_focus(&self) -> bool {
        self.fields
            .get(self.focus)
            .is_some_and(|f| matches!(f.control, Control::Folder | Control::Repository(_)))
    }

    /// Tab order: a folder field is two stops (its text, then Choose...), then the next field,
    /// then Cancel, then the submit button.
    fn move_focus(&mut self, forward: bool) {
        self.selected = false;
        let stops = self.submit_stop() + 1;
        if forward {
            if self.folder_at_focus() && !self.on_choose {
                self.on_choose = true;
                return;
            }
            self.on_choose = false;
            self.focus = (self.focus + 1) % stops;
        } else {
            if self.on_choose {
                self.on_choose = false;
                return;
            }
            self.focus = (self.focus + stops - 1) % stops;
            self.on_choose = self.folder_at_focus();
        }
    }

    /// Handles one key. Enter runs the form from anywhere except on Cancel; Escape cancels.
    pub(super) fn key(&mut self, key: FormKey) -> Outcome {
        // While Core works the form is kept as it is; only leaving it is allowed.
        if self.busy && key != FormKey::Escape {
            return Outcome::Nothing;
        }
        if let Some(field) = self.fields.get_mut(self.focus) {
            field.browsing = false;
        }
        match key {
            FormKey::Escape => {
                return if self.can_back {
                    Outcome::Back
                } else {
                    Outcome::Cancel
                };
            }
            FormKey::SelectAll => {
                self.selected = self.fields.get(self.focus).is_some_and(Field::accepts_text);
                return Outcome::Changed;
            }
            FormKey::Tab => {
                self.move_focus(true);
                return Outcome::Changed;
            }
            FormKey::BackTab => {
                self.move_focus(false);
                return Outcome::Changed;
            }
            FormKey::Enter
                if self.focus < self.fields.len()
                    && matches!(self.fields[self.focus].control, Control::Multiline { .. })
                    && !self.on_choose =>
            {
                let at = self.focus;
                let field = &mut self.fields[at];
                field.error = None;
                field.insert_checked("\n");
                return Outcome::Changed;
            }
            FormKey::AltEnter => {
                if !matches!(self.kind, Kind::StartAgent { .. }) || self.focus == self.cancel_stop()
                {
                    return Outcome::Nothing;
                }
                self.split = true;
                return self.try_submit();
            }
            FormKey::Enter => {
                self.split = false;
                if self.focus == self.cancel_stop() {
                    return Outcome::Cancel;
                }
                if self.on_choose {
                    return Outcome::ChooseFolder(self.focus);
                }
                self.choose_also(Some(self.focus) == self.also_stop());
                return self.try_submit();
            }
            FormKey::Space if self.on_choose => return Outcome::ChooseFolder(self.focus),
            _ => {}
        }
        if self.focus >= self.cancel_stop() && self.focus <= self.submit_stop() {
            return match key {
                FormKey::Space => {
                    if self.focus == self.cancel_stop() {
                        Outcome::Cancel
                    } else {
                        self.choose_also(Some(self.focus) == self.also_stop());
                        self.try_submit()
                    }
                }
                FormKey::Left | FormKey::Up => {
                    self.move_focus(false);
                    Outcome::Changed
                }
                FormKey::Right | FormKey::Down => {
                    self.move_focus(true);
                    Outcome::Changed
                }
                _ => Outcome::Nothing,
            };
        }
        if self.on_choose {
            return Outcome::Nothing;
        }
        let at = self.focus;
        // A paste goes in whole or not at all, and says why not.
        let key = match key {
            FormKey::Paste(text) => {
                let replacing = self.selected;
                let line = if connects(&self.action) {
                    connection_line
                } else {
                    field_line
                };
                match self.fields.get_mut(at).filter(|f| f.accepts_text()) {
                    Some(field) => {
                        let held = if replacing {
                            0
                        } else {
                            field.text.chars().count()
                        };
                        let number = matches!(field.control, Control::Number { .. });
                        let why = match line(&text).and_then(|line| {
                            // A number goes in as pasted, never as the digits found in it.
                            if !number {
                                return Ok(line);
                            }
                            let line = trim_spaces(&line).to_owned();
                            let digit = |c: char| c.is_ascii_digit() || matches!(c, '-' | '.');
                            line.chars().all(digit).then_some(line).ok_or(PASTE_NUMBER)
                        }) {
                            Err(why) => why,
                            Ok(line) if held + line.chars().count() > MAX_PASTE => TOO_LONG_PASTE,
                            Ok(line) => return self.put(at, FormKey::Paste(line)),
                        };
                        field.error = Some(why.to_owned());
                        return Outcome::Changed;
                    }
                    None => FormKey::Paste(text),
                }
            }
            FormKey::Text(text) if crate::app::text_safe::needs_clean(&text) => {
                match self.fields.get_mut(at).filter(|f| f.accepts_text()) {
                    Some(field) => {
                        field.error = Some(UNSHOWN_TEXT.to_owned());
                        return Outcome::Changed;
                    }
                    None => FormKey::Text(text),
                }
            }
            key => key,
        };
        self.put(at, key)
    }

    /// [`Form::key`] once a paste is known to fit.
    fn put(&mut self, at: usize, key: FormKey) -> Outcome {
        let replacing = std::mem::take(&mut self.selected);
        if replacing
            && let Some(field) = self.fields.get_mut(at)
            && let Control::Multiline { max_bytes, .. } = field.control
            && let FormKey::Text(text) | FormKey::Paste(text) = &key
            && clean_multiline(text).len() > max_bytes
        {
            field.error = Some(format!("This field is limited to {max_bytes} UTF-8 bytes."));
            return Outcome::Changed;
        }
        if let Some(field) = self.fields.get_mut(at)
            && field.accepts_text()
            && field.move_caret(&key, replacing)
        {
            return Outcome::Changed;
        }
        if replacing
            && matches!(
                key,
                FormKey::Text(_) | FormKey::Paste(_) | FormKey::Backspace
            )
            && let Some(field) = self.fields.get_mut(at)
        {
            field.text.clear();
        }
        let key = if matches!(key, FormKey::Backspace) && replacing {
            // The field was emptied: whatever follows it follows the empty value too.
            self.field_changed(at);
            return Outcome::Changed;
        } else {
            key
        };
        let changed_agent = self.edit(at, key);
        if changed_agent == Outcome::Changed {
            self.field_changed(at);
        }
        changed_agent
    }

    /// Applies a key to the field at `at`.
    fn edit(&mut self, at: usize, key: FormKey) -> Outcome {
        let Some(field) = self.fields.get_mut(at) else {
            return Outcome::Nothing;
        };
        field.error = None;
        let disabled: Vec<bool> = field.options().iter().map(|c| c.disabled).collect();
        let kind = std::mem::discriminant(&field.control);
        let is = |c: &Control| std::mem::discriminant(c) == kind;
        let choice = is(&Control::Choice(vec![]));
        let pick = is(&Control::Pick(vec![]));
        let number = is(&Control::Number {
            min: None,
            max: None,
            integer: false,
        });
        if matches!(field.control, Control::Repository(_))
            && matches!(key, FormKey::Up | FormKey::Down)
        {
            let at = field.repository_at();
            let to = match key {
                FormKey::Down => Some(at.map_or(0, |i| i + 1)),
                _ => at.and_then(|i| i.checked_sub(1)),
            };
            return match to.and_then(|i| field.options().get(i).cloned()) {
                Some(choice) => {
                    field.text = choice.value;
                    Outcome::Changed
                }
                None => Outcome::Nothing,
            };
        }
        let previous = |index: usize| (0..index).rev().find(|i| !disabled[*i]);
        let next = |index: usize| (index + 1..disabled.len()).find(|i| !disabled[*i]);
        // The first arrow on a picker nothing is chosen in chooses its first option.
        if field.unset && pick && matches!(key, FormKey::Up | FormKey::Down) {
            if let Some(first) = disabled.iter().position(|d| !d) {
                field.index = first;
                field.unset = false;
                return Outcome::Changed;
            }
            return Outcome::Nothing;
        }
        let moved = |field: &mut Field, to: Option<usize>| match to {
            Some(i) => {
                field.unset = false;
                field.index = i;
                Outcome::Changed
            }
            None => Outcome::Nothing,
        };
        match key {
            FormKey::Space | FormKey::Left | FormKey::Right if is(&Control::Toggle) => {
                field.on = !field.on;
                Outcome::Changed
            }
            FormKey::Left | FormKey::Up if choice || (pick && key == FormKey::Up) => {
                let to = previous(field.index);
                moved(field, to)
            }
            FormKey::Right | FormKey::Down if choice || (pick && key == FormKey::Down) => {
                let to = next(field.index);
                moved(field, to)
            }
            FormKey::Up if number => step_number(field, 1.0),
            FormKey::Down if number => step_number(field, -1.0),
            FormKey::Backspace if field.accepts_text() => {
                let at = field.caret();
                if let Some((before, _)) = field.text[..at].char_indices().next_back() {
                    field.text.replace_range(before..at, "");
                    field.caret = Some(before);
                }
                Outcome::Changed
            }
            FormKey::Space if field.accepts_text() => {
                field.insert_checked(" ");
                Outcome::Changed
            }
            FormKey::Paste(text) if field.accepts_text() => {
                let multiline = matches!(field.control, Control::Multiline { .. });
                let cleaned = if multiline {
                    clean_multiline(&text)
                } else {
                    clean_line(&text, MAX_PASTE)
                };
                let text: String = cleaned
                    .chars()
                    .filter(|c| !number || c.is_ascii_digit() || matches!(c, '-' | '.'))
                    .collect();
                field.insert_checked(&text);
                Outcome::Changed
            }
            FormKey::Text(text) if field.accepts_text() => {
                let multiline = matches!(field.control, Control::Multiline { .. });
                let cleaned = if multiline {
                    clean_multiline(&text)
                } else {
                    text.chars().filter(|c| !c.is_control()).collect()
                };
                let text: String = cleaned
                    .chars()
                    .filter(|c| !number || c.is_ascii_digit() || matches!(c, '-' | '.'))
                    .collect();
                field.insert_checked(&text);
                Outcome::Changed
            }
            _ => Outcome::Nothing,
        }
    }

    /// Fields that depend on another one follow it.
    pub(super) fn field_changed(&mut self, at: usize) {
        if let Kind::RemoveWorktree { by_repo } = &self.kind
            && self.fields.get(at).is_some_and(|f| f.key == "repo")
        {
            let typed = self.fields[at].text.trim().to_owned();
            let known = by_repo.iter().find(|(path, _)| *path == typed);
            let wanted = known.map(|(_, choices)| Control::Pick(choices.clone()));
            if let Some(name) = self.fields.iter_mut().find(|f| f.key == "name") {
                // Its own repository's worktrees to choose from, else a name to type.
                let wanted = wanted.unwrap_or(Control::Text);
                if name.control != wanted {
                    name.unset = matches!(wanted, Control::Pick(_));
                    name.control = wanted;
                    name.index = 0;
                    name.text.clear();
                    name.error = None;
                }
            }
        }
        if matches!(self.kind, Kind::Forward(_)) {
            super::cx::forward_form::changed(self, at);
        }
        if let Kind::StartAgent { .. } = self.kind {
            match self.fields.get(at).map(|f| f.key.as_str()) {
                Some("kind") => super::agent_form::agent_changed(self),
                Some("permission") => super::agent_form::permission_changed(self),
                Some("prompt") => super::agent_form::task_changed(self),
                Some("worktree") => super::agent_form::worktree_changed(self),
                Some("branch") => super::agent_form::branch_changed(self),
                _ => {}
            }
        }
    }

    /// Selects option `option` of the field at `at` (a click).
    pub(super) fn select(&mut self, at: usize, option: usize) -> bool {
        if self.busy {
            return false;
        }
        let Some(field) = self.fields.get_mut(at) else {
            return false;
        };
        let ok = field.options().get(option).is_some_and(|c| !c.disabled);
        if ok {
            if matches!(field.control, Control::Repository(_)) {
                field.text = field.options()[option].value.clone();
            }
            field.index = option;
            field.unset = false;
            field.error = None;
            field.browsing = false;
            self.focus_field(at);
            self.field_changed(at);
        }
        ok
    }

    pub(super) fn toggle(&mut self, at: usize) {
        if let Some(field) = self.fields.get_mut(at)
            && matches!(field.control, Control::Toggle)
        {
            field.on = !field.on;
            self.focus_field(at);
        }
    }

    pub(super) fn step(&mut self, at: usize, delta: f64) {
        if let Some(field) = self.fields.get_mut(at) {
            step_number(field, delta);
            self.focus = at;
        }
    }

    /// Checks every field; sets inline errors. True when the form can run.
    pub(super) fn validate(&mut self) -> bool {
        let mut ok = self.blocked.is_none();
        for field in &mut self.fields {
            field.error = None;
            if field.must_be_on && !field.on {
                field.error = Some("Turn this on to continue.".into());
                ok = false;
                continue;
            }
            let blank = match &field.control {
                Control::Text
                | Control::Multiline { .. }
                | Control::Folder
                | Control::Repository(_)
                | Control::Number { .. } => is_blank(&field.text),
                Control::Choice(_) | Control::Pick(_) => field.picked().is_none(),
                Control::Toggle | Control::Value => false,
            };
            if let Control::Multiline { max_bytes, .. } = field.control
                && field.text.len() > max_bytes
            {
                field.error = Some(format!("This field is limited to {max_bytes} UTF-8 bytes."));
                ok = false;
                continue;
            }
            if field.key == "to" && self.action == "agent.handover" && !blank && {
                let from = self.preset.get("from").and_then(Value::as_str);
                field.picked().map(|c| c.value.as_str()) == from && from.is_some()
            } {
                field.error = Some("Choose a different agent than the one handing over.".into());
                ok = false;
                continue;
            }
            if blank && !field.optional {
                field.error = Some(match field.control {
                    Control::Choice(_) | Control::Pick(_) => {
                        format!("Choose {}.", field.label.to_lowercase())
                    }
                    Control::Repository(_) => {
                        "Choose a repository, or type or choose its folder.".into()
                    }
                    _ => format!("{} is required.", field.label),
                });
                ok = false;
                continue;
            }
            if let (Control::Number { min, max, integer }, false) = (&field.control, blank) {
                match field.text.trim().parse::<f64>() {
                    Ok(n) if *integer && n.fract() != 0.0 => {
                        field.error = Some("Enter a whole number.".into());
                    }
                    Ok(n) if min.is_some_and(|m| n < m) => {
                        field.error = Some(format!(
                            "Must be at least {}.",
                            show_number(min.unwrap_or(0.0))
                        ));
                    }
                    Ok(n) if max.is_some_and(|m| n > m) => {
                        field.error = Some(format!(
                            "Must be at most {}.",
                            show_number(max.unwrap_or(0.0))
                        ));
                    }
                    Ok(_) => {}
                    Err(_) => field.error = Some("Enter a number.".into()),
                }
                ok &= field.error.is_none();
            }
        }
        if matches!(self.kind, Kind::Forward(_)) {
            super::cx::forward_form::reword(self);
        }
        if ok && matches!(self.kind, Kind::StartAgent { .. }) {
            ok = super::agent_form::check(self);
        }
        if ok && self.renames_to_the_same_name() {
            if let Some(to) = self.fields.iter_mut().find(|f| f.key == "to") {
                to.error = Some("Choose a different name.".into());
            }
            ok = false;
        }
        if !ok && let Some(i) = self.fields.iter().position(|f| f.error.is_some()) {
            self.focus = i;
        }
        ok
    }

    /// Whether Run is available: nothing blocks the form and every consent is given.
    #[cfg(test)]
    pub(super) fn can_run(&self) -> bool {
        self.blocked.is_none()
            && self.fields.iter().all(|f| {
                (!f.must_be_on || f.on)
                    && (f.optional
                        || match f.control {
                            Control::Choice(_) | Control::Pick(_) => f.picked().is_some(),
                            Control::Text
                            | Control::Multiline { .. }
                            | Control::Folder
                            | Control::Repository(_) => !is_blank(&f.text),
                            _ => true,
                        })
            })
            && !self.hands_over_to_itself()
            && !self.renames_to_the_same_name()
    }

    /// A rename whose new name is the name the agent already has.
    fn renames_to_the_same_name(&self) -> bool {
        if self.action != "agent.rename" {
            return false;
        }
        let agent = self
            .fields
            .iter()
            .find(|f| f.key == "agent")
            .and_then(|f| f.picked());
        let name = self
            .fields
            .iter()
            .find(|f| f.key == "to")
            .map(|f| f.text.trim());
        matches!((agent, name), (Some(agent), Some(name)) if agent.value == name)
    }

    /// A hand-over whose two ends are the same agent.
    #[cfg(test)]
    fn hands_over_to_itself(&self) -> bool {
        if self.action != "agent.handover" {
            return false;
        }
        let to = self
            .fields
            .iter()
            .find(|f| f.key == "to")
            .and_then(|f| f.picked());
        let from = self.preset.get("from").and_then(Value::as_str);
        matches!((to, from), (Some(to), Some(from)) if to.value == from)
    }

    /// Moves focus to a field (a click).
    pub(super) fn focus_field(&mut self, at: usize) {
        self.focus = at;
        self.on_choose = false;
        self.selected = false;
    }

    fn try_submit(&mut self) -> Outcome {
        if self.validate() {
            Outcome::Submit
        } else {
            Outcome::Changed
        }
    }

    /// The parameters to send: preset values plus every field that has one.
    pub(super) fn values(&self) -> Map<String, Value> {
        let mut out = self.preset.clone();
        for field in &self.fields {
            let value = match &field.control {
                Control::Toggle => Some(json!(field.on)),
                Control::Choice(_) | Control::Pick(_) => field.picked().map(|c| json!(c.value)),
                Control::Number { integer, .. } => field
                    .text
                    .trim()
                    .parse::<f64>()
                    .ok()
                    .map(|n| if *integer { json!(n as i64) } else { json!(n) }),
                Control::Text | Control::Folder => (!is_blank(&field.text))
                    .then(|| super::parse_param_value(&field.text, field.hint.as_deref())),
                Control::Multiline { .. } => (!is_blank(&field.text)).then(|| json!(field.text)),
                // A path is always text, never read back as a number or JSON.
                Control::Repository(_) => {
                    (!is_blank(&field.text)).then(|| json!(field.text.trim()))
                }
                Control::Value => None,
            };
            if let Some(value) = value
                && (!field.optional || !matches!(field.control, Control::Toggle) || field.on)
            {
                out.insert(field.key.clone(), value);
            }
        }
        out
    }
}

fn show_number(n: f64) -> String {
    if n.fract() == 0.0 {
        format!("{}", n as i64)
    } else {
        n.to_string()
    }
}

fn step_number(field: &mut Field, delta: f64) -> Outcome {
    let Control::Number { min, max, integer } = field.control else {
        return Outcome::Nothing;
    };
    let step = if integer { delta.round() } else { delta };
    // An empty box starts at the lowest allowed value; later presses move from what is there.
    let mut next = match field.text.trim().parse::<f64>() {
        Ok(current) => current + step,
        Err(_) => min.unwrap_or(0.0),
    };
    if let Some(m) = min {
        next = next.max(m);
    }
    if let Some(m) = max {
        next = next.min(m);
    }
    field.text = show_number(next);
    field.error = None;
    Outcome::Changed
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A lower-cased name finds its capitals in any script, a look-alike never its plain letter.
    #[test]
    fn folding_keeps_letters_apart_and_cases_together() {
        for (typed, name) in [
            ("ärger", "Ärger"),
            ("москва", "Москва"),
            ("σοφος", "ΣΟΦΟΣ"),
            ("σοφοσ", "Σοφος"),
            ("İstanbul", "İSTANBUL"),
        ] {
            assert_eq!(super::fold(typed), super::fold(name), "{typed}");
        }
        for (typed, name) in [("\u{212a}iosk", "kiosk"), ("istanbul", "İstanbul")] {
            assert_ne!(super::fold(typed), super::fold(name), "{typed}");
        }
    }

    #[test]
    fn a_long_command_can_be_reviewed_and_edited_at_either_end() {
        let mut command = Field::new("argv", "Command", Control::Text);
        let argument = format!("{} λ", "two  spaces ".repeat(15));
        command.text = json!(["/bin/sh", argument]).to_string();
        command.hint = Some("[".into());
        let mut form = Form::new("recovery", "Recovery", "Save", vec![command]);
        assert_eq!(form.key(FormKey::Home), Outcome::Changed);
        assert_eq!(form.fields[0].caret(), 0);
        assert_eq!(form.key(FormKey::Right), Outcome::Changed);
        assert_eq!(form.fields[0].caret(), 1);
        assert_eq!(form.key(FormKey::End), Outcome::Changed);
        assert_eq!(form.fields[0].caret(), form.fields[0].text.len());
        form.key(FormKey::Left);
        form.key(FormKey::Left);
        form.key(FormKey::Backspace);
        form.key(FormKey::Text("界".into()));
        assert_eq!(
            form.values()["argv"],
            json!(["/bin/sh", argument.replace('λ', "界")])
        );
    }

    fn text_field(key: &str, optional: bool) -> Field {
        let mut f = Field::new(key, &key.to_uppercase(), Control::Text);
        f.optional = optional;
        f
    }

    fn typed(form: &mut Form, text: &str) {
        form.key(FormKey::Text(text.into()));
    }

    #[test]
    fn tab_walks_the_fields_then_cancel_and_run_and_wraps() {
        let mut form = Form::new(
            "x.y",
            "T",
            "Run",
            vec![text_field("a", false), text_field("b", true)],
        );
        let mut seen = vec![form.focus];
        for _ in 0..4 {
            form.key(FormKey::Tab);
            seen.push(form.focus);
        }
        assert_eq!(seen, [0, 1, 2, 3, 0]);
        form.key(FormKey::BackTab);
        assert_eq!(form.focus, form.submit_stop());
    }

    #[test]
    fn a_required_text_field_blocks_run_with_an_inline_error_and_focus() {
        let mut form = Form::new(
            "x.y",
            "T",
            "Run",
            vec![text_field("a", true), text_field("b", false)],
        );
        assert_eq!(form.key(FormKey::Enter), Outcome::Changed);
        assert_eq!(form.fields[1].error.as_deref(), Some("B is required."));
        assert_eq!(form.focus, 1);
        typed(&mut form, "go");
        assert_eq!(form.key(FormKey::Enter), Outcome::Submit);
        assert_eq!(form.values()["b"], "go");
        assert!(
            !form.values().contains_key("a"),
            "an empty optional field sends nothing"
        );
    }

    #[test]
    fn escape_cancels_and_enter_on_cancel_cancels() {
        let mut form = Form::new("x.y", "T", "Run", vec![text_field("a", true)]);
        assert_eq!(form.key(FormKey::Escape), Outcome::Cancel);
        form.focus = form.cancel_stop();
        assert_eq!(form.key(FormKey::Enter), Outcome::Cancel);
    }

    #[test]
    fn a_toggle_flips_with_space_and_sends_a_boolean() {
        let mut form = Form::new(
            "x.y",
            "T",
            "Run",
            vec![Field::new("on", "On", Control::Toggle)],
        );
        assert_eq!(form.values()["on"], false);
        form.key(FormKey::Space);
        assert_eq!(form.values()["on"], true);
    }

    #[test]
    fn a_choice_moves_with_arrows_and_skips_disabled_options() {
        let mut off = Choice::new("b", "B");
        off.disabled = true;
        let options = vec![Choice::new("a", "A"), off, Choice::new("c", "C")];
        let mut form = Form::new(
            "x.y",
            "T",
            "Run",
            vec![Field::new("k", "K", Control::Choice(options))],
        );
        form.key(FormKey::Right);
        assert_eq!(form.values()["k"], "c");
        assert_eq!(
            form.key(FormKey::Right),
            Outcome::Nothing,
            "stays at the end"
        );
        form.key(FormKey::Left);
        assert_eq!(form.values()["k"], "a");
        assert!(!form.select(0, 1), "a disabled option cannot be clicked");
    }

    #[test]
    fn a_number_steps_within_its_bounds_and_validates_typing() {
        let control = Control::Number {
            min: Some(1.0),
            max: Some(5.0),
            integer: true,
        };
        let mut form = Form::new("x.y", "T", "Run", vec![Field::new("n", "Count", control)]);
        form.key(FormKey::Up);
        assert_eq!(form.fields[0].text, "1");
        for _ in 0..9 {
            form.key(FormKey::Up);
        }
        assert_eq!(form.fields[0].text, "5");
        form.key(FormKey::Down);
        assert_eq!(form.fields[0].text, "4");
        // Letters are not typed into a number.
        typed(&mut form, "x7");
        assert_eq!(form.fields[0].text, "47");
        assert_eq!(form.key(FormKey::Enter), Outcome::Changed);
        assert_eq!(form.fields[0].error.as_deref(), Some("Must be at most 5."));
        form.fields[0].text = "2.5".into();
        form.validate();
        assert_eq!(
            form.fields[0].error.as_deref(),
            Some("Enter a whole number.")
        );
        form.fields[0].text = "3".into();
        assert!(form.validate());
        assert_eq!(form.values()["n"], 3);
    }

    #[test]
    fn a_folder_asks_the_window_to_choose_and_a_picker_must_have_a_choice() {
        let mut form = Form::new(
            "x.y",
            "T",
            "Run",
            vec![
                Field::new("cwd", "Folder", Control::Folder),
                Field::new("pane", "Pane", Control::Pick(vec![])),
            ],
        );
        form.key(FormKey::Tab);
        assert_eq!(form.key(FormKey::Enter), Outcome::ChooseFolder(0));
        form.fields[0].text = "/work/api".into();
        assert!(!form.validate());
        assert_eq!(form.fields[1].error.as_deref(), Some("Choose pane."));
        let mut picked = Field::new(
            "pane",
            "Pane",
            Control::Pick(vec![Choice::new("p1", "api")]),
        );
        picked.optional = false;
        form.fields[1] = picked;
        assert!(form.validate());
        assert_eq!(form.values()["pane"], "p1");
        assert_eq!(form.values()["cwd"], "/work/api");
    }

    #[test]
    fn a_blocked_form_cannot_run() {
        let mut form = Form::new("x.y", "T", "Run", vec![text_field("a", true)]);
        form.blocked = Some("No agent is installed.".into());
        assert_eq!(form.key(FormKey::Enter), Outcome::Changed);
    }

    #[test]
    fn escape_steps_back_only_when_the_form_came_from_the_list() {
        let mut form = Form::new("x.y", "T", "Run", vec![text_field("a", true)]);
        assert_eq!(form.key(FormKey::Escape), Outcome::Cancel);
        form.can_back = true;
        assert_eq!(form.key(FormKey::Escape), Outcome::Back);
    }

    #[test]
    fn a_folder_has_a_choose_button_reached_by_tab_and_down_does_not_open_it() {
        let mut form = Form::new(
            "x.y",
            "T",
            "Run",
            vec![
                Field::new("cwd", "Folder", Control::Folder),
                text_field("a", true),
            ],
        );
        assert_ne!(form.key(FormKey::Down), Outcome::ChooseFolder(0));
        form.key(FormKey::Tab);
        assert!(
            form.on_choose && form.focus == 0,
            "Tab lands on Choose first"
        );
        assert_eq!(form.key(FormKey::Enter), Outcome::ChooseFolder(0));
        assert_eq!(form.key(FormKey::Space), Outcome::ChooseFolder(0));
        assert_eq!(
            form.key(FormKey::Text("x".into())),
            Outcome::Nothing,
            "no typing on the button"
        );
        form.key(FormKey::Tab);
        assert!(!form.on_choose && form.focus == 1);
        form.key(FormKey::BackTab);
        assert!(form.on_choose && form.focus == 0, "back lands on Choose");
        form.key(FormKey::BackTab);
        assert!(!form.on_choose && form.focus == 0);
    }

    #[test]
    fn a_pasted_line_is_one_line_cleaned_and_bounded() {
        assert_eq!(clean_line("one\ntwo", 50), "one");
        assert_eq!(clean_line("a\u{202e}b\u{7}c\u{2066}d", 50), "abcd");
        assert_eq!(
            clean_line("\u{e9}\u{e9}\u{e9}", 2),
            "\u{e9}\u{e9}",
            "cut on a character"
        );
        let mut form = Form::new("x.y", "T", "Run", vec![text_field("a", true)]);
        form.key(FormKey::Paste("path/to\nsecond".into()));
        assert_eq!(form.fields[0].text, "", "never the first line alone");
        assert_eq!(form.fields[0].error.as_deref(), Some(PASTE_LINE));
        form.key(FormKey::Paste("path/\\\nto\n".into()));
        assert_eq!(form.fields[0].text, "path/to");
    }

    /// A field a form runs with is never given part of a paste.
    #[test]
    fn a_paste_past_the_limit_is_refused_whole() {
        let mut form = Form::new("x.y", "T", "Run", vec![text_field("a", true)]);
        form.key(FormKey::Paste("a".repeat(1024)));
        assert_eq!(form.fields[0].text.len(), 1024);
        form.key(FormKey::Paste("b".into()));
        assert_eq!(form.fields[0].text.len(), 1024);
        assert_eq!(form.fields[0].error.as_deref(), Some(TOO_LONG_PASTE));
        form.key(FormKey::SelectAll);
        form.key(FormKey::Paste("c".repeat(1025)));
        assert_eq!(
            form.fields[0].text,
            "a".repeat(1024),
            "nothing was replaced"
        );
    }

    #[test]
    fn multiline_preserves_lines_and_whitespace_and_rejects_oversize_without_truncating() {
        let field = Field::new(
            "task",
            "Brief",
            Control::Multiline {
                max_bytes: 8,
                rows: 3,
            },
        );
        let mut form = Form::new("agent.handover", "Hand Off", "Review", vec![field]);
        form.key(FormKey::Paste("é\r\n x".into()));
        assert_eq!(form.fields[0].text, "é\n x");
        form.key(FormKey::SelectAll);
        assert_eq!(
            form.key(FormKey::Paste("ééxxxxxxxx".into())),
            Outcome::Changed
        );
        assert_eq!(
            form.fields[0].text, "é\n x",
            "rejected replacement keeps the reviewed value"
        );
        assert!(
            form.fields[0]
                .error
                .as_deref()
                .unwrap()
                .contains("8 UTF-8 bytes")
        );

        form.fields[0].control = Control::Multiline {
            max_bytes: 4,
            rows: 3,
        };
        form.fields[0].text = "é".into();
        form.fields[0].caret = Some(form.fields[0].text.len());
        form.fields[0].error = None;
        form.key(FormKey::Text("é".into()));
        assert_eq!(form.fields[0].text, "éé", "exact byte limit is accepted");
        form.key(FormKey::Text("x".into()));
        assert_eq!(
            form.fields[0].text, "éé",
            "over-limit typing is refused, not clipped"
        );
    }

    #[test]
    fn select_all_makes_the_next_typing_replace_the_field() {
        let mut form = Form::new("x.y", "T", "Run", vec![text_field("a", true)]);
        typed(&mut form, "abc");
        form.key(FormKey::SelectAll);
        typed(&mut form, "x");
        assert_eq!(form.fields[0].text, "x");
        typed(&mut form, "yz");
        form.key(FormKey::SelectAll);
        form.key(FormKey::Backspace);
        assert_eq!(form.fields[0].text, "");
    }

    fn repositories() -> Field {
        let mut one = Choice::new("/work/one", "one");
        one.detail = Some("/work/one".into());
        let list = vec![one, Choice::new("/work/two", "two")];
        Field::new("repo", "Repository", Control::Repository(list))
    }

    #[test]
    fn a_repository_is_chosen_with_the_arrows_or_typed_and_stays_text() {
        let mut form = Form::new("worktree.create", "T", "Run", vec![repositories()]);
        assert_eq!(form.key(FormKey::Enter), Outcome::Changed);
        assert!(
            form.fields[0]
                .error
                .as_deref()
                .unwrap()
                .contains("Choose a repository")
        );
        form.key(FormKey::Down);
        assert_eq!(form.fields[0].text, "/work/one");
        form.key(FormKey::Down);
        assert_eq!(form.fields[0].text, "/work/two");
        assert_eq!(
            form.key(FormKey::Down),
            Outcome::Nothing,
            "the end of the list"
        );
        form.key(FormKey::Up);
        assert_eq!(form.fields[0].repository_at(), Some(0));
        // Another folder is typed over it and is not in the list.
        form.key(FormKey::SelectAll);
        typed(&mut form, "/elsewhere");
        assert_eq!(form.fields[0].repository_at(), None);
        assert_eq!(form.values()["repo"], "/elsewhere");
        // A path that reads as a number or JSON is still the text typed.
        form.fields[0].text = "123".into();
        assert_eq!(form.values()["repo"], json!("123"));
    }

    #[test]
    fn a_repository_box_has_two_tab_stops_like_a_folder_and_a_busy_form_ignores_keys() {
        let mut form = Form::new(
            "x.y",
            "T",
            "Run",
            vec![repositories(), text_field("name", false)],
        );
        let mut seen = vec![(form.focus, form.on_choose)];
        for _ in 0..2 {
            form.key(FormKey::Tab);
            seen.push((form.focus, form.on_choose));
        }
        assert_eq!(seen, [(0, false), (0, true), (1, false)]);
        form.busy = true;
        assert_eq!(form.key(FormKey::Text("x".into())), Outcome::Nothing);
        assert_eq!(form.key(FormKey::Enter), Outcome::Nothing);
        assert!(!form.select(0, 1), "a click is ignored too");
        assert_eq!(form.key(FormKey::Escape), Outcome::Cancel);
    }

    #[test]
    fn remove_follows_the_repository_with_its_worktrees_and_keeps_a_choice_while_it_is_unchanged() {
        let mut name = Field::new("name", "Name", Control::Text);
        name.optional = false;
        let mut form = Form::new("worktree.remove", "T", "Remove", vec![repositories(), name]);
        form.kind = Kind::RemoveWorktree {
            by_repo: vec![
                (
                    "/work/one".into(),
                    vec![Choice::new("a", "a"), Choice::new("b", "b")],
                ),
                ("/work/two".into(), vec![]),
            ],
        };
        form.key(FormKey::Down);
        assert!(matches!(&form.fields[1].control, Control::Pick(o) if o.len() == 2));
        assert!(form.fields[1].unset, "the person chooses");
        form.fields[1].unset = false;
        form.fields[1].index = 1;
        form.field_changed(0);
        assert_eq!(form.fields[1].index, 1, "same repository: the choice stays");
        form.key(FormKey::Down);
        assert!(matches!(&form.fields[1].control, Control::Pick(o) if o.is_empty()));
        form.fields[0].text = "/elsewhere".into();
        form.field_changed(0);
        assert_eq!(form.fields[1].control, Control::Text);
    }
}
