//! The wheel table's rows for the pages, and the button of the SSH Keys page.

use super::*;

/// The wheel table's page row: 40 grants on Agent Access scrolled to the end, then Return.
/// The question it asked, and what the page drew.
pub(in crate::app::cx) fn wheel_probe() -> (String, Vec<String>) {
    let later = now_ms() / 1000 + 3000;
    let many: Vec<Value> = (0..40)
        .map(|i| {
            json!({"token_id": format!("t{i}"), "label": format!("row-{i:02}"), "active": true,
                "hosts": ["h1"], "families": ["exec"], "protected": false, "expires": later,
                "remote": {"hosts": "listed", "kube_contexts": "none", "host_can": ["exec"],
                    "kube_can": [], "destination_can": [], "destinations": []}})
        })
        .collect();
    let mut app = app_with(stub().with("token.list", Value::Array(many)));
    page(&mut app, Page::Agents);
    let draw_now = |app: &App| {
        let mut scene = UiScene::default();
        draw(app, &mut scene, Page::Agents, AREA);
        scene
            .texts()
            .iter()
            .map(|t| t.text.clone())
            .collect::<Vec<_>>()
    };
    draw_now(&app);
    let down = winit::event::MouseScrollDelta::LineDelta(0.0, -1000.0);
    wheel(&mut app, Page::Agents, down);
    let shown = draw_now(&app);
    key(&mut app, Page::Agents, NamedKey::Enter);
    let asked = app.confirm.as_ref().map(|card| card.title.clone());
    (asked.unwrap_or_default(), shown)
}

/// Which hosts use a key is asked only by pressing for it; until then nothing is said of that.
#[test]
fn the_keys_page_asks_which_hosts_use_them_only_on_a_press() {
    let listed = |usage: bool| {
        let hosts = if usage { json!(["h1"]) } else { json!([]) };
        json!({"dir": "/home/x/.ssh", "usage": usage, "agents": [], "hosts": [],
            "keys": [{"file": "/home/x/.ssh/id", "in_agent": false, "passphrase": "set",
                "hosts": hosts, "fingerprint": "SHA256:x"}]})
    };
    let mut app = app_with(stub().with("sshkey.list", listed(true)));
    answered(&mut app, "sshkey.list", &listed(false));
    let said = words(&page(&mut app, Page::Keys)).join("\n");
    assert!(!said.contains("Used by"), "{said}");
    assert!(said.contains("Match exec"), "{said}");
    let lines = page(&mut app, Page::Keys);
    press(&mut app, &lines, "Show Hosts Using These Keys");
    assert_eq!(launched(&app), [("sshkey.list".to_owned(), json!({}))]);
    answered(&mut app, "sshkey.list", &listed(true));
    let said = words(&page(&mut app, Page::Keys)).join("\n");
    assert!(said.contains("Used by 1 host"), "{said}");
    assert!(!said.contains("Show Hosts Using"), "{said}");
    // A service from before `usage: false` says so in words, not in its parameter error.
    let refused = json!({"error": {"code": "invalid_params",
        "message": "sshkey.list has no parameter \"usage\"; it takes none"}});
    answered(&mut app, "sshkey.list", &refused);
    let said = words(&page(&mut app, Page::Keys)).join("\n");
    assert!(said.contains("older than this window"), "{said}");
    assert!(!said.contains("no parameter"), "{said}");
    // The full list still works there, so the button stays.
    let lines = page(&mut app, Page::Keys);
    press(&mut app, &lines, "Show Hosts Using These Keys");
}

fn many(n: usize, f: impl Fn(String, usize) -> Value) -> Value {
    Value::Array((0..n).map(|i| f(format!("row-{i:02}"), i)).collect())
}

fn down() -> winit::event::MouseScrollDelta {
    winit::event::MouseScrollDelta::LineDelta(0.0, -1000.0)
}

fn drawn(app: &App, scope: &Scope) -> Vec<String> {
    let mut scene = UiScene::default();
    let lines = lines(app, scope);
    super::super::paint::draw(app, &mut scene, &lines, AREA, true);
    scene.texts().iter().map(|t| t.text.clone()).collect()
}

/// What Return did: the value of `key` in a new call, if any.
fn called(app: &App, key: &str) -> Option<String> {
    let all = launched(app).into_iter().chain(sent(app));
    let found = all.filter_map(|(_, params)| params[key].as_str().map(str::to_owned));
    found.reduce(|_, last| last)
}

#[test]
fn scrolled_forwards_do_not_draw_over_the_page_menu_in_a_low_window() {
    let rules = many(40, |name, i| {
        json!({"rule_id": name, "kind": "local", "listen_port": 7000 + i,
            "target_port": 80, "label": name, "state": "closed"})
    });
    let mut app = app_with(
        stub()
            .with("host.list", json!([host("h1", "db", "connected", 40)]))
            .with("forward.rule_list h1", rules),
    );
    app.viewport_size = (900, 360);
    app.cx.view.page = Page::Forwards;
    page(&mut app, Page::Forwards);
    let draw = |app: &App| {
        let mut scene = UiScene::default();
        crate::app::cx::view::draw(app, &mut scene, 900.0, 360.0);
        scene
    };
    draw(&app);
    // Move by fractions of the row height so a row crosses the top of the page.
    let top = app.cx.pages.0.borrow().area[1];
    let mut crossing = false;
    for _ in 0..30 {
        wheel(
            &mut app,
            Page::Forwards,
            winit::event::MouseScrollDelta::PixelDelta(winit::dpi::PhysicalPosition::new(
                0.0, -7.0,
            )),
        );
        let scene = draw(&app);
        for text in scene
            .texts()
            .into_iter()
            .filter(|text| text.text.starts_with("row-"))
        {
            let clip = text.clip.unwrap_or(text.rect);
            crossing |= text.rect[1] < top;
            assert!(
                clip[3] == 0.0 || clip[1] >= top,
                "{} clips to {clip:?}, page starts at {top}",
                text.text
            );
        }
    }
    assert!(crossing, "fixture must draw a row crossing the page top");
}

/// A forwards list of 40 rules, on the page or in a host's tab, scrolled to the end.
pub(in crate::app::cx) fn forwards_probe(in_tab: bool) -> (String, bool) {
    let rules = many(40, |name, i| {
        json!({"rule_id": name, "kind": "local", "listen_port": 7000 + i,
            "target_host": "127.0.0.1", "target_port": 80, "label": name, "state": "closed"})
    });
    let one = json!([host("h1", "db", "connected", 40)]);
    let stub = stub()
        .with("host.list", one)
        .with("forward.rule_list h1", rules);
    let mut app = app_with(stub);
    let scope = if in_tab {
        tab(&mut app, "h1", Tab::Forwards);
        Scope::Tab("h1".to_owned(), Tab::Forwards)
    } else {
        page(&mut app, Page::Forwards);
        Scope::Page(Page::Forwards)
    };
    drawn(&app, &scope);
    if in_tab {
        host_tab_wheel(&mut app, down());
    } else {
        wheel(&mut app, Page::Forwards, down());
    }
    let shown = drawn(&app, &scope);
    let enter = WinitKey::Named(NamedKey::Enter);
    if in_tab {
        host_tab_key(&mut app, "h1", "forwards", &enter);
    } else {
        key(&mut app, Page::Forwards, NamedKey::Enter);
    }
    let acted = called(&app, "rule_id").unwrap_or_default();
    let seen = !acted.is_empty() && shown.iter().any(|t| t.contains(&acted));
    (acted, seen)
}

/// 40 keys no agent holds, scrolled to the end: Return loads one that shows.
pub(in crate::app::cx) fn keys_probe() -> (String, bool) {
    let mut app = app_with(stub());
    let keys = many(40, |name, _| {
        json!({"file": format!("/home/x/.ssh/{name}"), "in_agent": false, "passphrase": "set",
            "hosts": [], "fingerprint": "SHA256:x"})
    });
    answered(
        &mut app,
        "sshkey.list",
        &json!({"dir": "/home/x/.ssh", "usage": false, "agents": [], "keys": keys}),
    );
    let scope = Scope::Page(Page::Keys);
    page(&mut app, Page::Keys);
    drawn(&app, &scope);
    wheel(&mut app, Page::Keys, down());
    let shown = drawn(&app, &scope);
    key(&mut app, Page::Keys, NamedKey::Enter);
    let file = called(&app, "file").unwrap_or_default();
    let name = file.rsplit('/').next().unwrap_or("").to_owned();
    let seen = !name.is_empty() && shown.contains(&name);
    (name, seen)
}

/// The record of activity has no controls in its rows: once the filters have scrolled away,
/// Return and Space press none of them.
pub(in crate::app::cx) fn activity_probe() -> (String, bool) {
    let records = many(60, |name, i| {
        json!({"seq": 100 - i, "time_ms": now_ms() - 60_000 * i as u64, "action": "host.exec",
            "host_label": name, "caller": {"kind": "person"}, "command": "true",
            "outcome": {"status": 0}})
    });
    let mut app = app_with(stub().with(
        "activity.remote_list",
        json!({"damaged": 0, "entries": records}),
    ));
    let scope = Scope::Page(Page::Activity);
    page(&mut app, Page::Activity);
    drawn(&app, &scope);
    // The keyboard goes to a filter that is not the one set.
    key(&mut app, Page::Activity, NamedKey::ArrowRight);
    key(&mut app, Page::Activity, NamedKey::ArrowRight);
    wheel(&mut app, Page::Activity, down());
    let shown = drawn(&app, &scope);
    let before = (app.cx.pages.0.borrow().caller, launched(&app).len());
    key(&mut app, Page::Activity, NamedKey::Enter);
    let after = (app.cx.pages.0.borrow().caller, launched(&app).len());
    let filters = shown.iter().any(|t| t == "Agents");
    (
        format!("{before:?} to {after:?}"),
        !filters && before == after,
    )
}

#[test]
fn refreshing_keys_keeps_the_selected_file_and_never_activates_a_replacement() {
    let key_row = |name: &str| {
        json!({"file": format!("/keys/{name}"), "in_agent": false, "passphrase": "set",
            "hosts": [], "fingerprint": "SHA256:x"})
    };
    let key_list = |names: &[&str]| {
        let keys: Vec<_> = names.iter().map(|name| key_row(name)).collect();
        json!({"dir": "/keys", "usage": false, "keys": keys})
    };
    let on_page = |app: &mut App, names: &[&str]| {
        answered(app, "sshkey.list", &key_list(names));
        page(app, Page::Keys);
    };
    let mut app = app_with(stub());
    on_page(&mut app, &["b", "c"]);
    key(&mut app, Page::Keys, NamedKey::ArrowDown);
    on_page(&mut app, &["a", "b", "c"]);
    key(&mut app, Page::Keys, NamedKey::Enter);
    assert_eq!(called(&app, "file").as_deref(), Some("/keys/c"));

    for key_press in [NamedKey::Enter, NamedKey::Space] {
        let mut app = app_with(stub());
        on_page(&mut app, &["a", "b"]);
        key(&mut app, Page::Keys, NamedKey::ArrowDown);
        key(&mut app, Page::Keys, NamedKey::ArrowDown);
        key(&mut app, Page::Keys, key_press);
        assert_eq!(launched(&app), [("sshkey.list".to_owned(), json!({}))]);
        key(&mut app, Page::Keys, key_press);
        assert_eq!(called(&app, "file"), None, "{key_press:?}");
    }
}

#[test]
fn a_keys_button_that_changes_by_itself_waits_before_return_or_space() {
    let listed = |loaded| {
        json!({"dir": "/keys", "usage": false,
            "keys": [{"file": "/keys/example", "in_agent": loaded, "passphrase": "set"}]})
    };
    for button in [NamedKey::Enter, NamedKey::Space] {
        let mut app = app_with(stub());
        answered(&mut app, "sshkey.list", &listed(false));
        page(&mut app, Page::Keys);
        let mut scene = UiScene::default();
        draw(&app, &mut scene, Page::Keys, AREA);
        answered(&mut app, "sshkey.list", &listed(true));
        key(&mut app, Page::Keys, button);
        assert!(app.cx.pages.0.borrow().popup.is_none(), "{button:?}");
        app.cx.pages.0.borrow().keys_moved.age();
        key(&mut app, Page::Keys, button);
        assert_eq!(
            app.cx
                .pages
                .0
                .borrow()
                .popup
                .as_ref()
                .map(|menu| menu.title.as_str()),
            Some("Install on"),
            "{button:?}"
        );
    }
}
