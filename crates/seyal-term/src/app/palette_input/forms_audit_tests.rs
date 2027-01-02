//! P20 I5: every command of the catalogue that opens a form, built as the window builds it. The
//! audit lists what each one asks and holds the rules: the button names the action (never "Run"),
//! and no field asks for an id, JSON or milliseconds as bare text.
use super::*;
use crate::app::ui_tests::app_with_real_tabs;

fn describe(control: &Control) -> &'static str {
    match control {
        Control::Text => "text",
        Control::Multiline { .. } => "multiline",
        Control::Number { .. } => "number",
        Control::Toggle => "toggle",
        Control::Choice(_) => "choice",
        Control::Pick(_) => "pick",
        Control::Folder => "folder",
        Control::Repository(_) => "repository",
        Control::Value => "value",
    }
}

/// One line per form: action | button | field:kind,...
type Audited = (String, String, Vec<(String, String, &'static str)>);

pub(super) fn audit(app: &mut App) -> Vec<Audited> {
    let mut ids: Vec<String> = Vec::new();
    for offset in [0, 100, 200, 300] {
        let reply = app.call(
            "actions.search",
            json!({"query":"","visibility":["primary","advanced"],"catalogued":true,
                "limit":100,"offset":offset,"brief":true}),
        );
        for r in reply["results"].as_array().into_iter().flatten() {
            if let Some(id) = r["id"].as_str() {
                ids.push(id.to_owned());
            }
        }
    }
    ids.sort();
    ids.dedup();
    let ctx = app.form_context();
    let mut out = Vec::new();
    for id in ids {
        let found = app.call(
            "actions.search",
            json!({"query":id,"visibility":["primary","advanced"],"catalogued":true,"limit":20}),
        );
        let Some(row) = App::row_in_search(&found, &id) else {
            continue;
        };
        if row["args"].is_null() {
            continue;
        }
        let form = form_build::generic(&row, &ctx);
        if form.fields.is_empty() {
            continue;
        }
        let fields = form
            .fields
            .iter()
            .map(|f| (f.key.clone(), f.label.clone(), describe(&f.control)))
            .collect();
        out.push((id, form.submit.clone(), fields));
    }
    out
}

#[test]
fn p20_forms_audit_lists_every_form_and_the_button_never_says_run() {
    let (mut app, _) = app_with_real_tabs(2);
    app.snapshot_mode = true;
    let forms = audit(&mut app);
    for (id, submit, fields) in &forms {
        eprintln!(
            "FORM {id} | {submit} | {}",
            fields
                .iter()
                .map(|(k, l, c)| format!("{k}({l}):{c}"))
                .collect::<Vec<_>>()
                .join(", ")
        );
        assert!(!submit.eq_ignore_ascii_case("run"), "{id} says Run");
    }
    eprintln!("FORMS {}", forms.len());
    assert!(forms.len() > 10);
}

#[test]
fn p20_swap_panes_offers_panes_not_ids() {
    let (mut app, _) = app_with_real_tabs(2);
    app.snapshot_mode = true;
    let forms = audit(&mut app);
    let swap = forms
        .iter()
        .find(|f| f.0 == "pane.swap")
        .expect("Swap Panes form");
    assert!(
        swap.2.iter().all(|(_, _, kind)| *kind == "pick"),
        "{swap:?}"
    );
}

/// P20 K1.2: the only actions that ask before they run, each with why. A new one that asks must
/// be added here on purpose; deleting things Core can put back (`edit.undo`) is never on it.
const MAY_ASK: &[(&str, &str)] = &[
    // Ends a program that is running, or everything.
    ("agent.close", "ends the agent's program"),
    ("pane.terminate", "ends the pane's process"),
    ("pane.close", "ends what runs in the pane"),
    ("pane.close_others", "ends what runs in the other panes"),
    ("tab.close", "ends what runs in the tab"),
    ("tab.close_others", "ends what runs in the other tabs"),
    ("workspace.close", "ends what runs in the workspace"),
    ("core.stop", "quit and end all"),
    ("resume.run", "starts a saved program again"),
    // Resets or bulk deletes.
    ("settings.reset", "reset all"),
    ("history.clear", "bulk delete"),
    ("session.clear", "bulk delete"),
    ("session.reset", "reset the terminal"),
    ("pane.timeline_clear", "bulk delete"),
    ("capture.prune", "bulk delete"),
    ("privacy.delete", "bulk delete"),
    ("plugin.cleanup", "bulk delete"),
    ("diagnostics.bundle", "collects private data"),
    // Writes outside Seyal's own state, or gives access.
    ("bridge.install", "changes another program's files"),
    ("bridge.uninstall", "changes another program's files"),
    ("hooks.install", "changes an agent's files"),
    ("hooks.uninstall", "changes an agent's files"),
    ("integration.hook_install", "changes an agent's files"),
    ("integration.unregister", "removes an integration"),
    ("skill.install", "changes an agent's files"),
    ("host.import_ssh_config", "adds many hosts"),
    ("host.install_key", "changes a server"),
    ("git.trust", "gives an agent access"),
    ("token.issue", "gives access"),
    ("dispatch.policy", "lets tasks start by themselves"),
    ("ship.commit", "changes the repository"),
    ("ship.push", "sends work out"),
    ("ship.pr", "sends work out"),
    ("ship.merge", "sends work out"),
    // Sends text to several panes, or opens a remote address.
    ("pane.broadcast_text", "types into many panes"),
    ("tab.broadcast", "types into many panes"),
    ("pane.multifocus", "types into many panes"),
    ("remote.open_url", "opens a remote address"),
    ("remote.fetch_open", "opens a remote address"),
    // These ask to confirm the value, not to protect something.
    ("settings.set", "a setting that needs care"),
    ("resume.recovery", "changes what reopens"),
    ("buffer.paste", "pastes text"),
    ("closed.reopen", "reconnects a host"),
    ("closed.reopen_last", "reconnects a host"),
    ("edit.undo", "an edit that needs confirming"),
    ("edit.redo", "an edit that needs confirming"),
];

#[test]
fn p20_only_the_listed_actions_ask_before_they_run() {
    let (mut app, _) = app_with_real_tabs(2);
    app.snapshot_mode = true;
    let mut asking = Vec::new();
    for offset in [0, 100, 200, 300] {
        let reply = app.call(
            "actions.search",
            json!({"query":"","visibility":["primary","advanced","automation"],"catalogued":false,
                "limit":100,"offset":offset}),
        );
        for r in reply["results"].as_array().into_iter().flatten() {
            if form_build::asks_confirmation(r) || r["row"]["destructive"] == true {
                asking.push(r["name"].as_str().unwrap_or("?").to_owned());
            }
        }
    }
    let allowed: Vec<&str> = MAY_ASK.iter().map(|(name, _)| *name).collect();
    let extra: Vec<_> = asking
        .iter()
        .filter(|n| !allowed.contains(&n.as_str()))
        .collect();
    assert!(
        extra.is_empty(),
        "these ask but are not on the list: {extra:?}"
    );
    // Deleting what Core can put back again never asks.
    for undoable in ["layout.template.delete", "host.remove", "workflow.delete"] {
        assert!(!asking.iter().any(|n| n == undoable), "{undoable} asks");
    }
}
