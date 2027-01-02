//! Title-bar tab and pane-signal rendering checks.

use super::*;

#[test]
fn title_bar_tabs_are_capsules_in_a_tray_and_the_active_one_is_raised() {
    let mut app = super::ui_tests::app_with_tabs(3);
    // A second workspace's tab never shows in the bar.
    app.last_layout["model"]["workspaces"]
        .as_array_mut()
        .expect("workspaces")
        .push(json!({"id":"w2","name":"Other","tabs":[{"id":"x0","name":"Elsewhere","root":{"pane":"px"}}]}));
    let colors = app.appearance.colors(true, false);
    let toolbar = Toolbar::new(&app, 1200.0);
    let slots = toolbar.tab_slots();
    assert_eq!(slots.len(), 3);
    assert!(slots.iter().all(|(_, id)| id != "x0"));
    let mut scene = gpu::UiScene::default();
    toolbar.draw(&mut scene, &app, 1200.0, colors);
    let shapes = scene.shapes();
    // The active capsule is the raised shape (shadowed); the inactive ones are flat.
    let raised = |rect: Rect| {
        shapes
            .iter()
            .any(|s| s.rect == rect && s.shadows[0].color[3] > 0)
    };
    assert!(raised(slots[0].0));
    assert!(!raised(slots[1].0) && !raised(slots[2].0));
    // One tray holds every capsule, with no workspace-colour stripe on them.
    let tray = shapes
        .iter()
        .find(|s| {
            s.rect[3] < scene::TITLE_HEIGHT
                && s.rect[1] < slots[0].0[1]
                && s.rect[0] < slots[0].0[0]
                && s.rect[0] + s.rect[2] > slots[2].0[0] + slots[2].0[2]
        })
        .expect("a tray behind the tabs");
    assert_eq!(tray.radii[0], 15.0, "the design system's tray radius");
    assert!(
        !shapes
            .iter()
            .any(|s| s.rect[3] == 2.0 && s.rect[2] == slots[1].0[2]),
        "the old per-tab stripe is gone"
    );
}

#[test]
fn an_all_working_header_draws_no_ring_halo_or_glow() {
    working_header_stays_calm(appearance::PaneSignals::Quiet);
}

#[test]
fn an_all_working_header_stays_calm_with_full_signals_too() {
    working_header_stays_calm(appearance::PaneSignals::Full);
}

fn working_header_stays_calm(signals: appearance::PaneSignals) {
    let mut app = super::ui_tests::app_with_tabs(1);
    app.appearance.signals = signals;
    let colors = app.appearance.colors(true, false);
    let view = PaneView {
        pane: "p0".into(),
        session: "s0".into(),
        rect: [0.0, 0.0, 1.0, 1.0],
        floating: false,
    };
    app.focused = "p0".into();
    let header = app.geometry().pane(view.rect).header;
    let draw = |app: &App, status| {
        let mut scene = gpu::UiScene::default();
        chrome::header(
            &mut scene,
            app,
            &view,
            header,
            chrome::HeaderText {
                title: "agent",
                status: Some(status),
                ..Default::default()
            },
            colors,
        );
        scene
    };
    let [hx, hy, hw, hh] = header;
    let working = draw(&app, appearance::Status::Working);
    for shape in working.shapes() {
        assert_eq!(shape.shadow, 0.0, "nothing glows");
        let [x, y, w, h] = shape.rect;
        assert!(
            x >= hx && y >= hy && x + w <= hx + hw + 0.01 && y + h <= hy + hh + 0.01,
            "nothing is drawn outside the header, so there is no halo"
        );
    }
    // The focused pane hides the working line (the focus ring marks it); an unfocused one shows
    // one calm 1 pt line in the working colour, inside the corners.
    let blue = colors.status_color(appearance::Status::Working);
    let is_line = |s: &gpu::UiShape| s.rect[3] == 1.0 && s.fill == blue;
    assert_eq!(
        working.shapes().into_iter().filter(|s| is_line(s)).count(),
        0
    );
    app.focused = "p1".into();
    let unfocused = draw(&app, appearance::Status::Working);
    assert_eq!(
        unfocused
            .shapes()
            .into_iter()
            .filter(|s| is_line(s))
            .count(),
        1
    );
    // Only needs-you and failed take the status colour on the edge; no header takes a wash.
    for status in [
        appearance::Status::AwaitingInput,
        appearance::Status::Approval,
        appearance::Status::Failed,
    ] {
        assert!(
            !draw(&app, status)
                .shapes()
                .iter()
                .any(|s| s.rect[2] > hw * 0.9 && s.fill[3] > 0),
            "{status:?}: the header draws no wash across itself"
        );
    }
    let signals = app.appearance.signals;
    for status in [
        appearance::Status::Working,
        appearance::Status::Running,
        appearance::Status::Succeeded,
        appearance::Status::Completed,
        appearance::Status::Idle,
    ] {
        assert_eq!(colors.pane_edge(Some(status), signals), colors.border);
    }
    for status in [
        appearance::Status::AwaitingInput,
        appearance::Status::Approval,
        appearance::Status::Failed,
    ] {
        assert_ne!(colors.pane_edge(Some(status), signals), colors.border);
    }
    // Background work does not need the person: no edge tint.
    let background = appearance::Status::Background(Some(2));
    assert_eq!(colors.pane_edge(Some(background), signals), colors.border);
    assert!(appearance::Status::Approval.needs_you());
    assert!(appearance::Status::AwaitingInput.needs_you());
    assert!(!background.needs_you());
    assert_eq!(
        colors.pane_edge(Some(appearance::Status::Working), signals),
        colors.border
    );
}

#[test]
fn a_plain_pane_header_chip_carries_its_words_and_adds_no_mark() {
    let mut app = super::ui_tests::app_with_tabs(1);
    app.appearance.signals = appearance::PaneSignals::Full;
    let colors = app.appearance.colors(true, false);
    let view = PaneView {
        pane: "p0".into(),
        session: "s0".into(),
        rect: [0.0, 0.0, 1.0, 1.0],
        floating: false,
    };
    app.focused = "p0".into();
    let header = app.geometry().pane(view.rect).header;
    let draw = |words: Option<&str>| {
        let mut scene = gpu::UiScene::default();
        chrome::header(
            &mut scene,
            &app,
            &view,
            header,
            chrome::HeaderText {
                title: "shell",
                status: Some(appearance::Status::Failed),
                status_words: words,
                ..Default::default()
            },
            colors,
        );
        scene
    };
    let worded = draw(Some("Failed (exit 2)"));
    let texts: Vec<String> = worded.texts().iter().map(|t| t.text.clone()).collect();
    assert!(texts.iter().any(|t| t == "Failed (exit 2)"), "{texts:?}");
    // The same shapes as the plain word: the words change the chip, not what marks the pane.
    let plain = draw(None);
    assert!(plain.texts().iter().any(|t| t.text == "Failed"));
    assert_eq!(worded.shapes().len(), plain.shapes().len());
}

#[test]
fn a_status_chip_fits_its_words_with_the_same_room_either_side() {
    // Measure in the face the process installs once, so another test cannot change the face
    // between drawing a chip and measuring its words.
    let _ = gpu::text_measure::install_system_ui_for_tests();
    let colors = super::ui_tests::app_with_tabs(1)
        .appearance
        .colors(true, false);
    let room = |word: &str| {
        let mut scene = gpu::UiScene::default();
        let width = chrome::status_pill_words(
            &mut scene,
            [0.0, 0.0, 400.0, 28.0],
            appearance::Status::Failed,
            word,
            colors,
        );
        assert!(width > 0.0, "{word}");
        // A chip never grows past its cap, and a face wide enough to need more (a wide sans-serif
        // on Linux) cuts its words there: the room either side is then not the question.
        if width >= 132.0 {
            return None;
        }
        let chip = scene.shapes()[0].rect;
        let dot = scene.shapes()[1].rect;
        let text = scene.texts()[0].rect;
        let drawn = super::kit::text_width_w(word, 12.0, super::kit::Weight::Semibold);
        let after = chip[0] + chip[2] - (text[0] + drawn);
        assert!(text[2] >= drawn, "{word}: the text box holds the words");
        Some((dot[0] - chip[0], after))
    };
    let short = room("Done").expect("a short word is never capped");
    for word in [
        "Failed (exit 2)",
        "Exited",
        "Needs you",
        "Failed (exit 127)",
    ] {
        let Some((before, after)) = room(word) else {
            continue;
        };
        assert!(
            (after - short.1).abs() < 0.01,
            "{word}: {after} after the words, {} for Done",
            short.1
        );
        assert!((before - short.0).abs() < 0.01, "{word}");
    }
    // Room after the words matches the room before the dot.
    assert!((short.1 - short.0).abs() <= 2.0, "{short:?}");
}

fn lined_app(lines: u8) -> (App, PaneView) {
    let mut app = super::ui_tests::app_with_tabs(1);
    app.appearance.header_lines = lines;
    app.focused = "p0".into();
    let view = PaneView {
        pane: "p0".into(),
        session: "s0".into(),
        rect: [0.0, 0.0, 1.0, 1.0],
        floating: false,
    };
    (app, view)
}

#[test]
fn extra_header_rows_take_exactly_their_height_from_the_terminal_and_keep_the_controls() {
    let (one, view) = lined_app(1);
    let base = one.geometry().pane(view.rect);
    let base_buttons: Vec<_> = chrome::header_buttons(base.header, false).collect();
    for lines in [2u8, 3] {
        let (app, _) = lined_app(lines);
        let g = app.geometry().pane(view.rect);
        let added = f32::from(lines - 1) * super::scene::HEADER_EXTRA_LINE;
        assert_eq!(g.header[3], base.header[3] + added, "{lines} rows");
        assert_eq!(g.card, base.card);
        assert_eq!(
            g.content[1] - base.content[1],
            added,
            "the terminal starts exactly the added height lower"
        );
        assert!(g.size[1] < base.size[1] && g.size[0] == base.size[0]);
        // The buttons and the grab handle stay on the first row; the whole header is a header.
        let buttons: Vec<_> = chrome::header_buttons(g.header, false).collect();
        assert_eq!(buttons, base_buttons);
        assert_eq!(
            chrome::header_handle(g.header),
            chrome::header_handle(base.header)
        );
        let low = [g.header[0] + 40.0, g.header[1] + g.header[3] - 2.0];
        assert!(contains(g.header, low) && !contains(base.header, low));
    }
    // Out of range values from an older or hand-edited file are clamped.
    let (mut app, _) = lined_app(9);
    assert_eq!(
        app.geometry().pane(view.rect).header[3],
        base.header[3] + 32.0
    );
    app.appearance.header_lines = 0;
    assert_eq!(app.geometry().pane(view.rect).header[3], base.header[3]);
}

#[test]
fn header_rows_place_folder_program_and_status_and_elide_long_text() {
    let long = format!("~/{}/end", "deep/".repeat(60));
    let draw = |lines: u8, cwd: &str| {
        let (app, view) = lined_app(lines);
        let mut app = app;
        app.appearance.header = appearance::HeaderDensity::Detailed;
        let colors = app.appearance.colors(true, false);
        let header = app.geometry().pane(view.rect).header;
        let mut scene = gpu::UiScene::default();
        chrome::header(
            &mut scene,
            &app,
            &view,
            header,
            chrome::HeaderText {
                title: "work",
                cwd: Some(cwd),
                process: Some("cargo"),
                status: Some(appearance::Status::Failed),
                status_words: Some("Failed (exit 2)"),
                ..Default::default()
            },
            colors,
        );
        let texts: Vec<(String, [f32; 4], bool)> = scene
            .texts()
            .iter()
            .map(|t| (t.text.clone(), t.rect, t.ellipsize_start))
            .collect();
        (texts, header)
    };
    let row_of = |texts: &[(String, [f32; 4], bool)], needle: &str| {
        texts
            .iter()
            .find(|(t, _, _)| t.contains(needle))
            // The row a text sits on is its vertical centre (a chip's label has its own box).
            .map(|(_, r, _)| (r[1] + r[3] * 0.5).round())
            .unwrap_or_else(|| panic!("{needle} not drawn: {texts:?}"))
    };
    let (one, _) = draw(1, "~/src");
    let title_y = row_of(&one, "work");
    assert_eq!(
        row_of(&one, "~/src"),
        title_y,
        "one row: all on the title's row"
    );
    assert_eq!(row_of(&one, "Failed (exit 2)"), title_y);

    let (two, _) = draw(2, "~/src");
    assert!(
        row_of(&two, "~/src") > title_y,
        "two rows: the detail moves down"
    );
    assert_eq!(row_of(&two, "~/src"), row_of(&two, "cargo"));
    assert_eq!(
        row_of(&two, "Failed (exit 2)"),
        title_y,
        "status stays by the title"
    );

    let (three, header) = draw(3, "~/src");
    let (cwd_y, process_y) = (row_of(&three, "~/src"), row_of(&three, "cargo"));
    assert!(title_y < cwd_y && cwd_y < process_y, "folder, then program");
    assert_eq!(
        row_of(&three, "Failed (exit 2)"),
        process_y,
        "status on the last row"
    );
    for (_, rect, _) in &three {
        assert!(
            rect[1] + rect[3] <= header[1] + header[3] + 0.5,
            "inside the header"
        );
    }

    // A path too long for the row is elided from its start inside the header's width (the
    // full path stays in the header tooltip and the spoken label).
    let (elided, header) = draw(3, &long);
    let (_, rect, from_start) = elided
        .iter()
        .find(|(t, _, _)| t == &long)
        .expect("the long path is drawn");
    assert!(*from_start);
    assert!(
        rect[0] + rect[2] <= header[0] + header[2],
        "{rect:?} in {header:?}"
    );
}

#[test]
fn header_rows_are_evenly_spaced_and_never_leave_a_blank_row_between_text() {
    // Each drawn text and its vertical centre, with the header's rect.
    let draw = |lines: u8, cwd: Option<&str>, process: Option<&str>| {
        let (mut app, view) = lined_app(lines);
        app.appearance.header = appearance::HeaderDensity::Detailed;
        let colors = app.appearance.colors(true, false);
        let header = app.geometry().pane(view.rect).header;
        let mut scene = gpu::UiScene::default();
        chrome::header(
            &mut scene,
            &app,
            &view,
            header,
            chrome::HeaderText {
                title: "work",
                cwd,
                process,
                status: Some(appearance::Status::Exited),
                status_words: Some("Exited"),
                ..Default::default()
            },
            colors,
        );
        let texts: Vec<(String, f32)> = scene
            .texts()
            .iter()
            .map(|t| (t.text.clone(), t.rect[1] + t.rect[3] * 0.5))
            .collect();
        (texts, header)
    };
    let at = |texts: &[(String, f32)], needle: &str| {
        texts
            .iter()
            .find(|(t, _)| t.contains(needle))
            .map(|(_, y)| *y)
            .unwrap_or_else(|| panic!("{needle} not drawn: {texts:?}"))
    };
    let pitch = super::scene::HEADER_EXTRA_LINE;
    let close = |a: f32, b: f32| (a - b).abs() < 0.5;

    // Every row one row-height below the one before, the title's row included.
    let (texts, header) = draw(3, Some("~/src"), Some("cargo"));
    let (title, folder, program) = (at(&texts, "work"), at(&texts, "~/src"), at(&texts, "cargo"));
    assert!(close(folder - title, pitch), "{title} {folder}");
    assert!(close(program - folder, pitch), "{folder} {program}");
    // The last row has as much room below it as the title has above it.
    assert!(
        close(header[1] + header[3] - program, title - header[1]),
        "{header:?} {title} {program}"
    );
    let (texts, _) = draw(2, Some("~/src"), Some("cargo"));
    assert!(close(at(&texts, "~/src") - at(&texts, "work"), pitch));

    // No folder known: the program and status move up to the second row, so no blank row sits
    // between the title and the text under it.
    let (texts, _) = draw(3, None, Some("cargo"));
    let title = at(&texts, "work");
    assert!(close(at(&texts, "cargo") - title, pitch), "{texts:?}");
    assert!(close(at(&texts, "Exited") - title, pitch), "{texts:?}");
    // Nothing but the status: it sits on the second row.
    let (texts, _) = draw(3, None, None);
    assert!(
        close(at(&texts, "Exited") - at(&texts, "work"), pitch),
        "{texts:?}"
    );
}
