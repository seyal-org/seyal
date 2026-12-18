//! Tab stripe and pane-signal rendering checks.

use super::*;

fn rects_of(scene: &gpu::UiScene) -> Vec<(Rect, gpu::UiColor)> {
    scene.shapes().iter().map(|s| (s.rect, s.fill)).collect()
}

/// The underline at the foot of a tab's raised pill (the pill is inset 4 pt in its slot and the
/// underline sits 4 pt above the pill's foot).
fn stripe_rect(slot: Rect, thickness: f32) -> Rect {
    let width = (slot[2] * 0.4).min(28.0);
    let foot = slot[1] + 4.0 + (slot[3] - 8.0);
    [
        slot[0] + (slot[2] - width) * 0.5,
        foot - thickness - 4.0,
        width,
        thickness,
    ]
}

#[test]
fn tabs_show_the_active_workspaces_tabs_with_a_two_point_workspace_stripe_each() {
    let mut app = super::ui_tests::app_with_tabs(3);
    // A second workspace's tab never shows in the strip.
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
    let workspace = app.active_workspace_color(colors);
    let stripe_of = |rect: Rect| {
        rects_of(&scene)
            .into_iter()
            .find(|(r, _)| stripe_rect(rect, 2.0) == *r)
            .expect("a 2 pt stripe along the top of the tab")
            .1
    };
    let active = stripe_of(slots[0].0);
    let inactive = stripe_of(slots[1].0);
    assert_eq!(active, workspace, "the active tab shows the full colour");
    assert_ne!(inactive, active, "inactive tabs are dimmed");
    assert_eq!(stripe_of(slots[2].0), inactive);
    // Dimmed, not another hue: it moves from the border toward the workspace colour.
    assert_eq!(inactive, colors.workspace_border(workspace, false));
    // The active tab is a raised fill; inactive tabs have none.
    let fills = rects_of(&scene);
    assert!(fills.iter().any(|(r, c)| *r
        == [
            slots[0].0[0],
            slots[0].0[1] + 4.0,
            slots[0].0[2],
            slots[0].0[3] - 8.0
        ]
        && *c == colors.surface));
    assert!(!fills.iter().any(|(r, _)| *r == slots[1].0));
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
    };
    app.focused = "p0".into();
    let header = app.geometry().pane(view.rect).header;
    let draw = |status| {
        let mut scene = gpu::UiScene::default();
        chrome::header(
            &mut scene,
            &app,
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
    let working = draw(appearance::Status::Working);
    for shape in working.shapes() {
        assert_eq!(shape.shadow, 0.0, "nothing glows");
        let [x, y, w, h] = shape.rect;
        assert!(
            x >= hx && y >= hy && x + w <= hx + hw + 0.01 && y + h <= hy + hh + 0.01,
            "nothing is drawn outside the header, so there is no halo"
        );
    }
    // One calm 2 pt line in the working colour, and the header fill stays neutral.
    let blue = colors.status_color(appearance::Status::Working);
    let lines = working
        .shapes()
        .into_iter()
        .filter(|s| s.rect[3] == 2.0 && s.fill == blue && s.rect[2] > hw * 0.9)
        .count();
    assert_eq!(lines, 1);
    assert_eq!(
        colors.pane_header_fill(Some(appearance::Status::Working), app.appearance.signals),
        colors.pane_header
    );
    // Only needs-you and failed take the status colour on the edge and header fill.
    let signals = app.appearance.signals;
    for status in [
        appearance::Status::Working,
        appearance::Status::Running,
        appearance::Status::Succeeded,
        appearance::Status::Completed,
        appearance::Status::Idle,
    ] {
        assert_eq!(
            colors.pane_edge(Some(status), false, signals),
            colors.border
        );
        assert_eq!(
            colors.pane_header_fill(Some(status), signals),
            colors.pane_header
        );
    }
    for status in [
        appearance::Status::AwaitingInput,
        appearance::Status::Approval,
        appearance::Status::Failed,
    ] {
        assert_ne!(
            colors.pane_edge(Some(status), false, signals),
            colors.border
        );
        assert_ne!(
            colors.pane_header_fill(Some(status), signals),
            colors.pane_header
        );
    }
    // Background work does not need the person: no edge or header tint.
    let background = appearance::Status::Background(Some(2));
    assert_eq!(
        colors.pane_edge(Some(background), false, signals),
        colors.border
    );
    assert_eq!(
        colors.pane_header_fill(Some(background), signals),
        colors.pane_header
    );
    assert!(appearance::Status::Approval.needs_you());
    assert!(appearance::Status::AwaitingInput.needs_you());
    assert!(!background.needs_you());
    // Focus is a neutral outline, not a hue.
    assert_eq!(
        colors.pane_edge(Some(appearance::Status::Working), true, signals),
        colors.text
    );
}

#[test]
fn the_tab_stripe_follows_the_border_width_and_never_gets_thinner_than_two_points() {
    for (border, thickness) in [(0.0, 2.0), (1.0, 2.0), (2.0, 4.0)] {
        let mut app = super::ui_tests::app_with_tabs(2);
        app.appearance.metrics.border = border;
        let colors = app.appearance.colors(true, false);
        let toolbar = Toolbar::new(&app, 1200.0);
        let slots = toolbar.tab_slots();
        let mut scene = gpu::UiScene::default();
        toolbar.draw(&mut scene, &app, 1200.0, colors);
        let rect = slots[0].0;
        assert!(
            rects_of(&scene)
                .iter()
                .any(|(r, _)| stripe_rect(rect, thickness) == *r),
            "border {border}: expected a {thickness} pt stripe"
        );
    }
}

#[test]
fn the_title_bar_names_the_active_workspace_as_a_switcher_that_yields_when_narrow() {
    let mut app = super::ui_tests::app_with_tabs(2);
    app.workspace = app.last_layout["model"]["workspaces"][0]["id"]
        .as_str()
        .expect("a workspace")
        .to_owned();
    assert!(!app.active_workspace_name().is_empty());
    let wide = Toolbar::new(&app, 1200.0);
    let at = |toolbar: &Toolbar| toolbar.hit([100.0, 18.0]).cloned();
    assert!(at(&wide) == Some(chrome::Tool::Workspace));
    // Too narrow for the name beside the jump box: the app name label stays, no switcher.
    let narrow = Toolbar::new(&app, 300.0);
    assert!(at(&narrow) != Some(chrome::Tool::Workspace));
}
