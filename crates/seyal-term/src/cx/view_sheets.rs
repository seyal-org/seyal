//! What the view does for New Host, the cards and the SSH config pages.

use super::{
    App, Cursor, Page, UiRect, call, cards, frame, head_height, hosts, kube_page, list, menus,
    pages, panel, read_hosts, read_typed, text,
};
use serde_json::json;

/// A typed host that was saved is no longer remembered as typed.
pub(super) fn forget_typed(app: &mut App, added: &str) {
    if let Some(entry) = app.cx.view.saving.clone()
        && let Ok(list) = call(app, "host.list", json!({}))
        && list
            .as_array()
            .into_iter()
            .flatten()
            .any(|row| row["host_id"] == added && entry.all_kept_by(row))
    {
        app.cx.view.saving = None;
        // A failure leaves the entry listed, where it can be removed by hand.
        let _ = call(app, "host.typed_remove", json!({"id": entry.id}));
        read_typed(app);
    }
}

/// New Host saved `id`: it is listed and selected, whether or not Core's event has come.
pub(in super::super) fn host_saved(app: &mut App, id: &str) {
    read_hosts(app);
    forget_typed(app, id);
    // What was saved is shown: on this page where it belongs here, else among all hosts.
    let page = app.cx.view.page.clone();
    let added = app.cx.view.data.hosts.iter().find(|h| h.id == id);
    if !page.lists_hosts() || !added.is_some_and(|h| list::on_page(&page, h)) {
        app.cx.view.page = Page::All;
    }
    if let Some(group) = added.map(|h| list::group_key(h.group.as_deref())) {
        app.cx.view.collapsed.remove(&group);
    }
    app.cx.view.query.clear();
    select_host(app, id);
}

pub(in super::super) fn select_host(app: &mut App, id: &str) {
    app.cx.view.marked.clear();
    app.cx.view.cursor = Some(Cursor::Host(id.to_owned()));
    app.cx.view.panel_up = true;
    list::reveal(app);
}

/// The area under the header, right of the rail: the import and export pages.
pub(in super::super) fn body_area(app: &App) -> UiRect {
    let frame = frame(app);
    let [x, y, w, h] = frame.view;
    let head = head_height(frame.mode);
    let left = frame.rail.map_or(x, |r| r[0] + r[2]);
    [left, y + head, (x + w - left).max(0.0), (h - head).max(0.0)]
}

pub(in super::super) fn hop_of(app: &App, host: &hosts::Host) -> String {
    panel::hop_of(app, host)
}

/// Whether the view's key list has answered.
pub(in super::super) fn keys_known(app: &App) -> bool {
    app.cx.view.data.keys.is_some()
}

/// `Save to a File…` of the export page: the path is asked over the view.
pub(in super::super) fn ask_export_path(app: &mut App, ids: &[String]) {
    menus::ask_export(app, ids);
}

/// Typed or pasted text: the page's own field when it has one that wants it, else the search.
pub(in super::super) fn typed(app: &mut App, line: &str) {
    // A form or card over the page takes it first.
    if app.cx.view.menu.is_none() && cards::text(app, line) {
        return;
    }
    if !page_text(app, line) {
        text(app, line);
    }
}

/// True when a page's own field took the text.
fn page_text(app: &mut App, line: &str) -> bool {
    let page = app.cx.view.page.clone();
    app.cx.view.menu.is_none()
        && match page {
            Page::Kubernetes => kube_page::text(app, line),
            page => pages::text(app, page, line),
        }
}

/// A screen reader's press on a node of a page that is not a list of hosts.
pub(in super::super) fn page_accessible_click(app: &mut App, node: accesskit::NodeId) -> bool {
    // Nothing under a card or a page of its own is pressed.
    if cards::modal(app) || cards::page_up(app) {
        return false;
    }
    let page = app.cx.view.page.clone();
    let Some(at) = app.cx.ids.place(node.0, super::a11y_keys(app)) else {
        return true;
    };
    app.cx.view.menu.is_none() && !page.lists_hosts() && pages::accessible_click(app, page, at)
}
