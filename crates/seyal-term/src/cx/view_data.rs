//! What the Connections view lists, read from Core: the records, again after a failed read,
//! and the keys once something is to show them.

use std::time::Instant;

use serde_json::{Value, json};

use super::*;

/// The keys are read only when something is to show them: reading them runs `ssh-keygen` and
/// `ssh-add`. `usage: false` leaves out which hosts use each, which would run `ssh -G` (and so
/// the config's `Match exec` lines).
pub(in crate::app::cx) fn need_keys(app: &mut App) {
    if app.cx.view.data.keys.is_none() && app.cx.view.awaiting_keys.is_none() {
        let asked = keys_request(app);
        launch_asked(app, "sshkey.list", json!({"usage": false}), asked);
    }
}

/// Both the key list and its usage are reads of this view's keys. The latest one owns the reply.
pub(in crate::app::cx) fn keys_request(app: &mut App) -> Value {
    let n = super::super::requests::next();
    app.cx.view.awaiting_keys = Some(n);
    super::super::requests::tag(KEYS_OWNER, n)
}

pub(super) fn read_hosts(app: &mut App) {
    let reply = match call(app, "host.list", json!({})) {
        Ok(reply) => reply,
        Err(e) => {
            let failures = &mut app.cx.view.data.hosts_failures;
            *failures = failures.saturating_add(1);
            return could_not_read(app, "your saved hosts", &e);
        }
    };
    let data = &mut app.cx.view.data;
    let before: Vec<String> = data.hosts.iter().map(|h| h.id.clone()).collect();
    data.hosts_failures = 0;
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
                crate::app::panels::name(row["host_id"].as_str()?),
                crate::app::panels::name(row["environment"].as_str()?),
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
    release_gone(app, &before);
    trim_marks(app);
}

/// Whether there are hosts to judge by.
fn data_known(data: &Data) -> bool {
    data.hosts_known && !data.hosts.is_empty()
}

pub(super) fn read_typed(app: &mut App) {
    match call(app, "host.typed_list", json!({})) {
        Ok(reply) => {
            app.cx.view.data.typed_known = true;
            app.cx.view.data.typed_failures = 0;
            let list = super::super::quick::typed_from(&reply);
            let kept: Vec<&str> = list.iter().map(|t| t.display.as_str()).collect();
            app.cx.view.data.barred =
                super::super::quick::left_out(&reply, "hosts", "display", &kept);
            app.cx.view.data.typed = list;
        }
        Err(e) => {
            let failures = &mut app.cx.view.data.typed_failures;
            *failures = failures.saturating_add(1);
            could_not_read(app, "the typed hosts", &e);
        }
    }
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
            let name = crate::app::panels::name(l["name"].as_str()?);
            let display = crate::app::panels::name(l["display"].as_str().unwrap_or(""));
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
                    .map(crate::app::panels::name)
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
            // A Return that waited for one of these reads acts on the search as it is now.
            super::list::seek(app);
            super::exact_read(app);
            panel::sync(app);
            app.force_dirty = true;
        }
    }
    app.cx.view.retry
}

/// How many live agent grants reach a host or a Kubernetes context: those the Agent Access page
/// has a row for.
pub(super) fn read_grants(app: &mut App) {
    let reply = match call(app, "token.list", json!({})) {
        Ok(reply) => reply,
        Err(e) => return could_not_read(app, "what agents can reach", &e),
    };
    app.cx.view.data.grants = reply
        .is_array()
        .then(|| crate::app::connections_agents::count_reaching(&reply));
    app.cx.view.data.tokens = reply;
}
