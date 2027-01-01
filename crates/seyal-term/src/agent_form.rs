//! New Agent Task: describe a task, and Seyal makes a worktree on a new branch, opens it in a
//! tab, starts the agent there with the task, and the sidebar tracks it. Which agents exist,
//! whether each is installed, and which permission modes each reports come from Core
//! (`agent.presets`); whether the folder is a git repository comes from Core too
//! (`worktree.list`). This file only lays them out. Nothing here names an agent.

use serde_json::{Value, json};

use super::form::{Choice, Control, Field, Form, Kind};
use super::form_build::{Context, humanize};

/// A "not installed" explanation that does not assume where the command should be.
const NOT_INSTALLED: &str = "Not installed. Seyal can't find this command on your PATH.";

/// The most characters a branch name made from the task keeps.
const BRANCH_MAX: usize = 40;

/// Up to this many installed agents show side by side; more become a list.
const SIDE_BY_SIDE: usize = 4;

fn agent_choice(preset: &Value) -> Choice {
    let kind = preset["kind"].as_str().unwrap_or("");
    let installed = preset["installed"] == true;
    let mut choice = Choice::new(kind, kind);
    choice.disabled = !installed;
    if installed {
        choice.badge = Some("Installed".into());
    } else {
        choice.detail = Some(NOT_INSTALLED.into());
        choice.badge = Some("Not installed".into());
    }
    choice
}

/// The plain words of the two permission modes every agent names alike; the value stays as the
/// agent's profile spells it.
fn plain_mode(name: &str) -> Option<&'static str> {
    match name {
        "accept-edits" => Some("Edit Without Asking"),
        "bypass" => Some("Never Ask"),
        _ => None,
    }
}

fn permission_field(preset: &Value) -> Option<Field> {
    let modes = preset["permissions"].as_array()?;
    if modes.is_empty() {
        return None;
    }
    let mut options: Vec<Choice> = modes
        .iter()
        .filter_map(|m| {
            let name = m["name"].as_str()?;
            let mut c = Choice::new(
                name,
                plain_mode(name).map_or_else(|| humanize(name), str::to_owned),
            );
            c.detail = m["about"].as_str().map(str::to_owned).or_else(|| {
                (m["weakens_approvals"] == true).then(|| "Skips some approval prompts".into())
            });
            Some(c)
        })
        .collect();
    if preset["default_permission"].is_null() {
        options.insert(0, Choice::new("", "Use agent settings"));
    }
    let mut field = Field::new("permission", "When it asks you", Control::Choice(options));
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

fn field<'a>(form: &'a Form, key: &str) -> Option<&'a Field> {
    form.fields.iter().find(|f| f.key == key)
}

fn position(form: &Form, key: &str) -> Option<usize> {
    form.fields.iter().position(|f| f.key == key)
}

/// A branch name made from the task's words: lower case, words joined by `-`, at most
/// `BRANCH_MAX` characters, never ending in a dash. Empty when the task has no usable word.
pub(super) fn branch_from(task: &str) -> String {
    let mut out = String::new();
    // ASCII only: every git host, shell and worktree name takes it as it is. Other letters
    // are left out of a word rather than splitting it.
    for word in task
        .split(|c: char| !c.is_alphanumeric())
        .map(|w| {
            w.chars()
                .filter(char::is_ascii_alphanumeric)
                .collect::<String>()
                .to_ascii_lowercase()
        })
        .filter(|w| !w.is_empty())
    {
        let extra = usize::from(!out.is_empty()) + word.chars().count();
        if out.chars().count() + extra > BRANCH_MAX {
            if out.is_empty() {
                out = word.chars().take(BRANCH_MAX).collect();
            }
            break;
        }
        if !out.is_empty() {
            out.push('-');
        }
        out.push_str(&word);
    }
    out
}

/// The worktree's folder name for `branch`: what Core takes (`[A-Za-z0-9_-]`, at most 64), so
/// `feature/login` becomes `feature-login`.
pub(super) fn worktree_name(branch: &str) -> String {
    let name: String = branch
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                c
            } else {
                '-'
            }
        })
        .take(64)
        .collect();
    let name = name.trim_matches('-');
    if name.is_empty() {
        "task".into()
    } else {
        name.into()
    }
}

/// Why `name` cannot be a branch, by git's own rules for a ref name; `None` when it can.
pub(super) fn branch_problem(name: &str) -> Option<&'static str> {
    if name.trim().is_empty() {
        return Some("Name the branch.");
    }
    let bad_char = name.chars().any(|c| {
        c.is_whitespace() || c.is_control() || matches!(c, '~' | '^' | ':' | '?' | '*' | '[' | '\\')
    });
    if bad_char {
        return Some("Use letters, numbers, dashes, dots and slashes only.");
    }
    if name.starts_with('-')
        || name.starts_with('/')
        || name.ends_with('/')
        || name.ends_with('.')
        || name.ends_with(".lock")
        || name.contains("..")
        || name.contains("//")
        || name.contains("@{")
        || name.split('/').any(|part| part.starts_with('.'))
    {
        return Some("That isn't a valid branch name.");
    }
    None
}

/// The New Agent Task form for `presets` (Core's `agent.presets` answer). `repo` is the focused
/// pane's folder when Core confirmed it is in a git repository; `draft` is task text kept from
/// the last time the form was closed without starting.
pub(super) fn start_agent(
    presets: Vec<Value>,
    ctx: &Context,
    repo: Option<String>,
    draft: &str,
) -> Form {
    let mut presets = presets;
    // Installed agents first, then by name.
    presets.sort_by_key(|p| {
        (
            p["installed"] != true,
            p["kind"].as_str().unwrap_or("").to_owned(),
        )
    });
    let installed: Vec<Choice> = presets
        .iter()
        .filter(|p| p["installed"] == true)
        .map(agent_choice)
        .collect();
    let mut task = Field::new("prompt", "Task", Control::Text);
    task.placeholder = Some("Describe the task for the agent".into());
    task.text = draft.to_owned();
    let agent_control = if !installed.is_empty() && installed.len() <= SIDE_BY_SIDE {
        Control::Choice(installed)
    } else {
        Control::Pick(presets.iter().map(agent_choice).collect())
    };
    let mut agent = Field::new("kind", "Agent", agent_control);
    agent.index = agent
        .options()
        .iter()
        .position(|c| !c.disabled)
        .unwrap_or(0);
    let worktree_choices = if repo.is_some() {
        vec![
            Choice::new("new", "New worktree and branch"),
            Choice::new("here", "This folder"),
        ]
    } else {
        let mut here = Choice::new("here", "This folder");
        here.detail = Some("Not a git repository, so no worktree can be made.".into());
        vec![here]
    };
    let place = Field::new("worktree", "Works in", Control::Choice(worktree_choices));
    let mut form = Form::new(
        "agent.start",
        "New Agent Task",
        "Start Task",
        vec![task, agent, place],
    );
    form.kind = Kind::StartAgent {
        presets,
        repo,
        branch_edited: false,
    };
    if let Some(pane) = &ctx.pane {
        form.preset.insert("anchor".into(), json!(pane));
    }
    if let Some(cwd) = &ctx.cwd {
        form.preset.insert("cwd".into(), json!(cwd));
    }
    if field(&form, "kind").is_none_or(|f| f.options().iter().all(|c| c.disabled)) {
        form.blocked = Some("No supported agent was found on this computer.".into());
    }
    worktree_changed(&mut form);
    agent_changed(&mut form);
    form.focus = 0;
    form
}

/// Shows the branch field while a new worktree is chosen, filled from the task until the person
/// edits it.
pub(super) fn worktree_changed(form: &mut Form) {
    let new = field(form, "worktree")
        .and_then(Field::picked)
        .is_some_and(|c| c.value == "new");
    let has = position(form, "branch").is_some();
    if new && !has {
        let at = position(form, "worktree").map_or(form.fields.len(), |i| i + 1);
        let mut branch = Field::new("branch", "Branch", Control::Text);
        branch.placeholder = Some("made from the task".into());
        form.fields.insert(at, branch);
        task_changed(form);
    } else if !new && has {
        form.fields.retain(|f| f.key != "branch");
        form.focus = form.focus.min(form.fields.len());
    }
    describe(form);
}

/// Keeps the branch name in step with the task while the person has not typed one.
pub(super) fn task_changed(form: &mut Form) {
    let edited = matches!(
        form.kind,
        Kind::StartAgent {
            branch_edited: true,
            ..
        }
    );
    if !edited {
        let task = field(form, "prompt")
            .map(|f| f.text.clone())
            .unwrap_or_default();
        if let Some(at) = position(form, "branch") {
            form.fields[at].text = branch_from(&task);
        }
    }
    describe(form);
}

/// The person typed in the branch field: from now on it is theirs.
pub(super) fn branch_changed(form: &mut Form) {
    if let Kind::StartAgent { branch_edited, .. } = &mut form.kind {
        *branch_edited = true;
    }
    describe(form);
}

/// The "What runs" line: the agent, where it works and where it opens, before anything starts.
pub(super) fn describe(form: &mut Form) {
    let kind = field(form, "kind")
        .and_then(Field::picked)
        .map(|c| c.label.clone());
    let folder = form
        .preset
        .get("cwd")
        .and_then(Value::as_str)
        .map(super::tabstrip::cwd_name);
    let branch = field(form, "branch").map(|f| f.text.trim().to_owned());
    let place = match (&branch, &folder) {
        (Some(b), Some(f)) if !b.is_empty() => format!("new worktree of {f} · branch {b}"),
        (Some(_), Some(f)) => format!("new worktree of {f}"),
        (None, Some(f)) => format!("in {f}"),
        _ => "in the default folder".into(),
    };
    form.description = kind.map(|k| format!("{k} · {place} · new tab"));
}

/// Keeps the permission choices in step with the chosen agent: the modes that agent reports, or
/// none when it reports none.
pub(super) fn agent_changed(form: &mut Form) {
    let Kind::StartAgent { presets, .. } = &form.kind else {
        return;
    };
    let kind = field(form, "kind")
        .and_then(Field::picked)
        .map(|c| c.value.clone());
    let wanted = kind
        .as_deref()
        .and_then(|k| preset_of(presets, k))
        .and_then(permission_field);
    form.fields
        .retain(|f| f.key != "permission" && f.key != "allow_weaken");
    if let Some(field) = wanted {
        form.fields.push(field);
    }
    form.focus = form.focus.min(form.fields.len());
    permission_changed(form);
    describe(form);
}

/// Whether `mode` of the agent chosen in `form` weakens approvals, by what that agent reports.
fn weakens(form: &Form, mode: &str) -> bool {
    let Kind::StartAgent { presets, .. } = &form.kind else {
        return false;
    };
    let kind = field(form, "kind")
        .and_then(Field::picked)
        .map(|c| c.value.clone());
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
    let mode = field(form, "permission")
        .and_then(Field::picked)
        .map(|c| c.value.clone());
    let needs = mode.as_deref().is_some_and(|m| weakens(form, m));
    let has = position(form, "allow_weaken").is_some();
    if needs && !has {
        let at = position(form, "permission").map_or(form.fields.len(), |i| i + 1);
        let mut consent = Field::new(
            "allow_weaken",
            "Allow this agent to skip approval prompts",
            Control::Toggle,
        );
        consent.must_be_on = true;
        consent.help = Some(
            "Off by default, and only for this task. The agent will not ask before doing what this mode allows.".into(),
        );
        form.fields.insert(at, consent);
    } else if !needs && has {
        form.fields.retain(|f| f.key != "allow_weaken");
        form.focus = form.focus.min(form.fields.len());
    }
}

/// Checks the fields generic validation cannot: the branch name. Returns whether it passed.
pub(super) fn check(form: &mut Form) -> bool {
    let Some(at) = position(form, "branch") else {
        return true;
    };
    match branch_problem(form.fields[at].text.trim()) {
        Some(problem) => {
            form.fields[at].error = Some(problem.into());
            false
        }
        None => true,
    }
}

/// The action and parameters Start runs. A permission mode other than the agent's own default
/// goes through `agent.start_preset`, which validates it against the manifest. `split`: ⌥⏎ was
/// pressed, so it opens beside the focused pane instead of in a new tab.
pub(super) fn submit(form: &Form) -> Option<(String, Value)> {
    let Kind::StartAgent { presets, repo, .. } = &form.kind else {
        return None;
    };
    let kind = field(form, "kind")?.picked()?.value.clone();
    let mut params = serde_json::Map::new();
    params.insert("kind".into(), json!(kind));
    if let Some(task) = field(form, "prompt")
        .map(|f| f.text.trim())
        .filter(|t| !t.is_empty())
    {
        params.insert("prompt".into(), json!(task));
    }
    if let Some(cwd) = form.preset.get("cwd") {
        params.insert("cwd".into(), cwd.clone());
    }
    let new = field(form, "worktree")
        .and_then(Field::picked)
        .is_some_and(|c| c.value == "new");
    if new && let (Some(repo), Some(branch)) = (repo, field(form, "branch")) {
        let branch = branch.text.trim();
        params.insert(
            "worktree".into(),
            json!({"repo": repo, "name": worktree_name(branch), "branch": branch}),
        );
    }
    // No agent name: Core names it after the worktree (so the sidebar tells two tasks apart),
    // or after its kind, and makes it unique.
    match form.preset.get("anchor") {
        Some(anchor) if form.split => {
            params.insert("placement".into(), json!("split"));
            params.insert("dir".into(), json!("right"));
            params.insert("anchor".into(), anchor.clone());
        }
        _ => {
            params.insert("placement".into(), json!("tab"));
        }
    }
    let preset = preset_of(presets, &kind)?;
    let chosen = field(form, "permission")
        .and_then(Field::picked)
        .map(|c| c.value.as_str())
        .filter(|mode| !mode.is_empty());
    let default = preset["default_permission"].as_str();
    if let Some(mode) = chosen.filter(|m| Some(*m) != default) {
        let weakens = preset["permissions"]
            .as_array()
            .into_iter()
            .flatten()
            .any(|p| p["name"] == mode && p["weakens_approvals"] == true);
        params.insert("permission".into(), json!(mode));
        // Consent is never implied: only the switch the person turned on sends it.
        if weakens && field(form, "allow_weaken").is_some_and(|f| f.on) {
            params.insert("confirm_weaken".into(), json!(true));
        }
        return Some(("agent.start_preset".into(), Value::Object(params)));
    }
    Some(("agent.start".into(), Value::Object(params)))
}

#[cfg(test)]
mod tests {
    use super::super::form::{FormKey, Outcome};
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

    fn task(repo: bool) -> Form {
        start_agent(presets(), &ctx(), repo.then(|| "/work/api".into()), "")
    }

    fn keys(form: &Form) -> Vec<&str> {
        form.fields.iter().map(|f| f.key.as_str()).collect()
    }

    fn at(form: &Form, key: &str) -> usize {
        position(form, key).unwrap()
    }

    fn type_task(form: &mut Form, text: &str) {
        form.focus = at(form, "prompt");
        assert_eq!(form.key(FormKey::Text(text.into())), Outcome::Changed);
    }

    #[test]
    fn permission_modes_are_named_in_plain_words_and_keep_their_values() {
        let preset = json!({"kind":"alpha","installed":true,"default_permission":"ask","permissions":[
            {"name":"ask"},{"name":"accept-edits"},{"name":"bypass","weakens_approvals":true}]});
        let field = permission_field(&preset).unwrap();
        let shown: Vec<(&str, &str)> = field
            .options()
            .iter()
            .map(|c| (c.value.as_str(), c.label.as_str()))
            .collect();
        assert!(shown.contains(&("accept-edits", "Edit Without Asking")));
        assert!(shown.contains(&("bypass", "Never Ask")));
        assert_eq!(field.label, "When it asks you");
    }

    #[test]
    fn the_task_comes_first_and_only_installed_agents_are_offered_side_by_side() {
        let form = task(true);
        assert_eq!(form.title, "New Agent Task");
        assert_eq!(
            keys(&form),
            ["prompt", "kind", "worktree", "branch", "permission"]
        );
        assert_eq!(form.focus, 0, "typing goes straight into the task");
        let agent = &form.fields[at(&form, "kind")];
        assert!(matches!(agent.control, Control::Choice(_)));
        let labels: Vec<_> = agent.options().iter().map(|c| c.label.as_str()).collect();
        assert_eq!(
            labels,
            ["alpha", "beta"],
            "not-installed agents are left out"
        );
        assert!(form.blocked.is_none());
    }

    #[test]
    fn many_installed_agents_become_a_list_that_still_shows_the_missing_ones() {
        let many: Vec<Value> = (0..6)
            .map(|i| json!({"kind": format!("a{i}"), "installed": i != 5, "permissions": []}))
            .collect();
        let form = start_agent(many, &ctx(), None, "");
        let agent = &form.fields[at(&form, "kind")];
        assert!(matches!(agent.control, Control::Pick(_)));
        assert_eq!(agent.options().len(), 6);
        for choice in &agent.options()[..5] {
            assert!(!choice.disabled);
            assert_eq!(choice.badge.as_deref(), Some("Installed"));
        }
        let missing = &agent.options()[5];
        assert!(missing.disabled);
        assert_eq!(missing.badge.as_deref(), Some("Not installed"));
        assert!(field(&form, "permission").is_none());
    }

    #[test]
    fn the_branch_follows_the_task_until_the_person_types_one() {
        let mut form = task(true);
        type_task(&mut form, "Fix the flaky login test!");
        assert_eq!(
            form.fields[at(&form, "branch")].text,
            "fix-the-flaky-login-test"
        );
        assert_eq!(
            form.description.as_deref(),
            Some("alpha · new worktree of api · branch fix-the-flaky-login-test · new tab")
        );
        form.focus = at(&form, "branch");
        form.key(FormKey::Text("-2".into()));
        type_task(&mut form, " now");
        assert_eq!(
            form.fields[at(&form, "branch")].text,
            "fix-the-flaky-login-test-2",
            "an edited branch is the person's"
        );
    }

    #[test]
    fn branch_names_are_short_and_checked_by_git_rules() {
        assert_eq!(
            branch_from("  Ünïcode café  migration "),
            "ncode-caf-migration"
        );
        assert_eq!(worktree_name("feature/login"), "feature-login");
        assert_eq!(worktree_name("ünïcode"), "n-code");
        assert_eq!(worktree_name("///"), "task");
        let long = branch_from("one two three four five six seven eight nine ten eleven");
        assert!(
            long.chars().count() <= BRANCH_MAX && !long.ends_with('-'),
            "{long}"
        );
        assert_eq!(branch_from("!!!"), "");
        assert_eq!(branch_problem("feature/login"), None);
        for bad in [
            "", "a b", "-x", "x..y", "x.lock", "a/.b", "x~1", "x/", "a@{b",
        ] {
            assert!(branch_problem(bad).is_some(), "{bad:?}");
        }
        let mut form = task(true);
        type_task(&mut form, "!!!");
        assert!(!form.validate());
        assert_eq!(
            form.fields[at(&form, "branch")].error.as_deref(),
            Some("Branch is required.")
        );
        let b = at(&form, "branch");
        form.fields[b].text = "a b".into();
        assert!(!form.validate());
        assert_eq!(
            form.fields[at(&form, "branch")].error.as_deref(),
            Some("Use letters, numbers, dashes, dots and slashes only.")
        );
        assert_eq!(form.focus, at(&form, "branch"));
    }

    #[test]
    fn a_task_is_required() {
        let mut form = task(true);
        assert!(!form.validate());
        assert_eq!(form.fields[0].error.as_deref(), Some("Task is required."));
    }

    #[test]
    fn outside_a_repository_it_starts_in_this_folder_with_no_branch() {
        let mut form = task(false);
        assert_eq!(keys(&form), ["prompt", "kind", "worktree", "permission"]);
        let place = &form.fields[at(&form, "worktree")];
        assert_eq!(place.options().len(), 1);
        assert_eq!(place.options()[0].value, "here");
        type_task(&mut form, "tidy the readme");
        assert_eq!(
            form.description.as_deref(),
            Some("alpha · in api · new tab")
        );
        let (action, params) = submit(&form).unwrap();
        assert_eq!(action, "agent.start");
        assert!(params.get("worktree").is_none());
        assert_eq!(params["cwd"], "/work/api");
        assert_eq!(params["prompt"], "tidy the readme");
    }

    #[test]
    fn start_makes_a_worktree_on_the_branch_and_opens_a_tab() {
        let mut form = task(true);
        type_task(&mut form, "add retries");
        assert!(form.validate());
        let (action, params) = submit(&form).unwrap();
        assert_eq!(action, "agent.start");
        assert_eq!(params["kind"], "alpha");
        assert_eq!(
            params["worktree"],
            json!({"repo": "/work/api", "name": "add-retries", "branch": "add-retries"})
        );
        assert!(params.get("name").is_none(), "Core names the agent");
        assert_eq!(params["placement"], "tab");
        assert_eq!(params["prompt"], "add retries");
        assert!(params.get("permission").is_none());
    }

    #[test]
    fn choosing_this_folder_drops_the_branch_and_the_worktree() {
        let mut form = task(true);
        type_task(&mut form, "add retries");
        assert!(form.select(at(&form, "worktree"), 1));
        assert!(position(&form, "branch").is_none());
        let (_, params) = submit(&form).unwrap();
        assert!(params.get("worktree").is_none());
    }

    #[test]
    fn option_enter_opens_beside_the_focused_pane() {
        let mut form = task(true);
        type_task(&mut form, "add retries");
        assert_eq!(form.key(FormKey::AltEnter), Outcome::Submit);
        let (_, params) = submit(&form).unwrap();
        assert_eq!(params["placement"], "split");
        assert_eq!(params["dir"], "right");
        assert_eq!(params["anchor"], "p1");
        assert_eq!(form.key(FormKey::Enter), Outcome::Submit);
        let (_, params) = submit(&form).unwrap();
        assert_eq!(params["placement"], "tab", "plain Enter is a tab again");
    }

    #[test]
    fn a_mode_that_skips_approvals_needs_its_own_consent_and_keeps_the_worktree() {
        let mut form = task(true);
        type_task(&mut form, "add retries");
        assert!(form.select(at(&form, "permission"), 2));
        let consent = at(&form, "allow_weaken");
        assert!(!form.fields[consent].on, "off by default");
        assert!(!form.can_run());
        assert!(!form.validate());
        let (_, params) = submit(&form).unwrap();
        assert!(params.get("confirm_weaken").is_none(), "never implied");
        form.toggle(consent);
        assert!(form.validate());
        let (action, params) = submit(&form).unwrap();
        assert_eq!(action, "agent.start_preset");
        assert_eq!(params["permission"], "free");
        assert_eq!(params["confirm_weaken"], true);
        assert_eq!(params["worktree"]["name"], "add-retries");
        assert!(form.select(at(&form, "permission"), 1));
        assert!(position(&form, "allow_weaken").is_none());
    }

    #[test]
    fn a_kind_without_a_default_keeps_its_cli_settings_until_a_mode_is_chosen() {
        let mut presets = presets();
        presets[1]["default_permission"] = Value::Null;
        let mut form = start_agent(presets, &ctx(), None, "");
        type_task(&mut form, "fix the parser");

        let permission = at(&form, "permission");
        assert_eq!(form.fields[permission].picked().unwrap().value, "");
        assert!(position(&form, "allow_weaken").is_none());
        let (action, params) = submit(&form).unwrap();
        assert_eq!(action, "agent.start");
        assert!(params.get("permission").is_none());

        assert!(form.select(permission, 2));
        assert_eq!(submit(&form).unwrap().1["permission"], "edits");
        assert!(form.select(permission, 3));
        assert!(position(&form, "allow_weaken").is_some());
        assert!(form.select(permission, 0));
        assert!(position(&form, "allow_weaken").is_none());
        assert_eq!(submit(&form).unwrap().0, "agent.start");
    }

    #[test]
    fn permission_modes_follow_the_chosen_agent() {
        let mut form = task(true);
        assert!(form.select(at(&form, "kind"), 1));
        assert_eq!(
            form.fields[at(&form, "kind")].picked().unwrap().value,
            "beta"
        );
        assert!(position(&form, "permission").is_none());
    }

    #[test]
    fn a_kept_draft_is_restored() {
        let form = start_agent(
            presets(),
            &ctx(),
            Some("/work/api".into()),
            "half a thought",
        );
        assert_eq!(form.fields[0].text, "half a thought");
        assert_eq!(form.fields[at(&form, "branch")].text, "half-a-thought");
    }

    #[test]
    fn with_no_agent_installed_the_form_says_so_and_will_not_run() {
        let none = vec![json!({"kind":"zeta","installed":false,"permissions":[]})];
        let mut form = start_agent(none, &ctx(), None, "x");
        assert!(form.blocked.is_some());
        assert!(!form.validate());
    }
}
