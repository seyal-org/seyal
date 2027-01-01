use super::*;
use crate::app::appearance::Appearance;

fn colors(dark: bool) -> ChromeColors {
    Appearance::default().colors(dark, false)
}

#[test]
fn reported_state_marks_have_distinct_greyscale_shapes_at_every_size() {
    for size in [
        MarkSize::List,
        MarkSize::Tab,
        MarkSize::Rail,
        MarkSize::Pane,
        MarkSize::Menu,
    ] {
        let signatures: Vec<_> = [
            Status::AwaitingInput,
            Status::Failed,
            Status::OnHold,
            Status::Working,
            Status::Waiting,
            Status::Completed,
            Status::Lost,
        ]
        .into_iter()
        .map(|status| {
            let mut scene = UiScene::default();
            state_mark(&mut scene, [12.0, 12.0], status, size, colors(true));
            (
                scene
                    .shapes()
                    .iter()
                    .map(|s| (s.rect, s.border_width, s.radii, s.fill[3]))
                    .collect::<Vec<_>>(),
                scene
                    .texts()
                    .iter()
                    .map(|t| t.text.clone())
                    .collect::<Vec<_>>(),
            )
        })
        .collect();
        for first in 0..signatures.len() {
            for second in first + 1..signatures.len() {
                assert_ne!(
                    signatures[first], signatures[second],
                    "{size:?} {first} {second}"
                );
            }
        }
    }
}

#[test]
fn missing_report_draws_no_mark_or_unknown_word() {
    let mut scene = UiScene::default();
    state_mark_option(
        &mut scene,
        [12.0, 12.0],
        None,
        MarkSize::List,
        colors(false),
    );
    assert!(scene.shapes().is_empty() && scene.texts().is_empty());
}

#[test]
fn only_reported_agent_states_draw_a_mark() {
    for status in [
        Status::Idle,
        Status::Stale,
        Status::Background(None),
        Status::Background(Some(3)),
        Status::Running,
        Status::Exited,
        Status::Succeeded,
    ] {
        let mut scene = UiScene::default();
        state_mark(
            &mut scene,
            [12.0, 12.0],
            status,
            MarkSize::Tab,
            colors(true),
        );
        assert!(
            scene.shapes().is_empty(),
            "{status:?} is not an agent report"
        );
    }
}

#[test]
fn working_has_a_smooth_open_arc_and_waiting_has_two_clock_hands() {
    let mut scene = UiScene::default();
    state_mark(
        &mut scene,
        [12.0, 12.0],
        Status::Working,
        MarkSize::Tab,
        colors(true),
    );
    assert!(
        scene.shapes().len() >= 16,
        "the arc needs enough samples for 1x"
    );
    assert!(scene.shapes().iter().all(|s| s.segment.is_some()));
    let mut clock = UiScene::default();
    state_mark(
        &mut clock,
        [12.0, 12.0],
        Status::Waiting,
        MarkSize::Tab,
        colors(true),
    );
    assert_eq!(clock.shapes().len(), 3);
    assert!(clock.shapes()[0].border_width.is_some());
}

/// Opt-in actual renderer captures: each size puts all seven marks beside their names.
#[test]
#[ignore = "writes mark comparison captures to SEYAL_P05_CAPTURES"]
fn capture_seven_marks_at_each_size_and_scale() {
    use crate::app::gpu::create_headless;
    use seyal_protocol::screen::Screen;

    let output = std::path::PathBuf::from(
        std::env::var_os("SEYAL_P05_CAPTURES").expect("name a capture directory"),
    );
    std::fs::create_dir_all(&output).unwrap();
    let (mut painter, adapter, hardware) = match pollster::block_on(create_headless()) {
        Ok(gpu) => gpu,
        Err(error) => {
            crate::test_support::skipped(&format!("P05 mark capture GPU: {error}"));
            return;
        }
    };
    eprintln!(
        "P05 capture adapter: {} ({:?}, hardware={hardware})",
        adapter.name, adapter.device_type
    );
    let states = [
        ("Needs you", Status::AwaitingInput),
        ("Failed", Status::Failed),
        ("On hold", Status::OnHold),
        ("Working", Status::Working),
        ("Waiting", Status::Waiting),
        ("Done", Status::Completed),
        ("Lost", Status::Lost),
    ];
    let sizes = [
        MarkSize::List,
        MarkSize::Tab,
        MarkSize::Rail,
        MarkSize::Pane,
        MarkSize::Menu,
    ];
    for scale in [1_u32, 2] {
        let px = (840 * scale, 110 * scale);
        painter.resize(px.0, px.1, scale as f32, 80, 24);
        for dark in [true, false] {
            let colors = colors(dark);
            for (index, size) in sizes.iter().enumerate() {
                let mut scene = UiScene::default();
                scene.shape(UiShape {
                    rect: [0.0, 0.0, 840.0, 110.0],
                    fill: colors.canvas,
                    ..Default::default()
                });
                for (n, (name, status)) in states.iter().enumerate() {
                    let x = 25.0 + n as f32 * 118.0;
                    state_mark(&mut scene, [x, 47.0], *status, *size, colors);
                    scene.text(UiText {
                        rect: [x - 16.0, 62.0, 108.0, 26.0],
                        text: (*name).into(),
                        size: 12.0,
                        color: colors.text,
                        ..Default::default()
                    });
                }
                painter.set_ui(&scene, scale as f32);
                let rgba = painter.render_rgba(px, &Screen::default()).unwrap();
                for grey in [false, true] {
                    let path = output.join(format!(
                        "marks-{}-{}-{scale}x-{}.png",
                        if dark { "dark" } else { "light" },
                        if grey { "grey" } else { "color" },
                        index
                    ));
                    let file = std::fs::File::create(path).unwrap();
                    let mut encoder = png::Encoder::new(file, px.0, px.1);
                    encoder.set_color(png::ColorType::Rgb);
                    encoder.set_depth(png::BitDepth::Eight);
                    let mut writer = encoder.write_header().unwrap();
                    let rgb: Vec<u8> = rgba
                        .as_chunks::<4>()
                        .0
                        .iter()
                        .flat_map(|pixel| {
                            let gray = (0.2126 * f32::from(pixel[0])
                                + 0.7152 * f32::from(pixel[1])
                                + 0.0722 * f32::from(pixel[2]))
                            .round() as u8;
                            if grey {
                                [gray; 3]
                            } else {
                                [pixel[0], pixel[1], pixel[2]]
                            }
                        })
                        .collect();
                    writer.write_image_data(&rgb).unwrap();
                }
            }
        }
    }
}

#[test]
fn menu_row_keeps_the_state_shape_and_end_cuts_the_long_title() {
    let mut scene = UiScene::default();
    let title = "Implement the refund endpoint with validation";
    let mut row = RowSpec::new(title);
    row.status = Some(Status::Failed);
    menu_row(
        &mut scene,
        [0.0, 0.0, 110.0, ROW_MENU],
        &row,
        RowState::Normal,
        colors(false),
    );
    assert!(scene.shapes().len() >= 2);
    assert!(!scene.texts().iter().any(|t| t.text == "Failed"));
    let drawn = scene.texts().into_iter().find(|t| t.text == title).unwrap();
    assert!(!drawn.ellipsize_middle);
    assert!(drawn.rect[2] <= 110.0);
}

#[test]
fn shared_state_row_reserves_mark_only_when_reported() {
    for dark in [false, true] {
        let rect = [12.0, 4.0, 110.0, 18.0];
        let mut plain = UiScene::default();
        let plain_width = state_row(
            &mut plain,
            rect,
            "Implement the refund endpoint with validation",
            None,
            13.0,
            false,
            colors(dark),
        );
        let mut reported = UiScene::default();
        let marked_width = state_row(
            &mut reported,
            rect,
            "Implement the refund endpoint with validation",
            Some(Status::Failed),
            13.0,
            false,
            colors(dark),
        );
        assert_eq!(plain_width, rect[2]);
        assert!(marked_width < plain_width);
        assert!(plain.shapes().is_empty());
        assert!(!reported.shapes().is_empty());
        assert_eq!(reported.texts().len(), 1);
        assert!(!reported.texts()[0].ellipsize_middle);
    }
}

#[test]
fn real_length_folder_and_branch_keep_both_ends_in_the_middle_cut() {
    for text in [
        "~/work/payments-platform/checkout-service",
        "feature/PAY-4821-implement-partial-refunds",
    ] {
        let cut = fit_middle(text, 12.0, Weight::Regular, 180.0);
        assert!(cut.contains('…'), "{cut}");
        assert!(cut.starts_with(text.chars().next().unwrap()), "{cut}");
        assert!(
            cut.ends_with(if text.starts_with('~') {
                "checkout-service"
            } else {
                "refunds"
            }),
            "{cut}"
        );
        assert!(text_width_w(&cut, 12.0, Weight::Regular) <= 180.0);
    }
}

#[test]
fn reference_titles_cut_at_whole_words_and_paths_in_the_middle() {
    let title = "Implement the refund endpoint with validation";
    for width in [110.0, 180.0, 220.0] {
        let shown = fit_title(title, 13.0, Weight::Medium, width);
        assert!(shown.ends_with('…'));
        assert!(text_width_w(&shown, 13.0, Weight::Medium) <= width);
        if width >= 180.0 {
            assert!(title.starts_with(shown.trim_end_matches('…')));
            assert!(
                title[shown.trim_end_matches('…').len()..].starts_with(' '),
                "cut must follow a whole word: {shown}"
            );
        }
    }
    for path in [
        "~/work/payments-platform/checkout-service",
        "feature/PAY-4821-implement-partial-refunds",
    ] {
        let shown = fit_middle(path, 12.0, Weight::Regular, 180.0);
        assert!(
            shown.contains('…')
                && shown.ends_with(if path.starts_with('~') {
                    "checkout-service"
                } else {
                    "refunds"
                })
        );
    }
    for word in [
        "Needs you",
        "Failed",
        "On hold",
        "Working",
        "Waiting",
        "Done",
        "Lost",
    ] {
        let width = text_width_w(word, 10.5, Weight::Semibold);
        assert_eq!(fit_title(word, 10.5, Weight::Semibold, width), word);
    }
}

#[test]
fn agent_state_drawing_is_delegated_to_the_kit() {
    // Connection's connected/lost symbols are transport state, not agent lifecycle. The
    // process chips' Run dot is similarly an ordinary program indicator, not an agent state.
    for (surface, source, shared) in [
        (
            "pane chip",
            include_str!("chrome/status.rs"),
            "kit::state_mark(",
        ),
        (
            "tab capsule",
            include_str!("chrome/toolbar.rs"),
            "kit::trailing_tab_mark(",
        ),
        (
            "workspace",
            include_str!("panels/draw.rs"),
            "kit::state_mark(",
        ),
        (
            "task chip",
            include_str!("panels/right.rs"),
            "kit::state_mark(",
        ),
        (
            "process tile",
            include_str!("process_tile.rs"),
            "kit::state_mark(",
        ),
        ("menu", include_str!("kit.rs"), "state_mark_ink("),
    ] {
        assert!(
            source.contains(shared),
            "{surface} must use the shared mark"
        );
    }
    let task = include_str!("panels/right.rs");
    assert!(
        !task.contains("rect: [rect[0] + 7.0, mid_y - 3.0, 6.0, 6.0],\n        fill: ink,"),
        "a task chip must not draw the retired state dot"
    );
}

fn contains(outer: UiRect, inner: UiRect) -> bool {
    inner[0] >= outer[0] - 0.01
        && inner[1] >= outer[1] - 0.01
        && inner[0] + inner[2] <= outer[0] + outer[2] + 0.01
        && inner[1] + inner[3] <= outer[1] + outer[3] + 0.01
}

#[test]
fn a_cap_on_the_lens_is_a_faint_veil_with_white_text() {
    for dark in [false, true] {
        let colors = colors(dark);
        let mut scene = UiScene::default();
        let row = [0.0, 0.0, 300.0, 34.0];
        let spec = RowSpec::new("Open");
        menu_row(&mut scene, row, &spec, RowState::Selected, colors);
        let lens = scene.shapes()[0].clone();
        assert_eq!(lens.fill[..3], tokens::on_fill(colors.accent).0[..3]);
        let width = keycap(
            &mut scene,
            200.0,
            17.0,
            "\u{21e7}\u{2318}P",
            CapSurface::OnPrimary,
            colors,
        );
        assert!(width >= CAP_HEIGHT);
        let cap = scene.shapes().last().copied().unwrap().clone();
        assert!(cap.fill[3] < 80, "{:?}", cap.fill);
        assert_eq!(scene.texts().last().unwrap().color, tokens::ON_LENS);
        assert_eq!(cap.rect[3], CAP_HEIGHT);
    }
}

#[test]
fn a_plain_cap_uses_the_tray_fill_and_secondary_text() {
    let colors = colors(false);
    let mut scene = UiScene::default();
    keycap(&mut scene, 0.0, 10.0, "esc", CapSurface::Plain, colors);
    assert_eq!(scene.shapes()[0].fill, tokens::tray(false));
    assert_eq!(scene.texts()[0].color, tokens::text_on_tray(false));
}

#[test]
fn hint_text_on_the_lens_is_muted_white_and_otherwise_tertiary() {
    let colors = colors(false);
    let mut scene = UiScene::default();
    hint_text(
        &mut scene,
        [0.0, 0.0, 60.0, 34.0],
        "\u{2318}1",
        true,
        colors,
    );
    hint_text(
        &mut scene,
        [0.0, 0.0, 60.0, 34.0],
        "\u{2318}1",
        false,
        colors,
    );
    let texts = scene.texts();
    assert_eq!(texts[0].color, tokens::ON_LENS_MUTED);
    assert_eq!(texts[1].color, tokens::text_tertiary(false));
    assert!(texts[0].align_right && scene.shapes().is_empty());
}

#[test]
fn a_row_on_the_lens_draws_its_content_in_lens_ink_and_a_destructive_lens_is_danger() {
    let colors = colors(false);
    let mut scene = UiScene::default();
    let mut spec = RowSpec::new("Delete");
    spec.subtitle = Some("forever");
    spec.hint = Some("\u{232b}");
    spec.destructive = true;
    let ink = menu_row(
        &mut scene,
        [0.0, 0.0, 300.0, 34.0],
        &spec,
        RowState::Selected,
        colors,
    );
    assert_eq!(
        scene.shapes()[0].fill[..3],
        tokens::on_fill(colors.danger_fill).0[..3]
    );
    assert_eq!(ink.title, tokens::ON_LENS);
    let texts = scene.texts();
    assert_eq!(texts[0].color, tokens::ON_LENS_MUTED, "hint");
    assert_eq!(texts[1].color, tokens::ON_LENS, "title");
    assert_eq!(texts[2].color, tokens::ON_LENS_MUTED, "subtitle");
    let mut plain = UiScene::default();
    menu_row(
        &mut plain,
        [0.0, 0.0, 300.0, 34.0],
        &spec,
        RowState::Normal,
        colors,
    );
    assert!(plain.shapes().is_empty(), "no hover wash and no lens");
    let mut off = UiScene::default();
    let ink = menu_row(
        &mut off,
        [0.0, 0.0, 300.0, 34.0],
        &spec,
        RowState::Disabled,
        colors,
    );
    assert_eq!(ink.title, tokens::text_tertiary(false));
}

#[test]
fn a_two_line_row_carries_a_tile_a_detail_line_and_a_check_column() {
    let colors = colors(false);
    let mut scene = UiScene::default();
    let mut spec = RowSpec::new("build");
    spec.detail = Some("~/code/seyal \u{b7} cargo");
    spec.leading = Leading::Tile(TileKind::Process(Some("cargo")));
    menu_row(
        &mut scene,
        [0.0, 0.0, 340.0, ROW_TWO_LINE],
        &spec,
        RowState::Normal,
        colors,
    );
    assert_eq!(scene.shapes()[0].rect[2], 20.0, "a 20 pt tile on two lines");
    let marks_and_labels = scene.texts();
    assert_eq!(
        marks_and_labels[0].process_mark,
        Some('\u{e001}'),
        "Cargo uses a bundled logomark"
    );
    let texts: Vec<&str> = marks_and_labels[1..]
        .iter()
        .map(|text| text.text.as_str())
        .collect();
    assert_eq!(texts, ["build", "~/code/seyal \u{b7} cargo"]);
}

#[test]
fn a_rule_is_a_one_point_line_inset_ten() {
    let colors = colors(true);
    let mut scene = UiScene::default();
    let used = menu_rule(&mut scene, 6.0, 100.0, 200.0, colors);
    assert_eq!(used, RULE_HEIGHT);
    let line = scene.shapes()[0];
    assert_eq!(
        (line.rect[0], line.rect[1], line.rect[2], line.rect[3]),
        (16.0, 106.0, 180.0, 1.0)
    );
    assert_eq!(line.fill, tokens::line(true));
}

#[test]
fn the_popover_surface_is_opaque_ringed_and_floating() {
    for dark in [false, true] {
        let colors = colors(dark);
        let mut scene = UiScene::default();
        popover_surface(&mut scene, [0.0, 0.0, 200.0, 100.0], Radius::Dialog, colors);
        let s = scene.shapes()[0];
        assert_eq!(s.fill[3], 255);
        assert_eq!(s.radii, [18.0; 4]);
        assert_eq!(s.border_width, Some(0.5));
        assert_eq!(s.shadows, tokens::elevation(Elevation::Floating, dark));
        assert_eq!(Radius::Popover.points(), 16.0);
        assert_eq!(Radius::HoverCard.points(), 14.0);
    }
}

#[test]
fn a_primary_button_is_a_gradient_with_a_highlight_and_a_destructive_one_uses_danger() {
    let colors = colors(false);
    let rect = [10.0, 10.0, 90.0, BUTTON_HEIGHT];
    let mut scene = UiScene::default();
    pill_button(
        &mut scene,
        rect,
        "Jump",
        ButtonKind::Primary,
        ButtonState::default(),
        Some("\u{2318}J"),
        colors,
    );
    let primary = scene.shapes()[0];
    assert_eq!(
        primary.fill_end.map(|c| c[..3].to_vec()),
        Some(tokens::on_fill(colors.accent).1[..3].to_vec())
    );
    assert!(primary.highlight[3] > 0 && primary.shadows[0].color[3] > 0);
    assert_ne!(primary.fill, primary.fill_end.unwrap());
    let cap = scene.shapes()[1];
    assert_eq!(cap.fill, tokens::ON_ACCENT_CAP, "an OnPrimary cap");
    let mut scene = UiScene::default();
    pill_button(
        &mut scene,
        rect,
        "Quit",
        ButtonKind::Destructive,
        ButtonState::default(),
        None,
        colors,
    );
    let danger = scene.shapes()[0];
    assert_eq!(
        danger.fill_end.map(|c| c[..3].to_vec()),
        Some(tokens::on_fill(colors.danger_fill).1[..3].to_vec())
    );
    assert_eq!(danger.shadows[0].color[3], 0, "no glow");
    let mut scene = UiScene::default();
    pill_button(
        &mut scene,
        rect,
        "Cancel",
        ButtonKind::Secondary,
        ButtonState::default(),
        None,
        colors,
    );
    assert_eq!(scene.shapes()[0].fill, tokens::tray(false));
    assert_eq!(scene.texts()[0].color, colors.text);
    let mut scene = UiScene::default();
    pill_button(
        &mut scene,
        rect,
        "Change",
        ButtonKind::Plain,
        ButtonState::default(),
        None,
        colors,
    );
    assert!(scene.shapes().is_empty());
    assert_eq!(
        scene.texts()[0].color,
        tokens::accent_ink(colors.accent, colors.dark)
    );
}

#[test]
fn the_focus_ring_sits_outside_the_button_in_the_accent() {
    let colors = colors(false);
    let rect = [10.0, 10.0, 90.0, BUTTON_HEIGHT];
    let mut scene = UiScene::default();
    let state = ButtonState {
        focused: true,
        ..ButtonState::default()
    };
    pill_button(
        &mut scene,
        rect,
        "OK",
        ButtonKind::Secondary,
        state,
        None,
        colors,
    );
    let ring = scene.shapes().last().copied().unwrap();
    assert_eq!(ring.border, colors.accent);
    assert_eq!(ring.border_width, Some(2.0));
    assert_eq!(ring.rect, [6.0, 6.0, 98.0, 38.0]);
    assert!(contains(ring.rect, rect) && !contains(rect, ring.rect));
    assert_eq!(ring.fill[3], 0);
}

#[test]
fn a_pressed_button_shrinks_to_96_percent_and_a_hot_one_gets_a_wash() {
    let colors = colors(false);
    let rect = [0.0, 0.0, 100.0, 30.0];
    let mut scene = UiScene::default();
    let state = ButtonState {
        pressed: true,
        ..ButtonState::default()
    };
    pill_button(
        &mut scene,
        rect,
        "OK",
        ButtonKind::Primary,
        state,
        None,
        colors,
    );
    let drawn = scene.shapes()[0].rect;
    assert!((drawn[2] - 96.0).abs() < 0.01 && (drawn[3] - 28.8).abs() < 0.01);
    let mut hot = UiScene::default();
    let state = ButtonState {
        hot: true,
        ..ButtonState::default()
    };
    pill_button(
        &mut hot,
        rect,
        "OK",
        ButtonKind::Primary,
        state,
        None,
        colors,
    );
    assert_eq!(hot.shapes()[1].fill, [0, 0, 0, 18]);
}

#[test]
fn segmented_returns_equal_rects_inside_the_tray_with_the_selected_one_raised() {
    let colors = colors(false);
    let tray = [10.0, 10.0, 300.0, 32.0];
    let mut scene = UiScene::default();
    let items = segmented(
        &mut scene,
        tray,
        &["Changes", "Files", "Activity"],
        1,
        SegSize::Standard,
        colors,
    );
    assert_eq!(items.len(), 3);
    for item in &items {
        assert!(contains(tray, *item));
        assert!((item[2] - items[0][2]).abs() < 0.01);
    }
    assert!((items[0][2] - 98.667).abs() < 0.01);
    let shapes = scene.shapes();
    assert_eq!(shapes[0].fill, tokens::tray(false));
    assert_eq!(shapes.len(), 2, "tray and one raised item");
    assert_eq!(shapes[1].rect, items[1]);
    assert_eq!(shapes[1].radii, [7.0; 4]);
    let texts = scene.texts();
    assert!(texts[1].medium && texts[1].color == colors.text);
    assert_eq!(texts[0].color, tokens::text_on_tray(false));
}

#[test]
fn scroll_affordance_is_silent_without_overflow_and_fades_only_where_rows_hide() {
    let colors = colors(false);
    let view = [0.0, 0.0, 300.0, 200.0];
    let surface = [255, 255, 255, 255];
    let mut scene = UiScene::default();
    scroll_affordance(&mut scene, view, 0, 5, 5, surface, colors);
    assert!(scene.shapes().is_empty(), "no thumb when everything fits");
    let mut top = UiScene::default();
    scroll_affordance(&mut top, view, 0, 5, 20, surface, colors);
    let shapes = top.shapes();
    assert_eq!(shapes.len(), 2, "a bottom fade and a thumb");
    assert_eq!(
        shapes[0].rect[1],
        200.0 - FADE_HEIGHT,
        "the fade is at the bottom"
    );
    assert_eq!(shapes[1].rect[2], THUMB_WIDTH);
    assert_eq!(shapes[1].rect[1], 0.0, "the thumb rests at the top");
    let mut middle = UiScene::default();
    scroll_affordance(&mut middle, view, 5, 5, 20, surface, colors);
    let shapes = middle.shapes();
    assert_eq!(shapes.len(), 3);
    assert_eq!(shapes[0].rect[1], 0.0);
    assert_eq!(shapes[0].fill[3], 255);
    assert_eq!(shapes[0].fill_end.unwrap()[3], 0);
    let mut end = UiScene::default();
    scroll_affordance(&mut end, view, 15, 5, 20, surface, colors);
    let shapes = end.shapes();
    assert_eq!(shapes.len(), 2, "a top fade and a thumb");
    let thumb = shapes[1];
    assert!(thumb.rect[3] >= 24.0 && (thumb.rect[1] + thumb.rect[3] - 200.0).abs() < 0.01);
    assert_eq!(thumb.fill[3], 90);
}

#[test]
fn windows_move_by_whole_rows_and_keep_the_selection_in_view() {
    assert_eq!(wheel_window(0, 20, 8, 1), 1);
    assert_eq!(wheel_window(0, 20, 8, -1), 0);
    assert_eq!(wheel_window(11, 20, 8, 5), 12);
    assert_eq!(keep_in_view(3, 3, 20, 8), 3);
    assert_eq!(keep_in_view(3, 2, 20, 8), 2);
    assert_eq!(keep_in_view(3, 11, 20, 8), 4);
    assert_eq!(keep_in_view(0, 5, 3, 8), 0);
}

#[test]
fn chords_format_the_same_everywhere() {
    assert_eq!(format_chord("cmd+shift+p", true), "\u{21e7}\u{2318}P");
    assert_eq!(format_chord("Cmd+Shift+T", true), "\u{21e7}\u{2318}T");
    assert_eq!(format_chord("cmd+j", true), "\u{2318}J");
    assert_eq!(format_chord("ctrl+shift+p", false), "Ctrl+Shift+P");
    assert_eq!(format_chord("ctrl+b c", false), "Ctrl+B C");
    assert_eq!(
        join_labels(&["\u{2318}".into(), "\u{21e7}".into(), "D".into()], true),
        "\u{21e7}\u{2318}D"
    );
    assert_eq!(
        join_labels(
            &["Ctrl".into(), "K".into(), "then".into(), "C".into()],
            false
        ),
        "Ctrl+K C"
    );
    assert!(!format_chord("cmd+shift+t", false).contains("Cmd"));
}

#[test]
fn group_headers_place_the_count_after_the_title_and_the_hint_at_the_end() {
    let colors = colors(false);
    let mut scene = UiScene::default();
    let used = section_header(
        &mut scene,
        [0.0, 0.0, 380.0, 40.0],
        "Needs you",
        Some(3),
        Some("\u{2318}J next"),
        HeaderStyle::Group,
        colors,
    );
    assert_eq!(used, GROUP_HEIGHT);
    let texts = scene.texts();
    assert_eq!(texts.len(), 3);
    assert!(texts[0].weight && texts[0].color == tokens::text_secondary(false));
    assert!(texts[1].medium && texts[1].rect[0] > texts[0].rect[0] + text_width("Needs you", 11.5));
    assert!(texts[2].align_right && texts[2].rect[0] + texts[2].rect[2] <= 370.01);
    let mut caption = UiScene::default();
    let used = section_header(
        &mut caption,
        [0.0, 0.0, 300.0, 40.0],
        "Not in the title bar",
        None,
        None,
        HeaderStyle::Caption(None),
        colors,
    );
    assert_eq!(used, CAPTION_HEIGHT);
    assert_eq!(caption.texts()[0].size, 11.0);
}

#[test]
fn an_empty_state_is_centred_with_a_tile_a_title_and_an_optional_button() {
    let colors = colors(false);
    let rect = [0.0, 0.0, 380.0, 220.0];
    let mut scene = UiScene::default();
    let button = empty_state(
        &mut scene,
        rect,
        TileKind::Notice,
        "You're all caught up",
        "Nothing needs you right now.",
        Some(("Open settings", ButtonKind::Secondary)),
        colors,
    );
    let button = button.expect("a button");
    assert!(contains(rect, button));
    assert!((button[0] + button[2] * 0.5 - 190.0).abs() < 0.01);
    assert_eq!(scene.shapes()[0].rect[2], EMPTY_TILE);
    assert!(
        scene
            .texts()
            .iter()
            .any(|t| t.text == "You're all caught up" && t.align_center)
    );
    let mut bare = UiScene::default();
    assert!(empty_state(&mut bare, rect, TileKind::Notice, "None", "", None, colors).is_none());
}

fn spec<'a>(kind: ToastKind, body: &'a str) -> ToastSpec<'a> {
    ToastSpec {
        kind,
        program: "claude",
        title: "Agent needs you",
        body,
        secondary: None,
        jump_chord: Some("\u{2318}J"),
    }
}

#[test]
fn toast_bodies_read_workspace_tab_then_message() {
    assert_eq!(
        toast_body("seyal", "build", "approve an edit"),
        "seyal \u{203a} build \u{b7} approve an edit"
    );
    assert_eq!(toast_body("", "build", "done"), "build \u{b7} done");
    assert_eq!(toast_body("seyal", "", ""), "seyal");
    assert_eq!(toast_body("", "", "hello"), "hello");
}

#[test]
fn toasts_stack_bottom_right_newest_lowest_and_clear_of_a_strip() {
    let ws = [200.0, 40.0, 900.0, 600.0];
    let specs = [
        spec(ToastKind::Info, "one"),
        spec(
            ToastKind::Attention,
            "two lines of text that is long enough to wrap around the toast width for sure",
        ),
    ];
    let layout = toast_layout(ws, 0.0, &specs);
    assert_eq!(layout.len(), 2);
    for l in &layout {
        assert_eq!(l.rect[2], TOAST_WIDTH);
        assert!((l.rect[0] + l.rect[2] - (ws[0] + ws[2] - TOAST_EDGE)).abs() < 0.01);
        assert!(contains(ws, l.rect));
    }
    assert!(
        (layout[1].rect[1] + layout[1].rect[3] - (ws[1] + ws[3] - TOAST_EDGE)).abs() < 0.01,
        "newest lowest"
    );
    assert!(
        layout[0].rect[1] + layout[0].rect[3] <= layout[1].rect[1],
        "no overlap"
    );
    assert!(layout[1].body.len() > 1);
    let strip = [ws[0], ws[1] + ws[3] - 60.0, ws[2], 60.0];
    let raised = toast_layout(ws, 60.0, &specs[1..]);
    assert!(
        raised[0].rect[1] + raised[0].rect[3] <= strip[1],
        "above the strip"
    );
    let jump = layout[1].first;
    assert!(
        jump[2] > button_width("Jump", None, false),
        "room for the chord"
    );
    assert_eq!(layout[1].second.map(|r| r[3]), Some(BUTTON_HEIGHT));
    assert!(layout[0].second.is_none(), "no details, no second button");
}

#[test]
fn a_toast_draws_a_surface_a_tile_and_its_buttons() {
    let colors = colors(false);
    let ws = [0.0, 0.0, 800.0, 600.0];
    let spec = spec(
        ToastKind::Attention,
        "seyal \u{203a} build \u{b7} approve an edit",
    );
    let layout = toast_layout(ws, 0.0, &[spec]);
    let mut scene = UiScene::default();
    toast(&mut scene, &spec, &layout[0], ToastHot::default(), colors);
    assert_eq!(scene.shapes()[0].rect, layout[0].rect);
    assert_eq!(scene.shapes()[0].radii, [16.0; 4]);
    let texts: Vec<&str> = scene.texts().iter().map(|t| t.text.as_str()).collect();
    assert!(
        texts.contains(&"Jump") && texts.contains(&"Later") && texts.contains(&"Agent needs you")
    );
    assert!(texts.iter().any(|t| t.contains('\u{203a}')));
}

#[test]
fn a_tooltip_stays_inside_its_bounds() {
    let mut scene = UiScene::default();
    let bounds = [0.0, 0.0, 400.0, 300.0];
    let rect = tooltip(
        &mut scene,
        [380.0, 290.0],
        "Toggle sidebar",
        Some("\u{2318}\\"),
        bounds,
    );
    assert!(contains(bounds, rect));
    assert_eq!(scene.shapes()[0].fill, [30, 31, 36, 240]);
    assert_eq!(scene.texts()[1].color[3], 153);
}

#[test]
fn kit_surfaces_read_their_colours_from_the_chrome_colours() {
    // A custom accent shows up in the lens, the primary button and the focus ring alike.
    let mut colors = colors(false);
    colors.accent = [200, 30, 120, 255];
    let mut scene = UiScene::default();
    menu_row(
        &mut scene,
        [0.0, 0.0, 200.0, 34.0],
        &RowSpec::new("x"),
        RowState::Selected,
        colors,
    );
    pill_button(
        &mut scene,
        [0.0, 50.0, 80.0, 30.0],
        "x",
        ButtonKind::Primary,
        ButtonState {
            focused: true,
            ..Default::default()
        },
        None,
        colors,
    );
    for s in scene.shapes() {
        if s.fill_end.is_some() || s.border_width == Some(2.0) {
            // The ring keeps the accent; a fill behind white text is darkened to read.
            let (c, want) = if s.border_width == Some(2.0) {
                (s.border, colors.accent)
            } else {
                (s.fill_end.unwrap(), tokens::on_fill(colors.accent).1)
            };
            assert_eq!(c[..3], want[..3]);
        }
    }
}

#[test]
fn wrapped_lines_fit_keep_non_ascii_separators_and_end_in_an_ellipsis_when_cut() {
    let rows = wrap_lines(
        "seyal \u{203a} build \u{b7} approve an edit to a file",
        120.0,
        12.0,
        4,
    );
    assert!(rows.len() > 1);
    assert!(rows.join(" ").contains('\u{203a}'));
    let cut = wrap_lines(&"word ".repeat(60), 120.0, 12.0, 2);
    assert_eq!(cut.len(), 2);
    assert!(cut[1].ends_with('\u{2026}'));
    assert!(wrap_lines("", 120.0, 12.0, 2).is_empty());
    let long = wrap_lines(&"x".repeat(80), 100.0, 12.0, 4);
    assert!(long.len() > 1);
    assert!(
        wrap_lines("a\u{202e}b", 100.0, 12.0, 2)[0]
            .chars()
            .all(|c| c != '\u{202e}')
    );
}

/// The old amber and green literals the dialogs, strip and quit list once carried. The kit's
/// status colours replace them; a file that brings one back has drifted off the kit.
#[test]
fn the_dialogs_carry_no_retired_hardcoded_colours() {
    let retired = [
        "[150, 88, 8",
        "[255, 241, 214",
        "[236, 178, 84",
        "[56, 43, 24",
        "[27, 122, 70",
        "[96, 200, 140",
    ];
    for (name, source) in [
        ("popover_quit.rs", include_str!("popover_quit.rs")),
        ("popover_strip.rs", include_str!("popover_strip.rs")),
        ("popover.rs", include_str!("popover.rs")),
        ("popover_card.rs", include_str!("popover_card.rs")),
    ] {
        for literal in retired {
            assert!(
                !source.contains(literal),
                "{name} has the retired colour {literal}"
            );
        }
    }
}

#[test]
fn a_button_held_down_draws_at_96_percent_about_its_centre() {
    let colors = colors(false);
    let rect = [3000.0, 3000.0, 100.0, BUTTON_HEIGHT];
    let draw = || {
        let mut scene = UiScene::default();
        pill_button(
            &mut scene,
            rect,
            "Jump",
            ButtonKind::Secondary,
            ButtonState::default(),
            None,
            colors,
        );
        scene.shapes()[0].rect
    };
    let rest = draw();
    // One test touches the shared press point, so no other test sees it.
    set_press(Some([3020.0, 3020.0]));
    let held = draw();
    set_press(Some([-50.0, -50.0]));
    let elsewhere = draw();
    set_press(None);
    assert_eq!(
        rest, elsewhere,
        "a press outside the button changes nothing"
    );
    assert!((held[2] - rest[2] * 0.96).abs() < 0.01 && (held[3] - rest[3] * 0.96).abs() < 0.01);
    assert!((held[0] + held[2] * 0.5 - (rest[0] + rest[2] * 0.5)).abs() < 0.01);
}

/// A name in ample room is never cut, whichever face is measured and however often it is drawn:
/// the capsule, the workspace button and a menu row size their text from the shaped width.
#[test]
fn short_names_in_ample_room_are_drawn_whole() {
    if !crate::app::gpu::text_measure::install_system_ui_for_tests() {
        return;
    }
    use crate::app::gpu::text_measure::{self, W};
    for (name, weight, kit_weight) in [
        ("Workspace", W::Semibold, Weight::Semibold),
        ("Home", W::Medium, Weight::Medium),
        ("Split Pane", W::Medium, Weight::Medium),
    ] {
        for size in [11.5_f32, 12.0, 13.0] {
            let drawn = text_measure::width(name, size, weight).unwrap();
            let laid = text_width_w(name, size, kit_weight);
            assert!(
                laid >= drawn && laid <= drawn + 1.0,
                "{name} at {size}: laid out {laid}, drawn {drawn}"
            );
        }
    }
    // Truncation only when the text really exceeds its room.
    assert_eq!(
        fit_end("Workspace", 13.0, Weight::Semibold, 300.0),
        "Workspace"
    );
    let tight = fit_end("a-very-long-workspace-name", 13.0, Weight::Semibold, 60.0);
    assert!(tight.ends_with('\u{2026}'));
    assert!(text_width_w(&tight, 13.0, Weight::Semibold) <= 60.0);
}

/// The description after a menu title starts a constant gap after the title's drawn width, row to
/// row (the gap does not vary with the letters of the title).
#[test]
fn the_subtitle_gap_after_a_menu_title_is_constant() {
    if !crate::app::gpu::text_measure::install_system_ui_for_tests() {
        return;
    }
    let chrome = colors(true);
    let mut gaps = Vec::new();
    for title in ["Split Pane", "Find in Terminal", "New Tab", "Il", "WWWW"] {
        let mut scene = UiScene::default();
        let spec = RowSpec {
            subtitle: Some("Open a new"),
            ..RowSpec::new(title)
        };
        menu_row(
            &mut scene,
            [0.0, 0.0, 600.0, 36.0],
            &spec,
            RowState::Normal,
            chrome,
        );
        let texts = scene.texts();
        let title_text = texts.iter().find(|t| t.text == title).unwrap();
        let sub = texts.iter().find(|t| t.text == "Open a new").unwrap();
        let drawn = crate::app::gpu::text_measure::width(
            title,
            title_text.size,
            crate::app::gpu::text_measure::W::Medium,
        )
        .unwrap();
        gaps.push(sub.rect[0] - (title_text.rect[0] + drawn));
    }
    let (min, max) = gaps
        .iter()
        .fold((f32::MAX, f32::MIN), |(a, b), g| (a.min(*g), b.max(*g)));
    assert!(max - min < 0.01, "gaps vary: {gaps:?}");
}

#[test]
fn a_keycap_is_wide_enough_for_its_whole_chord() {
    // Wide glyphs (W, M, the modifier symbols) must not be cut to an ellipsis.
    for chord in ["^⇧W", "⌃⌥⇧M", "Ctrl+Shift+W", "esc", "↵"] {
        let room = keycap_width(chord) - 10.0;
        assert!(
            room >= text_width_w(chord, 11.0, Weight::Regular),
            "{chord}: {room}"
        );
    }
    assert_eq!(keycap_width("K").max(CAP_HEIGHT), keycap_width("K"));
}
