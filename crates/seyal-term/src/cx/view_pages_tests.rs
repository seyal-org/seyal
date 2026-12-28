//! The Favorites and Open Now pages list exactly those hosts, in the list's order, and follow a
//! star or a pane.

use super::*;

/// The fleet with `starred` as the favorites.
fn starred(starred: &[&str]) -> Vec<Value> {
    let mut all = fleet();
    for row in &mut all {
        let on = starred.iter().any(|id| row["host_id"] == *id);
        row["favorite"] = json!(on);
    }
    all
}

fn give_pane(app: &mut App, pane: &str, id: &str) {
    app.panels
        .rows
        .append(&mut crate::app::panels::pane_rows(&json!({"rows": [
        {"pane": pane, "session": pane, "title": "t", "tab": "t1", "host": "x@y",
         "saved_host": {"id": id, "label": id, "endpoint": "x@y"}}]})));
}

/// The order All Hosts lists the hosts in, cut to `ids`.
fn in_list_order(app: &mut App, ids: &[&str]) -> Vec<String> {
    let page = app.cx.view.page.clone();
    set_page(app, Page::All);
    let order = list::hosts_shown(app);
    set_page(app, page);
    order
        .into_iter()
        .filter(|id| ids.contains(&id.as_str()))
        .collect()
}

#[test]
fn favorites_lists_the_starred_hosts_and_follows_the_star() {
    let mut app = opened_with(stub_with(starred(&["h3", "h1"])));
    click_on(
        &mut app,
        &Hit::Rail(Page::Favorites),
        ModifiersState::empty(),
    );
    let want = in_list_order(&mut app, &["h1", "h3"]);
    assert_eq!(want.len(), 2);
    assert_eq!(list::hosts_shown(&app), want);
    // A star more and one less, as Core then lists them.
    let stub = app.cx.view.stub.as_mut().expect("stub");
    stub.replies
        .insert("host.list".into(), Ok(Value::Array(starred(&["h3", "h5"]))));
    super::toggle_favorite(&mut app, "h1");
    assert_eq!(sent_named(&app, "host.edit")[0]["favorite"], json!(false));
    let want = in_list_order(&mut app, &["h3", "h5"]);
    assert_eq!(list::hosts_shown(&app), want);
}

#[test]
fn open_now_lists_the_hosts_with_a_pane_or_a_forward_and_follows_them() {
    let mut all = fleet();
    for row in &mut all {
        row["forwards_open"] = json!(if row["host_id"] == "h4" { 1 } else { 0 });
    }
    let mut app = opened_with(stub_with(all));
    click_on(&mut app, &Hit::Rail(Page::Open), ModifiersState::empty());
    assert_eq!(list::hosts_shown(&app), ["h4"], "a forward alone is open");
    give_pane(&mut app, "p1", "h3");
    give_pane(&mut app, "p2", "h1");
    let want = in_list_order(&mut app, &["h1", "h3", "h4"]);
    assert_eq!(want.len(), 3);
    assert_eq!(list::hosts_shown(&app), want);
    // The pane goes, and the one whose ssh ended is not open.
    app.panels.rows.retain(|row| row.pane != "p1");
    app.panels
        .rows
        .iter_mut()
        .filter(|row| row.pane == "p2")
        .for_each(|row| row.exited = true);
    assert_eq!(list::hosts_shown(&app), ["h4"]);
}
