//! The wheel table's rows for the pages, and the button of the SSH Keys page.

use super::*;

/// The wheel table's page row: 40 grants on Agent Access scrolled to the end, then Return.
/// The question it asked, and what the page drew.
pub(in crate::app::cx::pages) fn wheel_probe() -> (String, Vec<String>) {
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
