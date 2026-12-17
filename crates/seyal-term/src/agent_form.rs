//! The Start Agent form. Which agents exist, whether each is installed, and which permission
//! modes each reports all come from Core (`agent.presets`: the detection manifest plus a PATH
//! check); this file only lays them out. Nothing here names an agent.

use serde_json::{Value, json};

use super::form::{Choice, Control, Field, Form, Kind};
use super::form_build::{Context, humanize};

const WHERE: [(&str, &str); 4] = [
    ("tab", "New tab"),
    ("right", "Split right"),
    ("down", "Split below"),
    ("auto", "Auto layout"),
];

/// A "not installed" explanation that does not assume where the command should be.
const NOT_INSTALLED: &str = "Not installed. Seyal can't find this command on your PATH.";

fn agent_choice(preset: &Value) -> Choice {
    let kind = preset["kind"].as_str().unwrap_or("");
    let installed = preset["installed"] == true;
    let mut choice = Choice::new(kind, kind);
    choice.disabled = !installed;
    if installed {
        choice.detail = Some("Detected on this computer".into());
        choice.badge = Some("Ready".into());
    } else {
        choice.detail = Some(NOT_INSTALLED.into());
        choice.badge = Some("Not installed".into());
    }
    choice
}

fn permission_field(preset: &Value) -> Option<Field> {
    let modes = preset["permissions"].as_array()?;
    if modes.is_empty() {
        return None;
    }
    let options: Vec<Choice> = modes
        .iter()
        .filter_map(|m| {
            let name = m["name"].as_str()?;
            let mut c = Choice::new(name, humanize(name));
            if m["weakens_approvals"] == true {
                c.detail = Some("Skips some approval prompts".into());
            }
            Some(c)
        })
        .collect();
    let mut field = Field::new(
        "permission",
        "What may it do without asking?",
        Control::Choice(options),
    );
    if let Some(default) = preset["default_permission"].as_str() {
        field.index = field
            .options()
            .iter()
            .position(|c| c.value == default)
            .unwrap_or(0);
    }
    Some(field)
}

fn preset_of<'a>(presets: &'a [Value], kind: &str) -> Option<&'a Value> {
    presets.iter().find(|p| p["kind"] == kind)
}

/// The form for `presets` (Core's `agent.presets` answer) in the current context.
pub(super) fn start_agent(presets: Vec<Value>, ctx: &Context) -> Form {
    let mut presets = presets;
    presets.sort_by_key(|p| p["kind"].as_str().unwrap_or("").to_owned());
    let options: Vec<Choice> = presets.iter().map(agent_choice).collect();
    let mut agent = Field::new("kind", "Agent", Control::Pick(options));
    agent.index = agent
        .options()
        .iter()
        .position(|c| !c.disabled)
        .unwrap_or(0);
    agent.help = Some("Only agents found on this computer can be started.".into());
    let mut name = Field::new("name", "Name", Control::Text);
    name.optional = true;
    name.help = Some("Shown in the sidebar and pane header. Empty uses the agent's name.".into());
    let mut folder = Field::new("cwd", "Folder", Control::Folder);
    folder.optional = true;
    folder.text = ctx.cwd.clone().unwrap_or_default();
    folder.help = Some("Starts here. Defaults to this pane's folder.".into());
    let mut place = Field::new(
        "where",
        "Open in",
        Control::Choice(WHERE.iter().map(|(v, l)| Choice::new(*v, *l)).collect()),
    );
    // Without a pane to split there is only a new tab.
    if ctx.pane.is_none() {
        place.control = Control::Choice(vec![Choice::new("tab", "New tab")]);
    }
    let mut task = Field::new("prompt", "First task", Control::Text);
    task.optional = true;
    task.help = Some("Optional. Sent once the agent is ready.".into());
    let mut form = Form::new(
        "agent.start",
        "Start Agent",
        "Start",
        vec![agent, name, folder, place, task],
    );
    form.kind = Kind::StartAgent { presets };
    if let Some(pane) = &ctx.pane {
        form.preset.insert("anchor".into(), json!(pane));
    }
    if form.fields[0].options().iter().all(|c| c.disabled) {
        form.blocked = Some("No supported agent was found on this computer.".into());
    }
    agent_changed(&mut form);
    form.focus = 0;
    form
}

/// Keeps the permission choices in step with the chosen agent: the modes that agent reports, or
/// none when it reports none.
pub(super) fn agent_changed(form: &mut Form) {
    let Kind::StartAgent { presets } = &form.kind else {
        return;
    };
    let kind = form.fields[0].picked().map(|c| c.value.clone());
    let wanted = kind
        .as_deref()
        .and_then(|k| preset_of(presets, k))
        .and_then(permission_field);
    form.fields
        .retain(|f| f.key != "permission" && f.key != "allow_weaken");
    if let Some(field) = wanted {
        form.fields.insert(3, field);
    }
    permission_changed(form);
}

/// Whether `mode` of the agent chosen in `form` weakens approvals, by what that agent reports.
fn weakens(form: &Form, mode: &str) -> bool {
    let Kind::StartAgent { presets } = &form.kind else {
        return false;
    };
    let kind = form.fields[0].picked().map(|c| c.value.clone());
    kind.as_deref()
        .and_then(|k| preset_of(presets, k))
        .and_then(|p| p["permissions"].as_array())
        .into_iter()
        .flatten()
        .any(|p| p["name"] == mode && p["weakens_approvals"] == true)
}

/// A mode that skips approval prompts needs its own consent: a switch, off, that must be turned
/// on before Start works. Any other mode has no such switch.
pub(super) fn permission_changed(form: &mut Form) {
    let mode = form
        .fields
        .iter()
        .find(|f| f.key == "permission")
        .and_then(|f| f.picked())
        .map(|c| c.value.clone());
    let needs = mode.as_deref().is_some_and(|m| weakens(form, m));
    let has = form.fields.iter().any(|f| f.key == "allow_weaken");
    if needs && !has {
        let at = form
            .fields
            .iter()
            .position(|f| f.key == "permission")
            .map_or(form.fields.len(), |i| i + 1);
        let mut consent = Field::new(
            "allow_weaken",
            "Allow this agent to skip approval prompts",
            Control::Toggle,
        );
        consent.must_be_on = true;
        consent.help = Some(
            "Off by default. The agent will not ask before doing what this mode allows.".into(),
        );
        form.fields.insert(at, consent);
    } else if !needs && has {
        form.fields.retain(|f| f.key != "allow_weaken");
        form.focus = form.focus.min(form.fields.len());
    }
}

/// The action and parameters Start runs. A permission mode other than the agent's own default
/// goes through `agent.start_preset`, which validates it against the manifest.
pub(super) fn submit(form: &Form) -> Option<(String, Value)> {
    let Kind::StartAgent { presets } = &form.kind else {
        return None;
    };
    let values = form.values();
    let kind = values.get("kind")?.as_str()?.to_owned();
    let mut params = serde_json::Map::new();
    params.insert("kind".into(), json!(kind));
    if let Some(name) = values.get("name") {
        params.insert("name".into(), name.clone());
    }
    for key in ["cwd", "prompt"] {
        if let Some(v) = values.get(key) {
            params.insert(key.into(), v.clone());
        }
    }
    match values.get("where").and_then(Value::as_str) {
        Some("right" | "down") => {
            params.insert("placement".into(), json!("split"));
            params.insert("dir".into(), values["where"].clone());
            if let Some(anchor) = form.preset.get("anchor") {
                params.insert("anchor".into(), anchor.clone());
            }
        }
        Some("auto") => {
            params.insert("placement".into(), json!("auto"));
        }
        _ => {
            params.insert("placement".into(), json!("tab"));
        }
    }
    let preset = preset_of(presets, &kind)?;
    let chosen = values.get("permission").and_then(Value::as_str);
    let default = preset["default_permission"].as_str();
    if let Some(mode) = chosen.filter(|m| Some(*m) != default) {
        let weakens = preset["permissions"]
            .as_array()
            .into_iter()
            .flatten()
            .any(|p| p["name"] == mode && p["weakens_approvals"] == true);
        params.entry("name").or_insert(json!(kind));
        params.insert("permission".into(), json!(mode));
        // Consent is never implied: only the switch the person turned on sends it.
        if weakens && values.get("allow_weaken") == Some(&json!(true)) {
            params.insert("confirm_weaken".into(), json!(true));
        }
        return Some(("agent.start_preset".into(), Value::Object(params)));
    }
    Some(("agent.start".into(), Value::Object(params)))
}

#[cfg(test)]
mod tests {
    use super::super::form::FormKey;
    use super::*;

    fn presets() -> Vec<Value> {
        vec![
            json!({"kind":"zeta","installed":false,"permissions":[],"default_permission":null}),
            json!({"kind":"alpha","installed":true,"default_permission":"ask","permissions":[
                {"name":"ask","weakens_approvals":false},
                {"name":"edits","weakens_approvals":false},
                {"name":"free","weakens_approvals":true}]}),
            json!({"kind":"beta","installed":true,"permissions":[],"default_permission":null}),
        ]
    }

    fn ctx() -> Context {
        Context {
            pane: Some("p1".into()),
            cwd: Some("/work/api".into()),
            ..Default::default()
        }
    }

    #[test]
    fn the_picker_lists_what_core_reports_and_starts_on_an_installed_agent() {
        let form = start_agent(presets(), &ctx());
        let agent = &form.fields[0];
        let labels: Vec<_> = agent
            .options()
            .iter()
            .map(|c| (c.label.as_str(), c.disabled))
            .collect();
        assert_eq!(labels, [("alpha", false), ("beta", false), ("zeta", true)]);
        assert_eq!(agent.options()[2].badge.as_deref(), Some("Not installed"));
        assert_eq!(agent.options()[2].detail.as_deref(), Some(NOT_INSTALLED));
        assert_eq!(agent.index, 0);
        assert_eq!(
            form.fields[2].text, "/work/api",
            "the folder defaults to the current pane's"
        );
        assert!(form.blocked.is_none());
    }

    #[test]
    fn permission_modes_follow_the_chosen_agent_and_vanish_when_it_reports_none() {
        let mut form = start_agent(presets(), &ctx());
        let keys = |f: &Form| f.fields.iter().map(|x| x.key.clone()).collect::<Vec<_>>();
        assert_eq!(
            keys(&form),
            ["kind", "name", "cwd", "permission", "where", "prompt"]
        );
        let perm = &form.fields[3];
        assert_eq!(perm.options().len(), 3);
        assert_eq!(
            perm.options()[perm.index].value,
            "ask",
            "the agent's own default"
        );
        form.key(FormKey::Down);
        assert_eq!(form.fields[0].picked().unwrap().value, "beta");
        assert_eq!(keys(&form), ["kind", "name", "cwd", "where", "prompt"]);
        form.key(FormKey::Down);
        assert_eq!(
            form.fields[0].picked().unwrap().value,
            "beta",
            "not-installed cannot be chosen"
        );
    }

    #[test]
    fn with_no_agent_installed_the_form_says_so_and_will_not_run() {
        let none = vec![json!({"kind":"zeta","installed":false,"permissions":[]})];
        let mut form = start_agent(none, &ctx());
        assert!(form.blocked.is_some());
        assert!(!form.validate());
    }

    #[test]
    fn start_sends_placement_folder_and_only_a_non_default_mode_uses_a_preset() {
        let mut form = start_agent(presets(), &ctx());
        form.fields[1].text = "builder".into();
        form.fields[5].text = "run the tests".into();
        let (action, params) = submit(&form).unwrap();
        assert_eq!(action, "agent.start");
        assert_eq!(params["kind"], "alpha");
        assert_eq!(params["name"], "builder");
        assert_eq!(params["cwd"], "/work/api");
        assert_eq!(params["placement"], "tab");
        assert_eq!(params["prompt"], "run the tests");
        assert!(params.get("permission").is_none());
        // A mode that weakens approvals: nothing is consented to until the switch is turned on.
        assert!(form.select(3, 2));
        let consent = form
            .fields
            .iter()
            .position(|f| f.key == "allow_weaken")
            .unwrap();
        assert!(!form.fields[consent].on, "off by default");
        assert!(!form.can_run());
        assert!(!form.validate());
        assert_eq!(
            form.fields[consent].error.as_deref(),
            Some("Turn this on to continue.")
        );
        let (_, params) = submit(&form).unwrap();
        assert!(params.get("confirm_weaken").is_none(), "never implied");
        form.toggle(consent);
        assert!(form.can_run() && form.validate());
        let place = form.fields.iter().position(|f| f.key == "where").unwrap();
        form.fields[place].index = 2;
        let (action, params) = submit(&form).unwrap();
        assert_eq!(action, "agent.start_preset");
        assert_eq!(params["permission"], "free");
        assert_eq!(params["confirm_weaken"], true);
        assert_eq!(params["placement"], "split");
        assert_eq!(params["dir"], "down");
        assert_eq!(params["anchor"], "p1");
        form.fields[place].index = 3;
        let (_, params) = submit(&form).unwrap();
        assert_eq!(
            params["placement"], "auto",
            "the grid layout the old palette offered"
        );
        // Choosing a mode that does not weaken removes the switch and sends no consent.
        assert!(form.select(3, 1));
        assert!(form.fields.iter().all(|f| f.key != "allow_weaken"));
        let (_, params) = submit(&form).unwrap();
        assert!(params.get("confirm_weaken").is_none());
    }

    #[test]
    fn without_a_pane_to_split_the_only_place_is_a_new_tab() {
        let form = start_agent(presets(), &Context::default());
        let place = form.fields.iter().find(|f| f.key == "where").unwrap();
        assert_eq!(place.options().len(), 1);
    }
}
