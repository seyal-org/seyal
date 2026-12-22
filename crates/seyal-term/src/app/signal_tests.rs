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
