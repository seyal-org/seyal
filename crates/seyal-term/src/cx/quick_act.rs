//! What Quick Connect does when something is pressed: every call here follows an explicit press.

use serde_json::{Value, json};

use super::draw::Hit;
#[cfg(all(target_os = "macos", not(test)))]
use super::read_config;
use super::rows::{Button, Target};
use super::{App, Overlay, call, current_hosts, focus_pane, read_hosts, read_typed, refused, show};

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
            app.result = None;
            app.cx_close();
            app.after_action(name, &value);
            app.refresh_layout();
            true
        }
        Err(e) => {
            refused(app, &e);
            false
        }
    }
}

pub(super) fn open_host(app: &mut App, id: &str, how: How) {
    let params = placed(app, json!({"host_id": id}), how);
    open(app, "remote.open_session", params);
}

fn open_typed(app: &mut App, params: Value, how: How) {
    let params = placed(app, params, how);
    open(app, "remote.open_typed", params);
}

/// The pane of `panes` most likely used last: the focused one, else the one a tab of the shown
/// workspace remembers, else one any tab remembers, else the first.
fn recent_pane(app: &App, panes: &[String]) -> Option<String> {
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
    match target {
        Target::Host(id) => {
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
        Target::Typed(id) => open_typed(app, json!({"typed_id": id}), how),
        Target::Config(text) | Target::Connect(text) => {
            open_typed(app, json!({"text": text}), how);
        }
        Target::Kube { context, namespace } => {
            let mut params = json!({"context": context});
            if let Some(namespace) = namespace {
                params["namespace"] = json!(namespace);
            }
            // Without `tab` the pane opens beside the focused one.
            if how != How::SplitRight {
                params["tab"] = json!(true);
            }
            open(app, "kube.open_pane", params);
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
        Target::SaveAs(text) => show(
            app,
            json!({"view": "manage", "new_host": true, "text": text}),
        ),
    }
}

pub(super) fn press_button(app: &mut App, target: &Target, button: Button) {
    app.cx.quick.error = None;
    match (target, button) {
        (Target::Host(id), Button::Cancel) => {
            match call(app, "host.disconnect", json!({"host_id": id})) {
                Ok(_) => {
                    app.conn.connecting.remove(id);
                    read_hosts(app);
                }
                Err(e) => refused(app, &e),
            }
        }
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
                    if open(app, "remote.reopen_session", json!({"pane": pane})) {
                        focus_pane(app, &pane);
                    }
                }
                (Button::Retry, None) => open_host(app, id, How::NewTab),
                (_, Some(pane)) => focus_pane(app, &pane),
                _ => {}
            }
        }
        (Target::Typed(id), Button::Remove) => {
            match call(app, "host.typed_remove", json!({"id": id})) {
                Ok(_) => {
                    app.cx.quick.picked = None;
                    app.cx.quick.focus = None;
                    read_typed(app);
                }
                Err(e) => refused(app, &e),
            }
        }
        (Target::Typed(id), Button::Save) => {
            let typed = &app.cx.quick.data.typed;
            let Some(display) = typed
                .iter()
                .find(|t| t.id == *id)
                .map(|t| t.display.clone())
            else {
                return;
            };
            app.cx.quick.saving = Some((id.clone(), display.clone()));
            show(
                app,
                json!({"view": "manage", "new_host": true, "text": display}),
            );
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
            Ok(_) => read_config(app),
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
        Hit::SaveThese => show(app, json!({"view": "manage", "page": "hosts"})),
        Hit::ChooseConfig => choose_config(app),
    }
}

/// The actions of a saved host, in the palette's list until this card has a level of its own.
pub(super) fn open_actions(app: &mut App, id: &str, label: &str) {
    let asked = json!({"row": "host", "context": app.palette_scope(), "limit": 20});
    let Ok(reply) = call(app, "actions.search", asked) else {
        return;
    };
    let subject = crate::app::row_actions::Subject {
        kind: "host".into(),
        id: id.to_owned(),
        label: label.to_owned(),
    };
    let menu = crate::app::row_actions::Menu::from_reply(subject, &reply);
    if menu.items.is_empty() {
        return;
    }
    app.cx_close();
    app.query.clear();
    app.reset_palette_items();
    app.settle_palette();
    app.set_overlay(Overlay::Palette);
    let saved = crate::app::pick::Saved {
        query: String::new(),
        rows: app.filtered.clone(),
        selected: 0,
    };
    if let Some(chosen) = crate::app::pick::Pick::for_menu(menu, saved, None) {
        app.enter_pick(chosen);
    }
}
