//! What the Connections view lists, read from Core: the records, again after a failed read,
//! and the keys once something is to show them.

use std::time::Instant;

use serde_json::{Value, json};

use super::*;

/// The keys are read only when something is to show them: reading them runs `ssh -G` (and so
/// the config's `Match exec` lines), `ssh-keygen` and `ssh-add`.
pub(in crate::app::cx) fn need_keys(app: &mut App) {
    if app.cx.view.data.keys.is_none() && !app.cx.view.awaiting_keys {
        app.cx.view.awaiting_keys = true;
        launch(app, "sshkey.list", json!({}));
    }
}

pub(super) fn read_hosts(app: &mut App) {
    let reply = match call(app, "host.list", json!({})) {
        Ok(reply) => reply,
        Err(e) => return could_not_read(app, "your saved hosts", &e),
    };
    let data = &mut app.cx.view.data;
    data.hosts = hosts::hosts_from(&reply);
    data.records = reply
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(panel::fields::record)
        .collect();
    data.hosts_known = reply.is_array();
    data.own_label = reply
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|row| {
            Some((
                panels::plain(row["host_id"].as_str()?, 32),
                panels::plain(row["environment"].as_str()?, 32),
            ))
        })
        .collect();
    // A group exists only while a host has it.
    if let Page::Group(key) = &app.cx.view.page
        && data_known(&app.cx.view.data)
        && !app
            .cx
            .view
            .data
            .hosts
            .iter()
            .any(|h| list::group_key(h.group.as_deref()) == *key)
    {
        app.cx.view.page = Page::All;
    }
}

/// Whether there are hosts to judge by.
fn data_known(data: &Data) -> bool {
    data.hosts_known && !data.hosts.is_empty()
}

pub(super) fn read_typed(app: &mut App) {
    match call(app, "host.typed_list", json!({})) {
        Ok(reply) => {
            app.cx.view.data.typed_known = true;
            app.cx.view.data.typed = typed_from(&reply);
        }
        Err(e) => could_not_read(app, "the typed hosts", &e),
    }
}

fn typed_from(reply: &Value) -> Vec<Typed> {
    let text = |v: &Value, max: usize| {
        v.as_str()
            .map(|s| panels::plain(s, max))
            .filter(|s| !s.is_empty())
    };
    reply["hosts"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|h| {
            Some(Typed {
                id: text(&h["id"], 64)?,
                display: text(&h["display"], 255)?,
                key_name: text(&h["key_name"], 96),
                config_file: text(&h["config_file"], 512)
                    .map(|p| p.rsplit('/').next().unwrap_or(&p).to_owned()),
                other_options: h["other_options"] == true,
                replay: hosts::replayable(h),
                last_ms: h["last_ms"].as_u64().unwrap_or(0),
            })
        })
        .take(256)
        .collect()
}

pub(super) fn read_labels(app: &mut App) {
    let reply = match call(app, "connections.environments", json!({})) {
        Ok(reply) => reply,
        Err(e) => return could_not_read(app, "the environment labels", &e),
    };
    app.cx.view.data.labels = reply["labels"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|l| {
            let name = panels::plain(l["name"].as_str()?, 32);
            let display = panels::plain(l["display"].as_str().unwrap_or(""), 32);
            Some(Label {
                display: if display.is_empty() {
                    name.clone()
                } else {
                    display
                },
                protected: l["protected"] == true,
                groups: l["groups"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .map(|g| panels::plain(g, 48))
                    .collect(),
                name,
            })
        })
        .take(32)
        .collect();
}

pub(super) fn read_setting(app: &mut App) {
    if let Ok(reply) = call(
        app,
        "settings.get",
        json!({"key": "connections.remember_typed"}),
    ) {
        app.cx.view.data.remember = reply["value"] != false;
    }
}

/// A read failed: what was shown stays, the page says so, and it is read again shortly.
fn could_not_read(app: &mut App, what: &str, error: &seyal_protocol::ErrorBody) {
    app.cx.view.data.unread = Some(super::super::unread(what, error));
    app.cx.view.retry = Some(Instant::now() + super::super::READ_RETRY);
}

/// Every record the view lists, read again.
pub(super) fn read_records(app: &mut App) {
    app.cx.view.data.unread = None;
    read_hosts(app);
    read_typed(app);
    read_labels(app);
    read_grants(app);
}

/// Reads again after a failure, once it is due.
pub(in crate::app::cx) fn tick(app: &mut App, now: Instant) -> Option<Instant> {
    if app.cx.view.retry.is_some_and(|due| due <= now) {
        app.cx.view.retry = None;
        if app.overlay == Overlay::ConnectionsView || app.cx_is_under() {
            read_records(app);
            panel::sync(app);
            app.force_dirty = true;
        }
    }
    app.cx.view.retry
}

/// How many agent grants are live and name at least one host.
pub(super) fn read_grants(app: &mut App) {
    let reply = match call(app, "token.list", json!({})) {
        Ok(reply) => reply,
        Err(e) => return could_not_read(app, "what agents can reach", &e),
    };
    app.cx.view.data.grants = reply.as_array().map(|all| {
        all.iter()
            .filter(|g| {
                g["active"] == true
                    && g["revoked"] != true
                    && g["hosts"].as_array().is_some_and(|h| !h.is_empty())
            })
            .count()
    });
    app.cx.view.data.tokens = reply;
}
