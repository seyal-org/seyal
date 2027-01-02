//! What Quick Connect does when something is pressed: every call here follows an explicit press.

use serde_json::{Value, json};

use super::super::reuse;
use super::draw::Hit;
use super::rows::{Button, Read, Target};
use super::{
    App, Overlay, call, current_hosts, flow, focus_pane, read_hosts, read_typed, refused, show,
};
use seyal_protocol::ErrorBody;

/// Run by a press alone: for an address as typed, and for an unsaved host.
const OPEN_TYPED: &str = "remote.open_typed";

/// Which pane a connect asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum How {
    /// Enter or a click: to the host's pane when it has one, else a new tab.
    Return,
    NewTab,
    SplitRight,
}

fn placed(app: &App, mut params: Value, how: How) -> Value {
    params["pane"] = json!(app.focused);
    if how == How::SplitRight {
        params["placement"] = json!("split");
        params["dir"] = json!("right");
    } else {
        params["placement"] = json!("new_tab");
    }
    params
}

/// Asks Core for something that opens or changes a pane: the card closes when it did, and stays
/// with Core's message when it did not.
fn open(app: &mut App, name: &str, params: Value) -> bool {
    match call(app, name, params) {
        Ok(value) => {
            opened(app, name, &value);
            true
        }
        Err(e) => {
            refused(app, &e);
            false
        }
    }
}

/// `name` opened or changed a pane: the card closes and the window shows it.
fn opened(app: &mut App, name: &str, value: &Value) {
    app.result = None;
    app.cx_close();
    // A pane or tab opened here is shown: a page tab in front makes way.
    app.leave_window_tab();
    app.after_action(name, value);
    app.refresh_layout();
}

/// The worker's answer to a Kubernetes pane the card asked for.
pub(super) fn opened_kube(app: &mut App, name: &str, value: &Value, card_up: bool) {
    match value.get("error") {
        Some(error) => {
            let code = error["code"].as_str().unwrap_or_default();
            let message = error["message"].as_str().unwrap_or_default();
            if card_up {
                refused(app, &ErrorBody::new(code, message));
            } else {
                let message = super::super::panels::plain(message, 200);
                app.fail(name, code, &message);
            }
        }
        None => {
            app.result = None;
            // Only the card that asked is closed for it.
            if card_up {
                app.cx_close();
            }
            app.after_action(name, value);
            app.refresh_layout();
        }
    }
}

pub(super) fn open_host(app: &mut App, id: &str, how: How) {
    if !super::super::panel::settle(app, id) {
        return;
    }
    let params = placed(app, json!({"host_id": id}), how);
    open(app, "remote.open_session", params);
}

/// A remembered host or an alias of the SSH config: a Return goes to the pane that already runs
/// it, where Core knows one.
fn open_unsaved(app: &mut App, params: Value, how: How) {
    let params = placed(app, params, how);
    let name = OPEN_TYPED;
    let asked = reuse::open_typed(params, how == How::Return, |p| call(app, name, p));
    match asked {
        Ok(reuse::Opened::New(value)) => opened(app, name, &value),
        Ok(reuse::Opened::Existing(panes)) => {
            if let Some(pane) = recent_pane(app, &panes) {
                focus_pane(app, &pane);
            }
        }
        Err(e) => refused(app, &e),
    }
}

/// `word` as one word of an ssh line, read back exactly.
fn quoted(word: &str) -> String {
    let plain = |c: char| c.is_ascii_alphanumeric() || "._/@-:+".contains(c);
    if !word.is_empty() && word.chars().all(plain) {
        word.to_owned()
    } else {
        format!("'{}'", word.replace('\'', "'\\''"))
    }
}

/// The pane of `panes` most likely used last: the focused one, else the one a tab of the shown
/// workspace remembers, else one any tab remembers, else the first.
pub(super) fn recent_pane(app: &App, panes: &[String]) -> Option<String> {
    let has = |id: &str| panes.iter().any(|p| p == id);
    if has(&app.focused) {
        return Some(app.focused.clone());
    }
    let workspaces = app.last_layout["model"]["workspaces"].as_array();
    let remembered = |here: bool| {
        workspaces
            .into_iter()
            .flatten()
            .filter(|w| !here || w["id"] == app.workspace.as_str())
            .flat_map(|w| w["tabs"].as_array().into_iter().flatten())
            .filter_map(|tab| tab["focus"].as_str())
            .find(|id| has(id))
            .map(str::to_owned)
    };
    remembered(true)
        .or_else(|| remembered(false))
        .or_else(|| panes.first().cloned())
}

pub(super) fn connect(app: &mut App, target: &Target, how: How) {
    app.cx.quick.error = None;
    let target = &flow::placed_target(app, target, how);
    if flow::activate(app, target) {
        return;
    }
    match target {
        Target::Host(id) => {
            if !super::super::panel::settle(app, id) {
                return;
            }
            let panes: Vec<String> = current_hosts(app)
                .into_iter()
                .find(|h| h.id == *id)
                .map(|h| h.panes.into_iter().map(|p| p.pane).collect())
                .unwrap_or_default();
            match recent_pane(app, &panes).filter(|_| how == How::Return) {
                Some(pane) => focus_pane(app, &pane),
                None => open_host(app, id, how),
            }
        }
        Target::Pane { host, pane } => match how {
            How::Return => focus_pane(app, pane),
            _ => open_host(app, host, how),
        },
        Target::Typed(id) => open_unsaved(app, json!({"typed_id": id}), how),
        Target::Connect(text) => {
            let command = super::super::scopes::is_command_line(text)
                || matches!(super::reading(app), Some(Read::Is(address)) if address.command);
            let params = json!({"text": text});
            if command {
                let params = placed(app, params, how);
                open(app, OPEN_TYPED, params);
            } else {
                open_unsaved(app, params, how);
            }
        }
        // The alias means what it means in the file the row came from.
        Target::Config(alias, file) => {
            let text = match file {
                Some(file) => format!("ssh -F {} {}", quoted(file), quoted(alias)),
                None => alias.clone(),
            };
            open_unsaved(app, json!({"text": text}), how);
        }
        Target::Kube { context, namespace } => {
            let mut params = json!({"context": context});
            // The context's own namespace is not sent back to it: Core takes an override only
            // for a context that names its cluster and user.
            let known = app.scopes.contexts.iter().flatten();
            let own = known.into_iter().find(|c| c.name == *context);
            if let Some(namespace) = namespace
                && own.is_none_or(|own| own.namespace != *namespace)
            {
                params["namespace"] = json!(namespace);
            }
            // Without `tab` the pane opens beside the focused one.
            if how != How::SplitRight {
                params["tab"] = json!(true);
            }
            // It runs kubectl, so it goes to the worker; a second press asks nothing more. The
            // card stays up for the answer, while the palette closes and a failure is a notice.
            // Another choice made after that card closed is asked like any other.
            let on_card = app.overlay == Overlay::QuickConnect;
            if on_card && app.cx.quick.opening_kube.is_some() {
                return;
            }
            let n = super::super::requests::next();
            let tag = super::super::requests::tag("quick-kube", n);
            let target = params.to_string();
            let Some(asked) = app.cx.once.begin("kube.open_pane", &target, tag) else {
                return;
            };
            app.cx.quick.opening_kube = on_card.then_some(n);
            super::launch_asked(app, "kube.open_pane", params, asked);
        }
        Target::Local => {
            let local: Vec<String> = app
                .panels
                .rows
                .iter()
                .filter(|row| row.host.is_none() && !row.endpoint_unknown)
                .map(|row| row.pane.clone())
                .collect();
            if let Some(pane) = recent_pane(app, &local) {
                focus_pane(app, &pane);
            }
        }
        Target::SaveAs(text) => save_host(app, text),
        // Run by `flow::activate` above.
        Target::Offer
        | Target::GoPane
        | Target::Action(_)
        | Target::More
        | Target::Context(_)
        | Target::Pods(_)
        | Target::NewForward(_)
        | Target::Forward(_)
        | Target::Command(_)
        | Target::SearchAll
        | Target::Fill { .. } => {}
    }
}

/// `Save as Host…` of `text`: New Host with it, except for the alias of a row read from a config
/// file that is not the default one. The alias alone would mean the default file's afterwards, so
/// the page that reads that same file opens with it ticked. An ssh command without `-F` uses the
/// default file, whatever another file calls the word.
fn save_host(app: &mut App, text: &str) {
    let word = crate::app::form::trim_spaces(text);
    let config = &app.cx.quick.data.config;
    let from = config
        .iter()
        .find(|c| c.alias == word)
        .and_then(|c| c.file.clone());
    if let Some(file) = from {
        let alias = word.to_owned();
        show(app, json!({"view": "manage"}));
        super::super::view::import_alias(app, &alias, &file);
    } else {
        show(
            app,
            json!({"view": "manage", "new_host": true, "text": text}),
        );
    }
}

/// Cancel on a connect that is running.
pub(in crate::app::cx) fn cancel_connect(app: &mut App, id: &str) {
    // What was to follow the connect goes with it, whatever Core answers.
    super::super::pages::forget_connect(app, id);
    app.cx.connects.cancel(id);
    match call(app, "host.disconnect", json!({"host_id": id})) {
        Ok(_) => read_hosts(app),
        Err(e) => refused(app, &e),
    }
}

pub(super) fn press_button(app: &mut App, target: &Target, button: Button) {
    app.cx.quick.error = None;
    match (target, button) {
        (Target::Host(id), Button::Cancel) => cancel_connect(app, id),
        (Target::Host(id), Button::Retry | Button::ShowOutput) => {
            // The pane the ssh ended in, if it is still there.
            let ended = app
                .cx
                .quick
                .data
                .hosts
                .iter()
                .find(|h| h.id == *id)
                .and_then(|h| h.last_end.as_ref())
                .map(|end| end.pane.clone())
                .filter(|pane| app.panels.rows.iter().any(|row| row.pane == *pane));
            match (button, ended) {
                (Button::Retry, Some(pane)) => {
                    // What is typed for the host is saved first, or nothing is started.
                    if super::super::panel::settle(app, id)
                        && open(app, "remote.reopen_session", json!({"pane": pane}))
                    {
                        focus_pane(app, &pane);
                    }
                }
                (Button::Retry, None) => open_host(app, id, How::NewTab),
                (_, Some(pane)) => focus_pane(app, &pane),
                _ => {}
            }
        }
        (Target::Typed(id) | Target::Fill { id, .. }, Button::Remove) => {
            match call(app, "host.typed_remove", json!({"id": id})) {
                Ok(_) => {
                    app.cx.quick.picked = None;
                    app.cx.quick.focus = None;
                    read_typed(app);
                }
                Err(e) => refused(app, &e),
            }
        }
        (Target::Typed(id) | Target::Fill { id, .. }, Button::Save) => {
            let typed = &app.cx.quick.data.typed;
            let Some(entry) = typed.iter().find(|t| t.id == *id).cloned() else {
                return;
            };
            app.cx.quick.saving = Some(entry.clone());
            super::save_remembered(app, &entry);
        }
        _ => {}
    }
}

/// `Choose an SSH Config File…`: the system's file chooser where there is one, else the Settings
/// page of the setting it sets.
fn choose_config(app: &mut App) {
    #[cfg(all(target_os = "macos", not(test)))]
    {
        let Some(path) = crate::app::folder_picker::choose_file("") else {
            return;
        };
        let set = json!({"key": "remote.ssh_config_path", "value": path});
        match call(app, "settings.set", set) {
            Ok(_) => {
                // Another file: the last answer says nothing about it.
                super::config_moved(app);
                super::seek_for_field(app);
            }
            Err(e) => refused(app, &e),
        }
    }
    #[cfg(any(not(target_os = "macos"), test))]
    {
        app.cx_close();
        app.open_settings(Some("SSH config to import from"));
    }
}

pub(super) fn hit(app: &mut App, hit: Hit) {
    match hit {
        Hit::Row(target) => connect(app, &target, How::Return),
        Hit::Button(target, button) => press_button(app, &target, button),
        Hit::NewHost => show(app, json!({"view": "manage", "new_host": true})),
        Hit::Manage => show(app, json!({"view": "manage"})),
        Hit::SaveThese => {
            app.cx.sheets.import_wanted = true;
            show(app, json!({"view": "manage", "page": "hosts"}));
        }
        Hit::ChooseConfig => choose_config(app),
    }
}

/// The actions of a saved host, one level in.
pub(super) fn open_actions(app: &mut App, id: &str, label: &str) {
    flow::open_host_actions(app, id, label);
}
