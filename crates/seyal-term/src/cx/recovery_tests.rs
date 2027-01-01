//! The recovery cards. Core is stood in for wherever a button would run something, so no test
//! starts ssh or a key tool and nothing is contacted.

use std::time::{Duration, Instant};

use serde_json::{Value, json};
use winit::keyboard::{Key as WinitKey, ModifiersState, NamedKey};

use super::*;
use crate::app::keyboard::KeyInput;
use crate::app::ui_tests::app_with_real_tabs;
use crate::clipboard::RealClipboard;
use seyal_core::runtime::Runtime;

const AT: u64 = 52_320_000;

/// A window whose one pane ran on a saved host that Core knows.
fn window() -> (App, String) {
    let (mut app, _) = app_with_real_tabs(1);
    app.viewport_size = (1280, 720);
    app.cell = (8.0, 16.0);
    app.reduced_motion = true;
    let host = app.call(
        "host.add",
        json!({"label": "gpu-box", "host": "gpu-box.example", "user": "me"}),
    )["host_id"]
        .as_str()
        .expect("host id")
        .to_owned();
    app.cx.recovery.stub = Some(Stub::default());
    (app, host)
}

/// Puts `extra` on the focused pane's row, as `panel.state` would say it.
fn set_row(app: &mut App, extra: Value) {
    let mut row = json!({"pane": app.focused, "workspace": app.workspace, "tab": app.tab});
    for (key, value) in extra.as_object().into_iter().flatten() {
        row[key] = value.clone();
    }
    app.panels
        .replace_pane_rows(panels::pane_rows(&json!({"rows": [row]})));
}

fn ended(app: &mut App, host: &str, reason: &str) {
    let pane = app.focused.clone();
    ended_on(app, &pane, host, reason);
}

fn ended_on(app: &mut App, pane: &str, host: &str, reason: &str) {
    set_row(
        app,
        json!({"pane": pane, "host": "me@gpu-box.example",
            "saved_host": {"id": host, "label": "gpu-box"},
            "ended": {"reason": reason, "at_ms": AT, "at": "14:32", "host_id": host}}),
    );
}

/// A frame shows the focused pane's card, and it has been there long enough for a key.
fn on_screen(app: &mut App) {
    let pane = app.focused.clone();
    app.recovery_draw(&mut UiScene::default(), &pane, [0.0, 0.0, 1280.0, 720.0]);
    app.cx.recovery.drawn.age();
    app.typed_before = None;
    app.last_typed_at = None;
}

fn card(app: &App) -> Option<Card> {
    app.recovery_card(&app.focused)
}

fn asked(app: &App) -> Vec<(String, Value)> {
    app.cx
        .recovery
        .stub
        .as_ref()
        .map(|stub| stub.asked.clone())
        .unwrap_or_default()
}

fn answers(app: &mut App, name: &str, reply: Value) {
    let stub = app.cx.recovery.stub.as_mut().expect("stub");
    stub.replies.insert(name.to_owned(), reply);
}

/// Presses the button that says `act`, where it is drawn.
fn press(app: &mut App, act: Act) {
    let pane = app.focused.clone();
    let (_, at) = app.recovery_layout(&pane).expect("card");
    let (_, [x, y, w, h]) = *at
        .buttons
        .iter()
        .find(|(a, _)| *a == act)
        .unwrap_or_else(|| panic!("no {act:?} button"));
    assert!(app.recovery_click(&pane, (x + w * 0.5, y + h * 0.5)));
}

fn key(app: &mut App, key: WinitKey, text: Option<&str>) {
    app.handle_key(&KeyInput {
        logical: key.clone(),
        bare: key,
        text: text.map(str::to_owned),
        repeat: false,
    });
}

fn enter(app: &mut App) {
    key(app, WinitKey::Named(NamedKey::Enter), None);
}

fn toast(app: &App) -> String {
    app.notices
        .latest()
        .map(|n| n.text.clone())
        .unwrap_or_default()
}

#[test]
fn each_reason_has_its_own_card() {
    use Act::*;
    #[allow(clippy::type_complexity)]
    let table: [(&str, &str, &str, &[Act], bool); 7] = [
        (
            "no_answer",
            "gpu-box likely did not answer",
            "It may be switched off, or on a network you can\u{2019}t reach. On a VPN? Check that it is on.",
            &[Retry, EditHost, ClosePane],
            false,
        ),
        (
            "refused",
            "gpu-box likely refused the connection",
            "It answered, but ssh is likely not running there, or not on this port.",
            &[Retry, EditHost, ClosePane],
            false,
        ),
        (
            "name_not_found",
            "The address was likely not found",
            "Check the address for a typo, or your network\u{2019}s DNS.",
            &[EditHost, Retry, ClosePane],
            false,
        ),
        (
            "sign_in_refused",
            "It likely did not accept your key",
            "Check the user name, or put your key id_ed25519 on the host.",
            &[InstallKey, CopyPublicKey, Retry],
            false,
        ),
        (
            "host_key_changed",
            "The host\u{2019}s identity has likely changed",
            "A rebuilt server causes this. So does someone intercepting you. Ask whoever runs it before you go on.",
            &[CopyKnownHostsPath],
            false,
        ),
        (
            "dropped",
            "ssh ended at 14:32, likely a lost connection",
            "Reconnect opens a fresh shell in this pane. Your scrollback stays, and nothing is run again.",
            &[Reconnect, ClosePane],
            true,
        ),
        (
            "unknown",
            "ssh ended with an error",
            "Its own message is above. A test signs in once more and names the step that fails.",
            &[Test, Retry, ClosePane],
            true,
        ),
    ];
    for (reason, title, text, acts, caution) in table {
        let got = words(reason, "gpu-box", Some("14:32"), Some("id_ed25519"));
        assert_eq!(got.title, title, "{reason}");
        assert_eq!(got.text, text, "{reason}");
        assert_eq!(got.acts, acts, "{reason}");
        assert_eq!(got.caution, caution, "{reason}");
    }
    assert_eq!(
        words("sign_in_refused", "gpu-box", Some("14:32"), None).text,
        "Check the user name, or put one of your keys on the host."
    );
    let labels: Vec<&str> = [
        Retry,
        Reconnect,
        EditHost,
        ClosePane,
        InstallKey,
        CopyPublicKey,
        Test,
        CopyKnownHostsPath,
    ]
    .map(Act::label)
    .to_vec();
    assert_eq!(
        labels,
        [
            "Retry",
            "Reconnect",
            "Edit Host",
            "Close Pane",
            "Install Key\u{2026}",
            "Copy Public Key",
            "Test Connection",
            "Copy Known Hosts Path"
        ]
    );
}

#[test]
fn no_card_while_the_program_runs_even_if_core_sent_ended() {
    let (mut app, host) = window();
    set_row(
        &mut app,
        json!({"host": "me@gpu-box.example", "saved_host": {"id": host, "label": "gpu-box"}}),
    );
    assert_eq!(card(&app), None, "a running ssh has no card");
    assert!(!app.recovery_takes(&WinitKey::Named(NamedKey::Enter), false));

    ended(&mut app, &host, "no_answer");
    app.recovery_refresh();
    assert!(card(&app).is_some());
    // The pane was reconnected elsewhere and its row is behind: the new program is running.
    let pane = app.focused.clone();
    app.views
        .iter_mut()
        .find(|v| v.pane == pane)
        .expect("view")
        .session = "s-new".into();
    assert_eq!(card(&app), None);
    let mut scene = UiScene::default();
    app.recovery_draw(&mut scene, &pane, [0.0, 0.0, 900.0, 600.0]);
    assert_eq!(scene.len(), 0);
}

#[test]
fn no_card_for_a_typed_ssh_a_local_pane_or_a_kubernetes_pane() {
    let (mut app, host) = window();
    let end = json!({"reason": "dropped", "at_ms": AT, "at": "14:32", "host_id": host});
    for extra in [
        json!({}),
        json!({"identity": {"stale": true, "typed": {"destination": "10.0.4.40"}},
            "ended": end}),
        json!({"kube": {"context": "dev"}, "identity": {"stale": true}, "ended": end}),
    ] {
        set_row(&mut app, extra.clone());
        assert_eq!(card(&app), None, "{extra}");
    }
}

#[test]
fn a_changed_host_key_has_no_retry_and_no_trust_button() {
    let (mut app, host) = window();
    ended(&mut app, &host, "host_key_changed");
    let acts = card(&app).expect("card").words.acts;
    assert_eq!(acts, [Act::CopyKnownHostsPath]);
    for act in &acts {
        assert!(!act.label().to_lowercase().contains("trust"));
    }
    RealClipboard::reset();
    press(&mut app, Act::CopyKnownHostsPath);
    assert_eq!(
        asked(&app),
        [("host.known_hosts_path".to_owned(), json!({"host_id": host}))]
    );
    assert!(app.recovery_answered(
        "host.known_hosts_path",
        &json!({"path": "/home/me/.ssh/known_hosts"})
    ));
    assert_eq!(
        RealClipboard::peek().as_deref(),
        Some("/home/me/.ssh/known_hosts")
    );
    assert!(toast(&app).contains("Path copied"));
    // An answer this window did not ask for is not taken.
    assert!(!app.recovery_answered("host.known_hosts_path", &json!({"path": "/x"})));
}

#[test]
fn retry_and_reconnect_reopen_in_the_same_pane() {
    for (reason, act) in [("refused", Act::Retry), ("dropped", Act::Reconnect)] {
        let (mut app, host) = window();
        ended(&mut app, &host, reason);
        press(&mut app, act);
        assert_eq!(
            asked(&app),
            [(
                "remote.reopen_session".to_owned(),
                json!({"pane": app.focused})
            )]
        );
    }
}

#[test]
fn edit_host_and_test_connection_open_the_hosts_details() {
    let (mut app, host) = window();
    ended(&mut app, &host, "no_answer");
    press(&mut app, Act::EditHost);
    assert_eq!(app.overlay, Overlay::ConnectionsView);
    let shown = app.cx.request.clone().expect("request");
    assert_eq!(shown.host_id.as_deref(), Some(host.as_str()));
    assert_eq!(shown.tab.as_deref(), Some("details"));
    app.cx_close();

    ended(&mut app, &host, "unknown");
    press(&mut app, Act::Test);
    assert_eq!(app.overlay, Overlay::ConnectionsView);
    assert_eq!(
        asked(&app),
        [(
            "host.check".to_owned(),
            json!({"host_id": host, "force": true})
        )]
    );
    assert!(app.recovery_answered(
        "host.check",
        &json!({"ok": false, "checks": [
            {"check": "link", "state": "failed", "detail": "Permission denied"}]})
    ));
    // The card says it, where the person asked.
    assert!(
        app.cx_accessible()
            .rows
            .iter()
            .any(|(_, words, _)| words.contains("failed. Permission denied"))
    );
    assert!(!app.recovery_answered("host.check", &json!({"ok": true})));
}

#[test]
fn close_pane_closes_the_pane() {
    let (mut app, host) = window();
    ended(&mut app, &host, "no_answer");
    let before = app.views.len();
    let pane = app.focused.clone();
    app.action("pane.split", json!({"pane": pane, "dir": "right"}));
    app.force_dirty = true;
    app.sync();
    assert_eq!(app.views.len(), before + 1);
    let pane = app.focused.clone();
    ended(&mut app, &host, "no_answer");
    press(&mut app, Act::ClosePane);
    // The close path of the header's own control, with whatever it asks first.
    app.refresh_layout();
    app.force_dirty = true;
    app.sync();
    assert!(!app.views.iter().any(|v| v.pane == pane) || app.strip.is_some());
}

#[test]
fn return_runs_the_primary_button_only_when_the_pane_is_focused_and_ended() {
    let (mut app, host) = window();
    let pane = app.focused.clone();
    app.action("pane.split", json!({"pane": pane, "dir": "right"}));
    app.force_dirty = true;
    app.sync();
    let other = app.focused.clone();
    ended(&mut app, &host, "no_answer");

    // Modified, it is not the card's.
    app.modifiers = ModifiersState::SHIFT;
    enter(&mut app);
    app.modifiers = ModifiersState::empty();
    assert!(asked(&app).is_empty());

    // Focus on a pane with no card.
    let elsewhere = app
        .views
        .iter()
        .find(|v| v.pane != other)
        .expect("another pane")
        .pane
        .clone();
    app.action("pane.focus", json!({"pane": elsewhere}));
    ended_on(&mut app, &other, &host, "no_answer");
    enter(&mut app);
    assert!(asked(&app).is_empty());

    app.action("pane.focus", json!({"pane": other}));
    ended_on(&mut app, &other, &host, "no_answer");
    on_screen(&mut app);
    enter(&mut app);
    assert_eq!(
        asked(&app),
        [(
            "remote.reopen_session".to_owned(),
            json!({"pane": app.focused})
        )]
    );
}

#[test]
fn typing_into_an_ended_pane_with_a_card_reaches_no_session() {
    let dir = std::env::temp_dir().join(format!("seyal-rec-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("dir");
    let file = dir.join("input");
    let mut app = App::with_runtime(None, Runtime::new());
    app.viewport_size = (1280, 720);
    app.cell = (8.0, 16.0);
    let workspace = app.call("workspace.create", json!({"name":"W"}))["workspace"]
        .as_str()
        .expect("workspace")
        .to_owned();
    let script = format!(
        "stty raw -echo; printf READY; exec cat > '{}'",
        file.display()
    );
    app.call(
        "tab.create",
        json!({"workspace":workspace,"name":"rec","argv":["/bin/sh","-c",script]}),
    );
    app.refresh_layout();
    let until = Instant::now() + Duration::from_secs(10);
    while !file.exists() {
        assert!(Instant::now() < until, "the recording program");
        std::thread::sleep(Duration::from_millis(10));
    }
    app.force_dirty = true;
    app.sync();
    app.cx.recovery.stub = Some(Stub::default());
    ended(&mut app, "h1", "host_key_changed");
    for c in ["y", "e", "s"] {
        key(&mut app, WinitKey::Character(c.into()), Some(c));
    }
    key(&mut app, WinitKey::Named(NamedKey::ArrowUp), None);
    // With the card gone the same keys reach the pane again.
    app.panels.replace_pane_rows(Vec::new());
    key(&mut app, WinitKey::Character("Z".into()), Some("Z"));
    let mut got = Vec::new();
    while !got.ends_with(b"Z") {
        assert!(Instant::now() < until, "the sentinel");
        got = std::fs::read(&file).unwrap_or_default();
        std::thread::sleep(Duration::from_millis(10));
    }
    let _ = crate::test_support::remove_own(&dir);
    assert_eq!(got, b"Z");
}

#[test]
fn copy_public_key_asks_core_and_never_reads_a_file() {
    let (mut app, host) = window();
    let file = "/nonexistent/keys/id_ed25519";
    app.call("host.edit", json!({"host_id": host, "identity_file": file}));
    ended(&mut app, &host, "sign_in_refused");
    app.recovery_refresh();
    assert_eq!(
        card(&app).expect("card").words.text,
        "Check the user name, or put your key id_ed25519 on the host."
    );
    RealClipboard::reset();
    press(&mut app, Act::CopyPublicKey);
    assert_eq!(
        asked(&app),
        [("sshkey.public_key".to_owned(), json!({"file": file}))]
    );
    assert!(RealClipboard::peek().is_none());
    let n = app
        .cx
        .recovery
        .copying_key
        .expect("copy waits for its worker");
    assert!(app.cx_answered(
        "sshkey.public_key",
        &json!({
            "public_key": "ssh-ed25519 AAAA scene",
            "cx_asked": super::super::requests::tag("copy-public-key", n)
        })
    ));
    assert_eq!(
        RealClipboard::peek().as_deref(),
        Some("ssh-ed25519 AAAA scene")
    );
    assert!(toast(&app).contains("Public key copied"));
}

#[test]
fn without_a_set_key_copy_public_key_picks_one_first() {
    let (mut app, host) = window();
    ended(&mut app, &host, "sign_in_refused");
    app.recovery_refresh();
    RealClipboard::reset();
    answers(
        &mut app,
        "sshkey.public_key",
        json!({"public_key": "ssh-rsa BBBB"}),
    );
    press(&mut app, Act::CopyPublicKey);
    assert_eq!(
        asked(&app),
        [("sshkey.list".to_owned(), json!({"usage": false}))]
    );
    assert!(app.recovery_answered(
        "sshkey.list",
        &json!({"keys": [{"file": "/k/id_ed25519", "type": "ed25519"},
            {"file": "/k/legacy_rsa", "type": "rsa"}]})
    ));
    assert!(app.chip_menu_open(), "the pick takes the keyboard");
    key(&mut app, WinitKey::Named(NamedKey::ArrowDown), None);
    enter(&mut app);
    assert!(!app.chip_menu_open());
    assert_eq!(
        asked(&app).last(),
        Some(&(
            "sshkey.public_key".to_owned(),
            json!({"file": "/k/legacy_rsa"})
        ))
    );
    let n = app
        .cx
        .recovery
        .copying_key
        .expect("copy waits for its worker");
    assert!(app.cx_answered(
        "sshkey.public_key",
        &json!({
            "public_key": "ssh-rsa BBBB",
            "cx_asked": super::super::requests::tag("copy-public-key", n)
        })
    ));
    assert_eq!(RealClipboard::peek().as_deref(), Some("ssh-rsa BBBB"));
}

fn requested_key_list(app: &mut App, file: &str) -> Value {
    press(app, Act::CopyPublicKey);
    let n = app.cx.recovery.picking.as_ref().unwrap().0;
    let mut reply = json!({"keys": [{"file": file}]});
    super::super::requests::attach(&mut reply, &super::super::requests::tag(KEYS_OWNER, n));
    reply
}

#[test]
fn a_recovery_key_picker_uses_only_its_latest_reply() {
    let (mut app, host) = window();
    ended(&mut app, &host, "sign_in_refused");
    app.recovery_refresh();
    let old = requested_key_list(&mut app, "/keys/stale");
    let fresh = requested_key_list(&mut app, "/keys/current");
    assert!(app.cx_answered("sshkey.list", &old));
    assert!(!app.chip_menu_open());
    assert!(app.cx_answered("sshkey.list", &fresh));
    assert!(app.chip_menu_open());
}

#[test]
fn a_recovery_key_picker_cannot_replace_or_reopen_a_host_chip_menu() {
    for dismiss in [false, true] {
        let (mut app, host) = window();
        ended(&mut app, &host, "sign_in_refused");
        app.recovery_refresh();
        let reply = requested_key_list(&mut app, "/keys/stale");
        let rows = app.recovery_accessible().expect("cards").rows;
        assert!(app.recovery_accessible_click(node_of(&rows, "gpu-box, host menu", 0)));
        assert!(app.chip_menu_open());
        if dismiss {
            app.chip_menu_close();
        }
        let current = app.chip_menu_accessible().map(|menu| menu.label);
        assert!(app.cx_answered("sshkey.list", &reply));
        assert_eq!(app.chip_menu_accessible().map(|menu| menu.label), current);
    }
}

#[test]
fn a_recovery_key_picker_stays_closed_after_an_overlay_is_dismissed() {
    let (mut app, host) = window();
    ended(&mut app, &host, "sign_in_refused");
    app.recovery_refresh();
    let reply = requested_key_list(&mut app, "/keys/stale");
    app.set_overlay(Overlay::Keymap);
    app.set_overlay(Overlay::None);
    assert!(app.cx_answered("sshkey.list", &reply));
    assert!(!app.chip_menu_open());
}

#[test]
fn the_card_goes_when_the_pane_reconnects() {
    let (mut app, host) = window();
    ended(&mut app, &host, "dropped");
    app.recovery_refresh();
    assert!(card(&app).is_some());
    set_row(
        &mut app,
        json!({"host": "me@gpu-box.example", "saved_host": {"id": host, "label": "gpu-box"}}),
    );
    assert_eq!(card(&app), None);
    assert!(
        app.recovery_accessible()
            .is_some_and(|panel| { panel.rows.iter().all(|row| !row.1.contains("Reconnect")) })
    );
}

#[test]
fn the_card_is_announced_once() {
    let (mut app, host) = window();
    ended(&mut app, &host, "no_answer");
    app.recovery_refresh();
    assert_eq!(
        app.announcement_now(),
        "gpu-box likely did not answer. Retry, button."
    );
    app.announce("something else".into());
    app.recovery_refresh();
    assert_eq!(app.announcement_now(), "something else");
}

#[test]
fn a_screen_reader_reads_the_card_and_presses_its_buttons() {
    let (mut app, host) = window();
    ended(&mut app, &host, "refused");
    let panel = app.recovery_accessible().expect("panel");
    assert_eq!(panel.id, A11Y_RECOVERY);
    let said: Vec<&str> = panel.rows.iter().map(|r| r.1.as_str()).collect();
    assert_eq!(
        said[..4],
        [
            "gpu-box likely refused the connection. It answered, but ssh is likely not running there, or not on this port.",
            "Retry, button",
            "Edit Host, button",
            "Close Pane, button"
        ]
    );
    let retry = accesskit::NodeId(panel.rows[1].0);
    assert!(app.recovery_accessible_click(retry));
    assert_eq!(
        asked(&app),
        [(
            "remote.reopen_session".to_owned(),
            json!({"pane": app.focused})
        )]
    );
}

#[test]
fn a_narrow_pane_gets_the_short_card() {
    let words = words("no_answer", "gpu-box", Some("14:32"), None);
    let wide = layout([0.0, 0.0, 700.0, 500.0], &words).expect("wide");
    assert!(!wide.text.is_empty());
    assert_eq!(wide.buttons.len(), 3);
    assert_eq!(wide.card, [12.0, 488.0 - wide.card[3], 676.0, wide.card[3]]);

    // A narrow pane keeps the sentence, whole, while the card takes at most half of it.
    let narrow = layout([0.0, 0.0, 340.0, 500.0], &words).expect("narrow");
    let said: Vec<&str> = narrow.text.iter().map(|(_, line)| line.as_str()).collect();
    assert_eq!(said.join(" "), words.text);
    assert!(narrow.card[3] <= 250.0);
    assert_eq!(narrow.buttons.len(), 3);
    let low = layout([0.0, 0.0, 340.0, 250.0], &words).expect("low");
    assert!(low.text.is_empty());
    assert_eq!(low.buttons.len(), 3);

    let tiny = layout([0.0, 0.0, 200.0, 500.0], &words).expect("tiny");
    assert!(tiny.text.is_empty());
    assert_eq!(tiny.buttons.len(), 1);
    assert_eq!(tiny.buttons[0].0, Act::Retry);
    assert_eq!(tiny.card[3], 46.0);

    // Short rather than narrow: the explanation goes first, then all but one line.
    assert!(layout([0.0, 0.0, 700.0, 120.0], &words).is_some_and(|l| l.text.is_empty()));
    assert!(layout([0.0, 0.0, 700.0, 80.0], &words).is_some_and(|l| l.buttons.len() == 1));
    assert_eq!(layout([0.0, 0.0, 700.0, 40.0], &words), None);
    for at in [wide, narrow] {
        let [x, y, w, h] = at.card;
        for (_, [bx, by, bw, bh]) in at.buttons {
            assert!(bx >= x && by >= y && bx + bw <= x + w && by + bh <= y + h);
        }
    }
}

#[test]
fn a_press_on_the_card_reaches_no_selection() {
    let (mut app, host) = window();
    ended(&mut app, &host, "no_answer");
    let pane = app.focused.clone();
    let (_, at) = app.recovery_layout(&pane).expect("card");
    assert!(app.recovery_click(&pane, (at.card[0] + 2.0, at.card[1] + 2.0)));
    assert!(!app.recovery_click(&pane, (at.card[0] + 2.0, at.card[1] - 8.0)));
    assert!(asked(&app).is_empty());
}

#[test]
fn an_unknown_reason_string_from_core_shows_the_unknown_card() {
    let (mut app, host) = window();
    ended(&mut app, &host, "moon_phase");
    let card = card(&app).expect("card");
    assert_eq!(card.words, words("unknown", "gpu-box", Some("14:32"), None));
}

#[test]
fn hostile_labels_are_cleaned() {
    let (mut app, host) = window();
    ended(&mut app, &host, "no_answer");
    app.panels.rows[0].saved_host.as_mut().expect("saved").label =
        format!("gpu\u{1b}[31m\u{202e}box{}", "x".repeat(500));
    let title = card(&app).expect("card").words.title;
    assert!(
        !title.contains('\u{1b}') && !title.contains('\u{202e}'),
        "{title}"
    );
    assert!(title.chars().count() < 100);
}

#[test]
fn the_card_leaves_sshs_last_lines_in_sight_on_a_full_screen() {
    let words = words("dropped", "web", Some("14:32"), None);
    let frame = [0.0, 0.0, 700.0, 500.0];
    let mut at = layout(frame, &words).unwrap();
    let (card, button) = (at.card, at.buttons[0].1);
    at.lift(card[1] - 40.0);
    assert_eq!(at.card[1], 40.0);
    assert_eq!(
        button[1] - card[1],
        at.buttons[0].1[1] - 40.0,
        "it moves whole"
    );
    let unknown = super::words("dropped", "web", None, None);
    assert_eq!(unknown.title, "ssh ended, likely a lost connection");
}

#[test]
fn a_late_known_hosts_path_of_an_earlier_press_is_not_copied() {
    let (mut app, host) = window();
    ended(&mut app, &host, "host_key_changed");
    RealClipboard::reset();
    press(&mut app, Act::CopyKnownHostsPath);
    let asked = crate::app::cx::requests::tag("known-hosts", 0);
    let late = json!({"path": "/other/host/known_hosts", "cx_asked": asked});
    assert!(!app.recovery_answered("host.known_hosts_path", &late));
    assert_ne!(
        RealClipboard::peek().as_deref(),
        Some("/other/host/known_hosts")
    );
}

/// Every button of the card has the keyboard in turn; none of it reaches the ended pane.
#[test]
fn tab_moves_between_the_cards_buttons_and_return_or_space_presses_the_one_with_focus() {
    let focused = |app: &App| {
        let rows = app.recovery_accessible().expect("cards").rows;
        let on: Vec<String> = rows.into_iter().filter(|r| r.2).map(|r| r.1).collect();
        assert_eq!(on.len(), 1, "{on:?}");
        on[0].clone()
    };
    let shifted = |app: &mut App| {
        app.modifiers = ModifiersState::SHIFT;
        key(app, WinitKey::Named(NamedKey::Tab), None);
        app.modifiers = ModifiersState::empty();
    };
    let (mut app, host) = window();
    ended(&mut app, &host, "refused");
    on_screen(&mut app);
    let acts = card(&app).expect("card").words.acts;
    assert!(acts.len() > 1, "{acts:?}");
    let first = format!("{}, button", acts[0].label());
    assert_eq!(focused(&app), first);
    for act in acts.iter().cycle().skip(1).take(acts.len()) {
        key(&mut app, WinitKey::Named(NamedKey::Tab), None);
        assert_eq!(focused(&app), format!("{}, button", act.label()));
    }
    shifted(&mut app);
    let last = acts.len() - 1;
    assert_eq!(focused(&app), format!("{}, button", acts[last].label()));
    assert!(asked(&app).is_empty(), "moving presses nothing");
    // Space and Return press the button with the keyboard, not the first one.
    for press_key in [NamedKey::Space, NamedKey::Enter] {
        let (mut app, host) = window();
        ended(&mut app, &host, "refused");
        on_screen(&mut app);
        key(&mut app, WinitKey::Named(NamedKey::Tab), None);
        key(&mut app, WinitKey::Named(press_key), Some(" "));
        assert!(
            asked(&app)
                .iter()
                .all(|(n, _)| n != "remote.reopen_session"),
            "{press_key:?}: {:?}",
            asked(&app)
        );
        assert_ne!(
            app.overlay,
            Overlay::None,
            "{press_key:?}: the second button ran"
        );
    }
}

fn reopens(app: &App) -> usize {
    asked(app)
        .iter()
        .filter(|(name, _)| name == "remote.reopen_session")
        .count()
}

fn said(app: &App) -> Vec<String> {
    let panel = app.recovery_accessible().expect("cards");
    panel.rows.into_iter().map(|r| r.1).collect()
}

/// Retry and Reconnect go to the worker: the button says so, and a second press asks nothing.
#[test]
fn a_reopen_that_is_under_way_says_so_and_is_not_asked_twice() {
    for (reason, act, busy) in [
        ("refused", Act::Retry, "Retrying\u{2026}"),
        ("dropped", Act::Reconnect, "Reconnecting\u{2026}"),
    ] {
        let (mut app, host) = window();
        ended(&mut app, &host, reason);
        press(&mut app, act);
        assert!(
            said(&app).contains(&format!("{busy}, button")),
            "{:?}",
            said(&app)
        );
        let pane = app.focused.clone();
        let mut scene = UiScene::default();
        app.recovery_draw(&mut scene, &pane, [0.0, 0.0, 900.0, 600.0]);
        assert!(scene.texts().iter().any(|t| t.text == busy));
        press(&mut app, act);
        enter(&mut app);
        assert_eq!(reopens(&app), 1, "{reason}");
        // Core refused: said once, and the button can be pressed again.
        let refused = json!({"error": {"code": "not_found", "message": "no such host"}});
        assert!(app.recovery_answered("remote.reopen_session", &refused));
        assert!(app.notices.latest().is_some(), "{reason}");
        assert!(said(&app).contains(&format!("{}, button", act.label())));
        press(&mut app, act);
        assert_eq!(reopens(&app), 2);
    }
}

/// An answer for a pane that has closed, or already runs again, does and says nothing.
#[test]
fn a_late_reopen_answer_for_a_closed_or_reconnected_pane_does_nothing() {
    let refused = json!({"error": {"code": "not_found", "message": "no such pane"}});
    for row in [None, Some(json!({"host": "me@gpu-box.example"}))] {
        let (mut app, host) = window();
        ended(&mut app, &host, "refused");
        press(&mut app, Act::Retry);
        match row {
            Some(row) => set_row(&mut app, row),
            None => app.panels.replace_pane_rows(Vec::new()),
        }
        assert!(app.recovery_answered("remote.reopen_session", &refused));
        assert!(app.notices.latest().is_none());
    }
}

/// One under way per pane: another ended pane has its own.
#[test]
fn a_reopen_under_way_in_one_pane_leaves_the_other_panes_button() {
    let (mut app, host) = window();
    let first = app.focused.clone();
    app.action("pane.split", json!({"pane": first, "dir": "right"}));
    app.force_dirty = true;
    app.sync();
    let second = app.focused.clone();
    ended_on(&mut app, &second, &host, "refused");
    press(&mut app, Act::Retry);
    app.action("pane.focus", json!({"pane": first}));
    ended_on(&mut app, &first, &host, "refused");
    press(&mut app, Act::Retry);
    assert_eq!(reopens(&app), 2);
}

/// Drawing a card reads nothing itself: the host's key is asked of the worker, once.
#[test]
fn a_card_is_drawn_while_the_hosts_key_is_read_off_the_drawing_path() {
    let (mut app, host) = window();
    app.call(
        "host.edit",
        json!({"host_id": host, "identity_file": "/nonexistent/keys/id_ed25519"}),
    );
    app.cx.recovery.stub.as_mut().expect("stub").hold_reads = true;
    ended(&mut app, &host, "sign_in_refused");
    app.recovery_refresh();
    app.recovery_refresh();
    assert_eq!(
        card(&app).expect("card").words.text,
        "Check the user name, or put one of your keys on the host."
    );
    let held = app.cx.recovery.stub.as_ref().expect("stub").held.clone();
    assert_eq!(held.len(), 1);
    let mut reply = app.call("host.list", json!({}));
    crate::app::cx::requests::attach(&mut reply, &held[0]);
    assert!(app.recovery_answered("host.list", &reply));
    assert!(card(&app).expect("card").words.text.contains("id_ed25519"));
}

/// Two tiles whose ssh ended; the first of `app.views` is returned first.
fn two_ended(reason: &str) -> (App, String, String, String) {
    let (mut app, host) = window();
    let first = app.focused.clone();
    app.action("pane.split", json!({"pane": first, "dir": "right"}));
    app.force_dirty = true;
    app.sync();
    let second = app.focused.clone();
    let rows: Vec<Value> = [&first, &second]
        .iter()
        .map(|pane| {
            json!({"pane": pane, "workspace": app.workspace, "tab": app.tab,
                "host": "me@gpu-box.example", "saved_host": {"id": host, "label": "gpu-box"},
                "ended": {"reason": reason, "at_ms": AT, "at": "14:32", "host_id": host}})
        })
        .collect();
    app.panels
        .replace_pane_rows(panels::pane_rows(&json!({"rows": rows})));
    (app, host, first, second)
}

fn node_of(rows: &[(u64, String, bool)], words: &str, nth: usize) -> accesskit::NodeId {
    let found = rows.iter().filter(|r| r.1.starts_with(words)).nth(nth);
    accesskit::NodeId(found.unwrap_or_else(|| panic!("{words}: {rows:?}")).0)
}

/// A screen reader's button stands for its pane, its ending and its action, not for a place.
#[test]
fn a_card_button_read_before_the_cards_changed_is_that_cards_or_nothing() {
    let (mut app, _, first, _) = two_ended("refused");
    assert_eq!(app.views[0].pane, first);
    let rows = app.recovery_accessible().expect("cards").rows;
    let retry = node_of(&rows, "Retry, button", 0);
    // The tiles changed places: the button is still the first pane's.
    app.views.reverse();
    assert!(app.recovery_accessible_click(retry));
    assert_eq!(
        asked(&app),
        [("remote.reopen_session".to_owned(), json!({"pane": first}))]
    );
    // The card says something else now, or ended again: what was read does nothing.
    for change in ["reason", "time"] {
        let (mut app, host) = window();
        ended(&mut app, &host, "refused");
        let rows = app.recovery_accessible().expect("cards").rows;
        let (retry, close) = (
            node_of(&rows, "Retry, button", 0),
            node_of(&rows, "Close Pane, button", 0),
        );
        match change {
            "reason" => ended(&mut app, &host, "dropped"),
            _ => {
                let pane = app.focused.clone();
                set_row(
                    &mut app,
                    json!({"pane": pane, "saved_host": {"id": host, "label": "gpu-box"},
                        "ended": {"reason": "refused", "at_ms": AT + 1, "at": "14:33",
                            "host_id": host}}),
                );
            }
        }
        assert!(!app.recovery_accessible_click(retry), "{change}");
        if change == "time" {
            assert!(!app.recovery_accessible_click(close), "{change}");
        }
        assert!(asked(&app).is_empty(), "{change}: {:?}", asked(&app));
    }
}

#[test]
fn a_chip_read_before_the_tiles_changed_opens_its_own_pane_or_nothing() {
    let (mut app, _, first, _) = two_ended("refused");
    let rows = app.chip_rows();
    assert_eq!(rows.len(), 2);
    let rows = app.recovery_accessible().expect("cards").rows;
    let chip = node_of(&rows, "gpu-box, host menu", 0);
    app.views.reverse();
    assert!(app.recovery_accessible_click(chip));
    assert_eq!(app.chip_menu_pane(), Some(first.as_str()));
    app.chip_menu_close();
    app.panels.replace_pane_rows(Vec::new());
    assert!(!app.recovery_accessible_click(chip));
    assert!(!app.chip_menu_open());
}

/// A pane floated over the first one at `rect`, the first one focused and ended.
fn under_a_float(rect: [f64; 4]) -> (App, String) {
    let (mut app, host) = window();
    let pane = app.focused.clone();
    app.action("pane.split", json!({"pane": pane, "dir": "right"}));
    app.force_dirty = true;
    app.sync();
    let second = app.focused.clone();
    app.action("pane.float", json!({"pane": second}));
    app.action("pane.float_rect", json!({"pane": second, "rect": rect}));
    app.action("pane.focus", json!({"pane": pane}));
    app.refresh_layout();
    app.transition = None;
    app.force_dirty = true;
    app.sync();
    assert!(app.views.iter().any(|v| v.floating), "a floating pane");
    ended_on(&mut app, &pane, &host, "refused");
    (app, pane)
}

/// A card hidden under a floating pane takes no key, press or screen reader's press; one the
/// float leaves in sight stays, though the float overlaps its tile.
#[test]
fn a_hidden_card_takes_no_key_and_no_press() {
    let (app, pane) = under_a_float([0.0, 0.0, 1.0, 0.25]);
    let (_, at) = app
        .recovery_layout(&pane)
        .expect("in sight under the float");
    let button = at.buttons[0].1;
    let rows = app.recovery_accessible().expect("cards").rows;
    let retry = node_of(&rows, "Retry, button", 0);
    let mut scene = UiScene::default();
    app.recovery_draw_all(&mut scene, &app.geometry());
    assert!(scene.texts().iter().any(|t| t.text == "Retry"));

    let (mut covered, pane) = under_a_float([0.0, 0.4, 1.0, 0.6]);
    assert!(covered.recovery_layout(&pane).is_none());
    covered.announce("something else".into());
    covered.recovery_refresh();
    assert_eq!(
        covered.announcement_now(),
        "something else",
        "not said unseen"
    );
    enter(&mut covered);
    assert!(!covered.recovery_click(&pane, (button[0] + 2.0, button[1] + 2.0)));
    assert!(!covered.recovery_accessible_click(retry));
    assert!(
        covered
            .recovery_accessible()
            .is_none_or(|p| p.rows.iter().all(|r| !r.1.contains("button")))
    );
    let mut scene = UiScene::default();
    covered.recovery_draw_all(&mut scene, &covered.geometry());
    assert!(scene.texts().iter().all(|t| t.text != "Retry"));
    assert!(asked(&covered).is_empty(), "{:?}", asked(&covered));
}

/// Retry, Reconnect and Test Connection on the card save what is typed for the host first, or
/// start nothing.
#[test]
fn the_card_starts_nothing_over_an_unsaved_field() {
    use crate::app::cx::panel::fields::Field;
    for (reason, act) in [
        ("refused", Act::Retry),
        ("dropped", Act::Reconnect),
        ("no_answer", Act::Test),
    ] {
        let (mut app, host) = window();
        ended(&mut app, &host, reason);
        app.cx.panel.drafts.set(&host, Field::Port, "70000".into());
        if !card(&app).expect("card").words.acts.contains(&act) {
            continue;
        }
        press(&mut app, act);
        assert_eq!(reopens(&app), 0, "{act:?}: {:?}", asked(&app));
        assert_eq!(app.cx.card, None, "{act:?}");
        assert_eq!(app.overlay, Overlay::ConnectionsView, "{act:?}");
        assert!(app.cx.panel.drafts.of_host(&host), "{act:?}");
    }
}

/// With no path to copy, the card says nothing was copied.
#[test]
fn an_empty_known_hosts_path_is_said_not_to_have_been_copied() {
    let (mut app, host) = window();
    ended(&mut app, &host, "host_key_changed");
    press(&mut app, Act::CopyKnownHostsPath);
    assert!(app.recovery_answered("host.known_hosts_path", &json!({"path": ""})));
    assert!(app.notices.latest().is_some(), "nothing was said");
}

#[test]
fn on_a_full_screen_the_card_goes_to_the_top_of_the_pane() {
    let (mut app, host) = window();
    ended(&mut app, &host, "no_answer");
    let pane = app.focused.clone();
    let top = app.geometry().view(&app.views[0]).content[1];
    let at = |app: &App| app.recovery_layout(&pane).expect("card").1.card[1];
    assert!(at(&app) > top, "with room under the last line it stays low");
    let session = app.views[0].session.clone();
    app.rt
        .call(
            "session.type_text",
            json!({"session": session, "text": "\n".repeat(200)}),
        )
        .expect("filled");
    let end = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while at(&app) != top {
        assert!(
            std::time::Instant::now() < end,
            "the card stays over ssh's lines"
        );
        std::thread::sleep(std::time::Duration::from_millis(10));
        app.sync();
    }
}

#[path = "prompt_tests.rs"]
mod prompt;

#[path = "rules_recovery_tests.rs"]
mod rules_recovery;
