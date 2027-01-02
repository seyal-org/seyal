use super::*;

#[test]
fn only_top_tabs_keep_the_full_width_title_bar() {
    // The design system's title bar (`docs/design/design-system.md` §3).
    assert_eq!(scene::TITLE_HEIGHT, 54.0);
    let mut app = app_with_tabs(2);
    app.panels.tabs_titlebar = false;
    let toolbar = Toolbar::new(&app, 1200.0);
    // Controls live in the bar: nothing opens a workspace list from it.
    assert!(
        !(0..1200).any(|x| matches!(toolbar.hit([x as f32, 27.0]), Some(Tool::Sessions))),
        "the workspace dropdown is gone"
    );
    let geometry = app.geometry();
    assert_eq!(geometry.pane([0.0, 0.0, 1.0, 1.0]).card[1], 8.0);
    assert!(geometry.left_panel.unwrap()[1] > geometry.workspace[1]);
    // With the tabs in the sidebar the bar has none; in the title bar they are capsules in it.
    assert!(toolbar.tab_slots().is_empty());
    let titlebar = app_with_tabs(2);
    assert_eq!(titlebar.geometry().workspace[1], scene::TITLE_HEIGHT);
    assert_eq!(Toolbar::new(&titlebar, 1200.0).tab_slots().len(), 2);
    for (rect, _) in Toolbar::new(&titlebar, 1200.0).tab_slots() {
        assert!(rect[1] >= 0.0 && rect[1] + rect[3] <= scene::TITLE_HEIGHT);
    }
}

#[test]
fn a_title_bar_hairline_marks_the_edge_of_the_workspace_in_both_appearances() {
    let mut app = app_with_tabs(2);
    let width = 1200.0;
    let toolbar = Toolbar::new(&app, width);
    for dark in [false, true] {
        app.os_dark = dark;
        let colors = app.chrome_colors();
        assert_eq!(colors.dark, dark);
        let mut ui = UiScene::default();
        toolbar.draw(&mut ui, &app, width, colors);
        assert!(ui.shapes().iter().any(|shape| {
            shape.rect == [0.0, scene::TITLE_HEIGHT - 1.0, width, 1.0]
                && shape.fill == super::tokens::line(dark)
        }));
    }
}

#[test]
fn the_active_tab_has_a_close_button_and_inactive_ones_only_on_hover() {
    let app = app_with_tabs(3);
    let toolbar = Toolbar::new(&app, 1200.0);
    let slots = toolbar.tab_slots();
    assert_eq!(slots.len(), 3);
    let right_edge = |rect: Rect| [rect[0] + rect[2] - 15.0, rect[1] + rect[3] / 2.0];
    assert!(matches!(
        toolbar.hit(right_edge(slots[0].0)),
        Some(Tool::TabClose(id)) if id == "t0"
    ));
    assert!(matches!(
        toolbar.hit(right_edge(slots[1].0)),
        Some(Tool::Tab(id)) if id == "t1"
    ));
    // The new-tab button follows the last tab.
    let last = slots[2].0;
    assert!(matches!(
        toolbar.hit([last[0] + last[2] + 16.0, last[1] + last[3] / 2.0]),
        Some(Tool::NewTab)
    ));
}

#[test]
fn titlebar_tabs_grow_with_room_and_leave_the_new_tab_button_reachable() {
    let app = app_with_tabs(3);
    let widths = |bar: &Toolbar| {
        bar.tab_slots()
            .iter()
            .map(|(rect, _)| rect[2])
            .collect::<Vec<_>>()
    };
    let compact = Toolbar::new(&app, 780.0);
    let wide = Toolbar::new(&app, 1440.0);
    assert_eq!(compact.tab_slots().len(), 3);
    assert_eq!(wide.tab_slots().len(), 3);
    for (compact_width, wide_width) in widths(&compact).into_iter().zip(widths(&wide)) {
        assert!(wide_width > compact_width);
    }

    for pixels in (813..=1800).step_by(7) {
        let width = pixels as f32 / 1.25;
        let bar = Toolbar::new(&app, width);
        let add = bar.control_rect(&Tool::NewTab).expect("new tab fits");
        assert!(matches!(
            bar.hit([add[0] + add[2] / 2.0, add[1] + add[3] / 2.0]),
            Some(Tool::NewTab)
        ));
        let with_jump = Toolbar::build(&app, width, true);
        if with_jump.has_jump() && with_jump.strip().is_some_and(|strip| !strip.scrolls) {
            assert!(bar.has_jump(), "search and tabs fit at {width} pt");
        }
    }
}

#[test]
fn many_tabs_keep_a_minimum_width_and_overflow_into_a_list() {
    let app = app_with_tabs(40);
    let toolbar = Toolbar::new(&app, 900.0);
    let slots = toolbar.tab_slots();
    assert!(slots.len() < 40 && !slots.is_empty());
    // Every capsule holds its minimum along the strip; only an edge one is cut where it shows.
    let strip = toolbar.strip().expect("a strip");
    assert_eq!(strip.spans.len(), 40);
    assert!(
        strip
            .spans
            .iter()
            .all(|(_, w)| *w >= tabstrip::TAB_MIN_WIDTH - 0.01)
    );
    assert!(strip.max_offset() > 0.0, "the strip scrolls");
    // The "+" and "\u{22ef}" buttons follow the tray, outside it.
    let tray = toolbar.tray().expect("a tray");
    let more = toolbar.sessions_button().expect("the overflow button");
    assert!(more[0] >= tray[0] + tray[2], "outside the tray");
    let centre = |r: Rect| [r[0] + r[2] / 2.0, r[1] + r[3] / 2.0];
    assert!(matches!(toolbar.hit(centre(more)), Some(Tool::Sessions)));
    let add = (0..900)
        .map(|x| [x as f32, 27.0])
        .find(|p| matches!(toolbar.hit(*p), Some(Tool::NewTab)))
        .expect("the new-tab button");
    assert!(add[0] >= tray[0] + tray[2] && add[0] < more[0]);
}

#[test]
fn seven_tabs_fit_at_1180_in_content_sized_capsules_without_overflow() {
    // The widths a person sees: without the real font they are a wider estimate.
    let _ = crate::app::gpu::text_measure::install_system_ui_for_tests();
    let mut app = app_with_tabs(7);
    let names = [
        "dev",
        "agent",
        "a-much-longer-tab-name",
        "logs",
        "bench",
        "web",
        "deploy",
    ];
    let tabs: Vec<Value> = names
        .iter()
        .enumerate()
        .map(|(i, n)| {
            json!({"id":format!("t{i}"),"name":n,"name_is_custom":true,
                "root":{"pane":format!("p{i}")}})
        })
        .collect();
    app.last_layout = json!({"model":{"active_workspace":0,"workspaces":[{"id":"w1","name":"Work","tabs":tabs}],"panes":[]}});
    app.tab = "t2".into();
    let toolbar = Toolbar::new(&app, 1180.0);
    let slots = toolbar.tab_slots();
    assert_eq!(slots.len(), 7, "all seven fit");
    assert!(toolbar.sessions_button().is_none(), "no overflow button");
    let widths: Vec<f32> = slots.iter().map(|(r, _)| r[2]).collect();
    assert!(
        widths.iter().any(|w| (w - widths[0]).abs() > 1.0),
        "capsules follow their content, not one equal width: {widths:?}"
    );
    // The active capsule keeps room for its close button, and none is narrower than its minimum.
    assert!(widths[2] >= tabstrip::TAB_MIN_ACTIVE - 0.01);
    assert!(widths.iter().all(|w| *w >= tabstrip::TAB_MIN_WIDTH - 0.01));
}

#[test]
fn either_tab_placement_has_the_search_icon() {
    for titlebar in [true, false] {
        let mut app = app_with_tabs(3);
        app.panels.tabs_titlebar = titlebar;
        let width = 1180.0;
        let mut scene = UiScene::default();
        let toolbar = Toolbar::new(&app, width);
        assert!(toolbar.has_jump(), "titlebar={titlebar}");
        toolbar.draw(&mut scene, &app, width, app.chrome_colors());
        assert!(
            scene
                .texts()
                .iter()
                .all(|text| text.text != "Jump to anything")
        );
        assert!(
            scene.shapes().iter().any(|shape| {
                let search = toolbar.control_rect(&Tool::Jump).unwrap();
                scene::contains(search, [shape.rect[0], shape.rect[1]])
            }),
            "titlebar={titlebar}"
        );
    }
}
