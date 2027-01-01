use super::*;

/// The room kept at a row's right edge for its chevron.
const CHEVRON: f32 = 14.0;

fn draw_act_row(scene: &mut UiScene, rect: Rect, row: &ActRow, lit: bool, colors: ChromeColors) {
    let [x, y, w, _] = rect;
    if lit {
        scene.shape(UiShape {
            rect,
            fill: tokens::hover(colors.dark),
            border_width: Some(0.0),
            radii: [10.0; 4],
            ..UiShape::default()
        });
    }
    kit::glyph_tile(
        scene,
        [x + 8.0 + 4.0, y + (ACT_ROW - ACT_TILE) * 0.5],
        ACT_TILE,
        TileKind::Process(row.tile.as_deref()),
        None,
        colors.surface,
        colors,
    );
    let left = x + 8.0 + 26.0 + 9.0;
    // Every row opens something: a run its story, a job the pane it runs in.
    text(
        scene,
        [x + w - 8.0 - CHEVRON, y, CHEVRON, ACT_ROW],
        "\u{203a}",
        14.0,
        t3(colors),
        TextStyle {
            right: true,
            middle: true,
            ..TextStyle::default()
        },
    );
    let right = x + w - 8.0 - CHEVRON - 4.0;
    let line_y = y + 9.0;
    let mut room = right - left;
    if let Some((label, tone)) = &row.chip {
        let used = chip(scene, right, line_y + 8.0, label, *tone, colors);
        room -= used + 9.0;
    } else if let Some(age) = &row.age {
        let age_w = kit::text_width(age, 11.0) + 4.0;
        text(
            scene,
            [right - age_w, line_y, age_w, 16.0],
            age,
            11.0,
            t3(colors),
            TextStyle {
                right: true,
                ..TextStyle::default()
            },
        );
        room -= age_w + 9.0;
    }
    text(
        scene,
        [left, line_y, room.max(0.0), 16.0],
        &row.name,
        12.5,
        colors.text,
        TextStyle {
            medium: true,
            middle: true,
            ..TextStyle::default()
        },
    );
    text(
        scene,
        [left, line_y + 17.0, (right - left).max(0.0), 14.0],
        &row.sub,
        11.0,
        t2(colors),
        TextStyle::default(),
    );
}

pub(super) fn draw_activity(
    scene: &mut UiScene,
    layout: &RightLayout,
    state: &PanelsState,
    pointer: Point,
    colors: ChromeColors,
) {
    let rows = state.act_rows();
    let items = state.act_items();
    if rows.is_empty() {
        let (title, detail) = state.activity.runs_notice.as_deref().map_or(
            (
                "No agent activity",
                "Background work and past agent runs show up here.",
            ),
            |notice| ("Run history unavailable", notice),
        );
        kit::empty_state(
            scene,
            layout.list,
            TileKind::Notice,
            title,
            detail,
            None,
            colors,
        );
        draw_footer(scene, layout, state, colors);
        return;
    }
    let keyed = state.focus == Some(PanelFocus::Right) && state.keyboard_focus;
    let first = state.act_first.min(items.len().saturating_sub(1));
    let window = act_window(&items, first, layout.list[3]);
    let mut ring = None;
    let mut selectable_shown = 0;
    for (_, y, item) in &window {
        let at = [
            layout.list[0],
            layout.list[1] + y,
            layout.list[2],
            act_height(*item),
        ];
        match item {
            ActItem::Caption(group, count) => {
                let count = group.counted().then(|| count.to_string());
                kit::section_header(
                    scene,
                    [at[0] - 4.0, at[1], at[2] + 8.0, at[3]],
                    group.title(),
                    None,
                    count.as_deref(),
                    kit::HeaderStyle::Group,
                    colors,
                );
            }
            ActItem::Row(n) => {
                selectable_shown += 1;
                let Some(row) = rows.get(*n) else { continue };
                // No row is selected until the keyboard is used here (as in Files and Changes).
                let selected = keyed && *n == state.act_sel;
                draw_act_row(scene, at, row, selected || contains(at, pointer), colors);
                if selected {
                    ring = Some(at);
                }
            }
        }
    }
    if let Some(r) = ring {
        kit::row_focus_ring(scene, r, colors);
    }
    kit::scroll_affordance(
        scene,
        layout.list,
        first,
        window.len(),
        items.len(),
        colors.surface,
        colors,
    );
    let _ = selectable_shown;
    draw_footer(scene, layout, state, colors);
}

/// The note under the list, when there is one.
fn draw_footer(
    scene: &mut UiScene,
    layout: &RightLayout,
    state: &PanelsState,
    colors: ChromeColors,
) {
    let Some(note) = state.act_footer() else {
        return;
    };
    let width = (layout.footer[2] - 16.0).max(0.0);
    for (index, line) in kit::wrap_lines(note, width, 11.0, 3).iter().enumerate() {
        text(
            scene,
            [
                layout.footer[0] + 8.0,
                layout.footer[1] + 8.0 + index as f32 * 15.0,
                width,
                15.0,
            ],
            line,
            11.0,
            t3(colors),
            TextStyle::default(),
        );
    }
}

#[cfg(test)]
#[test]
fn p10_activity_does_not_mark_idle_cancelled_or_unreported_runs() {
    use crate::app::panels::activity::RunState;

    for state in [RunState::Idle, RunState::Cancelled, RunState::Unknown] {
        let (word, tone) = run_chip(state, false, true).expect("the status stays visible");
        assert_eq!(word, state.label());
        assert_eq!(tone, ChipTone::Quiet);
        let mut scene = UiScene::default();
        let colors = crate::app::appearance::Appearance::default().colors(true, false);
        chip(&mut scene, 160.0, 20.0, &word, tone, colors);
        assert_eq!(scene.shapes().len(), 1, "only the chip background");
        assert_eq!(scene.texts()[0].text, word);
    }
    assert_eq!(
        run_chip(RunState::Waiting, false, true),
        Some(("Waiting".into(), ChipTone::Wait))
    );
    assert_eq!(
        run_chip(RunState::Running, false, true),
        Some(("Running".into(), ChipTone::Work))
    );
}
