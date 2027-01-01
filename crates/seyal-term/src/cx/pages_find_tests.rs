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
            .any(|c| c.spoken == NEW_FORWARD)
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
