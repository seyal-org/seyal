//! New Host, the two cards and the SSH config pages against a stand-in for Core: every call is
//! recorded, so no test opens ssh.

use serde_json::{Value, json};
use seyal_core::runtime::Runtime;
use winit::keyboard::{ModifiersState, NamedKey};

use super::{App, Card, Ctl, Overlay, rect_of};
use crate::app::cx::Show;
use crate::app::cx::view::tests::{
    Stub, app_at, fleet_hosts, host, launched, manage, named, opened_with, press_key, primary_mod,
    sent, sent_named, spoken_rows, stub_with,
};

/// The reply Core's own reader gives for `text`.
fn read_by_core(text: &str) -> Value {
    Runtime::new()
        .call("host.read_address", json!({"text": text}))
        .expect("an address Core reads")
}

fn stub() -> Stub {
    let mut hosts = fleet_hosts();
    hosts[0]["identity_file"] = json!("/home/x/.ssh/id_ed25519");
    stub_with(hosts)
}

fn form(stub: Stub, text: Option<&str>) -> App {
    let show = Show {
        new_host: true,
        text: text.map(str::to_owned),
        refused: None,
        ..manage()
    };
    app_at(1488, stub, show)
}

/// New Host with `text` pasted into Address, read by Core's own reader.
fn typed(stub: Stub, text: &str) -> App {
    let mut app = form(stub.with("host.read_address", read_by_core(text)), None);
    app.cx_text(text);
    app
}

fn drawn(app: &App) -> Vec<String> {
    let mut scene = crate::app::gpu::UiScene::default();
    let size = app.geometry().viewport;
    crate::app::cx::view::draw(app, &mut scene, size[2], size[3]);
    scene.texts().iter().map(|t| t.text.clone()).collect()
}

fn says(app: &App, text: &str) -> bool {
    drawn(app).iter().any(|t| t == text)
}

/// Everything drawn, one string: a wrapped sentence is read across its lines.
fn page(app: &App) -> String {
    drawn(app).join(" ")
}

fn press(app: &mut App, ctl: Ctl) {
    let [x, y, w, h] = rect_of(app, ctl).unwrap_or_else(|| panic!("no {ctl:?}"));
    app.pointer = (
        f64::from((x + w * 0.5) * app.scale),
        f64::from((y + h * 0.5) * app.scale),
    );
    app.modifiers = ModifiersState::empty();
    crate::app::cx::view::click(app);
}

fn retype(app: &mut App, ctl: Ctl, text: &str) {
    press(app, ctl);
    for _ in 0..80 {
        named(app, NamedKey::Backspace);
    }
    app.cx_text(text);
}

fn acted(app: &App) -> Vec<String> {
    const ACTS: [&str; 6] = [
        "host.add",
        "host.edit",
        "host.check",
        "host.install_key",
        "remote.open_session",
        "host.import_ssh_config",
    ];
    sent(app)
        .iter()
        .chain(launched(app))
        .map(|(name, _)| name.clone())
        .filter(|name| ACTS.contains(&name.as_str()))
        .collect()
}

#[test]
fn one_field_is_enough_and_the_name_is_suggested() {
    let mut app = typed(stub(), "web.example.com");
    let text = page(&app);
    for want in [
        "New Host",
        "Read as ",
        "web.example.com",
        "Suggested from the address. Change it if you like.",
        "Group, key, jump host and more",
    ] {
        assert!(text.contains(want), "{want}: {text}");
    }
    named(&mut app, NamedKey::Enter);
    assert_eq!(
        sent_named(&app, "host.add"),
        [&json!({"label": "web", "host": "web.example.com"})]
    );
}

#[test]
fn a_whole_ssh_command_is_read_back_and_fills_port_and_key() {
    let line = "ssh -p 2222 -i /srv/keys/ci -J bastion deploy@web.example.com";
    let mut app = typed(stub(), line);
    let said = spoken_rows(&app).join("\n");
    assert!(
        said.contains(
            "Read as user deploy, host web.example.com, port 2222, key ci, through bastion"
        ),
        "{said}"
    );
    press(&mut app, Ctl::More);
    let text = page(&app);
    for want in ["2222", "ci", "deploy", "bastion"] {
        assert!(drawn(&app).iter().any(|t| t == want), "{want}: {text}");
    }
    press(&mut app, Ctl::Save);
    assert_eq!(
        sent_named(&app, "host.add"),
        [
            &json!({"label": "web", "host": "web.example.com", "user": "deploy", "port": 2222,
            "identity_file": "/srv/keys/ci", "proxy_jump": "bastion"})
        ]
    );
}

#[test]
fn a_password_in_the_address_is_refused_and_never_sent_to_host_add() {
    const MESSAGE: &str = "An address cannot carry a password. ssh will ask for it in the pane.";
    let mut stub = stub();
    let refused = Runtime::new().call(
        "host.read_address",
        json!({"text": "me:hunter2@web.example.com"}),
    );
    stub.replies.insert("host.read_address".into(), refused);
    let mut app = form(stub, None);
    app.cx_text("me:hunter2@web.example.com");
    assert!(page(&app).contains("An address cannot carry a password."));
    let said = spoken_rows(&app);
    assert!(said.contains(&format!("Address, invalid. {MESSAGE}")));
    assert!(!said.join(" ").contains("hunter2"), "{said:?}");
    // The typing stays.
    assert!(says(&app, "me:hunter2@web.example.com"));
    assert!(rect_of(&app, Ctl::Save).is_none(), "Save is off");
    assert!(rect_of(&app, Ctl::SaveConnect).is_none());
    named(&mut app, NamedKey::Enter);
    assert!(acted(&app).is_empty());
}

#[test]
fn an_invalid_port_is_never_saved_even_after_esc() {
    let mut app = typed(stub(), "web.example.com");
    press(&mut app, Ctl::More);
    retype(&mut app, Ctl::Port, "70000");
    assert!(page(&app).contains("Port must be 1 to 65535. Not saved."));
    named(&mut app, NamedKey::Enter);
    assert!(acted(&app).is_empty());
    named(&mut app, NamedKey::Escape);
    assert!(!says(&app, "Group, key, jump host and more"), "form left");
    assert_eq!(app.overlay, Overlay::ConnectionsView);
    app.cx_show(Show {
        new_host: true,
        refused: None,
        ..manage()
    });
    assert!(says(&app, "70000"), "the typing stays");
    assert!(rect_of(&app, Ctl::Save).is_none());
    named(&mut app, NamedKey::Enter);
    assert!(acted(&app).is_empty());
}

#[test]
fn save_contacts_nothing() {
    let mut all = fleet_hosts();
    all.push(host("h9", "web", None, json!({"host": "web.example.com"})));
    let stub = stub_with(all).with("host.add", json!({"host_id": "h9"}));
    let mut app = typed(stub, "web.example.com");
    press(&mut app, Ctl::Save);
    assert_eq!(acted(&app), ["host.add"]);
    assert_eq!(app.overlay, Overlay::ConnectionsView);
    assert_eq!(app.cx_selected_host().as_deref(), Some("h9"));
    assert!(!says(&app, "Group, key, jump host and more"), "form gone");
}

#[test]
fn save_and_connect_opens_a_new_tab() {
    let mut all = fleet_hosts();
    all.push(host("h9", "web", None, json!({})));
    let stub = stub_with(all).with("host.add", json!({"host_id": "h9"}));
    let mut app = typed(stub, "web.example.com");
    let pane = app.focused.clone();
    press(&mut app, Ctl::SaveConnect);
    assert_eq!(acted(&app), ["host.add", "remote.open_session"]);
    assert_eq!(
        sent_named(&app, "remote.open_session"),
        [&json!({"host_id": "h9", "pane": pane, "placement": "new_tab"})]
    );
    assert_eq!(app.overlay, Overlay::None, "the view closes");
}

#[test]
fn cores_refusal_keeps_the_form() {
    let mut stub = stub();
    stub.replies.insert(
        "host.add".into(),
        Err(seyal_protocol::ErrorBody::new(
            "conflict",
            "label web is already used",
        )),
    );
    let mut app = typed(stub, "web.example.com");
    press(&mut app, Ctl::Save);
    assert!(page(&app).contains("label web is already used"));
    assert!(says(&app, "web.example.com"), "still filled");
    assert!(rect_of(&app, Ctl::Cancel).is_some());
}

#[test]
fn a_new_host_draft_survives_closing_the_view() {
    let mut app = typed(stub(), "web.example.com");
    app.cx_close();
    assert_eq!(app.overlay, Overlay::None);
    app.cx_show(Show {
        new_host: true,
        refused: None,
        ..manage()
    });
    assert!(says(&app, "web.example.com"));
    press(&mut app, Ctl::Cancel);
    app.cx_show(Show {
        new_host: true,
        refused: None,
        ..manage()
    });
    assert!(!says(&app, "web.example.com"), "Cancel discards it");
}

#[test]
fn reopening_new_host_keeps_draft_values_but_discards_their_undo_history() {
    let mut app = typed(stub(), "web.example.com");
    press(&mut app, Ctl::Name);
    press_key(
        &mut app,
        primary_mod(),
        winit::keyboard::Key::Character("a".into()),
        None,
    );
    app.cx_text("primary");
    app.cx_text(" host");
    assert!(says(&app, "primary host"));
    app.cx_close();
    app.cx_show(Show {
        new_host: true,
        refused: None,
        ..manage()
    });
    press(&mut app, Ctl::Name);
    press_key(
        &mut app,
        primary_mod(),
        winit::keyboard::Key::Character("z".into()),
        None,
    );
    assert!(says(&app, "primary host"));
}

#[test]
fn a_prefilled_address_is_read_and_a_typed_entry_is_forgotten_once_saved() {
    let mut all = fleet_hosts();
    all.push(host(
        "h9",
        "10.0.4.40",
        None,
        json!({"host": "10.0.4.40", "user": "deploy"}),
    ));
    let text = "deploy@10.0.4.40";
    let stub = stub_with(all)
        .with("host.read_address", read_by_core(text))
        .with("host.add", json!({"host_id": "h9"}));
    let mut app = form(stub, Some(text));
    assert!(says(&app, text));
    press(&mut app, Ctl::Save);
    assert_eq!(acted(&app), ["host.add"]);
    assert_eq!(sent_named(&app, "host.add")[0]["label"], json!("10.0.4.40"));
}

#[test]
fn other_options_are_shown_and_not_saved() {
    let line = "ssh -o ServerAliveInterval=5 -A ops@10.0.4.21";
    let mut app = typed(stub(), line);
    let said = spoken_rows(&app).join("\n");
    assert!(said.contains("and 2 other options"), "{said}");
    let text = page(&app);
    assert!(text.contains("Other options are not saved with the host."));
    press(&mut app, Ctl::Save);
    assert_eq!(
        sent_named(&app, "host.add"),
        [&json!({"label": "10.0.4.21", "host": "10.0.4.21", "user": "ops"})]
    );
}

#[test]
fn a_relative_key_is_asked_for_and_never_dropped() {
    let mut app = typed(stub(), "ssh -i keys/ci web.example.com");
    assert!(page(&app).contains("Choose the key: its path was relative."));
    for ctl in [Ctl::SaveConnect, Ctl::Save] {
        press(&mut app, ctl);
        assert!(sent_named(&app, "host.add").is_empty(), "{ctl:?}");
        assert_eq!(app.cx.sheets.focus, Some(Ctl::Key), "{ctl:?}");
        assert!(page(&app).contains("Default (ssh decides)") || rect_of(&app, Ctl::Key).is_some());
    }
    // The person says ssh decides.
    super::new_host::chosen(&mut app, Ctl::Key, super::Choice::None);
    press(&mut app, Ctl::Save);
    assert_eq!(
        sent_named(&app, "host.add"),
        [&json!({"label": "web", "host": "web.example.com"})]
    );
}

#[test]
fn dismissing_new_host_in_a_narrow_window_brings_the_list_back() {
    for by_key in [true, false] {
        let show = Show {
            new_host: true,
            ..manage()
        };
        let mut app = app_at(700, stub(), show);
        assert!(crate::app::cx::view::panel_rect(&app).is_some());
        if by_key {
            named(&mut app, NamedKey::Escape);
        } else {
            press(&mut app, Ctl::Cancel);
        }
        assert!(crate::app::cx::view::panel_rect(&app).is_none(), "{by_key}");
        assert!(crate::app::cx::view::focus(&app) == crate::app::cx::view::Column::List);
        assert!(page(&app).contains("orders-db"), "{}", page(&app));
    }
}

fn check_reply(failed: Option<usize>, detail: &str) -> Value {
    let checks: Vec<Value> = ["link", "host_trust", "authentication", "platform"]
        .iter()
        .enumerate()
        .map(|(i, name)| {
            let state = match failed {
                Some(at) if i == at => "failed",
                Some(at) if i > at => "not_run",
                _ => "ok",
            };
            let detail = if *name == "platform" {
                "Linux x86_64"
            } else {
                detail
            };
            json!({"check": name, "ok": state == "ok", "state": state, "detail": detail})
        })
        .collect();
    json!({"host_id": "h1", "ok": false, "checks": checks,
        "reached": {"host": "10.0.4.33", "via": "me@bastion.example"},
        "user": "ops", "identity_file": "/home/x/.ssh/id_ed25519", "reused": false,
        "verified": {"host_key": failed.is_none(), "authentication": failed.is_none()}})
}

/// What the test found, in one sentence.
#[path = "test_verdict_tests.rs"]
mod verdict;

/// The Test Connection card of h1, asked by a press.
fn testing() -> App {
    let mut app = opened_with(stub());
    app.cx_card(Card::Test {
        host_id: "h1".into(),
    });
    app
}

#[test]
fn the_test_runs_only_on_a_press_and_once() {
    let mut app = opened_with(stub());
    assert!(acted(&app).is_empty(), "opening runs nothing");
    crate::app::cx::view::tests::select_host(&mut app, "h1");
    assert!(acted(&app).is_empty());
    app.cx_card(Card::Test {
        host_id: "h1".into(),
    });
    assert_eq!(acted(&app), ["host.check"]);
    assert!(says(&app, "Test Connection: orders-db"));
    assert!(says(&app, "Reaching the host"));
    // Keys and presses while it runs start nothing.
    named(&mut app, NamedKey::Enter);
    let _ = drawn(&app);
    assert_eq!(acted(&app), ["host.check"]);
}

#[test]
fn a_passed_test_shows_four_steps_and_recorded_in_activity() {
    let mut app = testing();
    // Core's `ok` is false on a host without Seyal; the four steps decide.
    app.cx_answered("host.check", &check_reply(None, "fine"));
    let text = page(&app);
    for want in [
        "Reached 10.0.4.33 through me@bastion.example",
        "Host key matches your known_hosts",
        "Signed in as ops",
        "Ready: Linux on x86_64",
        "Recorded in Activity",
        "Connect",
    ] {
        assert!(text.contains(want), "{want}: {text}");
    }
    assert!(text.contains("Ran one read-only command there: uname,"));
    // The keyboard moved to Connect as the answer arrived: it waits a moment.
    app.cx.sheets.moved.age();
    named(&mut app, NamedKey::Enter);
    assert_eq!(sent_named(&app, "remote.open_session").len(), 1);
    assert_eq!(app.overlay, Overlay::None);
}

#[test]
fn a_failed_sign_in_names_the_step_offers_the_key_and_leaves_the_rest_not_run() {
    let mut app = testing();
    app.cx_answered("host.check", &check_reply(Some(2), "Permission denied"));
    let text = page(&app);
    for want in [
        "Sign-in refused",
        "The host answered but did not accept id_ed25519, the key this",
        "Install This Key\u{2026}",
        "Use Another Key\u{2026}",
        "System check not run",
        "Uses a password?",
        "Connect in a Pane",
        "and ssh will ask you there.",
        "Install Key\u{2026} puts your key on the host once",
    ] {
        assert!(text.contains(want), "{want}: {text}");
    }
    assert!(!text.contains("Recorded in Activity"));
    press(&mut app, Ctl::InstallThis);
    assert_eq!(
        launched(&app).last().unwrap(),
        &(
            "host.install_key".to_owned(),
            json!({"host_id": "h1", "public_key_file": "/home/x/.ssh/id_ed25519.pub"})
        )
    );
}

#[test]
fn a_changed_host_key_offers_no_trust_button() {
    let mut app = testing();
    app.cx_answered("host.check", &check_reply(Some(1), "HOST KEY CHANGED"));
    let text = page(&app);
    for want in [
        "Host key did not match",
        "HOST KEY CHANGED",
        "Seyal never accepts a host key for you.",
        "Sign-in not tried",
    ] {
        assert!(text.contains(want), "{want}: {text}");
    }
    assert_eq!(super::test_card::stops(&app), [Ctl::Done]);
    let buttons: Vec<String> = spoken_rows(&app)
        .into_iter()
        .filter(|r| r.ends_with(", button") && r.starts_with(['D', 'T', 'C', 'U', 'I']))
        .filter(|r| r.contains("Connect in") || r.contains("Trust") || r == "Done, button")
        .collect();
    assert_eq!(buttons, ["Done, button"]);
    named(&mut app, NamedKey::Enter);
    assert!(!says(&app, "Test Connection: orders-db"), "Done closes");
    assert_eq!(acted(&app), ["host.check"]);
}

#[test]
fn the_test_result_is_announced_once() {
    let mut app = testing();
    app.cx_answered("host.check", &check_reply(Some(2), "denied"));
    assert_eq!(app.announcement_now(), "Test failed at sign-in.");
    app.priority_announcement = None;
    app.last_announcement.clear();
    app.cx_answered("host.check", &check_reply(None, "again"));
    let _ = drawn(&app);
    assert_eq!(app.announcement_now(), "");
    let mut app = testing();
    app.cx_answered("host.check", &check_reply(None, "fine"));
    assert_eq!(app.announcement_now(), "Test passed.");
}

#[test]
fn install_key_shows_the_command_and_fingerprint_before_anything_runs_and_cancel_is_default() {
    let command = "ssh-copy-id -i /home/x/.ssh/id_ed25519.pub ops@orders-db.example";
    let mut app = opened_with(stub());
    let ask = |app: &mut App| {
        app.cx_card(Card::InstallKey {
            host_id: "h1".into(),
            key: None,
        });
        app.cx_answered(
            "host.install_key",
            &json!({"host_id": "h1", "command": command, "fingerprint": "SHA256:CNJRabc7uXo",
                "confirm_required": true}),
        );
    };
    ask(&mut app);
    let text = page(&app);
    for want in [
        "Put id_ed25519 on orders-db?",
        "Adds one line to ~/.ssh/authorized_keys there.",
        "Key fingerprint",
        "SHA256:CNJRabc7uXo",
        "Run in a Pane",
        "Cancel",
    ] {
        assert!(text.contains(want), "{want}: {text}");
    }
    assert!(text.contains("ssh-copy-id -i"), "{text}");
    // Nothing has run: only the preview, without `confirm`.
    assert!(sent_named(&app, "host.install_key").is_empty());
    assert!(
        launched(&app)
            .iter()
            .all(|(_, p)| p.get("confirm").is_none())
    );
    assert_eq!(super::focused(&app), Some(Ctl::Cancel));
    named(&mut app, NamedKey::Enter);
    assert!(sent_named(&app, "host.install_key").is_empty());
    assert!(!says(&app, "Run in a Pane"), "Return cancelled");
    ask(&mut app);
    let pane = app.focused.clone();
    press(&mut app, Ctl::Run);
    assert_eq!(
        sent_named(&app, "host.install_key"),
        [
            &json!({"host_id": "h1", "public_key_file": "/home/x/.ssh/id_ed25519.pub",
            "confirm": true, "fingerprint": "SHA256:CNJRabc7uXo", "pane": pane,
            "placement": "split", "dir": "down"})
        ]
    );
    assert_eq!(app.overlay, Overlay::None);
}

#[test]
fn a_host_without_a_key_is_asked_which_to_install() {
    let mut app = opened_with(stub());
    app.cx_answered(
        "sshkey.list",
        &json!({"keys": [{"file": "/home/x/.ssh/deploy_ed25519", "in_agent": false}]}),
    );
    app.cx_card(Card::InstallKey {
        host_id: "h2".into(),
        key: None,
    });
    assert!(says(&app, "deploy_ed25519"));
    assert!(acted(&app).is_empty());
    named(&mut app, NamedKey::Enter);
    assert_eq!(
        launched(&app).last().unwrap().1,
        json!({"host_id": "h2", "public_key_file": "/home/x/.ssh/deploy_ed25519.pub"})
    );
}

#[test]
fn a_card_over_the_view_takes_the_right_press_too() {
    let mut app = testing();
    let [x, y, w, h] = rect_of(&app, Ctl::Done).expect("Done");
    app.pointer = (
        f64::from((x - 300.0 + w * 0.5) * app.scale),
        f64::from((y + h * 0.5) * app.scale),
    );
    crate::app::cx::view::right_click(&mut app);
    assert!(says(&app, "Test Connection: orders-db"));
    assert!(!says(&app, "Remove from Favorites"));
    named(&mut app, NamedKey::Escape);
    assert!(!says(&app, "Test Connection: orders-db"));
    assert_eq!(app.overlay, Overlay::ConnectionsView, "one step back");
}

fn dry_run() -> Value {
    json!({"path": "/etc/demo/config", "dry_run": true,
    "skipped": [{"pattern": "*"}, {"pattern": "!x"}],
    "candidates": [
        {"alias": "bastion-eu", "status": "new",
         "effective": {"hostname": "bastion.example.com", "user": "me", "port": 22}},
        {"alias": "build-runner-1", "status": "new", "effective":
         {"hostname": "build-1.example.com", "user": "ci", "port": 2222,
          "proxy_jump": "bastion-eu"}},
        {"alias": "web", "status": "already_saved",
         "effective": {"hostname": "web.example", "user": "me", "port": 22}},
        {"alias": "pi", "status": "conflict", "reason": "the name pi is used",
         "effective": {"hostname": "pi.example", "user": "me", "port": 22}},
        {"alias": "old-nas", "status": "skipped", "reason": "ssh -G failed: bad"}
    ]})
}

/// The import page with Core's dry run answered.
fn importing() -> App {
    let mut app = opened_with(stub());
    super::import::open_import(&mut app);
    app.cx_answered("host.import_ssh_config", &dry_run());
    app
}

#[test]
fn import_lists_new_saved_skipped_and_counts_wildcards() {
    let app = importing();
    let text = page(&app);
    for want in [
        "Save hosts from your SSH config",
        "They keep following /etc/demo/config,",
        "me@bastion.example.com",
        "ci@build-1.example.com:2222 \u{b7} through bastion-eu",
        "Saved",
        "Name in use",
        "ssh could not read this entry",
        "Skipped",
        "2 wildcard entries (Host *) are not machines,",
        "Put them in group",
        "None",
        "Save 2 Hosts",
        "Cancel",
    ] {
        assert!(text.contains(want), "{want}: {text}");
    }
    assert_eq!(
        launched(&app).last().unwrap(),
        &(
            "host.import_ssh_config".to_owned(),
            json!({"compact": true, "limit": 256})
        )
    );
}

#[test]
fn import_into_a_group_passes_it_to_core() {
    let mut app = importing();
    press(&mut app, Ctl::Row(1));
    assert!(says(&app, "Save 1 Host"));
    press(&mut app, Ctl::Group);
    // The first group of the list.
    named(&mut app, NamedKey::Enter);
    press(&mut app, Ctl::SaveHosts);
    let asked = &launched(&app).last().unwrap().1;
    assert_eq!(asked["select"], json!(["bastion-eu"]));
    assert_eq!(asked["confirm"], json!(true));
    assert_eq!(asked["path"], json!("/etc/demo/config"));
    assert!(
        asked["group"].as_str().is_some_and(|g| !g.is_empty()),
        "{asked}"
    );
    app.cx_answered(
        "host.import_ssh_config",
        &json!({"dry_run": false, "imported": [{"alias": "bastion-eu"}], "not_imported": []}),
    );
    assert!(!says(&app, "Save hosts from your SSH config"));
    assert_eq!(app.announcement_now(), "Saved 1 host");
}

#[test]
fn save_these_hosts_opens_the_import_page() {
    let mut app = opened_with(stub());
    app.cx.sheets.import_wanted = true;
    app.cx_show(Show {
        page: Some("hosts".into()),
        ..manage()
    });
    assert!(says(&app, "Save hosts from your SSH config"));
    named(&mut app, NamedKey::Escape);
    assert!(!says(&app, "Save hosts from your SSH config"));
    assert_eq!(app.overlay, Overlay::ConnectionsView);
}

#[test]
fn export_shows_the_text_and_never_overwrites() {
    let mut app = opened_with(stub());
    super::import::open_export(&mut app, Vec::new());
    assert_eq!(
        launched(&app).last().unwrap(),
        &("host.export_ssh_config".to_owned(), json!({}))
    );
    app.cx_answered(
        "host.export_ssh_config",
        &json!({"text": "Host web\n  HostName web.example\n", "exported": 1,
            "refused": [{"host_id": "h2", "reason": "ssh could not read it"}]}),
    );
    let text = page(&app);
    for want in [
        "Export as SSH Config",
        "Host web",
        "HostName web.example",
        "orders-api: ssh could not read it",
        "Copy",
        "Save to a File\u{2026}",
        "Done",
    ] {
        assert!(text.contains(want), "{want}: {text}");
    }
    press(&mut app, Ctl::SaveFile);
    assert_eq!(app.overlay, Overlay::Palette);
    assert_eq!(
        app.form.as_ref().expect("form").action,
        "host.export_ssh_config"
    );
    app.set_overlay(Overlay::None);
    app.form = None;
    app.cx_answered(
        "host.export_ssh_config",
        &json!({"error": {"code": "conflict",
            "message": "/tmp/x exists; export never overwrites"}}),
    );
    let text = page(&app);
    assert!(text.contains("export never overwrites"), "{text}");
    assert!(text.contains("Host web"), "the text stays");
}

#[test]
fn new_host_over_a_page_takes_what_is_typed() {
    for page in ["kubernetes", "activity", "keys"] {
        let show = Show {
            page: Some(page.to_owned()),
            ..manage()
        };
        let stub = stub().with("host.read_address", read_by_core("ops@10.0.4.9"));
        let mut app = app_at(1488, stub, show);
        app.cx_show(Show {
            new_host: true,
            refused: None,
            ..manage()
        });
        app.cx_text("ops@10.0.4.9");
        assert!(says(&app, "ops@10.0.4.9"), "{page}: the address has it");
        assert!(says(&app, "10.0.4.9"), "{page}: and it is read back");
    }
}

#[test]
fn return_on_a_dropdown_or_the_disclosure_opens_it_and_saves_nothing() {
    let added = stub().with("host.add", json!({"host_id": "h9"}));
    let mut app = typed(added, "ops@10.0.4.9");
    let press_return = |app: &mut App| {
        let enter = winit::keyboard::Key::Named(winit::keyboard::NamedKey::Enter);
        app.cx_key(&enter, None);
    };
    app.cx.sheets.focus = Some(Ctl::More);
    press_return(&mut app);
    assert!(
        super::new_host::stops(&app).contains(&Ctl::User),
        "the disclosure opened"
    );
    for ctl in [Ctl::Key, Ctl::Environment, Ctl::ThroughPick, Ctl::Group] {
        app.cx.sheets.focus = Some(ctl);
        press_return(&mut app);
        let open = app.cx.sheets.picker.as_ref().map(|p| p.at);
        assert_eq!(open, Some(ctl));
        app.cx.sheets.picker = None;
    }
    assert!(acted(&app).is_empty(), "nothing was saved or connected");
    app.cx.sheets.focus = Some(Ctl::Name);
    press_return(&mut app);
    assert_eq!(acted(&app), ["host.add", "remote.open_session"]);
}

#[test]
fn new_host_select_all_replaces_or_clears_the_focused_field() {
    use winit::keyboard::Key;

    fn select_all(app: &mut App) {
        press_key(app, primary_mod(), Key::Character("a".into()), None);
    }
    fn field(app: &App, ctl: Ctl) -> String {
        super::new_host::value(&app.cx.sheets.add, ctl)
    }

    let mut app = form(stub(), None);
    app.cx_text("qa-host");
    select_all(&mut app);
    let mut scene = crate::app::gpu::UiScene::default();
    let [_, _, w, h] = app.geometry().viewport;
    super::super::view::draw(&app, &mut scene, w, h);
    let address = scene
        .texts()
        .into_iter()
        .find(|row| row.text == "qa-host")
        .unwrap();
    assert!(address.caret, "the caret marks the edge of the selection");
    assert_eq!(address.caret_index, Some("qa-host".len()));
    let colors = app.chrome_colors();
    let color = crate::app::tokens::field_selection(colors.accent, colors.dark);
    assert!(scene.shapes().iter().any(|shape| {
        shape.fill == color
            && shape.rect[0] == address.rect[0]
            && shape.rect[2] < address.rect[2]
            && shape.rect[3] > address.size
            && shape.rect[3] < address.rect[3]
            && shape.radii[0] > 0.0
    }));
    press_key(
        &mut app,
        ModifiersState::empty(),
        Key::Character("q".into()),
        Some("q"),
    );
    assert_eq!(field(&app, Ctl::Address), "q");

    named(&mut app, NamedKey::Tab);
    app.cx_text("qa-name");
    select_all(&mut app);
    // IME commits and clipboard pastes enter through cx_text.
    app.cx_text(&"x".repeat(600));
    assert_eq!(field(&app, Ctl::Name), "qa-name");
    app.cx_text("qa-stage");
    assert_eq!(field(&app, Ctl::Name), "qa-stage");

    named(&mut app, NamedKey::Tab); // More
    named(&mut app, NamedKey::Space);
    named(&mut app, NamedKey::Tab); // User
    named(&mut app, NamedKey::Tab); // Port
    assert_eq!(app.cx.sheets.focus, Some(Ctl::Port));
    app.cx_text("2222");
    select_all(&mut app);
    app.cx_text("22");
    assert_eq!(field(&app, Ctl::Port), "22");
    select_all(&mut app);
    named(&mut app, NamedKey::Delete);
    assert!(field(&app, Ctl::Port).is_empty());

    app.cx_text("22");
    select_all(&mut app);
    named(&mut app, NamedKey::ArrowLeft);
    app.cx_text("1");
    assert_eq!(field(&app, Ctl::Port), "122");

    select_all(&mut app);
    named(&mut app, NamedKey::Tab);
    press_key(
        &mut app,
        ModifiersState::SHIFT,
        Key::Named(NamedKey::Tab),
        None,
    );
    assert_eq!(app.cx.sheets.focus, Some(Ctl::Port));
    app.cx_text("2");
    assert_eq!(
        field(&app, Ctl::Port).len(),
        4,
        "changing fields clears selection"
    );
}

/// Nothing a person pastes into New Host is cut to fit and then saved.
#[test]
fn new_host_never_saves_a_cut_line() {
    let mut app = form(stub(), None);
    let long = format!("ssh ops@h.example echo {}", "x".repeat(4100));
    app.cx_text(&long);
    assert_eq!(app.cx.sheets.add.draft.address, long);
    app.cx.sheets.focus = Some(Ctl::Save);
    app.cx_key(
        &winit::keyboard::Key::Named(winit::keyboard::NamedKey::Enter),
        None,
    );
    assert!(acted(&app).is_empty());
    assert!(
        drawn(&app).iter().any(|t| t.contains("Too long")),
        "{:?}",
        drawn(&app)
    );
    // A field with its own limit takes all of a paste or none of it.
    let mut app = form(stub(), None);
    app.cx.sheets.focus = Some(Ctl::Name);
    app.cx_text("web");
    app.cx_text(&"y".repeat(600));
    assert_eq!(super::new_host::value(&app.cx.sheets.add, Ctl::Name), "web");
    assert!(
        drawn(&app)
            .iter()
            .any(|t| t.contains("at most 512 characters"))
    );
}

/// The reply of a request this card is not waiting for.
fn stale(mut reply: Value, owner: &str) -> Value {
    reply["cx_asked"] = crate::app::cx::requests::tag(owner, 0);
    reply
}

#[test]
fn a_late_test_or_key_reply_is_not_shown_on_a_later_card() {
    let mut app = testing();
    let earlier = stale(check_reply(Some(2), "from the earlier run"), "check");
    app.cx_answered("host.check", &earlier);
    assert!(!page(&app).contains("from the earlier run"));
    app.cx_answered("host.check", &check_reply(None, "fine"));
    assert!(page(&app).contains("Ready: Linux on x86_64"));

    let mut app = testing();
    app.cx_answered("host.check", &check_reply(Some(2), "denied"));
    app.cx_card(Card::InstallKey {
        host_id: "h1".into(),
        key: Some("/home/x/.ssh/id_ed25519".into()),
    });
    let preview = |command: &str| json!({"command": command, "fingerprint": "SHA256:x"});
    app.cx_answered(
        "host.install_key",
        &stale(preview("earlier-command"), "key"),
    );
    assert!(!drawn(&app).iter().any(|t| t.contains("earlier-command")));
    app.cx_answered("host.install_key", &preview("this-command"));
    assert!(
        drawn(&app).iter().any(|t| t.contains("this-command")),
        "{:?}",
        drawn(&app)
    );
}

#[test]
fn a_late_export_is_not_shown_for_another_selection() {
    let mut app = form(stub(), None);
    crate::app::cx::cards::import::open_export(&mut app, vec!["h1".into()]);
    let text = |t: &str| json!({"text": t, "refused": []});
    app.cx_answered(
        "host.export_ssh_config",
        &stale(text("Host earlier"), "export"),
    );
    assert!(!drawn(&app).iter().any(|t| t.contains("Host earlier")));
    app.cx_answered("host.export_ssh_config", &text("Host chosen"));
    assert!(drawn(&app).iter().any(|t| t.contains("Host chosen")));
}

/// A key or config path past the width of any box is saved as it was read, never cut.
#[test]
fn long_paths_are_saved_whole_and_longer_than_any_path_is_refused() {
    let long = format!("/home/x/{}/id", "k".repeat(700));
    let reply = json!({"kind": "command", "display": "ops@h.example", "user": "ops",
        "host": "h.example", "identity_file": long, "identity_path": long,
        "suggested_name": "h"});
    let added = stub()
        .with("host.read_address", reply)
        .with("host.add", json!({"host_id": "h9"}));
    let mut app = form(added, None);
    app.cx_text("ssh -i long ops@h.example");
    app.cx.sheets.focus = Some(Ctl::Save);
    app.cx_key(
        &winit::keyboard::Key::Named(winit::keyboard::NamedKey::Enter),
        None,
    );
    assert_eq!(sent_named(&app, "host.add")[0]["identity_file"], long);
    // What `sshkey.list` and the config's dry run name is used as it is.
    let (keys, _) = crate::app::cx::panel::fields::keys(&json!({"keys": [{"file": long}]}));
    assert_eq!(keys[0].path, long);
    let effective = crate::app::cx::panel::fields::effective(
        &json!({"candidates": [{"alias": "a", "effective": {"identity_files": [long]}}]}),
        "a",
    )
    .expect("effective");
    assert_eq!(effective.key.as_deref(), Some(long.as_str()));
    let huge = "p".repeat(1025);
    let (keys, _) = crate::app::cx::panel::fields::keys(&json!({"keys": [{"file": huge}]}));
    assert!(keys.is_empty(), "refused whole, never cut");
}

#[test]
fn new_host_refuses_a_paste_of_several_lines() {
    let mut app = form(stub(), None);
    app.cx_text("ops@h.example\nops@other.example");
    assert_eq!(app.cx.sheets.add.draft.address, "");
    assert!(
        drawn(&app)
            .iter()
            .any(|t| t == "Paste one command at a time"),
        "{:?}",
        drawn(&app)
    );
    app.cx_text("ops@h.example\n");
    assert_eq!(app.cx.sheets.add.draft.address, "ops@h.example");
}

/// An export too long to hold is refused: a cut one would be copied and used as if whole.
#[test]
fn an_export_too_long_to_hold_is_refused_not_cut() {
    let mut app = form(stub(), None);
    crate::app::cx::cards::import::open_export(&mut app, vec!["h1".into()]);
    let huge = format!("Host a\n{}", "x".repeat(256 * 1024));
    app.cx_answered(
        "host.export_ssh_config",
        &json!({"text": huge, "refused": []}),
    );
    let shown = drawn(&app);
    assert!(
        shown.iter().any(|t| t.contains("too long to copy")),
        "{shown:?}"
    );
    assert!(!shown.iter().any(|t| t == "Host a"), "{shown:?}");
}

/// What one saving would leave behind is said for that address only.
#[test]
fn the_note_of_one_save_goes_when_the_address_changes_or_the_form_reopens() {
    let why = "The command had other options.";
    let mut app = form(stub(), Some("ops@h.example"));
    crate::app::cx::cards::new_host::note(&mut app, why);
    assert!(drawn(&app).iter().any(|t| t == why));
    app.cx_text("x");
    assert!(!drawn(&app).iter().any(|t| t == why), "{:?}", drawn(&app));
    crate::app::cx::cards::new_host::note(&mut app, why);
    app.cx_ask(json!({"view": "manage", "new_host": true}));
    assert!(!drawn(&app).iter().any(|t| t == why), "{:?}", drawn(&app));
}

/// An explicit test asks for a fresh run, past a block an earlier failure left.
#[test]
fn an_explicit_test_asks_for_a_fresh_one() {
    let app = testing();
    let asked: Vec<&Value> = sent(&app)
        .iter()
        .chain(launched(&app))
        .filter(|(name, _)| name == "host.check")
        .map(|(_, params)| params)
        .collect();
    assert_eq!(asked, [&json!({"host_id": "h1", "force": true})]);
}

/// The card says what this run's ssh verified, and no more.
#[test]
fn a_test_says_only_what_ssh_verified() {
    let said = |reused: bool, verified: Value| {
        let mut app = testing();
        let mut reply = check_reply(None, "fine");
        reply["reused"] = json!(reused);
        reply["verified"] = verified;
        app.cx_answered("host.check", &reply);
        page(&app)
    };
    let reused = said(true, json!({"host_key": false, "authentication": false}));
    for want in [
        "Host key not checked again",
        "Already signed in as ops",
        "This test reused an open connection.",
    ] {
        assert!(reused.contains(want), "{want}: {reused}");
    }
    assert!(!reused.contains("known_hosts"), "{reused}");
    for verified in [
        json!({"host_key": false, "authentication": true}),
        Value::Null,
    ] {
        let only_ok = said(false, verified);
        assert!(only_ok.contains("ssh accepted the host key"), "{only_ok}");
        assert!(only_ok.contains("Signed in as ops"), "{only_ok}");
        assert!(!only_ok.contains("known_hosts"), "{only_ok}");
    }
}

/// The wheel reaches every row of a long pick list of New Host.
#[test]
fn the_wheel_scrolls_a_long_pick_list_of_new_host() {
    let mut hosts = fleet_hosts();
    for i in 0..30 {
        let mut row = hosts[1].clone();
        row["host_id"] = json!(format!("g{i}"));
        row["label"] = json!(format!("extra-{i:02}"));
        row["group"] = json!(format!("group-{i:02}"));
        hosts.push(row);
    }
    let mut app = form(stub_with(hosts), None);
    press(&mut app, Ctl::More);
    press(&mut app, Ctl::Group);
    assert!(!says(&app, "group-29"), "{:?}", drawn(&app));
    let [x, y, w, h] = rect_of(&app, Ctl::Group).expect("the box");
    app.pointer = (
        f64::from((x + w * 0.5) * app.scale),
        f64::from((y + h + 30.0) * app.scale),
    );
    crate::app::cx::view::wheel(
        &mut app,
        winit::event::MouseScrollDelta::LineDelta(0.0, -60.0),
    );
    assert!(says(&app, "group-29"), "{:?}", drawn(&app));
}

/// A second opening reads again even while the first one's reply is still on the way.
#[test]
fn the_import_page_opened_again_asks_again() {
    let mut app = opened_with(stub());
    super::import::open_import(&mut app);
    super::import::open_import(&mut app);
    assert_eq!(
        launched(&app)
            .iter()
            .filter(|(n, _)| n == "host.import_ssh_config")
            .count(),
        2
    );
}

/// The new group's name field is read out, and a name that is too long is refused in sight.
#[test]
fn the_import_page_speaks_the_new_group_field() {
    let mut app = opened_with(stub());
    super::import::open_import(&mut app);
    app.cx_answered(
        "host.import_ssh_config",
        &json!({"path": "/etc/demo/config", "dry_run": true, "next": null,
            "candidates": [{"alias": "a1", "status": "new", "effective":
                {"hostname": "10.1.1.1", "user": "me", "port": 22, "proxy_jump": null}}]}),
    );
    // "New group" sits after the fleet's groups in the list.
    let found = (0..8).any(|down| {
        press(&mut app, Ctl::Group);
        for _ in 0..down {
            named(&mut app, NamedKey::ArrowDown);
        }
        named(&mut app, NamedKey::Enter);
        spoken_rows(&app)
            .iter()
            .any(|line| line.starts_with("New group name, text field, "))
    });
    assert!(found, "{:?}", spoken_rows(&app));
}

fn heard(app: &App) -> String {
    crate::app::cx::view::tests::spoken_rows(app).join("\n")
}

#[test]
fn the_name_note_of_new_host_is_spoken() {
    let app = typed(stub_with(fleet_hosts()), "ops@one.example");
    assert!(
        page(&app).contains("Suggested from the address. Change it if you like."),
        "{}",
        page(&app)
    );
    assert!(
        heard(&app).contains("Suggested from the address. Change it if you like."),
        "{}",
        heard(&app)
    );
}

#[test]
fn an_install_card_with_no_key_to_offer_says_why() {
    let mut app = app_at(1488, stub_with(fleet_hosts()), manage());
    let card = || Card::InstallKey {
        host_id: "h2".into(),
        key: None,
    };
    app.cx_card(card());
    assert!(heard(&app).contains("Reading your keys"), "{}", heard(&app));
    app.cx_answered("sshkey.list", &json!({"keys": []}));
    let why = "There is no key in your key folder.";
    assert!(heard(&app).contains(why), "{}", heard(&app));
}

/// After the wheel, Return picks a row of the list that is on screen.
#[test]
fn the_wheel_leaves_the_lit_row_of_a_picker_in_sight() {
    let mut hosts = fleet_hosts();
    for i in 0..30 {
        let mut row = hosts[1].clone();
        row["host_id"] = json!(format!("g{i}"));
        row["label"] = json!(format!("extra-{i:02}"));
        row["group"] = json!(format!("group-{i:02}"));
        hosts.push(row);
    }
    let mut app = form(stub_with(hosts), None);
    press(&mut app, Ctl::More);
    press(&mut app, Ctl::Group);
    app.pointer = (0.0, 0.0);
    crate::app::cx::view::wheel(
        &mut app,
        winit::event::MouseScrollDelta::LineDelta(0.0, -60.0),
    );
    let picker = app.cx.sheets.picker.as_ref().expect("open");
    assert!(
        picker.sel >= picker.first,
        "{} {}",
        picker.sel,
        picker.first
    );
}

#[test]
fn a_refused_save_says_why_at_the_field_even_when_it_is_folded_away() {
    let cases: [(Ctl, &str, &str); 2] = [
        (Ctl::Port, "70000", "Port must be 1 to 65535."),
        (Ctl::Name, "", "Name"),
    ];
    for (bad, text, why) in cases {
        for how in ["return", "chord"] {
            let mut app = typed(stub(), "web.example.com");
            press(&mut app, Ctl::More);
            retype(&mut app, bad, text);
            press(&mut app, Ctl::More);
            press(&mut app, Ctl::Address);
            match how {
                "return" => named(&mut app, NamedKey::Enter),
                _ => press_key(
                    &mut app,
                    primary_mod(),
                    winit::keyboard::Key::Named(NamedKey::Enter),
                    None,
                ),
            }
            assert!(acted(&app).is_empty(), "{bad:?} {how}: {:?}", acted(&app));
            assert_eq!(app.cx.sheets.focus, Some(bad), "{bad:?} {how}");
            assert!(rect_of(&app, bad).is_some(), "{bad:?} {how}: shown");
            let said = app.announcement_now();
            assert!(said.contains(why), "{bad:?} {how}: {said:?}");
        }
    }
}

#[test]
fn a_saved_host_is_listed_and_chosen_from_every_page() {
    for page in ["favorites", "open", "recent", "hosts"] {
        let mut all = fleet_hosts();
        let stub = stub_with(all.clone())
            .with("host.add", json!({"host_id": "h9"}))
            .with("host.read_address", read_by_core("web.example.com"));
        let show = Show {
            page: Some(page.into()),
            new_host: true,
            ..manage()
        };
        let mut app = app_at(1488, stub, show);
        app.cx_text("web.example.com");
        all.push(host("h9", "web-new", None, json!({})));
        let stub = app.cx.view.stub.as_mut().unwrap();
        stub.replies
            .insert("host.list".into(), Ok(Value::Array(all)));
        press(&mut app, Ctl::Save);
        assert_eq!(app.cx_selected_host().as_deref(), Some("h9"), "{page}");
        assert!(page_says(&app, "web-new"), "{page}: {:?}", drawn(&app));
    }
}

fn page_says(app: &App, word: &str) -> bool {
    drawn(app).iter().any(|t| t == word)
}

#[path = "rules_cards_tests.rs"]
mod rules_cards;

#[test]
fn a_held_backspace_removes_no_tag_of_a_new_host() {
    let mut app = typed(stub(), "web.example.com");
    press(&mut app, Ctl::More);
    press(&mut app, Ctl::Tags);
    app.cx_text("web,");
    let tagged = |app: &App| spoken_rows(app).iter().any(|w| w == "Tag web");
    assert!(tagged(&app), "{:?}", spoken_rows(&app));
    let key = winit::keyboard::Key::Named(NamedKey::Backspace);
    app.handle_key(&crate::app::keyboard::KeyInput {
        logical: key.clone(),
        bare: key,
        text: None,
        repeat: true,
    });
    assert!(tagged(&app), "the tag stays");
}

#[test]
fn an_import_that_is_out_is_not_asked_again() {
    let mut app = opened_with(stub());
    let import = "host.import_ssh_config";
    let dry_run = json!({"path": "/c", "dry_run": true, "candidates": [{"alias": "a",
        "status": "new", "effective": {"hostname": "a.example", "user": "me", "port": 22}}]});
    for _ in 0..2 {
        crate::app::cx::cards::import::open_import(&mut app);
        app.cx_answered(import, &dry_run);
        press(&mut app, Ctl::SaveHosts);
        named(&mut app, NamedKey::Escape);
    }
    let asked = launched(&app);
    let saves = asked
        .iter()
        .filter(|(n, p)| n == import && p["confirm"] == true);
    assert_eq!(saves.count(), 1, "{asked:?}");
}

/// In a low window every control of a card can be reached and seen.
#[test]
fn a_card_in_a_low_window_shows_the_control_with_the_keyboard() {
    for height in [360u32, 420, 480] {
        for card in ["test", "install"] {
            let mut app = opened_with(stub());
            let keys: Vec<Value> = (0..12)
                .map(|i| json!({"file": format!("/k/key_{i:02}"), "in_agent": false}))
                .collect();
            app.cx_answered("sshkey.list", &json!({ "keys": keys }));
            app.viewport_size = (900, height);
            app.cx_card(match card {
                "test" => Card::Test {
                    host_id: "h1".into(),
                },
                _ => Card::InstallKey {
                    host_id: "h2".into(),
                    key: None,
                },
            });
            let bottom = height as f32;
            let mut seen = 0;
            for _ in 0..24 {
                named(&mut app, NamedKey::Tab);
                let Some(focus) = app.cx.sheets.focus else {
                    continue;
                };
                let at = rect_of(&app, focus)
                    .unwrap_or_else(|| panic!("{card} {height}: {focus:?} is not shown"));
                assert!(
                    at[1] >= 0.0 && at[1] + at[3] <= bottom,
                    "{card} {height} {at:?}"
                );
                seen += 1;
            }
            assert!(seen > 0, "{card} {height}");
        }
    }
}

#[test]
fn low_connection_cards_draw_their_footer_once_and_stay_in_their_column() {
    for (width, height) in [(900u32, 360u32), (500, 400)] {
        for install in [false, true] {
            let mut app = opened_with(stub());
            app.viewport_size = (width, height);
            let keys: Vec<_> = (0..12)
                .map(|i| json!({"file": format!("/keys/example-{i}"), "in_agent": false}))
                .collect();
            app.cx_answered("sshkey.list", &json!({"keys": keys}));
            app.cx_card(if install {
                Card::InstallKey {
                    host_id: "h1".into(),
                    key: None,
                }
            } else {
                Card::Test {
                    host_id: "h1".into(),
                }
            });
            if !install {
                let detail = (0..15)
                    .map(|i| format!("Step detail {i}"))
                    .collect::<Vec<_>>()
                    .join("\n");
                app.cx_answered("host.check", &check_reply(Some(2), &detail));
            }

            let mut scene = crate::app::gpu::UiScene::default();
            super::draw_over(&app, &mut scene);
            let column = super::card_column(&app);
            let visible: Vec<_> = scene
                .texts()
                .into_iter()
                .filter_map(|text| {
                    let clip = text.clip.unwrap_or(text.rect);
                    (clip[2] > 0.0 && clip[3] > 0.0).then_some((text, clip))
                })
                .collect();
            let footer = if install { "Cancel" } else { "Done" };
            let footer_rect = rect_of(&app, if install { Ctl::Cancel } else { Ctl::Done })
                .expect("footer is reachable");
            let footer_labels: Vec<_> = visible
                .iter()
                .filter(|(text, _)| text.text == footer)
                .collect();
            assert_eq!(footer_labels.len(), 1, "{width}x{height} {footer}");
            assert!(footer_labels[0].1[1] >= footer_rect[1]);
            for (text, clip) in visible {
                assert!(
                    clip[1] >= column[1] && clip[1] + clip[3] <= column[1] + column[3] + 0.5,
                    "{width}x{height} {}: {clip:?} outside {column:?}",
                    text.text
                );
            }
        }
    }
}
