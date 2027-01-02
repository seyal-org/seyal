//! The parameter step as a form: one labelled control per parameter instead of typed raw ids.
//! The model is pure (no drawing, no window) so every control, the focus order and the
//! validation are tested directly. The schema comes from Core (`args` on an action row: name,
//! type, choices, and `kind` for references and folders); nothing here names an action.

use std::ops::Range;

use serde_json::{Map, Value, json};

use super::text_edit::{EditCommand, EditLayout, History, Motion, TextEdit, Unit};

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
    /// Parameter value for a labeled choice whose wire type is not a string.
    pub parameter: Option<Value>,
    /// Quiet until a wall-clock instant, regardless of dispatch delay.
    pub until: Option<std::time::SystemTime>,
    /// An optional swatch shown beside the choice's name.
    pub swatch: Option<super::gpu::UiColor>,
}

impl Choice {
    pub(super) fn new(value: impl Into<String>, label: impl Into<String>) -> Self {
        Self {
            value: value.into(),
            label: label.into(),
            detail: None,
            badge: None,
            disabled: false,
            parameter: None,
            until: None,
            swatch: None,
        }
    }

    pub(super) fn available(&self) -> bool {
        !self.disabled
            && self
                .until
                .is_none_or(|until| until > std::time::SystemTime::now())
    }

    fn parameter(&self) -> Value {
        self.parameter.clone().unwrap_or_else(|| json!(self.value))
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
    /// The other end of a selection, when there is one.
    anchor: Option<usize>,
    /// Undo and caret-column state, for the text whose hash is kept beside it.
    history: History,
    history_of: u64,
    /// How far a long single line is scrolled (read and kept by the drawing, hence the cell).
    pub scroll: std::cell::Cell<f32>,
    pub scroll_start: std::cell::Cell<usize>,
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
    /// Shown and selectable, never edited (the lines a card will send).
    pub read_only: bool,
    /// A typed way round the list: when this field has text, it is the value of the field with
    /// this key, and that field is not asked for (an id from another folder, as in 1.0.0).
    pub typed_into: Option<String>,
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
            anchor: None,
            history: History::default(),
            history_of: 0,
            scroll: std::cell::Cell::new(0.0),
            scroll_start: std::cell::Cell::new(0),
            on: false,
            index: 0,
            unset: false,
            kind: None,
            error: None,
            hint: None,
            must_be_on: false,
            window: std::cell::Cell::new(0),
            browsing: false,
            read_only: false,
            typed_into: None,
        }
    }

    pub(super) fn options(&self) -> &[Choice] {
        match &self.control {
            Control::Choice(o) | Control::Pick(o) | Control::Repository(o) => o,
            _ => &[],
        }
    }

    pub(super) fn accepts_text(&self) -> bool {
        !self.read_only
            && matches!(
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

    pub(super) fn multiline(&self) -> bool {
        matches!(self.control, Control::Multiline { .. })
    }

    /// Whether the undo history and selection still describe the text (something else may have
    /// written it: a chosen folder, a name that follows the task).
    fn current(&self) -> bool {
        self.history_of == text_hash(&self.text)
    }

    pub(super) fn selection(&self) -> Option<Range<usize>> {
        let caret = self.caret();
        let anchor = self.anchor.filter(|_| self.current())?;
        let anchor = self.text.floor_char_boundary(anchor.min(self.text.len()));
        (anchor != caret).then(|| anchor.min(caret)..anchor.max(caret))
    }

    /// The caret sits at the end of a soft-wrapped line.
    pub(super) fn upstream(&self) -> bool {
        self.current() && self.history.upstream()
    }

    /// Runs `edit` on an editor over this field's text, and keeps what it leaves.
    pub(super) fn with_editor<R>(&mut self, edit: impl FnOnce(&mut TextEdit) -> R) -> R {
        let current = self.current();
        let caret = self.caret();
        let max = match self.control {
            Control::Multiline { max_bytes, .. } => max_bytes,
            _ => usize::MAX,
        };
        let history = std::mem::take(&mut self.history);
        let mut editor = TextEdit::resume(
            std::mem::take(&mut self.text),
            caret,
            self.anchor.filter(|_| current).unwrap_or(caret),
            self.multiline(),
            max,
            if current { history } else { History::default() },
        );
        let out = edit(&mut editor);
        let (text, caret, anchor, history) = editor.into_parts();
        self.history_of = text_hash(&text);
        self.text = text;
        self.caret = Some(caret);
        self.anchor = (anchor != caret).then_some(anchor);
        self.history = history;
        out
    }

    /// Selects the whole text.
    pub(super) fn select_all(&mut self) {
        self.with_editor(|e| e.apply(EditCommand::SelectAll));
    }

    /// Types `text` over the selection, saying why when it does not fit.
    fn insert_checked(&mut self, text: &str) -> bool {
        let refused = self.with_editor(|e| {
            let refused = !e.fits(text);
            e.insert(text);
            refused
        });
        if refused && let Control::Multiline { max_bytes, .. } = self.control {
            self.error = Some(format!("This field is limited to {max_bytes} UTF-8 bytes."));
        }
        !refused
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
            .filter(|c| c.available() && !self.unset)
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
    /// ⌘⏎ or Ctrl+Enter in a multiline field: run the form, since Enter adds a line there.
    Submit,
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
    /// Gives selected text or a command's output to an agent (`app/give_agent.rs`).
    Give(Box<super::give_agent::Give>),
    /// Removes a worktree: its `name` choices follow the chosen repository. Each entry is a
    /// repository path and the worktrees Core reported for it.
    RemoveWorktree { by_repo: Vec<(String, Vec<Choice>)> },
    /// The result of creating a worktree; Run opens it in a tab and Cancel is "Done".
    Created,
    /// A form of the Connections Pods view (`connections_pods.rs`): it checks its own values and
    /// Cancel returns to the view.
    Pods,
    /// Writes or edits a review comment on diff lines (`review_flow.rs`).
    /// Sends review comments to a running agent (`review_flow.rs`).
    /// The sentence that saves a port forward (`cx/forward_form.rs`).
    Forward(Box<super::cx::forward_form::Sheet>),
    /// Edits a message waiting for an agent (`app/waiting.rs`).
    Waiting(Box<super::waiting::Edit>),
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

fn text_hash(text: &str) -> u64 {
    use std::hash::{DefaultHasher, Hash, Hasher};
    let mut hasher = DefaultHasher::new();
    text.hash(&mut hasher);
    hasher.finish()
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
        if let Kind::Give(give) = &mut self.kind {
            give.now = plain;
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
            FormKey::Submit => {
                self.split = false;
                self.choose_also(false);
                return self.try_submit();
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
                    && self.fields[self.focus].accepts_text()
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
                if let Some(field) = self.fields.get(at)
                    && matches!(field.control, Control::Multiline { .. })
                {
                    return self.put(at, FormKey::Paste(clean_multiline(&text)));
                }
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
                            let selected = field
                                .selection()
                                .map_or(0, |r| field.text[r].chars().count());
                            field.text.chars().count() - selected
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
        if let Some(field) = self.fields.get_mut(at)
            && field.accepts_text()
        {
            if replacing {
                field.select_all();
            }
            let motion = match key {
                FormKey::Left => Some(Motion::CharLeft),
                FormKey::Right => Some(Motion::CharRight),
                FormKey::Home => Some(Motion::LineStart),
                FormKey::End => Some(Motion::LineEnd),
                FormKey::Up if field.multiline() => Some(Motion::LineUp),
                FormKey::Down if field.multiline() => Some(Motion::LineDown),
                _ => None,
            };
            if let Some(motion) = motion {
                field.with_editor(|e| e.apply(EditCommand::Move(motion)));
                return Outcome::Changed;
            }
        }
        let changed_agent = self.edit(at, key);
        if changed_agent == Outcome::Changed {
            self.field_changed(at);
        }
        changed_agent
    }

    /// Applies an editing command to the focused text field; `layout` says where its lines
    /// wrap, for the moves that go by visual lines.
    pub(super) fn command(&mut self, command: EditCommand, layout: Option<&EditLayout>) -> Outcome {
        if self.busy || self.on_choose {
            return Outcome::Nothing;
        }
        let at = self.focus;
        let replacing = std::mem::take(&mut self.selected);
        let Some(field) = self.fields.get_mut(at).filter(|f| f.accepts_text()) else {
            return Outcome::Nothing;
        };
        field.browsing = false;
        if replacing {
            field.select_all();
        }
        let before = text_hash(&field.text);
        let moved = field.with_editor(|e| match layout {
            Some(layout) => e.apply_in(command, layout),
            None => e.apply(command),
        });
        if text_hash(&field.text) != before {
            field.error = None;
            self.field_changed(at);
        }
        if moved {
            Outcome::Changed
        } else {
            Outcome::Nothing
        }
    }

    /// A pointer put the caret at `byte` of the field at `at`, keeping the selection's other end
    /// when `extend`.
    pub(super) fn point(&mut self, at: usize, byte: usize, upstream: bool, extend: bool) {
        self.focus_field(at);
        if let Some(field) = self.fields.get_mut(at) {
            field.browsing = false;
            field.with_editor(|e| e.point(byte, upstream, extend));
        }
    }

    /// A double or triple click (and the drag after it) selects by `unit` from `first` to the
    /// unit at `byte`.
    pub(super) fn point_unit(&mut self, at: usize, byte: usize, unit: Unit, first: Range<usize>) {
        self.focus_field(at);
        if let Some(field) = self.fields.get_mut(at) {
            field.browsing = false;
            field.with_editor(|e| e.drag(byte, unit, first));
        }
    }

    /// The selected part of the focused field, all of it after Select All.
    pub(super) fn selected_text(&self) -> Option<&str> {
        let field = self.fields.get(self.focus).filter(|f| f.accepts_text())?;
        if self.selected {
            return (!field.text.is_empty()).then_some(field.text.as_str());
        }
        field.selection().map(|r| &field.text[r])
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
                field.with_editor(|e| e.apply(EditCommand::Delete(Motion::CharLeft)));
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
                if !text.is_empty() {
                    field.insert_checked(&text);
                }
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
                if !text.is_empty() {
                    field.insert_checked(&text);
                }
                Outcome::Changed
            }
            _ => Outcome::Nothing,
        }
    }

    /// Fields that depend on another one follow it.
    pub(super) fn field_changed(&mut self, at: usize) {
        // A typed way round a list and the list exclude each other: what is seen is what is sent.
        if let Some(changed) = self.fields.get(at) {
            if let Some(target) = changed.typed_into.clone() {
                if !is_blank(&changed.text)
                    && let Some(list) = self.fields.iter_mut().find(|f| f.key == target)
                {
                    list.unset = true;
                    list.error = None;
                }
            } else {
                let key = changed.key.clone();
                if let Some(typed) = self
                    .fields
                    .iter_mut()
                    .find(|f| f.typed_into.as_deref() == Some(key.as_str()))
                    && !typed.text.is_empty()
                {
                    typed.text.clear();
                    typed.caret = None;
                    typed.anchor = None;
                    typed.error = None;
                }
            }
        }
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
        if matches!(self.kind, Kind::Give(_)) {
            super::give_agent::changed(self);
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
            self.field_changed(at);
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
        let typed: Vec<String> = self
            .fields
            .iter()
            .filter(|f| !is_blank(&f.text))
            .filter_map(|f| f.typed_into.clone())
            .collect();
        for field in &mut self.fields {
            field.error = None;
            if typed.contains(&field.key) {
                continue;
            }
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
        if ok {
            ok = self.check_alternatives();
        }
        if !ok && let Some(i) = self.fields.iter().position(|f| f.error.is_some()) {
            self.focus = i;
        }
        ok
    }

    /// Whether `key` has a value: typed in its field or decided in the preset.
    fn has_value(&self, key: &str) -> bool {
        let decided = self
            .preset
            .get(key)
            .is_some_and(|v| !v.is_null() && v.as_str() != Some(""));
        decided
            || self.fields.iter().any(|f| {
                f.key == key
                    && match &f.control {
                        Control::Choice(_) | Control::Pick(_) => f.picked().is_some(),
                        Control::Toggle | Control::Value => false,
                        _ => !is_blank(&f.text),
                    }
            })
    }

    /// Values that only make sense together, said in plain words: a pod logs take a pod or a
    /// label selector (one of them), and a forward needs a target port unless it is dynamic.
    fn check_alternatives(&mut self) -> bool {
        let (key, message) = match self.action.as_str() {
            "kube.logs_pane" => match (self.has_value("pod"), self.has_value("selector")) {
                (false, false) => ("pod", "Give a pod or a label selector."),
                (true, true) => ("pod", "Give a pod or a label selector, not both."),
                _ => return true,
            },
            "forward.open" => {
                let dynamic = self.preset.get("direction").and_then(Value::as_str)
                    == Some("dynamic")
                    || self.fields.iter().any(|f| {
                        f.key == "direction" && f.picked().is_some_and(|c| c.value == "dynamic")
                    });
                if dynamic || self.has_value("target_port") || self.has_value("rule_id") {
                    return true;
                }
                (
                    "target_port",
                    "Enter the target port, or choose a dynamic forward.",
                )
            }
            _ => return true,
        };
        match self.fields.iter_mut().find(|f| f.key == key) {
            Some(field) => field.error = Some(message.into()),
            None => return true,
        }
        false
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
            if field.typed_into.is_some() {
                continue;
            }
            let value = match &field.control {
                Control::Toggle => Some(json!(field.on)),
                Control::Choice(_) | Control::Pick(_) => field.picked().map(|choice| {
                    if let Some(until) = choice.until {
                        let timestamp = until
                            .duration_since(std::time::UNIX_EPOCH)
                            .unwrap_or_default();
                        out.insert("until_ms".into(), json!(timestamp.as_millis() as u64));
                        return json!(0);
                    }
                    choice.parameter()
                }),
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
        for field in &self.fields {
            if let Some(target) = &field.typed_into
                && !is_blank(&field.text)
            {
                out.insert(target.clone(), json!(field.text.trim()));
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
#[path = "form/tests.rs"]
mod tests;
