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
    // The pane goes, and the one whose ssh ended is not open. The row that has the cursor stays
    // listed until the cursor moves, so it is the one that is still open.
    app.cx.view.cursor = Some(Cursor::Host("h4".into()));
    app.panels.rows.retain(|row| row.pane != "p1");
    app.panels
        .rows
        .iter_mut()
        .filter(|row| row.pane == "p2")
        .for_each(|row| row.exited = true);
    assert_eq!(list::hosts_shown(&app), ["h4"]);
}

#[test]
fn open_servers_come_first_with_how_many_panes_and_leave_their_group() {
    let mut app = opened_with(stub());
    let names = |app: &App| -> Vec<(String, usize)> {
        list::lines(app)
            .into_iter()
            .filter_map(|l| match l {
                Line::Header { name, count, .. } => Some((name, count)),
                _ => None,
            })
            .collect()
    };
    assert!(!names(&app).iter().any(|(n, _)| n == "Open now"));
    give_pane(&mut app, "p1", "h3");
    give_pane(&mut app, "p2", "h3");
    give_pane(&mut app, "p3", "h1");
    let lines = list::lines(&app);
    let Line::Header { name, count, .. } = &lines[0] else {
        panic!("{:?}", names(&app));
    };
    assert_eq!((name.as_str(), *count), ("Open now", 2));
    // Their own groups no longer list them.
    let all = names(&app);
    assert!(all.contains(&("Production".to_owned(), 1)), "{all:?}");
    assert!(!all.iter().any(|(n, _)| n == "Staging"), "{all:?}");
    // The row says how many panes.
    let said = list::line_spoken(&app, &lines[1]);
    let said3 = list::line_spoken(&app, &lines[2]);
    assert!(
        said.contains("2 panes") || said3.contains("2 panes"),
        "{said} / {said3}"
    );
    // It is a list of what is open, not a group: no menu to rename it.
    assert!(menus::items(&app, &MenuKind::Group(list::OPEN_NOW.to_owned())).is_empty());
    // Closing them changes it.
    app.panels.rows.clear();
    assert!(!names(&app).iter().any(|(n, _)| n == "Open now"));
    assert!(names(&app).iter().any(|(n, _)| n == "Staging"));
}

#[test]
fn a_narrow_window_lists_the_open_servers_first() {
    let mut app = app_at(500, stub(), manage());
    give_pane(&mut app, "p1", "h5");
    assert_eq!(list::hosts_shown(&app)[0], "h5");
}
