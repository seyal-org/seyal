//! Where the parts of the save form sit, how they are drawn, and what a screen reader is told.
//! Hit targets use the rectangles the paint uses.

use super::{
    list_draw::{draw_foot, origin, words},
    save::{Focus, Save, Step},
    *,
};
use crate::app::{
    appearance::ChromeColors,
    field_editor::Line,
    gpu::{UiRect, UiScene, UiShape},
    kit, scene,
    text_edit::{Face, TextEditState},
    tokens,
};

const PAD: f32 = 16.0;
const HEAD: f32 = 56.0;
const LABEL: f32 = 20.0;
const ROW: f32 = 36.0;
const FOOT: f32 = 56.0;
const CHIP_H: f32 = 34.0;
const SHOWN: usize = 6;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Hit {
    Name,
    Check(usize),
    Text(usize),
    Add,
    Chip(usize),
    ValueName,
    MakeValue,
    Place(bool),
    Cancel,
    Save,
}

pub(super) struct Layout {
    pub(super) card: UiRect,
    pub(super) name_label: UiRect,
    pub(super) steps_label: UiRect,
    pub(super) values_label: UiRect,
    pub(super) place_label: UiRect,
    pub(super) foot: UiRect,
    /// The step rows shown: index, checkbox, text field.
    pub(super) rows: Vec<(usize, UiRect, UiRect)>,
    pub(super) controls: Vec<(UiRect, Hit)>,
}

impl Layout {
    pub(super) fn for_app(app: &App) -> Option<Self> {
        let [_, _, width, height] = app.geometry().viewport;
        Some(Self::new(
            width,
            height,
            app.workflows.save.as_ref()?,
            app.workflows.anchor,
        ))
    }

    pub(super) fn new(width: f32, height: f32, save: &Save, anchor: Option<[f32; 4]>) -> Self {
        let w = (width - 32.0).clamp(0.0, 760.0);
        let (left, top) = origin(width, height, w, anchor);
        // Everything but the step rows: the head, the name, the labels, the values, the place and
        // the foot.
        let fixed = HEAD
            + (LABEL + kit::FIELD_HEIGHT + 10.0)
            + LABEL
            + 6.0
            + (LABEL + CHIP_H + 8.0)
            + (LABEL + kit::FIELD_HEIGHT + 10.0)
            + FOOT;
        // In a window too short for the form below its button, it goes to the top instead.
        let top = if fixed + ROW > height - top - 12.0 {
            12.0
        } else {
            top
        };
        let inner = (w - 2.0 * PAD).max(0.0);
        let x = left + PAD;
        let room = (height - top - 12.0).max(0.0);
        // Rows that fit: all (up to a few) when there is room, fewer in a short window.
        let mut shown = save.steps.len().min(SHOWN);
        while shown > 1 && fixed + shown as f32 * ROW > room {
            shown -= 1;
        }
        let first = if save.steps.len() <= shown {
            0
        } else {
            let focus = match save.focus {
                Focus::Check(i) | Focus::Text(i) => i,
                _ => 0,
            };
            focus
                .saturating_sub(shown - 1)
                .min(save.steps.len() - shown)
        };
        let total = fixed + shown as f32 * ROW;
        let card = [left, top, w, total.min(room.max(fixed))];
        let mut y = top + HEAD;
        let name_label = [x, y, inner, LABEL];
        let name = [x, y + LABEL, inner, kit::FIELD_HEIGHT];
        y += LABEL + kit::FIELD_HEIGHT + 10.0;
        let steps_label = [x, y, inner, LABEL];
        y += LABEL;
        let mut controls = vec![(name, Hit::Name)];
        let mut rows = Vec::new();
        for index in first..(first + shown).min(save.steps.len()) {
            let check = [x + 4.0, y + (ROW - 18.0) * 0.5, 18.0, 18.0];
            let text = [x + 34.0, y + 2.0, (inner - 34.0).max(0.0), ROW - 4.0];
            controls.push((check, Hit::Check(index)));
            controls.push((text, Hit::Text(index)));
            rows.push((index, check, text));
            y += ROW;
        }
        // A last control of the list: one more step.
        let add_w = kit::button_width("Add a Step", None, true);
        let add = [x + inner - add_w, steps_label[1], add_w, LABEL];
        controls.push((add, Hit::Add));
        y += 6.0;
        let values_label = [x, y, inner, LABEL];
        y += LABEL;
        let mut cx = x;
        for (i, value) in save.values.iter().enumerate() {
            let text = format!("{}  {}", value.name, value.kind.title());
            let cw = (kit::text_width(&text, 13.0) + 24.0).min(inner);
            if cx + cw > x + inner {
                break;
            }
            controls.push(([cx, y, cw, CHIP_H], Hit::Chip(i)));
            cx += cw + 8.0;
        }
        let make_w = kit::button_width("Ask for Selection", None, true);
        let name_w = 150.0;
        let make = [x + inner - make_w, y, make_w, CHIP_H];
        let value_name = [make[0] - 8.0 - name_w, y, name_w, CHIP_H];
        controls.push((make, Hit::MakeValue));
        controls.push((value_name, Hit::ValueName));
        y += CHIP_H + 8.0;
        let place_label = [x, y, inner, LABEL];
        let place = [x, y + LABEL, inner, kit::FIELD_HEIGHT];
        let half = place[2] * 0.5;
        controls.push(([place[0], place[1], half, place[3]], Hit::Place(false)));
        controls.push((
            [place[0] + half, place[1], half, place[3]],
            Hit::Place(true),
        ));
        let foot = [left, card[1] + card[3] - FOOT, w, FOOT];
        let save_w = kit::button_width("Save", None, false);
        let cancel_w = kit::button_width("Cancel", None, false);
        let by = foot[1] + (FOOT - kit::BUTTON_HEIGHT) * 0.5;
        let save_rect = [
            foot[0] + foot[2] - PAD - save_w,
            by,
            save_w,
            kit::BUTTON_HEIGHT,
        ];
        controls.push((save_rect, Hit::Save));
        controls.push((
            [
                save_rect[0] - 10.0 - cancel_w,
                by,
                cancel_w,
                kit::BUTTON_HEIGHT,
            ],
            Hit::Cancel,
        ));
        Self {
            card,
            name_label,
            steps_label,
            values_label,
            place_label,
            foot,
            rows,
            controls,
        }
    }

    pub(super) fn hit(&self, point: [f32; 2]) -> Option<Hit> {
        // Later controls sit on top of earlier ones (the chips over nothing, the buttons last).
        self.controls
            .iter()
            .rev()
            .find(|(rect, _)| scene::contains(*rect, point))
            .map(|(_, hit)| hit.clone())
    }

    pub(super) fn rect(&self, hit: &Hit) -> Option<UiRect> {
        self.controls
            .iter()
            .find(|(_, h)| h == hit)
            .map(|(r, _)| *r)
    }
}

fn field(
    app: &App,
    scene: &mut UiScene,
    rect: UiRect,
    text: &str,
    edit: &TextEditState,
    focused: bool,
    mono: bool,
    hint: &str,
    colors: ChromeColors,
) {
    scene.shape(UiShape {
        rect,
        fill: tokens::field(colors.dark),
        border: if focused { colors.accent } else { [0; 4] },
        border_width: focused.then_some(2.0),
        radii: [11.0; 4],
        ..UiShape::default()
    });
    let inner = [rect[0] + 12.0, rect[1], (rect[2] - 24.0).max(0.0), rect[3]];
    Line {
        text,
        edit,
        preedit: focused.then_some(app.preedit.as_str()),
    }
    .draw_face(scene, inner, Face { size: 13.5, mono }, hint, colors);
}

pub(super) fn draw(app: &App, scene: &mut UiScene, width: f32, height: f32) {
    let colors = app.chrome_colors();
    let Some(save) = app.workflows.save.as_ref() else {
        return;
    };
    let layout = Layout::new(width, height, save, app.workflows.anchor);
    scene.start_overlay();
    scene.shape(UiShape {
        rect: [0.0, 0.0, width, height],
        fill: tokens::scrim(colors.dark),
        ..UiShape::default()
    });
    scene.start_popover();
    kit::popover_surface(scene, layout.card, kit::Radius::Popover, colors);
    let [x, y, w, _] = layout.card;
    let muted = tokens::text_secondary(colors.dark);
    kit::glyph_tile(
        scene,
        [x + PAD, y + PAD],
        36.0,
        process_tile::TileKind::Workflow,
        None,
        kit::surface_fill(colors),
        colors,
    );
    words(
        scene,
        [x + PAD + 48.0, y + PAD, w - 2.0 * PAD - 48.0, 36.0],
        "Save as a workflow",
        colors.text,
        17.0,
        true,
    );
    words(scene, layout.name_label, "Name", colors.text, 12.5, true);
    if let Some(rect) = layout.rect(&Hit::Name) {
        field(
            app,
            scene,
            rect,
            &save.name,
            &save.name_edit,
            save.focus == Focus::Name,
            false,
            "What you call it",
            colors,
        );
    }
    let label = "Steps";
    words(scene, layout.steps_label, label, colors.text, 12.5, true);
    let from = if save.from_tab > 0 {
        format!("from this tab, newest {}", save.from_tab)
    } else {
        "one command on each line".to_owned()
    };
    words(
        scene,
        [
            layout.steps_label[0] + kit::text_width_w(label, 12.5, kit::Weight::Medium) + 6.0,
            layout.steps_label[1],
            layout.steps_label[2],
            LABEL,
        ],
        &from,
        muted,
        12.0,
        false,
    );
    for (index, check, text) in &layout.rows {
        let step: &Step = &save.steps[*index];
        let focused = matches!(save.focus, Focus::Text(i) if i == *index);
        scene.shape(UiShape {
            rect: *check,
            fill: if step.on {
                colors.accent
            } else {
                tokens::field(colors.dark)
            },
            border: if matches!(save.focus, Focus::Check(i) if i == *index) {
                colors.accent
            } else {
                tokens::popover_ring(colors.dark)
            },
            border_width: Some(1.5),
            radii: [5.0; 4],
            ..UiShape::default()
        });
        if step.on {
            words(scene, *check, "\u{2713}", [255, 255, 255, 255], 13.0, true);
        }
        let room = step.note.map_or(0.0, |n| kit::text_width(n, 12.0) + 16.0);
        let body = [text[0], text[1], (text[2] - room).max(0.0), text[3]];
        field(
            app,
            scene,
            body,
            &step.text,
            &step.edit,
            focused,
            true,
            "A command",
            colors,
        );
        if let Some(note) = step.note {
            words(
                scene,
                [text[0] + text[2] - room + 8.0, text[1], room - 8.0, text[3]],
                note,
                muted,
                12.0,
                false,
            );
        }
    }
    if let Some(rect) = layout.rect(&Hit::Add) {
        kit::pill_button(
            scene,
            rect,
            "Add a Step",
            kit::ButtonKind::Secondary,
            kit::ButtonState::default(),
            None,
            colors,
        );
    }
    let label = "Ask each time";
    words(scene, layout.values_label, label, colors.text, 12.5, true);
    words(
        scene,
        [
            layout.values_label[0] + kit::text_width_w(label, 12.5, kit::Weight::Medium) + 6.0,
            layout.values_label[1],
            layout.values_label[2],
            LABEL,
        ],
        "Select a part of a command to add one",
        muted,
        12.0,
        false,
    );
    for (i, value) in save.values.iter().enumerate() {
        if let Some(rect) = layout.rect(&Hit::Chip(i)) {
            scene.shape(UiShape {
                rect,
                fill: tokens::field(colors.dark),
                radii: [11.0; 4],
                ..UiShape::default()
            });
            let text = format!("{}  {}", value.name, value.kind.title());
            words(
                scene,
                [rect[0] + 12.0, rect[1], rect[2] - 24.0, rect[3]],
                &text,
                colors.text,
                13.0,
                false,
            );
        }
    }
    if let Some(rect) = layout.rect(&Hit::ValueName) {
        field(
            app,
            scene,
            rect,
            &save.value_name,
            &save.value_edit,
            save.focus == Focus::ValueName,
            false,
            "Its name",
            colors,
        );
    }
    if let Some(rect) = layout.rect(&Hit::MakeValue) {
        let ready = save.last_text.is_some_and(|i| save.selection(i).is_some());
        kit::pill_button(
            scene,
            rect,
            "Ask for Selection",
            kit::ButtonKind::Secondary,
            kit::ButtonState {
                disabled: !ready,
                ..Default::default()
            },
            None,
            colors,
        );
    }
    words(
        scene,
        layout.place_label,
        "Keep it in",
        colors.text,
        12.5,
        true,
    );
    if let Some(first) = layout.rect(&Hit::Place(false)) {
        let tray = [first[0], first[1], first[2] * 2.0, first[3]];
        kit::segmented(
            scene,
            tray,
            &["Only on this Mac", "This project, for everyone who has it"],
            usize::from(save.project),
            kit::SegSize::Standard,
            colors,
        );
    }
    scene.shape(UiShape {
        rect: [layout.foot[0], layout.foot[1], layout.foot[2], 1.0],
        fill: tokens::popover_ring(colors.dark),
        ..UiShape::default()
    });
    let said = save
        .wrong
        .clone()
        .unwrap_or_else(|| "Nothing runs when you save.".to_owned());
    let left_w = layout.foot[2] - 2.0 * PAD - 220.0;
    words(
        scene,
        [layout.foot[0] + PAD, layout.foot[1], left_w.max(0.0), FOOT],
        &said,
        if save.wrong.is_some() {
            colors.danger
        } else {
            muted
        },
        12.5,
        false,
    );
    if let Some(rect) = layout.rect(&Hit::Cancel) {
        kit::pill_button(
            scene,
            rect,
            "Cancel",
            kit::ButtonKind::Secondary,
            kit::ButtonState::default(),
            None,
            colors,
        );
    }
    if let Some(rect) = layout.rect(&Hit::Save) {
        kit::pill_button(
            scene,
            rect,
            "Save",
            kit::ButtonKind::Primary,
            kit::ButtonState {
                disabled: app.workflows.busy(),
                ..Default::default()
            },
            None,
            colors,
        );
    }
    let _ = draw_foot;
}

// What a screen reader is told.

const A11Y: u64 = cx::A11Y_CX + 0xF_0000 + 0x4000;

pub(super) fn accessible(save: &Save) -> panels::AccessiblePanel {
    let mut rows = vec![(
        A11Y,
        "Save as a workflow. Nothing runs when you save.".to_owned(),
        false,
    )];
    rows.push((
        A11Y + 1,
        format!("Name, {}", save.name),
        save.focus == Focus::Name,
    ));
    for (i, step) in save.steps.iter().enumerate() {
        let state = if step.on { "on" } else { "off" };
        let note = step.note.map_or_else(String::new, |n| format!(", {n}"));
        rows.push((
            A11Y + 0x10 + i as u64,
            format!("Step {}, {state}, {}{note}", i + 1, step.text),
            matches!(save.focus, Focus::Check(n) | Focus::Text(n) if n == i),
        ));
    }
    for (i, value) in save.values.iter().enumerate() {
        rows.push((
            A11Y + 0x100 + i as u64,
            format!("Asked each time: {}, {}", value.name, value.kind.title()),
            false,
        ));
    }
    rows.push((
        A11Y + 2,
        if save.project {
            "Kept in this project, for everyone who has it".to_owned()
        } else {
            "Kept only on this Mac".to_owned()
        },
        save.focus == Focus::Place,
    ));
    if let Some(wrong) = &save.wrong {
        rows.push((A11Y + 3, format!("Problem: {wrong}"), false));
    }
    rows.push((A11Y + 4, "Cancel".into(), false));
    rows.push((A11Y + 5, "Save".into(), false));
    panels::AccessiblePanel {
        id: A11Y + 6,
        label: "Save as a workflow".into(),
        rows,
    }
}

impl App {
    pub(in crate::app) fn workflows_save_accessible_click(&mut self, node: u64) -> bool {
        if self.workflows.save.is_none() {
            return false;
        }
        match node.checked_sub(A11Y) {
            Some(4) => self.workflows_save_cancel(),
            Some(5) => self.workflows_save(),
            Some(n) if (0x10..0x100).contains(&n) => {
                let at = (n - 0x10) as usize;
                if let Some(save) = &mut self.workflows.save
                    && let Some(step) = save.steps.get_mut(at)
                {
                    step.on = !step.on;
                    save.focus = Focus::Check(at);
                }
            }
            _ => return false,
        }
        true
    }
}
