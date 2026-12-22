//! New Worktree and Remove Worktree in the palette (#523): the repository is chosen from the
//! list Core gives (`worktree.repositories`), the form stays up with what was typed while Core
//! works and when it refuses, and a created worktree is shown (name, branch, path) with a way to
//! open it. Nothing is opened unless asked: a new worktree does not take over the workspace.

use super::form::{Choice, Control, Field, Form, Kind};
use super::form_build::Context;
use super::*;

/// The actions whose form this module shapes.
pub(super) fn is_worktree_form(action: &str) -> bool {
    matches!(action, "worktree.create" | "worktree.remove")
}

/// The repositories of Core's answer as picker rows: the folder name, with its path beside it
/// so two clones of one name can be told apart.
fn repository_choices(fetched: &Value) -> Vec<Choice> {
    fetched["repositories"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|repo| {
            let path = repo["path"].as_str()?;
            let name = repo["name"].as_str().unwrap_or(path);
            let mut choice = Choice::new(path, panels::plain(name, 60));
            choice.detail = Some(panels::plain(path, 400));
            if repo["focused"] == true {
                choice.badge = Some("This pane".into());
            }
            Some(choice)
        })
        .collect()
}

/// Each repository's worktrees to remove, by repository path.
fn worktree_choices(fetched: &Value) -> Vec<(String, Vec<Choice>)> {
    fetched["repositories"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|repo| {
            let path = repo["path"].as_str()?.to_owned();
            let rows = repo["worktrees"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|w| {
                    let name = w["name"].as_str()?;
                    let mut choice = Choice::new(name, panels::plain(name, 60));
                    choice.detail = w["path"].as_str().map(|p| panels::plain(p, 400));
                    choice.badge = w["branch"].as_str().map(|b| panels::plain(b, 40));
                    choice.disabled = w["valid"] != true;
                    Some(choice)
                })
                .collect();
            Some((path, rows))
        })
        .collect()
}

/// Puts what Core listed into the form's context: the choices, and the focused pane's repository
/// (the one to use when none is chosen).
pub(super) fn add_repositories(ctx: &mut Context, fetched: &Value) {
    ctx.repositories = repository_choices(fetched);
    ctx.repository = fetched["repositories"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|repo| repo["focused"] == true)
        .and_then(|repo| repo["path"].as_str().map(str::to_owned));
}

/// Remove Worktree: the worktrees to choose from follow the repository.
pub(super) fn shape_remove(form: &mut Form, fetched: &Value) {
    form.kind = Kind::RemoveWorktree {
        by_repo: worktree_choices(fetched),
    };
    if let Some(at) = form.fields.iter().position(|f| f.key == "repo") {
        form.field_changed(at);
    }
}

impl App {
    /// Core answered a worktree action. True when the form took the answer (so no separate
    /// notice is needed): a refusal stays on the form, with what was typed, and a created
    /// worktree is shown. A checkout with changes goes to the existing confirmation instead.
    pub(super) fn worktree_form_complete(&mut self, name: &str, value: &Value) -> bool {
        if !is_worktree_form(name)
            || !self
                .form
                .as_ref()
                .is_some_and(|f| f.busy && f.action == name)
        {
            return false;
        }
        let Some(error) = value.get("error") else {
            return self.worktree_succeeded(name, value);
        };
        let message = error["message"].as_str().unwrap_or("That did not work");
        if name == "worktree.remove" && super::confirm_generic::dirty_files(message).is_some() {
            // The confirmation card asks about the changes; the form's work is done.
            self.form = None;
            return false;
        }
        let code = error["code"].as_str().unwrap_or("");
        let Some(form) = self.form.as_mut() else {
            return false;
        };
        form.busy = false;
        let key = if matches!(code, "not_a_repository" | "untrusted_ownership") {
            "repo"
        } else {
            "name"
        };
        // The folder is in the box already: say what is wrong with it, not where it is.
        let shown = if message.ends_with("is not a Git repository") {
            "This folder is not a Git repository.".to_owned()
        } else if message.ends_with("is not a folder that exists") {
            "This folder does not exist.".to_owned()
        } else {
            panels::plain(message, 300)
        };
        if let Some(at) = form.fields.iter().position(|f| f.key == key) {
            form.fields[at].error = Some(shown);
            form.focus_field(at);
        }
        self.announce(format!("Error. {message}"));
        self.force_dirty = true;
        true
    }

    fn worktree_succeeded(&mut self, name: &str, value: &Value) -> bool {
        if name == "worktree.remove" {
            let removed = self
                .form
                .as_ref()
                .and_then(|f| {
                    f.values()
                        .get("name")
                        .and_then(Value::as_str)
                        .map(str::to_owned)
                })
                .unwrap_or_default();
            self.form = None;
            self.set_overlay(Overlay::None);
            self.confirm(format!("Removed worktree {removed}"));
            return true;
        }
        let text = |key: &str| panels::plain(value[key].as_str().unwrap_or(""), 400);
        let (name, branch, path) = (text("name"), text("branch"), text("path"));
        let mut fields = Vec::new();
        for (key, label, shown) in [
            ("name", "Name", &name),
            ("branch", "Branch", &branch),
            ("path", "Path", &path),
        ] {
            let mut field = Field::new(key, label, Control::Value);
            field.text = shown.clone();
            fields.push(field);
        }
        let mut result = Form::new("worktree.created", "Worktree created", "Open", fields);
        result.description = Some("It is not open yet. Open starts a tab in it.".into());
        result.kind = Kind::Created;
        result.cancel = "Done".into();
        result.preset.insert("name".into(), json!(name));
        result.preset.insert("cwd".into(), json!(path));
        result.focus = result.submit_stop();
        self.announce(format!(
            "Worktree {name} created on branch {branch} at {path}"
        ));
        self.form = Some(result);
        self.force_dirty = true;
        true
    }

    /// Open on the result: a tab in the new worktree, through the one action that makes tabs.
    pub(super) fn open_created_worktree(&mut self, form: &Form) {
        let mut params = json!({"name": form.preset["name"], "cwd": form.preset["cwd"]});
        if !self.workspace.is_empty() {
            params["workspace"] = json!(self.workspace);
        }
        self.form = None;
        self.launch_action("tab.create".into(), params);
        self.set_overlay(Overlay::None);
        self.force_dirty = true;
    }
}

#[cfg(test)]
#[path = "worktree_flow_tests.rs"]
mod tests;
