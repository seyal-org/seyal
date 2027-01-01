//! What the Kubernetes page draws: the context list with its tiles, and the panel of the selected
//! context with its shell button, namespace field, pods and their actions.

use super::*;

/// The context tile: a seven-sided mark on the cluster's hue.
fn tile(scene: &mut UiScene, [x, y]: [f32; 2], size: f32) {
    scene.shape(UiShape {
        rect: [x, y, size, size],
        fill: [0x7d, 0x87, 0xea, 255],
        fill_end: Some([0x4c, 0x57, 0xc4, 255]),
        radii: [size * 0.28; 4],
        ..UiShape::default()
    });
    let k = size * 0.62 / 16.0;
    let o = [x + size * 0.19, y + size * 0.19];
    let p = |a: f32, b: f32| [o[0] + a * k, o[1] + b * k];
    let ring = [
        p(8.0, 1.5),
        p(13.2, 4.1),
        p(14.3, 9.5),
        p(10.7, 14.0),
        p(5.3, 14.0),
        p(1.7, 9.5),
        p(2.8, 4.1),
    ];
    for i in 0..ring.len() {
        let next = ring[(i + 1) % ring.len()];
        scene.shape(UiShape::stroke(ring[i], next, 1.3, tokens::ON_LENS));
    }
    let centre = p(8.0, 8.2);
    scene.shape(UiShape {
        rect: [centre[0] - 2.0 * k, centre[1] - 2.0 * k, 4.0 * k, 4.0 * k],
        border: tokens::ON_LENS,
        border_width: Some(1.3),
        radii: [2.0 * k; 4],
        ..UiShape::default()
    });
}

fn button(
    hot: bool,
    scene: &mut UiScene,
    rect: UiRect,
    label: &str,
    kind: ButtonKind,
    colors: ChromeColors,
) {
    let state = ButtonState {
        hot,
        ..ButtonState::default()
    };
    kit::pill_button(scene, rect, label, kind, state, None, colors);
}

pub(super) fn draw_list(
    app: &App,
    scene: &mut UiScene,
    at: &Places,
    list: UiRect,
    labels: &[(String, EnvTag)],
    colors: ChromeColors,
) {
    let [x, y, w, _] = list;
    let second = tokens::text_secondary(colors.dark);
    words(
        scene,
        [x + 18.0, y + 10.0, w - 36.0, 18.0],
        CAPTION,
        12.0,
        second,
        Weight::Semibold,
    );
    for (i, (line, bad)) in notice_lines(app, w).into_iter().enumerate() {
        let rect = [x + 18.0, y + 32.0 + i as f32 * 18.0, w - 36.0, 18.0];
        let color = if bad { colors.danger } else { second };
        words(scene, rect, &line, 12.0, color, Weight::Regular);
    }
    let hovered = at.context_at(app.logical_pointer());
    let contexts = shown(app);
    let here = selected(app).map(|c| c.name);
    let (focus, ring) = {
        let s = app.cx.kube.0.borrow();
        (s.focus, s.ring)
    };
    if contexts.is_empty() {
        words(
            scene,
            [x + 18.0, y + rows_top(app, w) + 6.0, w - 36.0, 18.0],
            NO_MATCH,
            12.0,
            second,
            Weight::Regular,
        );
    }
    let start = scene.len();
    for (i, rect) in &at.rows {
        let context = &contexts[*i];
        let [rx, ry, rw, rh] = *rect;
        let on = is_here(context, here.as_deref());
        if on {
            scene.shape(super::super::view::raised_row(*rect, 10.0, colors.dark));
            if ring && focus == Focus::List {
                kit::focus_ring(scene, *rect, colors);
            }
        } else if hovered == Some(*i) {
            chrome::shape(scene, *rect, 10.0, tokens::hover(colors.dark), [0; 4]);
        }
        let mid = ry + rh * 0.5;
        tile(scene, [rx + 10.0, mid - 12.0], 24.0);
        let mut right = rx + rw - 10.0;
        if let Some(tag) = tag_of(labels, &context.name) {
            let wide = environment_tag::compact_width(tag);
            right -= wide;
            environment_tag::draw(scene, [right, mid - 10.0, wide, 20.0], tag, colors);
            right -= 10.0;
        }
        if context.current {
            let wide = kit::text_width(DEFAULT, 12.0) + 4.0;
            right -= wide;
            words(
                scene,
                [right, mid - 9.0, wide, 18.0],
                DEFAULT,
                12.0,
                second,
                Weight::Regular,
            );
            right -= 10.0;
        }
        let left = rx + 44.0;
        let room = (right - left).max(0.0);
        words(
            scene,
            [left, ry + 9.0, room, 18.0],
            &kit::fit_end(&context.name, 13.0, Weight::Medium, room),
            13.0,
            colors.text,
            Weight::Medium,
        );
        let namespace = match &context.unusable {
            Some(why) => format!("Cannot be used: {why}"),
            None => format!("Namespace {}", own_namespace(context)),
        };
        words(
            scene,
            [left, ry + 28.0, room, 16.0],
            &kit::fit_end(&namespace, 12.0, Weight::Regular, room),
            12.0,
            second,
            Weight::Regular,
        );
    }
    scene.clip_rows_from(start, at.context_rows);
}

fn draw_field(
    app: &App,
    scene: &mut UiScene,
    at: &Places,
    context: &Context,
    colors: ChromeColors,
) {
    let value = namespace(app, context);
    let state = app.cx.kube.0.borrow();
    let focused = state.focus == Focus::Namespace && super::super::view::menu_closed(app);
    let bad = state.error.is_some();
    let border = if bad {
        colors.danger
    } else if focused {
        colors.accent
    } else {
        [0; 4]
    };
    scene.shape(UiShape {
        rect: at.field,
        fill: tokens::field(colors.dark),
        border,
        border_width: Some(if border == [0; 4] { 0.0 } else { 1.5 }),
        radii: [9.0; 4],
        ..UiShape::default()
    });
    let unfocused = TextEditState::default();
    let edit = state
        .namespace_edit
        .as_ref()
        .filter(|(name, _)| *name == context.name)
        .map_or(&unfocused, |(_, edit)| edit);
    Line {
        text: &value,
        edit,
        preedit: focused.then_some(&app.preedit),
    }
    .draw_face(scene, namespace_area(at.field), NAMESPACE_FACE, "", colors);
    let chevron = namespaces::chevron_area(at.field);
    let [x, y, w, h] = chevron;
    let ink = if contains(chevron, app.logical_pointer()) {
        colors.text
    } else {
        tokens::text_secondary(colors.dark)
    };
    chrome::icon(
        scene,
        [x + w * 0.5, y + h * 0.5],
        chrome::Icon::ChevronDown,
        ink,
    );
}

pub(super) fn draw_panel(
    app: &App,
    scene: &mut UiScene,
    at: &Places,
    panel: UiRect,
    labels: &[(String, EnvTag)],
    colors: ChromeColors,
) {
    let Some(context) = selected(app) else {
        return;
    };
    let second = tokens::text_secondary(colors.dark);
    let [px, py, pw, _] = panel;
    let left = px + 14.0;
    let mut right = px + pw - 14.0;
    tile(scene, [left, py + 16.0], 32.0);
    if let Some(tag) = tag_of(labels, &context.name) {
        let wide = environment_tag::compact_width(tag);
        right -= wide;
        environment_tag::draw(scene, [right, py + 22.0, wide, 20.0], tag, colors);
        right -= 10.0;
    }
    let room = (right - left - 42.0).max(0.0);
    words(
        scene,
        [left + 42.0, py + 14.0, room, 20.0],
        &kit::fit_end(&context.name, 16.0, Weight::Semibold, room),
        16.0,
        colors.text,
        Weight::Semibold,
    );
    let cluster = context
        .cluster
        .as_ref()
        .map_or_else(|| "No cluster named".to_owned(), |c| format!("Cluster {c}"));
    words(
        scene,
        [left + 42.0, py + 35.0, room, 16.0],
        &kit::fit_end(&cluster, 12.0, Weight::Regular, room),
        12.0,
        second,
        Weight::Regular,
    );
    words(
        scene,
        [left, at.field[1] - 20.0, at.field[2], 16.0],
        "Namespace",
        12.0,
        second,
        Weight::Semibold,
    );
    draw_field(app, scene, at, &context, colors);
    let hot = contains(at.open, app.logical_pointer());
    button(hot, scene, at.open, OPEN_SHELL, ButtonKind::Primary, colors);
    let error = app.cx.kube.0.borrow().error;
    for (rect, line) in &at.help {
        let color = if Some(line.as_str()) == error {
            colors.danger
        } else {
            second
        };
        words(scene, *rect, line, 12.0, color, Weight::Regular);
    }
    scene.shape(UiShape {
        rect: [left, at.rule, pw - 28.0, 1.0],
        fill: tokens::line(colors.dark),
        ..UiShape::default()
    });
    let pods = shown_pods(app, &context);
    let read = match &pods {
        Shown::Listed(read) => Some(read),
        _ => None,
    };
    let [hx, hy, hw, hh] = at.heading;
    words(
        scene,
        [hx, hy, hw, hh],
        &heading(read),
        12.0,
        second,
        Weight::Semibold,
    );
    let label = if last_read(app, &context).is_some() {
        REFRESH
    } else {
        SHOW_PODS
    };
    let hot = contains(at.load, app.logical_pointer());
    button(hot, scene, at.load, label, ButtonKind::Secondary, colors);
    let (focus, ring, pod, only) = {
        let s = app.cx.kube.0.borrow();
        (s.focus, s.ring, s.pod, s.problems_only)
    };
    if let Some((all, problems)) = pod_counts(app, &context).filter(|(all, _)| *all > 0) {
        for (k, (rect, text)) in at
            .filter
            .iter()
            .zip(filter_words(all, problems))
            .enumerate()
        {
            let on = only == (k == 1);
            if on {
                scene.shape(super::super::view::raised_row(*rect, 8.0, colors.dark));
            } else if contains(*rect, app.logical_pointer()) {
                scene.shape(UiShape {
                    rect: *rect,
                    fill: tokens::hover(colors.dark),
                    radii: [8.0; 4],
                    ..UiShape::default()
                });
            }
            let ink = if on { colors.text } else { second };
            words(
                scene,
                [rect[0] + 11.0, rect[1] + 5.0, rect[2] - 14.0, 18.0],
                &text,
                12.0,
                ink,
                Weight::Medium,
            );
            if ring && focus == Focus::Filter && on {
                kit::focus_ring(scene, *rect, colors);
            }
        }
    }
    let line_at = |scene: &mut UiScene, top: f32, value: &str, color| {
        for (i, row) in kit::wrap_lines(value, pw - 28.0, 12.0, 6)
            .iter()
            .enumerate()
        {
            let rect = [left, top + i as f32 * 18.0, pw - 28.0, 18.0];
            words(scene, rect, row, 12.0, color, Weight::Regular);
        }
    };
    match &pods {
        Shown::Reading => line_at(scene, at.below, READING_PODS, second),
        Shown::NotAsked => line_at(scene, at.below, LOOK, second),
        Shown::Failed(why) => line_at(scene, at.below, why, colors.danger),
        Shown::Listed(p) if p.rows.is_empty() => {
            let words = empty_list(p, app.cx.kube.0.borrow().problems_only);
            line_at(scene, at.below, &words, second);
            if p.omitted > 0 {
                let rows = kit::wrap_lines(&words, pw - 28.0, 12.0, 6).len();
                line_at(
                    scene,
                    at.below + rows as f32 * 18.0,
                    &omitted_words(p.omitted),
                    second,
                );
            }
        }
        Shown::Listed(p) => {
            let start = scene.len();
            let hovered = at.pod_button_at(app.logical_pointer());
            for (i, rect) in &at.pods {
                let Some(row) = p.rows.get(*i) else { continue };
                let [rx, ry, rw, rh] = *rect;
                let on = *i == pod;
                if on {
                    scene.shape(super::super::view::raised_row(*rect, 10.0, colors.dark));
                }
                let tone = colors.status_color(pods::status_of(&row.status));
                let mid = ry + rh * 0.5;
                chrome::shape(scene, [rx + 10.0, mid - 4.0, 8.0, 8.0], 4.0, tone, [0; 4]);
                let end = match at.buttons.first().filter(|_| on) {
                    Some(first) => first[0] - 8.0,
                    None => rx + rw - 10.0,
                };
                let text_left = rx + 28.0;
                // The name has the whole line; the buttons of the selected row sit beside the
                // state line and take room from its detail first.
                let full = (rx + rw - 10.0 - text_left).max(0.0);
                let state_room = (end - text_left).max(0.0);
                words(
                    scene,
                    [text_left, ry + 6.0, full, 18.0],
                    &kit::fit_end(&row.name, 13.0, Weight::Medium, full),
                    13.0,
                    colors.text,
                    Weight::Medium,
                );
                let status_w = (kit::text_width(&row.word, 12.0) + 2.0).min(state_room);
                words(
                    scene,
                    [text_left, ry + 30.0, status_w, 16.0],
                    &row.word,
                    12.0,
                    tone,
                    Weight::Regular,
                );
                if !row.detail.is_empty() && state_room > status_w {
                    let rest = format!(" {}", row.detail);
                    let left = state_room - status_w;
                    words(
                        scene,
                        [text_left + status_w, ry + 30.0, left, 16.0],
                        &kit::fit_end(&rest, 12.0, Weight::Regular, left),
                        12.0,
                        second,
                        Weight::Regular,
                    );
                }
                if on {
                    for (k, (rect, act)) in at.buttons.iter().zip(pods::ACTS).enumerate() {
                        let kind = if act == Act::Shell {
                            ButtonKind::Primary
                        } else {
                            ButtonKind::Secondary
                        };
                        button(hovered == Some(k), scene, *rect, &act.shown(), kind, colors);
                        if ring && focus == Focus::Pods(k) {
                            kit::focus_ring(scene, *rect, colors);
                        }
                    }
                }
            }
            if p.omitted > 0 {
                let end = at.below + p.rows.len() as f32 * POD - app.cx.kube.0.borrow().scroll;
                line_at(scene, end + 4.0, &omitted_words(p.omitted), second);
            }
            scene.clip_rows_from(start, at.pod_rows);
        }
    }
    if ring {
        match focus {
            Focus::Open => kit::focus_ring(scene, at.open, colors),
            Focus::Load => kit::focus_ring(scene, at.load, colors),
            _ => {}
        }
    }
    let suggesting = app.cx.kube.0.borrow().suggesting.clone();
    if let (Some(lit), Some(first), Some(last)) =
        (suggesting, at.suggest.first(), at.suggest.last())
    {
        let surface = [
            first.1[0],
            first.1[1] - 4.0,
            first.1[2],
            last.1[1] + last.1[3] - first.1[1] + 8.0,
        ];
        kit::popover_surface(scene, surface, kit::Radius::Popover, colors);
        let choices = namespaces::choices(app, &context);
        for (i, rect) in &at.suggest {
            let (choice, note) = &choices[*i];
            let row = [rect[0] + 4.0, rect[1], rect[2] - 8.0, rect[3]];
            let spec = kit::RowSpec {
                hint: (!note.is_empty()).then_some(note.as_str()),
                ..kit::RowSpec::new(choice.label())
            };
            let state = if *choice == lit || contains(row, app.logical_pointer()) {
                kit::RowState::Selected
            } else {
                kit::RowState::Normal
            };
            kit::menu_row(scene, row, &spec, state, colors);
        }
    }
}
