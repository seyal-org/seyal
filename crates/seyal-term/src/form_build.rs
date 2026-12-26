//! Builds a [`Form`] from an action's declared parameters. Core describes each parameter (name,
//! type, choices and, for references and folders, a `kind`); this maps those to controls. Which
//! live things exist right now comes in as a [`Context`], so tests need no window.

use serde_json::{Value, json};

use super::form::{Choice, Control, Field, Form};

/// Parameters the window never asks a person for: transport details, and `confirm`, which is
/// the confirmation card's job.
const HIDDEN: &[&str] = &[
    "confirm",
    "client",
    "token",
    "origin",
    "expected_revision",
    "event",
    "forward_id",
    "host_id",
    "force",
];

/// What exists right now, for pickers and for the values the current pane supplies.
#[derive(Clone, Debug, Default)]
pub(super) struct Context {
    pub pane: Option<String>,
    pub tab: Option<String>,
    pub workspace: Option<String>,
    pub session: Option<String>,
    /// The focused pane's folder.
    pub cwd: Option<String>,
    pub panes: Vec<Choice>,
    pub tabs: Vec<Choice>,
    pub workspaces: Vec<Choice>,
    pub sessions: Vec<Choice>,
    /// The agent in the focused pane, and every live agent.
    pub agent: Option<String>,
    pub agents: Vec<Choice>,
    /// The repositories Core lists for a worktree, and the focused pane's among them.
    pub repositories: Vec<Choice>,
    pub repository: Option<String>,
    /// The names of the saved layouts.
    pub layouts: Vec<Choice>,
}

impl Context {
    fn current(&self, kind: &str) -> Option<&String> {
        match kind {
            "pane" => self.pane.as_ref(),
            "tab" => self.tab.as_ref(),
            "workspace" => self.workspace.as_ref(),
            "session" => self.session.as_ref(),
            "agent" => self.agent.as_ref(),
            _ => None,
        }
    }

    fn options(&self, kind: &str) -> &[Choice] {
        match kind {
            "pane" => &self.panes,
            "tab" => &self.tabs,
            "workspace" => &self.workspaces,
            "session" => &self.sessions,
            "agent" => &self.agents,
            "layout" => &self.layouts,
            _ => &[],
        }
    }
}

/// Words for the parameters people meet most; anything else reads as its own name spaced out
/// ("close_empty_workspace" is "Close empty workspace").
pub(super) fn humanize(name: &str) -> String {
    let known = match name {
        "cwd" => "Folder",
        "argv" => "Command",
        "env" => "Environment",
        "cols" => "Columns",
        "rows" => "Rows",
        "dir" => "Direction",
        "to" => "Hand over to",
        "from" => "From",
        _ => "",
    };
    if !known.is_empty() {
        return known.to_owned();
    }
    let spaced = name.replace(['_', '.'], " ");
    let mut c = spaced.chars();
    c.next()
        .map(|f| f.to_uppercase().chain(c).collect())
        .unwrap_or_default()
}

fn field_for(arg: &Value, ctx: &Context) -> Field {
    let name = arg["name"].as_str().unwrap_or("");
    let choices: Vec<Choice> = arg["choices"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(|c| Choice::new(c, humanize(c)))
        .collect();
    let control = match (arg["type"].as_str().unwrap_or(""), arg["kind"].as_str()) {
        (_, Some(kind @ ("pane" | "tab" | "workspace" | "session" | "agent" | "layout"))) => {
            Control::Pick(ctx.options(kind).to_vec())
        }
        (_, Some("folder")) => Control::Folder,
        (_, Some("repository")) => Control::Repository(ctx.repositories.clone()),
        ("boolean", _) => Control::Toggle,
        ("integer", _) => Control::Number {
            min: None,
            max: None,
            integer: true,
        },
        ("number", _) => Control::Number {
            min: None,
            max: None,
            integer: false,
        },
        (_, _) if !choices.is_empty() && choices.len() <= 4 => Control::Choice(choices),
        (_, _) if !choices.is_empty() => Control::Pick(choices),
        _ => Control::Text,
    };
    let mut field = Field::new(name, &humanize(name), control);
    field.kind = arg["kind"].as_str().map(str::to_owned);
    if arg["kind"] == "layout" {
        // `name` alone says nothing about what is chosen.
        field.label = "Saved layout".into();
        field.unset = true;
    }
    // A value with no single plain shape is typed as text and read back by what it looks like:
    // JSON where it parses, a list of words for an array, otherwise the text itself.
    match arg["type"].as_str().unwrap_or("") {
        "string" => field.hint = Some("string".into()),
        "array" => {
            field.hint = Some("[".into());
            field.help = Some("Items separated by spaces, or a JSON list.".into());
        }
        "object" => field.help = Some("A JSON object.".into()),
        "any" | "" if arg["kind"].is_null() => {
            field.help = Some("Text, a number, or JSON.".into());
        }
        _ => {}
    }
    field.optional = arg["required"] != true;
    // `to` receives a hand-over where it names an agent, and is the new name where it is text.
    if name == "to" && arg["kind"] != "agent" {
        field.label = "New name".into();
    }
    if let Some(kind) = arg["kind"].as_str()
        && let Some(current) = ctx.current(kind)
        && let Some(i) = field.options().iter().position(|c| &c.value == current)
    {
        field.index = i;
    }
    // Who receives a hand-over is a choice the person makes, never the agent already handing over.
    if name == "to" && arg["kind"] == "agent" {
        field.unset = true;
    }
    if arg["kind"] == "folder" {
        field.text = ctx.cwd.clone().unwrap_or_default();
    }
    // The focused pane's repository is the one to use unless another is chosen.
    if arg["kind"] == "repository" {
        field.text = ctx.repository.clone().unwrap_or_default();
        field.help = Some(
            "Choose a repository below, or type or choose another folder (Up and Down move through the list).".into(),
        );
    }
    field
}

fn listed(row: &Value, key: &str, name: &str) -> bool {
    row[key]
        .as_array()
        .into_iter()
        .flatten()
        .any(|n| n.as_str() == Some(name))
}

pub(super) fn asks_confirmation(row: &Value) -> bool {
    row["args"]
        .as_array()
        .into_iter()
        .flatten()
        .any(|arg| arg["name"] == "confirm")
}

/// The form for `row` (a palette row carrying `args`). What it asks:
/// - the row's own `preset` values are decided and never asked;
/// - a reference to the current pane, tab, workspace or session is filled from the current one
///   (the palette acts on "this pane"), unless the catalogue says `ask`;
/// - the other required parameters, and the optional ones the catalogue lists in `fields`;
/// - never an optional parameter nobody curated. Every required parameter can be typed here: an
///   array, object or untyped one is a text box read back as JSON, a word list or plain text.
pub(super) fn generic(row: &Value, ctx: &Context) -> Form {
    let action = row["name"].as_str().unwrap_or("");
    let ask = row["form"] == "ask";
    let mut preset = row["preset"].as_object().cloned().unwrap_or_default();
    let mut fields = Vec::new();
    for arg in row["args"].as_array().into_iter().flatten() {
        let name = arg["name"].as_str().unwrap_or("");
        if name.is_empty() || HIDDEN.contains(&name) || preset.contains_key(name) {
            continue;
        }
        let required = arg["required"] == true || listed(row, "require", name);
        if !required && !listed(row, "fields", name) {
            continue;
        }
        if !ask
            && let Some(kind @ ("pane" | "tab" | "workspace" | "session")) = arg["kind"].as_str()
            && let Some(current) = ctx.current(kind)
        {
            preset.insert(name.to_owned(), json!(current));
            continue;
        }
        let mut field = field_for(arg, ctx);
        field.optional = !required;
        // A starting value the row chose (the folder downloads go to), not the pane's folder.
        if let Some(text) = row["defaults"][name].as_str() {
            field.text = text.to_owned();
        }
        fields.push(field);
    }
    // Required ones first, in the order Core declares them.
    fields.sort_by_key(|f| f.optional);
    let title = row["title"]
        .as_str()
        .unwrap_or(action)
        .trim_end_matches('\u{2026}');
    // Labels and placeholders the catalogue chose, where the generated words read poorly.
    for field in &mut fields {
        if let Some(label) = row["labels"][field.key.as_str()].as_str() {
            field.label = label.to_owned();
        }
        if let Some(hint) = row["hints"][field.key.as_str()].as_str()
            && matches!(
                field.control,
                Control::Text | Control::Folder | Control::Number { .. }
            )
        {
            field.placeholder = Some(hint.to_owned());
        }
    }
    let submit = row["submit"].as_str().unwrap_or("Run");
    let mut form = Form::new(action, title, submit, fields);
    form.description = row["description"]
        .as_str()
        .filter(|d| !d.is_empty())
        .map(str::to_owned);
    form.preset = preset;
    // A repository already chosen for the person (the focused pane's) is not typed again: the
    // form starts on the first thing still to be filled in.
    if form
        .fields
        .iter()
        .any(|f| matches!(f.control, Control::Repository(_)) && !f.text.trim().is_empty())
        && let Some(at) = form.fields.iter().position(|f| {
            !f.optional
                && match &f.control {
                    Control::Text | Control::Folder | Control::Repository(_) => {
                        f.text.trim().is_empty()
                    }
                    Control::Pick(_) | Control::Choice(_) => f.picked().is_none(),
                    _ => false,
                }
        })
    {
        form.focus = at;
    }
    form
}

#[cfg(test)]
mod tests {
    use super::super::form::{Control, Form};
    use super::*;

    fn ctx() -> Context {
        let pick = |v: &str, l: &str| Choice::new(v, l);
        Context {
            pane: Some("p1".into()),
            tab: Some("t2".into()),
            workspace: Some("w1".into()),
            cwd: Some("/work/api".into()),
            panes: vec![pick("p1", "api"), pick("p2", "web")],
            tabs: vec![pick("t1", "one"), pick("t2", "two")],
            workspaces: vec![pick("w1", "seyal"), pick("w2", "infra")],
            ..Default::default()
        }
    }

    fn row(name: &str, params: Value) -> Value {
        json!({"name": name, "title": "Do It\u{2026}", "args": params})
    }

    fn arg(name: &str, ty: &str, required: bool, choices: &[&str], kind: Value) -> Value {
        json!({"name": name, "type": ty, "required": required, "choices": choices, "kind": kind})
    }

    fn control<'a>(form: &'a Form, key: &str) -> &'a Control {
        &form.fields.iter().find(|f| f.key == key).unwrap().control
    }

    #[test]
    fn each_schema_type_gets_its_control() {
        let args = json!([
            arg("dir", "string", true, &["right", "down"], Value::Null),
            arg("wrap", "boolean", true, &[], Value::Null),
            arg("cells", "integer", true, &[], Value::Null),
            arg("ratio", "number", true, &[], Value::Null),
            arg("session", "string", true, &[], json!("session")),
            arg("cwd", "string", true, &[], json!("folder")),
            arg("text", "string", true, &[], Value::Null),
            arg(
                "mode",
                "string",
                true,
                &["a", "b", "c", "d", "e"],
                Value::Null
            ),
        ]);
        let form = generic(&row("pane.move", args), &ctx());
        assert!(matches!(control(&form, "dir"), Control::Choice(o) if o.len() == 2));
        assert_eq!(control(&form, "wrap"), &Control::Toggle);
        assert!(matches!(
            control(&form, "cells"),
            Control::Number { integer: true, .. }
        ));
        assert!(matches!(
            control(&form, "ratio"),
            Control::Number { integer: false, .. }
        ));
        assert!(matches!(control(&form, "session"), Control::Pick(_)));
        assert_eq!(control(&form, "cwd"), &Control::Folder);
        assert_eq!(control(&form, "text"), &Control::Text);
        assert!(matches!(control(&form, "mode"), Control::Pick(o) if o.len() == 5));
    }

    #[test]
    fn a_saved_layout_name_is_picked_from_the_layouts_and_starts_unchosen() {
        let args = json!([
            arg("name", "string", true, &[], json!("layout")),
            arg("tab", "string", true, &[], json!("tab")),
        ]);
        let mut with = ctx();
        with.layouts = vec![Choice::new("dev", "dev"), Choice::new("review", "review")];
        let form = generic(&row("layout.template.load", args.clone()), &with);
        assert!(matches!(control(&form, "name"), Control::Pick(o) if o.len() == 2));
        assert_eq!(form.preset["tab"], "t2", "the current tab is not asked");
        assert_eq!(form.fields[0].label, "Saved layout");
        assert!(form.fields[0].unset, "nothing is chosen for the person");
        // No layout saved yet: an empty pick, not a text box to type a name into.
        let none = generic(&row("layout.template.load", args), &ctx());
        assert!(matches!(control(&none, "name"), Control::Pick(o) if o.is_empty()));
        // A `name` that is not a layout stays text.
        let text = json!([arg("name", "string", true, &[], Value::Null)]);
        assert_eq!(
            control(&generic(&row("layout.template.save", text), &with), "name"),
            &Control::Text
        );
    }

    #[test]
    fn only_required_and_catalogue_listed_parameters_are_asked() {
        let mut args = vec![arg("must", "string", true, &[], Value::Null)];
        for i in 0..8 {
            args.push(arg(&format!("opt{i}"), "string", false, &[], Value::Null));
        }
        let mut r = row("x.y", json!(args));
        let form = generic(&r, &ctx());
        assert_eq!(form.fields.len(), 1, "a long tail of options is not asked");
        r["fields"] = json!(["opt3"]);
        let form = generic(&r, &ctx());
        assert_eq!(
            form.fields
                .iter()
                .map(|f| f.key.as_str())
                .collect::<Vec<_>>(),
            ["must", "opt3"]
        );
        assert!(form.fields[1].optional);
        r["require"] = json!(["opt5"]);
        let form = generic(&r, &ctx());
        assert!(form.fields.iter().any(|f| f.key == "opt5" && !f.optional));
    }

    #[test]
    fn a_reference_to_the_current_thing_is_filled_in_and_not_asked() {
        let args = json!([
            arg("pane", "string", true, &[], json!("pane")),
            arg("tab", "string", true, &[], json!("tab")),
            arg("workspace", "string", true, &[], json!("workspace")),
        ]);
        let form = generic(&row("tab.create", args.clone()), &ctx());
        assert_eq!(form.preset["pane"], "p1");
        assert_eq!(form.preset["tab"], "t2");
        assert_eq!(form.preset["workspace"], "w1");
        assert!(form.fields.is_empty(), "nothing to ask: it runs");
        // The catalogue can ask instead: a picker that starts on the current one.
        let mut ask = row("pane.move", args);
        ask["form"] = json!("ask");
        let form = generic(&ask, &ctx());
        assert_eq!(form.fields.len(), 3);
        assert_eq!(form.fields[1].index, 1);
    }

    #[test]
    fn an_agent_reference_is_a_picker_of_live_agents() {
        let mut c = ctx();
        c.agent = Some("b".into());
        c.agents = vec![Choice::new("a", "a"), Choice::new("b", "b")];
        let mut r = row(
            "agent.close",
            json!([arg("agent", "string", true, &[], json!("agent"))]),
        );
        r["form"] = json!("ask");
        let form = generic(&r, &c);
        assert!(matches!(control(&form, "agent"), Control::Pick(o) if o.len() == 2));
        assert_eq!(
            form.fields[0].index, 1,
            "starts on the focused pane's agent"
        );
    }

    #[test]
    fn the_folder_starts_at_the_current_panes_folder_and_hidden_parameters_are_not_asked() {
        let args = json!([
            arg("cwd", "string", true, &[], json!("folder")),
            arg("confirm", "boolean", true, &[], Value::Null),
            arg("expected_revision", "integer", false, &[], Value::Null),
        ]);
        let form = generic(&row("x.y", args), &ctx());
        assert_eq!(form.fields.len(), 1);
        assert_eq!(form.fields[0].text, "/work/api");
        assert_eq!(form.fields[0].label, "Folder");
        assert_eq!(
            form.title, "Do It",
            "the trailing ellipsis is not part of a title"
        );
    }

    #[test]
    fn the_row_decides_a_value_so_it_is_not_asked() {
        let args = json!([arg("dir", "string", true, &["right", "down"], Value::Null)]);
        let mut r = row("pane.split", args);
        r["preset"] = json!({"dir": "down"});
        let form = generic(&r, &ctx());
        assert!(form.fields.is_empty());
        assert_eq!(form.preset["dir"], "down");
        r["preset"] = Value::Null;
        assert_eq!(generic(&r, &ctx()).fields.len(), 1, "undecided: asked");
    }

    #[test]
    fn a_required_value_without_a_plain_shape_is_typed_and_read_back() {
        let args = json!([
            arg("note", "string", true, &[], Value::Null),
            arg("argv", "array", true, &[], Value::Null),
            arg("env", "object", true, &[], Value::Null),
            arg("any", "any", true, &[], Value::Null),
        ]);
        let form = generic(&row("x.y", args), &ctx());
        assert!(
            form.blocked.is_none(),
            "nothing is left to the command line"
        );
        assert_eq!(form.fields.len(), 4);
        for f in &form.fields {
            assert_eq!(f.control, Control::Text, "{}", f.key);
            assert!(
                f.key == "note" || f.help.is_some(),
                "{} says how to type it",
                f.key
            );
        }
        let mut form = form;
        for (f, text) in form.fields.iter_mut().zip(["hi", "a b", "{\"k\":1}", "7"]) {
            f.text = text.into();
        }
        let v = form.values();
        assert_eq!(v["note"], "hi");
        assert_eq!(v["argv"], json!(["a", "b"]));
        assert_eq!(v["env"], json!({"k": 1}));
        assert_eq!(v["any"], json!(7));
    }

    #[test]
    fn labels_read_as_words() {
        assert_eq!(humanize("close_empty_workspace"), "Close empty workspace");
        assert_eq!(humanize("cwd"), "Folder");
        assert_eq!(humanize("argv"), "Command");
    }
}
