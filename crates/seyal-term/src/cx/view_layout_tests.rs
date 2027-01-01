//! How the view is laid out at a medium width: the host filter beside the pages, and the
//! import and export pages below them.

use super::*;

#[test]
fn medium_width_puts_the_host_filter_in_a_menu_and_the_pages_in_a_row() {
    let mut app = app_at(1100, stub(), manage());
    let frame = super::frame(&app);
    assert_eq!(frame.mode, Width::Medium);
    assert!(frame.rail.is_none() && frame.panel.is_some());
    assert!(spoken_rows(&app).contains(&"All Hosts, menu button".to_owned()));
    click_on(&mut app, &Hit::PageMenu, ModifiersState::empty());
    let spoken = spoken_rows(&app);
    assert!(spoken.contains(&"All Hosts, 5".to_owned()));
    // The menu filters hosts; the pages are the row above it, so they are not in the menu.
    assert!(!spoken.contains(&"Agent Access, 0".to_owned()));
    assert!(spoken.contains(&"Agent Access, tab".to_owned()));
    named(&mut app, NamedKey::ArrowDown);
    named(&mut app, NamedKey::ArrowDown);
    named(&mut app, NamedKey::Enter);
    assert_eq!(app.cx.view.page, Page::Favorites);
    assert!(spoken_rows(&app).contains(&"Favorites, menu button".to_owned()));
}

#[test]
fn a_medium_window_reserves_the_full_page_menu_height_before_the_page() {
    let mut app = app_at(900, stub(), manage());
    app.viewport_size = (900, 360);
    super::set_page(&mut app, Page::Favorites);
    let frame = super::frame(&app);
    assert_eq!(frame.mode, Width::Medium);
    let [_, top, _, height] = rail::head(&app, &frame).page_menu.expect("page menu");
    assert!(
        frame.page[1] >= top + height,
        "the page starts at {} inside a button that ends at {}",
        frame.page[1],
        top + height
    );
}

#[test]
fn ssh_config_page_titles_and_controls_start_below_the_medium_page_menu() {
    for (width, height) in [(900, 360), (1100, 650)] {
        let mut app = app_at(width, stub(), manage());
        app.viewport_size = (width, height);
        for import in [true, false] {
            let (title, close) = if import {
                cards::import::open_import(&mut app);
                ("Save hosts from your SSH config", cards::Ctl::Cancel)
            } else {
                cards::import::open_export(&mut app, Vec::new());
                ("Export as SSH Config", cards::Ctl::Done)
            };
            let frame = super::frame(&app);
            assert_eq!(frame.mode, Width::Medium);
            let [_, top, _, menu_height] = rail::head(&app, &frame).page_menu.expect("page menu");
            let bottom = top + menu_height;
            let mut scene = crate::app::gpu::UiScene::default();
            super::draw(&app, &mut scene, width as f32, height as f32);
            let texts = scene.texts();
            let heading = texts.iter().find(|text| text.text == title).expect(title);
            assert!(
                heading.rect[1] >= bottom,
                "{title} starts at {} inside a menu button ending at {bottom}",
                heading.rect[1]
            );
            let clip = heading.clip.expect("a clipped page");
            assert!(clip[1] >= bottom && clip[3] > 0.0, "{title}: {clip:?}");
            let close = cards::rect_of(&app, close).expect("closing control");
            assert!(close[1] >= bottom && close[1] + close[3] <= height as f32);
        }
    }
}

#[test]
fn compact_ssh_config_import_rows_and_footer_have_separate_space() {
    for width in [500, 900] {
        let mut app = app_at(width, stub(), manage());
        app.viewport_size = (width, 360);
        cards::import::open_import(&mut app);
        app.cx_answered(
            "host.import_ssh_config",
            &json!({
                "path": "/example/config",
                "dry_run": true,
                "skipped": [{"pattern": "*"}],
                "candidates": [{
                    "alias": "sample-alias",
                    "status": "new",
                    "effective": {"hostname": "example.invalid", "user": "ops", "port": 22}
                }]
            }),
        );
        let mut scene = crate::app::gpu::UiScene::default();
        super::draw(&app, &mut scene, width as f32, 360.0);
        let texts = scene.texts();
        let by_text = |word: &str| {
            texts
                .iter()
                .find(|text| text.text.contains(word))
                .unwrap_or_else(|| panic!("missing {word} at {width}×360"))
                .rect
        };
        let detail = by_text("ops@example.invalid");
        let wildcard = by_text("wildcard entry");
        let heading = by_text("Put them in group");
        let group = cards::rect_of(&app, cards::Ctl::Group).expect("group");
        let row = cards::rect_of(&app, cards::Ctl::Row(0)).expect("visible host row");
        assert!(
            detail[1] + detail[3] <= wildcard[1] || wildcard[1] + wildcard[3] <= detail[1],
            "detail overlaps the summary at {width}×360"
        );
        assert!(
            row[1] + row[3] <= wildcard[1] || wildcard[1] + wildcard[3] <= row[1],
            "row hit overlaps the summary at {width}×360"
        );
        assert!(
            wildcard[1] + wildcard[3] <= heading[1],
            "summary overlaps the group label at {width}×360"
        );
        assert!(
            wildcard[1] + wildcard[3] <= group[1],
            "summary overlaps the group control at {width}×360"
        );
        assert!(
            row[1] + row[3] <= heading[1],
            "row hit overlaps the group label at {width}×360"
        );
    }
}
