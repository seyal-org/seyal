//! Save as a workflow (N4): the name, the steps from the newest finished commands of this tab (a
//! failed one starts left out), the parts of a command to ask for each time, and where to keep it.
//! Nothing runs when it is saved. The definition is Core's (`workflow.save`); this builds the text
//! of it from what is typed.

use super::{list::Op, *};
use crate::app::{command_results::Part, text_edit::TextEditState};

pub(super) const NAME_MAX: usize = 80;
pub(super) const STEP_MAX: usize = 512;
const STEPS_MAX: usize = 12;
/// How many finished commands the form starts from.
const NEWEST: usize = 5;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Kind {
    Text,
    Secret,
    YesNo,
    File,
    Folder,
}

impl Kind {
    pub(super) fn word(self) -> &'static str {
        match self {
            Kind::Text => "text",
            Kind::Secret => "secret",
            Kind::YesNo => "yes_no",
            Kind::File => "file",
            Kind::Folder => "folder",
        }
    }

    pub(super) fn title(self) -> &'static str {
        match self {
            Kind::Text => "Text",
            Kind::Secret => "Secret, typed hidden",
            Kind::YesNo => "Yes or no",
            Kind::File => "A file",
            Kind::Folder => "A folder",
        }
    }

    fn next(self) -> Self {
        match self {
            Kind::Text => Kind::Secret,
            Kind::Secret => Kind::YesNo,
            Kind::YesNo => Kind::File,
            Kind::File => Kind::Folder,
            Kind::Folder => Kind::Text,
        }
    }
}

pub(super) struct Step {
    pub(super) text: String,
    pub(super) edit: TextEditState,
    pub(super) on: bool,
    /// Why it starts left out.
    pub(super) note: Option<&'static str>,
}

impl Step {
    fn new(text: String, on: bool, note: Option<&'static str>) -> Self {
        Self {
            text,
            edit: TextEditState::default(),
            on,
            note,
        }
    }
}

pub(super) struct Value {
    pub(super) name: String,
    pub(super) kind: Kind,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Focus {
    Name,
    Check(usize),
    Text(usize),
    ValueName,
    Place,
}

pub(in crate::app) struct Save {
    pub(super) name: String,
    pub(super) name_edit: TextEditState,
    pub(super) steps: Vec<Step>,
    pub(super) values: Vec<Value>,
    /// The name the next value gets.
    pub(super) value_name: String,
    pub(super) value_edit: TextEditState,
    /// Kept in the project (for everyone who has it), not only on this Mac.
    pub(super) project: bool,
    /// The folder of the pane the form was opened from, when it has one to keep a file in.
    pub(super) folder: Option<String>,
    pub(super) focus: Focus,
    /// The step the last selection was in, for "Ask for selection".
    pub(super) last_text: Option<usize>,
    pub(super) wrong: Option<String>,
    /// Which try of the ID this is (the name taken again gets `-2`, `-3`).
    attempt: u32,
    /// How many of the steps came from finished commands.
    pub(super) from_tab: usize,
}

/// The ID a name makes: letters, digits, dashes, underscores.
pub(super) fn slug(name: &str) -> String {
    let mut out = String::new();
    for c in name.trim().chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
        } else if !out.ends_with('-') && !out.is_empty() {
            out.push('-');
        }
    }
    let out = out.trim_matches('-').chars().take(48).collect::<String>();
    if out.is_empty() {
        "workflow".to_owned()
    } else {
        out
    }
}

/// `text` as a TOML string.
fn toml_string(text: &str) -> String {
    let mut out = String::from("\"");
    for c in text.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            c if c.is_control() => {}
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

impl Save {
    pub(super) fn new(steps: Vec<Step>, from_tab: usize, folder: Option<String>) -> Self {
        let steps = if steps.is_empty() {
            vec![Step::new(String::new(), true, None)]
        } else {
            steps
        };
        Self {
            name: String::new(),
            name_edit: TextEditState::default(),
            steps,
            values: Vec::new(),
            value_name: String::new(),
            value_edit: TextEditState::default(),
            project: false,
            folder,
            focus: Focus::Name,
            last_text: None,
            wrong: None,
            attempt: 0,
            from_tab,
        }
    }

    /// The steps that will be saved, in order.
    pub(super) fn chosen(&self) -> Vec<&str> {
        self.steps
            .iter()
            .filter(|s| s.on && !s.text.trim().is_empty())
            .map(|s| s.text.trim())
            .collect()
    }

    /// The values a step still names: a value nobody uses is not saved.
    pub(super) fn used_values(&self) -> Vec<&Value> {
        let chosen = self.chosen();
        self.values
            .iter()
            .filter(|v| {
                let mark = format!("{{{{{}}}}}", v.name);
                chosen.iter().any(|c| c.contains(&mark))
            })
            .collect()
    }

    /// Why it cannot be saved yet, in words.
    pub(super) fn problem(&self) -> Option<&'static str> {
        if self.name.trim().is_empty() {
            return Some("Give it a name");
        }
        if self.chosen().is_empty() {
            return Some("Tick at least one step");
        }
        None
    }

    /// The selection of step `i`, when there is one.
    pub(super) fn selection(&self, i: usize) -> Option<String> {
        let step = self.steps.get(i)?;
        let range = step.edit.selection(&step.text)?;
        Some(step.text[range].to_owned())
    }

    /// The selected part of step `i` becomes a value of the name in the name field (or the next
    /// free `valueN`); a name that is already a value is the same value: it is asked once.
    pub(super) fn make_value(&mut self, i: usize) -> bool {
        let Some(selected) = self.selection(i) else {
            self.wrong = Some("Select a part of a command first".into());
            return false;
        };
        if selected.trim().is_empty() {
            return false;
        }
        let mut name: String = self
            .value_name
            .trim()
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || c == '_' {
                    c
                } else {
                    '_'
                }
            })
            .collect();
        if name.is_empty() {
            let mut n = self.values.len() + 1;
            while self.values.iter().any(|v| v.name == format!("value{n}")) {
                n += 1;
            }
            name = format!("value{n}");
        }
        if !self.values.iter().any(|v| v.name == name) {
            self.values.push(Value {
                name: name.clone(),
                kind: Kind::Text,
            });
        }
        let step = &mut self.steps[i];
        let replaced = step
            .edit
            .insert(&mut step.text, &format!("{{{{{name}}}}}"), STEP_MAX);
        self.value_name.clear();
        self.value_edit = TextEditState::default();
        self.wrong = None;
        replaced
    }

    /// The definition as Core's TOML.
    pub(super) fn source(&self) -> String {
        let mut out = format!("name = {}\n", toml_string(self.name.trim()));
        out.push_str(if self.project {
            "place = \"project\"\n"
        } else {
            "place = \"mac\"\n"
        });
        for value in self.used_values() {
            out.push_str(&format!(
                "\n[[prompts]]\nname = {}\nkind = {}\n",
                toml_string(&value.name),
                toml_string(value.kind.word())
            ));
        }
        for command in self.chosen() {
            out.push_str(&format!(
                "\n[[steps]]\ncommand = {}\n",
                toml_string(command)
            ));
        }
        out
    }

    fn id(&self) -> String {
        let base = slug(&self.name);
        if self.attempt == 0 {
            base
        } else {
            format!("{base}-{}", self.attempt + 1)
        }
    }

    pub(super) fn cycle_kind(&mut self, i: usize) {
        if let Some(value) = self.values.get_mut(i) {
            value.kind = value.kind.next();
        }
    }

    pub(super) fn add_step(&mut self) {
        if self.steps.len() < STEPS_MAX {
            self.steps.push(Step::new(String::new(), true, None));
            self.focus = Focus::Text(self.steps.len() - 1);
        }
    }
}

impl App {
    /// The form, from the newest finished commands of the pane the list was opened from; an empty
    /// one when there are none.
    pub(in crate::app) fn workflows_new(&mut self) {
        let session = self.workflows.session.clone();
        let mut steps = Vec::new();
        if let Some(session) = &session
            && let Some((screen, _)) = self.rt.screen(session)
        {
            let items = self.command_items_now(session, &screen);
            // Newest first in the pane; the form lists them in the order they ran.
            for item in items.iter().take(NEWEST).rev() {
                let Ok(copied) = self.read_command(session, Some(item.id), Part::Command) else {
                    continue;
                };
                let text = copied.text.lines().next().unwrap_or("").trim().to_owned();
                if text.is_empty() {
                    continue;
                }
                let failed = item.exit != 0;
                steps.push(Step::new(
                    text,
                    !failed,
                    failed.then_some("Failed, left out"),
                ));
            }
        }
        let from_tab = steps.len();
        let folder = self.workflows.cwd.clone();
        self.workflows.save = Some(Save::new(steps, from_tab, folder));
        self.workflows.menu = None;
        self.workflows.message = None;
        self.force_dirty = true;
    }

    /// Save: Core writes it; the form closes and the list shows it.
    pub(in crate::app) fn workflows_save(&mut self) {
        if self.workflows.busy() {
            return;
        }
        let Some(save) = &mut self.workflows.save else {
            return;
        };
        if let Some(problem) = save.problem() {
            save.wrong = Some(problem.to_owned());
            self.force_dirty = true;
            return;
        }
        let mut params = json!({"id": save.id(), "source": save.source()});
        if save.project {
            match &save.folder {
                Some(folder) => params["project"] = json!(folder),
                None => {
                    save.wrong = Some("This pane has no project folder".into());
                    return;
                }
            }
        }
        self.workflows_send("workflow.save", Op::SaveNew, params);
    }

    /// Core's answer to the save. A name that is taken tries `name-2`.
    pub(super) fn workflows_saved(&mut self, result: Result<(), (String, String)>) {
        match result {
            Ok(()) => {
                self.workflows.save = None;
                self.workflows.message = Some("Saved. Nothing ran.".into());
                self.workflows_list();
            }
            Err((code, message)) => {
                let Some(save) = &mut self.workflows.save else {
                    return;
                };
                if code == "conflict" && save.attempt < 9 {
                    save.attempt += 1;
                    return self.workflows_save();
                }
                save.wrong = Some(message);
            }
        }
        self.force_dirty = true;
    }
}
