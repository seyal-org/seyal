//! Find a forward, and Copy Address on an open one.

use super::*;
use crate::app::cx::pages::listed::NO_FORWARD_MATCH;

fn with_query(app: &mut App, query: &str) {
    app.cx.view.query = query.to_owned();
}

#[test]
fn the_forwards_page_has_a_search_and_a_host_tab_does_not() {
    assert_eq!(Page::Forwards.search_words(), Some("Find a forward"));
    let mut app = app();
    with_query(&mut app, "admin");
    let one = words(&tab(&mut app, "h1", Tab::Forwards));
    assert!(
        one.iter().any(|w| w.contains("Orders database")),
        "a host's own tab is not filtered: {one:?}"
    );
}

#[test]
fn the_search_keeps_the_forwards_that_match_and_their_hosts() {
    let mut app = app();
    let all = words(&page(&mut app, Page::Forwards));
    assert!(all.iter().any(|w| w.contains("Orders database")), "{all:?}");
    assert!(all.iter().any(|w| w.contains("Admin page")), "{all:?}");
    with_query(&mut app, "admin");
    let some = words(&page(&mut app, Page::Forwards));
    assert!(some.iter().any(|w| w.contains("Admin page")), "{some:?}");
    assert!(
        !some.iter().any(|w| w.contains("Orders database")),
        "{some:?}"
    );
    assert!(some.contains(&"orders-db, heading".to_owned()), "{some:?}");
    assert!(
        !some.contains(&"staging-web, heading".to_owned()),
        "{some:?}"
    );
    // Every word must be there, whatever the case.
    with_query(&mut app, "ORDERS metrics");
    let two = words(&page(&mut app, Page::Forwards));
    assert!(two.iter().any(|w| w.contains("Metrics")), "{two:?}");
    assert!(!two.iter().any(|w| w.contains("Admin page")), "{two:?}");
}

#[test]
fn a_search_that_finds_nothing_says_so_and_keeps_new_forward() {
    let mut app = app();
    with_query(&mut app, "no such thing");
    let lines = page(&mut app, Page::Forwards);
    let said = words(&lines);
    assert!(said.contains(&NO_FORWARD_MATCH.to_owned()), "{said:?}");
    assert!(
        lines
            .iter()
            .flat_map(|l| &l.controls)
            .any(|c| c.spoken == "Open")
    );
}

#[test]
fn copy_address_is_offered_on_an_open_local_forward_and_copies_it() {
    use crate::clipboard::{Clipboard, RealClipboard};
    let mut app = app();
    let _ = page(&mut app, Page::Forwards);
    let lines = page(&mut app, Page::Forwards);
    // The menu of the open forward (r1) and the one that is off (r2).
    let menu = |app: &mut App, spoken: &str| {
        press(app, &lines, spoken);
        let popup = app.cx.pages.0.borrow().popup.clone().expect("the menu");
        popup.items.iter().map(|i| i.0.clone()).collect::<Vec<_>>()
    };
    let open = menu(&mut app, "Forward actions: Orders database");
    assert_eq!(
        open,
        ["Edit", "Copy Address", "Open in Browser", "Remove Rule"]
    );
    let mut app = app_after_reset();
    let _ = page(&mut app, Page::Forwards);
    let lines = page(&mut app, Page::Forwards);
    let off = menu(&mut app, "Forward actions: Admin page");
    assert_eq!(off, ["Edit", "Remove Rule"]);
    run(&mut app, Cmd::CopyAddress(5432), AREA);
    assert_eq!(RealClipboard.get_text().unwrap(), "localhost:5432");
    let _ = lines;
}

fn app_after_reset() -> App {
    app()
}

#[test]
fn every_key_can_copy_its_public_half_and_the_agent_sentence_is_said() {
    let mut app = app();
    reads::keys_answered(&mut app, &key_list());
    let lines = page(&mut app, Page::Keys);
    let said = words(&lines);
    assert!(said[1].contains("Your key agent has it."), "{said:?}");
    assert!(
        said[2].contains("Your key agent does not have it."),
        "{said:?}"
    );
    // Only a key with no passphrase has the menu; the others have their own button.
    {
        let name = "legacy_rsa";
        let mut app = app_after_reset();
        reads::keys_answered(&mut app, &key_list());
        let lines = page(&mut app, Page::Keys);
        press(&mut app, &lines, &format!("Key actions: {name}"));
        let popup = app.cx.pages.0.borrow().popup.clone().expect("the menu");
        let items: Vec<&str> = popup.items.iter().map(|i| i.0.as_str()).collect();
        assert_eq!(items.last(), Some(&"Copy Public Key"), "{name}: {items:?}");
    }
}

#[test]
fn copy_public_key_never_opens_the_private_file_itself() {
    // The window asks Core for the public half by the key's file name; it holds no file handle.
    let src = include_str!("pages.rs");
    assert!(src.contains("app.copy_public_key(&file)"));
    assert!(!src.contains("File::open"));
}

#[test]
fn forwards_page_has_inline_port_host_address_and_open_controls() {
    let mut app = app();
    let lines = page(&mut app, Page::Forwards);
    let labels: Vec<_> = lines
        .iter()
        .flat_map(|l| &l.controls)
        .map(|c| c.spoken.as_str())
        .collect();
    for label in ["Remote port", "Server", "Local port", "Open"] {
        assert!(labels.contains(&label), "Missing {label}: {labels:?}");
    }
}

#[test]
fn a_passphrase_does_not_hide_the_copy_public_key_control() {
    let mut app = app();
    let mut reply = key_list();
    reply["keys"][0]["public_file"] = json!("/nowhere/.ssh/id_ed25519.pub");
    reply["keys"][0]["fingerprint"] = Value::Null;
    reads::keys_answered(&mut app, &reply);
    let lines = page(&mut app, Page::Keys);
    assert!(
        lines
            .iter()
            .flat_map(|l| &l.controls)
            .any(|c| c.spoken == "Copy Public Key")
    );
}

#[test]
fn inline_forward_saves_and_opens_from_the_page_in_both_directions() {
    for reverse in [false, true] {
        let mut app = app_with(stub().with("forward.rule_add", json!({"rule_id": "inline"})));
        app.overlay = Overlay::ConnectionsView;
        app.cx.view.page = Page::Forwards;
        let lines = page(&mut app, Page::Forwards);
        if reverse {
            press(
                &mut app,
                &lines,
                "The other way round: let the server use a port here",
            );
        }
        press(&mut app, &lines, "Server");
        key(&mut app, Page::Forwards, NamedKey::Enter);
        let lines = page(&mut app, Page::Forwards);
        let placed = paint::place(&lines, AREA, 0.0);
        let at = placed
            .iter()
            .zip(&lines)
            .find(|(_, l)| matches!(l.body, Body::InlineForward(..)))
            .unwrap()
            .0;
        for (slot, port) in [(0, "46379"), (2, "46380")] {
            let [x, y, w, h] = at.controls[slot];
            assert!(click(&mut app, Page::Forwards, [x + w * 0.5, y + h * 0.5]));
            assert!(text(&mut app, Page::Forwards, port));
        }
        press(&mut app, &lines, "Open");
        assert_eq!(app.overlay, Overlay::ConnectionsView);
        assert_eq!(app.cx.view.page, Page::Forwards);
        assert!(app.form.is_none());
        assert_eq!(
            asked(&app, "forward.rule_add"),
            [json!({
                "host_id":"h1", "kind": if reverse { "reverse" } else { "local" },
                "listen_port":46380, "target_port":46379,
            })]
        );
        assert!(launched(&app).contains(&(
            "forward.open".to_owned(),
            json!({"host_id":"h1","rule_id":"inline"})
        )));
    }
}

#[test]
fn key_details_list_four_servers_then_explain_an_unused_unverified_key() {
    let mut app = app();
    let mut reply = key_list();
    reply["keys"][0]["hosts"] = json!([
        {"label":"one"}, {"label":"two"}, {"label":"three"}, {"label":"four"}
    ]);
    reply["keys"][2]["public_file"] = Value::Null;
    reads::keys_answered(&mut app, &reply);
    let lines = page(&mut app, Page::Keys);
    assert!(words(&lines).contains(&"four".to_owned()));
    let placed = paint::place(&lines, [0.0, 0.0, 650.0, 600.0], 0.0);
    let detail = lines
        .iter()
        .position(|l| matches!(l.body, Body::KeyDetails(..)))
        .unwrap();
    assert!(placed[detail].rect[0] > placed[1].rect[0]);
    press(&mut app, &lines, "Select legacy_rsa");
    let unused = page(&mut app, Page::Keys);
    assert!(
        words(&unused).contains(&"No saved server\u{2019}s settings name this key.".to_owned())
    );
    assert!(
        words(&unused)
            .iter()
            .any(|w| w.starts_with("Copy unavailable."))
    );
    assert!(
        !unused
            .iter()
            .flat_map(|l| &l.controls)
            .any(|c| c.spoken == "Copy Public Key")
    );
}

#[test]
fn selecting_a_key_with_the_keyboard_focuses_its_own_copy_button() {
    let mut app = app();
    let mut reply = key_list();
    for (i, name) in ["id_ed25519", "deploy_ed25519"].into_iter().enumerate() {
        reply["keys"][i]["public_file"] = json!(format!("/nowhere/.ssh/{name}.pub"));
    }
    reads::keys_answered(&mut app, &reply);
    page(&mut app, Page::Keys);
    assert!(key(&mut app, Page::Keys, NamedKey::ArrowRight));
    assert!(key(&mut app, Page::Keys, NamedKey::Enter));
    assert_eq!(
        lit_key_command(&app),
        Some(Cmd::CopyPublicKey("/nowhere/.ssh/id_ed25519".into()))
    );
}

#[test]
fn focusing_the_header_search_leaves_an_empty_forwards_pages_port_field() {
    let mut app = app_with(stub().with("host.list", json!([host("h1", "db", "connected", 0)])));
    app.cx.view.page = Page::Forwards;
    let lines = page(&mut app, Page::Forwards);
    press(&mut app, &lines, "Remote port");
    assert!(text(&mut app, Page::Forwards, "443"));
    focus_search(&app);
    assert!(!text(&mut app, Page::Forwards, "db"));
    assert!(
        page(&mut app, Page::Forwards)
            .iter()
            .flat_map(|l| &l.controls)
            .any(|c| c.spoken == "Remote port: 443")
    );
}

#[test]
fn macos_tab_text_moves_focus_out_of_the_inline_port_editor() {
    let mut app = app_with(stub().with("host.list", json!([host("h1", "db", "connected", 0)])));
    let lines = page(&mut app, Page::Forwards);
    press(&mut app, &lines, "Remote port");
    assert!(text(&mut app, Page::Forwards, "443"));
    assert!(key_with_text(
        &mut app,
        Page::Forwards,
        &WinitKey::Named(NamedKey::Tab),
        Some("\t")
    ));
    assert!(!text(&mut app, Page::Forwards, "9"));
    assert!(key(&mut app, Page::Forwards, NamedKey::Enter));
    assert_eq!(
        app.cx.pages.0.borrow().popup.as_ref().unwrap().title,
        "Choose a server"
    );
}

#[test]
fn the_new_forward_form_scrolls_into_view_with_its_focused_field_in_a_small_window() {
    let hosts: Vec<Value> = (0..6)
        .map(|i| host(&format!("h{i}"), &format!("box-{i:02}"), "disconnected", 0))
        .collect();
    let mut app = app_with(stub().with("host.list", json!(hosts)));
    app.overlay = Overlay::ConnectionsView;
    app.cx.view.page = Page::Forwards;
    let small: UiRect = [100.0, 90.0, 520.0, 200.0];
    app.cx.pages.0.borrow_mut().area = small;
    page(&mut app, Page::Forwards);
    let scope = Scope::Page(Page::Forwards);
    let fits = |app: &App| {
        let lines = lines(app, &scope);
        let state = app.cx.pages.0.borrow();
        let placed = paint::place(&lines, state.area, state.scroll);
        let at = placed
            .iter()
            .zip(&lines)
            .find(|(_, l)| matches!(l.body, Body::InlineForward(..)))
            .unwrap()
            .0
            .controls[0];
        (
            at[1],
            at[1] + at[3],
            state.area[1],
            state.area[1] + state.area[3],
        )
    };
    let (top, _, _, area_bottom) = fits(&app);
    assert!(
        top > area_bottom,
        "the form starts below the window: {top} vs {area_bottom}"
    );
    crate::app::cx::pages::scrolling::go(&mut app, &scope, |c| {
        c.cmd == Cmd::InlineForward(crate::app::cx::pages::inline::Part::Port(false))
    });
    let (top, bottom, area_top, area_bottom) = fits(&app);
    assert!(
        top >= area_top && bottom <= area_bottom,
        "the port field is in view: {top}..{bottom} in {area_top}..{area_bottom}"
    );
}
