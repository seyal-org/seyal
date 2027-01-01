//! The list's card: where each thing sits, how it is drawn, and what a screen reader is told.
//! Hit targets use the rectangles the paint uses.

use super::*;
use crate::app::{
    appearance::ChromeColors,
    gpu::{UiColor, UiRect, UiScene, UiShape, UiText},
    kit, scene, tokens,
};
use model::{Line, Section};

const PAD: f32 = 10.0;
const FOOT: f32 = 40.0;
const NOTE: f32 = 26.0;
const TOP: f32 = 74.0;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Hit {
    Row(usize),
    Menu(usize),
    Undo,
    Close,
}

pub(super) struct Layout {
    pub(super) card: UiRect,
    pub(super) field: UiRect,
    pub(super) list: UiRect,
    /// Section names, with where they go.
    pub(super) headers: Vec<(UiRect, Section)>,
    pub(super) controls: Vec<(UiRect, Hit)>,
    pub(super) note: Option<UiRect>,
    pub(super) foot: UiRect,
}

fn contains(rect: UiRect, point: [f32; 2]) -> bool {
    scene::contains(rect, point)
}

impl Layout {
    pub(super) fn for_app(app: &App) -> Self {
        let [_, _, width, height] = app.geometry().viewport;
        Self::new(width, height, &app.workflows)
    }

    pub(super) fn new(width: f32, height: f32, state: &State) -> Self {
        let w = (width - 32.0).clamp(0.0, 720.0);
        let top = TOP.min((height * 0.1).max(12.0));
        let room = (height - top - 12.0).max(0.0);
        let lines = model::lines(&state.items);
        let body = if state.detail.is_some() {
            room
        } else if state.menu.is_some() {
            kit::GROUP_HEIGHT + 5.0 * kit::ROW_MENU
        } else {
            let listed: f32 = lines
                .iter()
                .map(|line| match line {
                    Line::Header(_) => kit::GROUP_HEIGHT,
                    Line::Row(_) => kit::ROW_TWO_LINE,
                })
                .sum();
            listed.max(2.0 * kit::ROW_TWO_LINE)
        };
        let note = state.message.is_some()
            || !state.problems.is_empty()
            || state.undo.is_some()
            || matches!(state.phase, Phase::Failed(_));
        let fixed = PAD * 2.0 + kit::FIELD_HEIGHT + 8.0 + FOOT + if note { NOTE } else { 0.0 };
        let height_all = (fixed + body).min(room);
        let card = [(width - w) * 0.5, top, w, height_all];
        let field = [
            card[0] + PAD,
            card[1] + PAD,
            (w - 2.0 * PAD).max(0.0),
            kit::FIELD_HEIGHT,
        ];
        let list_top = field[1] + field[3] + 8.0;
        let foot = [card[0], card[1] + card[3] - FOOT, w, FOOT];
        let note_rect = note.then(|| {
            [
                card[0] + PAD,
                foot[1] - NOTE,
                (w - 2.0 * PAD).max(0.0),
                NOTE,
            ]
        });
        let list_bottom = note_rect.map_or(foot[1], |n| n[1]);
        let list = [
            card[0] + kit::SURFACE_PADDING,
            list_top,
            (w - 2.0 * kit::SURFACE_PADDING).max(0.0),
            (list_bottom - list_top).max(0.0),
        ];
        let mut headers = Vec::new();
        let mut controls = Vec::new();
        if state.detail.is_some() {
            let button = [
                foot[0] + foot[2] - PAD - 96.0,
                foot[1] + 6.0,
                96.0,
                kit::BUTTON_HEIGHT,
            ];
            controls.push((button, Hit::Close));
        } else if let Some(menu) = &state.menu {
            let mut y = list[1] + kit::GROUP_HEIGHT;
            for index in 0..state
                .items
                .get(menu.item)
                .map_or(0, |item| state.choices(item).len())
            {
                if y + kit::ROW_MENU > list[1] + list[3] + 0.5 {
                    break;
                }
                controls.push(([list[0], y, list[2], kit::ROW_MENU], Hit::Menu(index)));
                y += kit::ROW_MENU;
            }
        } else {
            let mut y = list[1];
            let end = list[1] + list[3];
            for line in lines.iter().skip(state.first) {
                let h = match line {
                    Line::Header(_) => kit::GROUP_HEIGHT,
                    Line::Row(_) => kit::ROW_TWO_LINE,
                };
                if y + h > end + 0.5 {
                    break;
                }
                let rect = [list[0], y, list[2], h];
                match line {
                    Line::Header(section) => headers.push((rect, *section)),
                    Line::Row(index) => controls.push((rect, Hit::Row(*index))),
                }
                y += h;
            }
        }
        if state.undo.is_some()
            && let Some(note) = note_rect
        {
            controls.push((
                [note[0] + note[2] - 64.0, note[1] + 1.0, 64.0, NOTE - 2.0],
                Hit::Undo,
            ));
        }
        Self {
            card,
            field,
            list,
            headers,
            controls,
            note: note_rect,
            foot,
        }
    }

    pub(super) fn hit(&self, point: [f32; 2]) -> Option<Hit> {
        self.controls
            .iter()
            .find(|(rect, _)| contains(*rect, point))
            .map(|(_, hit)| hit.clone())
    }

    fn rect(&self, hit: &Hit) -> Option<UiRect> {
        self.controls
            .iter()
            .find(|(_, h)| h == hit)
            .map(|(r, _)| *r)
    }

    /// How many lines of the list show at once, from its first.
    pub(super) fn shown(&self) -> usize {
        self.headers.len()
            + self
                .controls
                .iter()
                .filter(|(_, h)| matches!(h, Hit::Row(_)))
                .count()
    }
}

impl App {
    /// Scrolls so the chosen row shows whole.
    pub(in crate::app) fn workflows_fit(&mut self) {
        let lines = model::lines(&self.workflows.items);
        let Some(at) = lines
            .iter()
            .position(|line| *line == Line::Row(self.workflows.selected))
        else {
            return;
        };
        // A header goes with its first row.
        if at < self.workflows.first + 1 {
            self.workflows.first = if at > 0 && matches!(lines[at - 1], Line::Header(_)) {
                at - 1
            } else {
                at
            };
        }
        for _ in 0..lines.len() {
            let layout = Layout::for_app(self);
            if layout.rect(&Hit::Row(self.workflows.selected)).is_some() {
                break;
            }
            self.workflows.first += 1;
        }
    }
}

fn words(
    scene: &mut UiScene,
    rect: UiRect,
    text: impl Into<String>,
    color: UiColor,
    size: f32,
    weight: bool,
) {
    if rect[2] > 0.0 && rect[3] > 0.0 {
        scene.text(UiText {
            rect,
            text: text_safe::clean(&text.into()),
            color,
            size,
            weight,
            must_fit: true,
            ..Default::default()
        });
    }
}

fn draw_foot(scene: &mut UiScene, foot: UiRect, keys: &[(String, &str)], colors: ChromeColors) {
    let mid = foot[1] + foot[3] * 0.5;
    let mut x = foot[0] + PAD + 2.0;
    let muted = tokens::text_tertiary(colors.dark);
    for (cap, label) in keys {
        x += kit::keycap(scene, x, mid, cap, kit::CapSurface::Plain, colors) + 6.0;
        let w = kit::text_width(label, 11.0) + 10.0;
        words(scene, [x, foot[1], w, foot[3]], *label, muted, 11.0, false);
        x += w + 12.0;
    }
}

pub(super) fn draw(app: &App, scene: &mut UiScene, width: f32, height: f32) {
    let state = &app.workflows;
    let colors = app.chrome_colors();
    let layout = Layout::new(width, height, state);
    scene.start_overlay();
    scene.shape(UiShape {
        rect: [0.0, 0.0, width, height],
        fill: tokens::scrim(colors.dark),
        ..UiShape::default()
    });
    scene.start_popover();
    kit::popover_surface(scene, layout.card, kit::Radius::Popover, colors);
    let muted = tokens::text_secondary(colors.dark);
    let faint = tokens::text_tertiary(colors.dark);
    if let Some(detail) = &state.detail {
        return draw_detail(scene, &layout, detail, colors);
    }
    kit::filter_field(
        scene,
        layout.field,
        state.line(&app.preedit),
        "Find a workflow",
        colors,
    );
    if let Some(menu) = &state.menu
        && let Some(item) = state.items.get(menu.item)
    {
        words(
            scene,
            [
                layout.list[0] + 10.0,
                layout.list[1] + 4.0,
                layout.list[2] - 20.0,
                18.0,
            ],
            item.name.clone(),
            muted,
            11.5,
            true,
        );
        for (rect, hit) in &layout.controls {
            let Hit::Menu(index) = hit else { continue };
            let Some((choice, title)) = state.choices(item).get(*index).copied() else {
                continue;
            };
            let mut spec = kit::RowSpec::new(title);
            spec.destructive = choice == Choice::Delete;
            kit::menu_row(
                scene,
                *rect,
                &spec,
                if *index == menu.selected {
                    kit::RowState::Selected
                } else {
                    kit::RowState::Normal
                },
                colors,
            );
        }
    } else {
        draw_list(app, scene, &layout, colors);
    }
    if let Some(note) = layout.note {
        let (text, color) = match (&state.message, &state.phase, state.problems.first()) {
            (Some(message), _, _) => (message.clone(), muted),
            (None, Phase::Failed(error), _) => (error.clone(), colors.danger),
            (None, _, Some(problem)) => (problem.clone(), colors.danger),
            _ => (String::new(), muted),
        };
        let room = if state.undo.is_some() { 72.0 } else { 0.0 };
        words(
            scene,
            [note[0], note[1], note[2] - room, note[3]],
            text,
            color,
            12.0,
            false,
        );
    }
    for (rect, hit) in &layout.controls {
        if *hit == Hit::Undo {
            kit::pill_button(
                scene,
                *rect,
                "Undo",
                kit::ButtonKind::Secondary,
                kit::ButtonState::default(),
                None,
                colors,
            );
        }
    }
    let rule = [layout.foot[0], layout.foot[1], layout.foot[2], 1.0];
    scene.shape(UiShape {
        rect: rule,
        fill: tokens::popover_ring(colors.dark),
        ..UiShape::default()
    });
    let enter = kit::format_chord("enter", kit::MAC);
    let keys: Vec<(String, &str)> = if state.menu.is_some() {
        vec![(enter, "choose"), ("esc".into(), "back")]
    } else {
        vec![
            (enter, "or click to run"),
            (
                kit::format_chord(if kit::MAC { "cmd+k" } else { "ctrl+k" }, kit::MAC),
                "pin, give it a key, copy, delete",
            ),
            ("esc".into(), "close"),
        ]
    };
    draw_foot(scene, layout.foot, &keys, colors);
    let _ = faint;
}

fn draw_list(app: &App, scene: &mut UiScene, layout: &Layout, colors: ChromeColors) {
    let state = &app.workflows;
    let muted = tokens::text_secondary(colors.dark);
    let middle = |text: String, color: UiColor, scene: &mut UiScene| {
        words(
            scene,
            [
                layout.list[0] + 12.0,
                layout.list[1] + 16.0,
                layout.list[2] - 24.0,
                20.0,
            ],
            text,
            color,
            13.0,
            false,
        );
    };
    match &state.phase {
        Phase::Loading if state.items.is_empty() => {
            return middle("Looking for workflows\u{2026}".into(), muted, scene);
        }
        Phase::Failed(_) if state.items.is_empty() => {
            return middle(
                "Seyal could not read your workflows.".into(),
                colors.danger,
                scene,
            );
        }
        _ => {}
    }
    if state.items.is_empty() {
        let text = if state.query.trim().is_empty() {
            "No workflows yet. Saved ones show here: pinned, in this project, and only on this Mac."
                .to_owned()
        } else {
            format!(
                "No workflow matches \u{201c}{}\u{201d}.",
                state.query.trim()
            )
        };
        return middle(text, muted, scene);
    }
    for (rect, section) in &layout.headers {
        kit::section_header(
            scene,
            *rect,
            section.title(),
            None,
            None,
            kit::HeaderStyle::Group,
            colors,
        );
    }
    for (rect, hit) in &layout.controls {
        let Hit::Row(index) = hit else { continue };
        let Some(item) = state.items.get(*index) else {
            continue;
        };
        let summary = item.summary();
        let hint = if item.needs_review {
            "Look first".to_owned()
        } else {
            item.key.clone().unwrap_or_default()
        };
        let mut spec = kit::RowSpec::new(&item.name);
        spec.detail = Some(&summary);
        spec.hint = Some(&hint)
            .filter(|hint| !hint.is_empty())
            .map(String::as_str);
        spec.leading = kit::Leading::Tile(process_tile::TileKind::Action("run"));
        kit::menu_row(
            scene,
            *rect,
            &spec,
            if *index == state.selected {
                kit::RowState::Selected
            } else {
                kit::RowState::Normal
            },
            colors,
        );
    }
    kit::scroll_affordance(
        scene,
        layout.list,
        state.first,
        layout.shown(),
        model::lines(&state.items).len(),
        kit::surface_fill(colors),
        colors,
    );
}

fn draw_detail(scene: &mut UiScene, layout: &Layout, detail: &Detail, colors: ChromeColors) {
    let [x, y, w, _] = layout.card;
    words(
        scene,
        [x + PAD + 4.0, y + PAD, w - 2.0 * PAD - 8.0, 24.0],
        detail.name.clone(),
        colors.text,
        16.0,
        true,
    );
    let size = 13.0;
    let mut top = y + PAD + 32.0;
    for line in kit::wrap_lines(&detail.sentence, w - 2.0 * PAD - 8.0, size, 4) {
        words(
            scene,
            [x + PAD + 4.0, top, w - 2.0 * PAD - 8.0, 18.0],
            line,
            tokens::text_secondary(colors.dark),
            size,
            false,
        );
        top += 18.0;
    }
    top += 10.0;
    let bottom = layout.foot[1] - 6.0;
    for (i, step) in detail.steps.iter().enumerate() {
        if top + 20.0 > bottom {
            words(
                scene,
                [x + PAD + 4.0, top, w - 2.0 * PAD - 8.0, 18.0],
                format!("\u{2026} and {} more", detail.steps.len() - i),
                tokens::text_tertiary(colors.dark),
                12.0,
                false,
            );
            break;
        }
        let text = kit::fit_end(step, 13.0, kit::Weight::Regular, w - 2.0 * PAD - 48.0);
        words(
            scene,
            [x + PAD + 4.0, top, 24.0, 18.0],
            format!("{}", i + 1),
            tokens::text_tertiary(colors.dark),
            12.0,
            false,
        );
        words(
            scene,
            [x + PAD + 30.0, top, w - 2.0 * PAD - 40.0, 18.0],
            text,
            colors.text,
            13.0,
            false,
        );
        top += 22.0;
    }
    if let Some(rect) = layout.rect(&Hit::Close) {
        kit::pill_button(
            scene,
            rect,
            "Close",
            kit::ButtonKind::Secondary,
            kit::ButtonState {
                focused: true,
                ..Default::default()
            },
            None,
            colors,
        );
    }
}

// What a screen reader is told.

const A11Y: u64 = cx::A11Y_CX + 0xF_0000;
const A11Y_FIELD: u64 = A11Y + 1;
const A11Y_NOTE: u64 = A11Y + 2;
const A11Y_UNDO: u64 = A11Y + 3;
const A11Y_CLOSE: u64 = A11Y + 4;
const A11Y_ROWS: u64 = A11Y + 0x100;
const A11Y_MENU: u64 = A11Y + 0x80;

pub(super) fn accessible(app: &App) -> panels::AccessiblePanel {
    let state = &app.workflows;
    let mut rows = Vec::new();
    if let Some(detail) = &state.detail {
        rows.push((
            A11Y_NOTE,
            format!("{}. {}", detail.name, detail.sentence),
            false,
        ));
        for (i, step) in detail.steps.iter().enumerate() {
            rows.push((
                A11Y_ROWS + i as u64,
                format!("Step {}: {step}", i + 1),
                false,
            ));
        }
        rows.push((A11Y_CLOSE, "Close".into(), true));
    } else {
        let field = if state.query.is_empty() {
            "Find a workflow, search field".to_owned()
        } else {
            format!("Find a workflow, search field: {}", state.query)
        };
        rows.push((A11Y_FIELD, field, state.menu.is_none()));
        match (&state.menu, &state.phase) {
            (Some(menu), _) => {
                if let Some(item) = state.items.get(menu.item) {
                    for (i, (_, title)) in state.choices(item).iter().enumerate() {
                        rows.push((
                            A11Y_MENU + i as u64,
                            format!("{title}, {}", item.name),
                            i == menu.selected,
                        ));
                    }
                }
            }
            (None, Phase::Loading) if state.items.is_empty() => {
                rows.push((A11Y_NOTE, "Looking for workflows".into(), false));
            }
            (None, _) => {
                for (i, item) in state.items.iter().enumerate() {
                    let key = item
                        .key
                        .as_deref()
                        .map_or_else(String::new, |k| format!(", key {k}"));
                    let look = if item.needs_review {
                        ", look first"
                    } else {
                        ""
                    };
                    rows.push((
                        A11Y_ROWS + i as u64,
                        format!(
                            "{}, {}, {}{key}{look}",
                            item.name,
                            item.section().title(),
                            item.summary()
                        ),
                        i == state.selected,
                    ));
                }
            }
        }
        if let Some(message) = &state.message {
            rows.push((A11Y_NOTE, message.clone(), false));
        }
        if state.undo.is_some() {
            rows.push((A11Y_UNDO, "Undo".into(), false));
        }
    }
    panels::AccessiblePanel {
        id: A11Y,
        label: "Workflows".into(),
        rows,
    }
}

impl App {
    pub(in crate::app) fn workflows_accessible_click(&mut self, node: u64) {
        if node == A11Y_CLOSE {
            self.workflows.detail = None;
        } else if node == A11Y_UNDO {
            self.workflows_undo();
        } else if let Some(menu) = &self.workflows.menu {
            if (A11Y_MENU..A11Y_MENU + 8).contains(&node)
                && let Some(item) = self.workflows.items.get(menu.item)
                && let Some((choice, _)) = self
                    .workflows
                    .choices(item)
                    .get((node - A11Y_MENU) as usize)
                    .copied()
            {
                let index = menu.item;
                self.workflows_choose(index, choice);
            }
        } else if node >= A11Y_ROWS {
            let index = (node - A11Y_ROWS) as usize;
            if index < self.workflows.items.len() {
                self.workflows.selected = index;
                self.workflows_activate(index);
            }
        }
    }
}
