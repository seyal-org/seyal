//! The Overview tab: the first thing a host shows, with the same actions as its header.

use serde_json::json;
use winit::keyboard::NamedKey;

use super::*;

/// The view with host `id` selected, on the tab it opens on.
fn fresh(id: &str) -> App {
    let mut app = opened_with(stub());
    select_host(&mut app, id);
    app
}

#[test]
fn a_host_opens_on_its_overview_and_settings_is_the_last_tab() {
    let app = fresh("h1");
    let spoken = spoken_rows(&app);
    for want in [
        "Overview, tab, 1 of 5, selected",
        "Forwards, tab, 2 of 5",
        "Activity, tab, 3 of 5",
        "Agents, tab, 4 of 5",
        "Settings, tab, 5 of 5",
    ] {
        assert!(spoken.contains(&want.to_owned()), "{want}: {spoken:#?}");
    }
    // The fields are not on the first tab.
    assert!(
        !spoken.iter().any(|r| r.starts_with("Address, ")),
        "{spoken:#?}"
    );
    assert!(
        spoken.iter().any(|r| r.starts_with("New Pane ")),
        "{spoken:#?}"
    );
    assert!(
        spoken.iter().any(|r| r.starts_with("New Split ")),
        "{spoken:#?}"
    );
    assert!(spoken.contains(&"No pane is open on this server.".to_owned()));
}

#[test]
fn the_tab_row_names_the_overview_and_settings_as_first_and_last() {
    let mut app = fresh("h1");
    let drawn = drawn(&app);
    assert!(says_all(
        &drawn,
        &["Overview", "Forwards", "Activity", "Agents", "Settings"]
    ));
    // The arrow keys walk the row to the end and the fields show there.
    press(&mut app, Stop::Tabs);
    for _ in 0..4 {
        named(&mut app, NamedKey::ArrowRight);
    }
    assert!(spoken_rows(&app).iter().any(|r| r.starts_with("Address, ")));
}

fn says_all(drawn: &[String], words: &[&str]) -> bool {
    words.iter().all(|w| drawn.iter().any(|t| t == w))
}

#[test]
fn return_opens_a_pane_and_option_return_splits_from_the_overview() {
    let mut app = fresh("h1");
    press(&mut app, Stop::NewPane);
    assert_eq!(
        sent_named(&app, "remote.open_session")[0]["host_id"],
        json!("h1")
    );
    let mut app = fresh("h1");
    press(&mut app, Stop::NewSplit);
    assert_eq!(
        sent_named(&app, "remote.open_session")[0]["placement"],
        json!("split")
    );
    // Option-Return from the tab itself.
    let mut app = fresh("h1");
    app.cx.panel.stop = Stop::NewPane;
    press_key(
        &mut app,
        ModifiersState::ALT,
        winit::keyboard::Key::Named(NamedKey::Enter),
        None,
    );
    assert_eq!(
        sent_named(&app, "remote.open_session")[0]["placement"],
        json!("split")
    );
}

#[test]
fn copy_files_needs_an_open_pane_and_says_so() {
    let mut app = fresh("h1");
    press(&mut app, Stop::CopyFiles);
    assert!(app.overlay == Overlay::ConnectionsView);
    assert!(app.form.is_none());
    let spoken = spoken_rows(&app);
    assert!(
        spoken.contains(&"Copy Files\u{2026}, dimmed, Open a pane on this host first".to_owned()),
        "{spoken:#?}"
    );
}

#[test]
fn an_open_host_names_its_panes_its_forwards_and_its_agents() {
    let mut app = fresh("h1");
    give_pane(&mut app, "h1", "orders-db");
    let spoken = spoken_rows(&app);
    assert!(
        spoken.iter().any(|r| r.starts_with("Go to Pane ")),
        "{spoken:#?}"
    );
    assert!(spoken.contains(&"1 pane open".to_owned()), "{spoken:#?}");
    assert!(
        spoken.contains(&"No forwards are on.".to_owned()),
        "{spoken:#?}"
    );
    assert!(
        spoken.contains(&"No agent has access.".to_owned()),
        "{spoken:#?}"
    );
    assert!(
        spoken
            .iter()
            .any(|r| r.starts_with("Copy Files") && r.ends_with(", button")),
        "{spoken:#?}"
    );
}

#[test]
fn a_protected_host_says_what_seyal_asks_first_and_another_says_nothing() {
    let said = |id: &str| {
        spoken_rows(&fresh(id))
            .iter()
            .any(|r| r.contains("protected server"))
    };
    assert!(said("h1"));
    assert!(!said("h3"));
}

#[test]
fn a_request_for_the_details_tab_shows_the_settings() {
    let mut app = opened_with(stub());
    app.cx_close();
    let mut show = manage();
    show.tab = Some("details".into());
    app.cx_show(show);
    select_host(&mut app, "h1");
    assert_eq!(app.cx.panel.tab, super::super::SETTINGS);
}

#[test]
fn settings_is_whole_in_the_tab_row_of_a_narrow_panel() {
    for width in [440, 600, 760, 1100] {
        let mut app = app_at(width, stub(), manage());
        select_host(&mut app, "h1");
        let mut scene = crate::app::gpu::UiScene::default();
        let size = app.geometry().viewport;
        crate::app::cx::view::draw(&app, &mut scene, size[2], size[3]);
        for word in ["Overview", "Settings"] {
            let text = scene
                .texts()
                .into_iter()
                .find(|t| t.text == word && t.size < 13.0);
            let text = text.unwrap_or_else(|| panic!("{width}: no {word}"));
            let need =
                crate::app::kit::text_width_w(word, text.size, crate::app::kit::Weight::Medium);
            assert!(
                text.rect[2] >= need,
                "{width}: {word} has {} for {need}",
                text.rect[2]
            );
        }
    }
}

#[test]
fn the_compact_host_header_keeps_its_title_and_primary_label() {
    let mut app = fresh("h1");
    app.viewport_size = (760, 560);
    let (host, _) = super::super::shown(&app).expect("host");
    let mut scene = crate::app::gpu::UiScene::default();
    let size = app.geometry().viewport;
    crate::app::cx::view::draw(&app, &mut scene, size[2], size[3]);
    let [x, y, w, h] = draw::rect_of(&app, Stop::Primary).expect("primary");
    assert!(
        scene.texts().iter().any(|t| {
            t.rect[0] >= x
                && t.rect[0] < x + w
                && t.rect[1] >= y
                && t.rect[1] < y + h
                && t.text.starts_with(super::super::CONNECT)
        }),
        "primary label must be drawn in the header"
    );
    assert!(
        scene
            .texts()
            .iter()
            .any(|t| t.text == host.label && t.size == 16.0)
    );
}
