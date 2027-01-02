use super::*;

fn reply(app: &App, request: usize, files: &[&str]) -> Value {
    let rows: Vec<Value> = files.iter().map(|file| json!({"file": file})).collect();
    let mut value = json!({"usage": false, "keys": rows});
    let asked = &app.cx.view.stub.as_ref().unwrap().key_requests[request];
    crate::app::cx::requests::attach(&mut value, asked);
    value
}

fn install_with_cached_key(file: &str) -> App {
    let mut app = opened_with(stub());
    set_page(&mut app, Page::Keys);
    let cached = reply(&app, 0, &[file]);
    app.cx_answered("sshkey.list", &cached);
    app.cx_reset_for_test();
    app.cx_show(manage());
    app.cx_card(cards::Card::InstallKey {
        host_id: "h5".into(),
        key: None,
    });
    app
}

fn preview(app: &App) -> Option<&str> {
    launched(app)
        .iter()
        .find(|(name, _)| name == "host.install_key")
        .and_then(|(_, params)| params["public_key_file"].as_str())
}

#[test]
fn install_key_keeps_its_focused_path_when_keys_are_inserted() {
    let mut app = install_with_cached_key("/keys/b");
    let fresh = reply(&app, 1, &["/keys/a", "/keys/b"]);
    app.cx_answered("sshkey.list", &fresh);
    named(&mut app, NamedKey::Enter);
    assert_eq!(preview(&app), Some("/keys/b.pub"));
}

#[test]
fn install_key_requires_a_new_choice_when_the_focused_path_is_gone() {
    let mut app = install_with_cached_key("/keys/b");
    let fresh = reply(&app, 1, &["/keys/a"]);
    app.cx_answered("sshkey.list", &fresh);
    named(&mut app, NamedKey::Enter);
    named(&mut app, NamedKey::Space);
    app.cx.sheets.moved.age();
    named(&mut app, NamedKey::Enter);
    assert_eq!(preview(&app), None);
    named(&mut app, NamedKey::Tab);
    named(&mut app, NamedKey::Enter);
    assert_eq!(preview(&app), Some("/keys/a.pub"));
}

#[test]
fn an_install_key_node_does_not_follow_the_same_name_to_another_path() {
    let mut app = install_with_cached_key("/keys/old/id");
    let id = app
        .cx_accessible()
        .rows
        .into_iter()
        .find(|(_, words, _)| words == "id, button")
        .map(|row| accesskit::NodeId(row.0))
        .unwrap();
    let fresh = reply(&app, 1, &["/keys/current/id"]);
    app.cx_answered("sshkey.list", &fresh);
    app.cx_accessible_click(id);
    assert_eq!(preview(&app), None);
}

#[test]
fn the_reopened_keys_page_and_sidebar_ignore_an_older_reply() {
    for close in [true, false] {
        let mut app = opened_with(stub());
        set_page(&mut app, Page::Keys);
        if close {
            app.cx_reset_for_test();
        }
        // Asking for a page again reads it again; a plain ask goes to the tab as it is.
        app.cx_show(Show::parse(&json!({"view": "manage", "page": "keys"})).expect("a show"));
        set_page(&mut app, Page::Keys);
        let old = reply(&app, 0, &["/keys/old"]);
        let fresh = reply(&app, 1, &["/keys/current-a", "/keys/current-b"]);
        assert!(app.cx_answered("sshkey.list", &old));
        assert_eq!(count_of(&app, "SSH Keys"), None);
        assert!(app.cx_answered("sshkey.list", &fresh));
        assert_eq!(count_of(&app, "SSH Keys"), Some(2));
        assert!(app.cx_answered("sshkey.list", &old));
        assert_eq!(count_of(&app, "SSH Keys"), Some(2));
        assert_eq!(panel::keys(&app)[0].path, "/keys/current-a");
    }
}

#[test]
fn a_late_list_error_cannot_replace_the_current_key_usage_result() {
    let mut app = opened_with(stub());
    set_page(&mut app, Page::Keys);
    let mut error = json!({"error": {"code": "io", "message": "older request failed"}});
    let older = &app.cx.view.stub.as_ref().unwrap().key_requests[0];
    crate::app::cx::requests::attach(&mut error, older);
    let mut usage = json!({"usage": true, "keys": [{"file": "/keys/current"}]});
    crate::app::cx::requests::attach(&mut usage, &keys_request(&mut app));
    assert!(app.cx_answered("sshkey.list", &usage));
    assert!(app.cx_answered("sshkey.list", &error));
    assert_eq!(count_of(&app, "SSH Keys"), Some(1));
    assert_eq!(panel::keys(&app)[0].path, "/keys/current");
}

#[test]
fn the_install_key_picker_stops_showing_a_read_in_progress_when_it_fails() {
    let mut app = install_with_cached_key("/keys/b");
    let mut error = json!({"error": {"code": "io", "message": "key folder unavailable"}});
    let asked = &app.cx.view.stub.as_ref().unwrap().key_requests[1];
    crate::app::cx::requests::attach(&mut error, asked);
    assert!(app.cx_answered("sshkey.list", &error));
    let spoken = app.cx_accessible().rows;
    assert!(
        spoken
            .iter()
            .any(|(_, words, _)| words.contains("key folder unavailable"))
    );
    assert!(
        !spoken
            .iter()
            .any(|(_, words, _)| words.contains("Reading your keys"))
    );
    named(&mut app, NamedKey::Enter);
    assert_eq!(preview(&app), None);
}

#[test]
fn the_install_key_picker_reports_synchronous_key_queue_rejection() {
    let mut app = opened_with(stub());
    app.cx.view.stub.as_mut().unwrap().key_launch_fails = true;
    app.cx_card(cards::Card::InstallKey {
        host_id: "h5".into(),
        key: None,
    });
    let spoken = app.cx_accessible().rows;
    assert!(spoken.iter().any(|(_, words, _)| {
        words.contains("Could not read your keys: Window action queue is full")
    }));
    assert!(
        spoken
            .iter()
            .all(|(_, words, _)| !words.contains("Reading your keys"))
    );
}

fn address_reads(app: &App) -> usize {
    sent(app)
        .iter()
        .filter(|(name, _)| name == "host.read_address")
        .count()
}

#[test]
fn a_search_typed_on_keys_reads_nothing_and_is_read_when_carried_to_hosts() {
    let mut app = opened_with(stub());
    set_page(&mut app, Page::Keys);
    app.cx.view.query = "ops@10.0.4.41".to_owned();
    changed(&mut app);
    assert_eq!(address_reads(&app), 0, "no ssh configuration read on Keys");
    set_page(&mut app, Page::All);
    assert_eq!(
        address_reads(&app),
        1,
        "read as Return needs it, as in 1.0.0"
    );
    assert!(app.cx.view.reading.is_some());
}
