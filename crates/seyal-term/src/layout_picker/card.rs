//! The picker uses the window's popover surface, fields and controls. Its pictures are shapes.

use super::*;
use crate::app::{
    appearance::ChromeColors,
    gpu::{UiColor, UiText},
    kit, scene, tokens,
};

const PADDING: f32 = 14.0;
const GAP: f32 = 8.0;
const CLEAR: UiColor = [0; 4];

pub(super) struct Layout {
    pub(super) panel: Rect,
    pub(super) text: f32,
    pub(super) columns: usize,
    pub(super) saved_visible: usize,
    header: Rect,
    status: Rect,
    yours: Rect,
    instruction: Rect,
    pub(super) controls: Vec<(Rect, Hit)>,
}

fn band(rect: Rect, offset: f32, h: f32) -> Rect {
    [rect[0], rect[1] + offset, rect[2], h]
}

fn inset([x, y, w, h]: Rect, size: f32) -> Rect {
    [
        x + size,
        y + size,
        (w - 2.0 * size).max(0.0),
        (h - 2.0 * size).max(0.0),
    ]
}

fn spread(controls: &mut Vec<(Rect, Hit)>, row: Rect, hits: impl IntoIterator<Item = Hit>) {
    let hits: Vec<_> = hits.into_iter().collect();
    let width = (row[2] + GAP) / hits.len().max(1) as f32;
    controls.extend(hits.into_iter().enumerate().map(|(i, hit)| {
        (
            [
                row[0] + width * i as f32,
                row[1],
                (width - GAP).max(0.0),
                row[3],
            ],
            hit,
        )
    }));
}

impl Layout {
    pub(super) fn for_app(app: &App) -> Self {
        let geometry = app.geometry();
        let [x, _, workspace, _] = geometry.workspace;
        let [_, _, w, h] = geometry.viewport;
        Self::new(
            [x, workspace, w, h],
            app.appearance.metrics.text_size,
            &app.layout_picker,
        )
    }

    pub(super) fn new([x, workspace, w, h]: [f32; 4], text: f32, state: &State) -> Self {
        let anchor = if workspace >= 320.0 { workspace } else { w };
        let width = (anchor - 24.0).clamp(0.0, 756.0);
        let x = if workspace >= 320.0 { x } else { 0.0 };
        let text = text.max(11.0);
        let line = text + 7.0;
        let row = (text + 13.0).max(29.0);
        let content_width = (width - 2.0 * PADDING).max(0.0);
        let columns = if content_width >= 4.0 * (text * 10.0 + GAP) {
            4
        } else if content_width >= 2.0 * (text * 8.0 + GAP) {
            2
        } else {
            1
        };
        let all_rows = PRESETS.len().div_ceil(columns);
        let fixed = 2.0 * PADDING + 3.0 * line + 3.0 * row + 3.0 * GAP;
        let wanted_tile = line * 3.0 + 64.0;
        let available = (h - 24.0 - fixed).max(0.0);
        let rows = ((available / wanted_tile).floor() as usize).clamp(1, all_rows);
        let tile = (available / rows as f32 - GAP).clamp(0.0, wanted_tile);
        let editing = state.editing.is_some();
        let grid = state.open.is_some() && !editing;
        let grid_height = if grid {
            rows as f32 * (tile + GAP)
        } else {
            0.0
        };
        let height = if editing {
            2.0 * PADDING + 4.0 * row + line
        } else {
            fixed + grid_height
        };
        let panel = [
            x + (anchor - width) / 2.0,
            ((h - height) / 2.0).max(0.0),
            width,
            height.min(h),
        ];
        let content = inset(panel, PADDING);
        let header = band(content, 0.0, line + GAP);
        let status = band(content, line + GAP, 2.0 * line);
        let mut controls = Vec::new();
        let mut saved_visible = 0;
        let mut yours = [0.0; 4];
        let mut instruction = [0.0; 4];

        if editing {
            controls.push((band(content, 3.0 * line + GAP, row), Hit::Field));
            spread(
                &mut controls,
                band(content, 3.0 * line + row + 2.0 * GAP, row),
                [Hit::Keep, Hit::Cancel],
            );
        } else {
            let grid_top = line + GAP;
            if grid {
                let active_row = match state.focus {
                    Some(Hit::Preset(i)) => i / columns,
                    _ => 0,
                };
                let first = active_row.saturating_sub(rows - 1).min(all_rows - rows);
                for row_at in 0..rows {
                    let index = (first + row_at) * columns;
                    let band = band(content, grid_top + row_at as f32 * (tile + GAP), tile);
                    spread(
                        &mut controls,
                        band,
                        (index..(index + columns).min(PRESETS.len())).map(Hit::Preset),
                    );
                }
            }
            let mid = grid_top + grid_height;
            yours = band(content, mid, line);
            if let Some(offer) = &state.open {
                let count = offer.saved.len();
                let selected = match state.choice {
                    Some(Hit::Saved(i)) => i,
                    _ => 0,
                };
                saved_visible = ((content[2] / (text * 8.0 + GAP)) as usize).max(1);
                let paging = count > saved_visible;
                if paging {
                    saved_visible = saved_visible.saturating_sub(2).max(1);
                }
                let first = selected / saved_visible * saved_visible;
                let mut chips = Vec::new();
                if paging && first > 0 {
                    chips.push(Hit::Earlier);
                }
                chips.extend((first..(first + saved_visible).min(count)).map(Hit::Saved));
                if paging && first + saved_visible < count {
                    chips.push(Hit::Later);
                }
                spread(&mut controls, band(content, mid + line, row), chips);

                let mut actions = vec![Hit::Save];
                if state.saved().is_some() {
                    actions.extend([Hit::Rename, Hit::Delete]);
                }
                if state.undo.is_some() {
                    actions.push(Hit::Undo);
                }
                spread(
                    &mut controls,
                    band(content, mid + line + row + GAP, row),
                    actions,
                );
            }
            instruction = band(content, mid + line + 2.0 * row + GAP, line);
            let footer = band(content, mid + 2.0 * line + 2.0 * row + 2.0 * GAP, row);
            if state.open.is_some() && state.lease.is_some() {
                spread(&mut controls, footer, [Hit::Keep, Hit::NewTab, Hit::Cancel]);
            } else {
                spread(&mut controls, footer, [Hit::Cancel]);
            }
        }
        // Hit targets share the exact rectangles used for paint. A very short window
        // cannot pick through the bottom of the card.
        controls.retain(|(rect, _)| {
            rect[2] > 0.0 && rect[3] > 0.0 && rect[1] + rect[3] <= panel[1] + panel[3]
        });
        Self {
            panel,
            text,
            columns,
            saved_visible,
            header,
            status,
            yours,
            instruction,
            controls,
        }
    }

    pub(super) fn hit(&self, point: [f32; 2]) -> Option<Hit> {
        self.controls
            .iter()
            .find(|(rect, _)| scene::contains(*rect, point))
            .map(|(_, hit)| hit.clone())
    }

    pub(super) fn field(&self) -> Option<Rect> {
        self.controls
            .iter()
            .find(|(_, hit)| *hit == Hit::Field)
            .map(|(rect, _)| inset(*rect, 4.0))
    }

    pub(super) fn stops(&self, state: &State) -> Vec<Hit> {
        let Some(open) = &state.open else {
            return vec![Hit::Cancel];
        };
        let mut stops: Vec<_> = (0..PRESETS.len()).map(Hit::Preset).collect();
        stops.extend((0..open.saved.len()).map(Hit::Saved));
        stops.extend(
            self.controls
                .iter()
                .map(|(_, hit)| hit)
                .filter(|hit| {
                    !matches!(
                        hit,
                        Hit::Preset(_) | Hit::Saved(_) | Hit::Earlier | Hit::Later
                    )
                })
                .cloned(),
        );
        stops
    }
}

fn label(
    scene: &mut UiScene,
    rect: Rect,
    words: impl Into<String>,
    color: UiColor,
    size: f32,
    weight: bool,
) {
    if rect[2] > 0.0 && rect[3] > 0.0 {
        scene.text(UiText {
            rect,
            text: text_safe::clean(&words.into()),
            color,
            size,
            weight,
            ..Default::default()
        });
    }
}

fn tile_words(item: &Choice, index: usize, narrow: Option<u64>) -> String {
    if let Some(columns) = narrow {
        format!("Window too narrow, {columns} letters")
    } else if matches!(index, 0 | 2) && item.overflow > 0 {
        format!("2 shown, {} get their own tab", item.overflow)
    } else {
        PRESETS[index].2.into()
    }
}

fn draw_tile(
    scene: &mut UiScene,
    bounds: Rect,
    index: usize,
    selected: bool,
    item: &Choice,
    narrow: Option<u64>,
    colors: ChromeColors,
) {
    let text = colors.metrics.text_size.max(11.0);
    let surface = tokens::composite(tokens::field(colors.dark), kit::surface_fill(colors));
    let fill = if selected {
        tokens::accent_tint(surface, colors.accent)
    } else {
        surface
    };
    let muted = tokens::readable(tokens::text_secondary(colors.dark), &[fill], 4.5);
    let border = if selected { colors.accent } else { CLEAR };
    chrome::shape(scene, bounds, 10.0, fill, border);

    let inside = inset(bounds, GAP);
    let picture_height = (inside[3] - 3.0 * (text + 5.0)).max(0.0);
    let picture_width = inside[2].min(picture_height * 1.9);
    let shadow_ink = tokens::composite(
        [
            muted[0],
            muted[1],
            muted[2],
            if narrow.is_some() { 64 } else { 128 },
        ],
        fill,
    );
    for (i, [x, y, w, h]) in item.picture.iter().copied().enumerate() {
        let pane = [
            inside[0] + picture_width * x,
            inside[1] + picture_height * y,
            (picture_width * w - 2.0).max(0.0),
            (picture_height * h - 2.0).max(0.0),
        ];
        let ink = if index == 0 && selected && i == 1 && narrow.is_none() {
            colors.accent
        } else {
            shadow_ink
        };
        chrome::shape(scene, pane, 3.0, ink, CLEAR);
    }
    if index == 1 && picture_height >= 10.0 {
        chrome::shape(
            scene,
            [
                inside[0],
                inside[1] + picture_height * 0.94,
                picture_width * 0.98,
                3.0,
            ],
            1.5,
            shadow_ink,
            CLEAR,
        );
    }
    let line = text + 5.0;
    let y = picture_height + 1.0;
    label(
        scene,
        band(inside, y, line),
        PRESETS[index].1,
        if narrow.is_some() { muted } else { colors.text },
        text,
        true,
    );
    // Put the number on its own line so it can be read even at large UI text sizes.
    if let Some(columns) = narrow {
        label(
            scene,
            band(inside, y + line, line),
            "Window too narrow",
            muted,
            (text - 1.0).max(10.0),
            false,
        );
        label(
            scene,
            band(inside, y + 2.0 * line, line),
            format!("{columns} letters"),
            muted,
            (text - 1.0).max(10.0),
            false,
        );
    } else {
        label(
            scene,
            band(inside, y + line, line),
            tile_words(item, index, None),
            muted,
            (text - 1.0).max(10.0),
            false,
        );
    }
}

fn control_label(hit: &Hit, state: &State, width: f32, text: f32) -> String {
    match hit {
        Hit::Saved(i) => state
            .open
            .as_ref()
            .and_then(|offer| offer.saved.get(*i))
            .map_or_else(String::new, |choice| choice.id.clone()),
        Hit::Earlier => "‹".into(),
        Hit::Later => "›".into(),
        Hit::Save if width < text * 15.0 => "Save Layout…".into(),
        Hit::Save => "Save This Tab as a Layout…".into(),
        Hit::Rename => "Rename…".into(),
        Hit::Delete => "Delete".into(),
        Hit::Undo => "Undo".into(),
        Hit::Keep if state.editing.is_some() => "Save".into(),
        Hit::Keep => format!("{} keep", kit::format_chord("enter", kit::MAC)),
        Hit::NewTab if !kit::MAC && width < 128.0 => "New tab".into(),
        Hit::NewTab => format!("{} in a new tab", kit::format_chord("alt+enter", kit::MAC)),
        Hit::Cancel if state.editing.is_some() => "Cancel".into(),
        Hit::Cancel => "Esc as it was".into(),
        _ => String::new(),
    }
}

pub(super) fn draw(app: &App, scene: &mut UiScene, layout: Layout) {
    let state = &app.layout_picker;
    let colors = app.chrome_colors();
    let geometry = app.geometry();
    let muted = tokens::text_secondary(colors.dark);
    let text = layout.text;
    kit::popover_surface(scene, layout.panel, kit::Radius::Dialog, colors);
    let mut header = layout.header;
    if let Some(offer) = &state.open
        && header[2] >= 360.0
    {
        let count = (text * 11.0).min(header[2] / 2.0);
        header[2] -= count;
        label(
            scene,
            [header[0] + header[2], header[1], count, header[3]],
            format!("{} panes in this tab", offer.count),
            muted,
            text,
            false,
        );
    }
    label(scene, header, TITLE, colors.text, text + 4.0, true);

    if state.editing.is_none() && state.open.is_some() {
        let empty = state
            .open
            .as_ref()
            .is_some_and(|offer| offer.saved.is_empty());
        label(
            scene,
            layout.yours,
            if empty {
                "Yours  ·  No saved layouts"
            } else {
                "Yours"
            },
            colors.text,
            text,
            true,
        );
    }
    let status = if let Some(message) = state.status() {
        Some(message)
    } else if state.applying() {
        Some("Working…")
    } else if state
        .editing
        .as_ref()
        .is_some_and(|editing| editing.old.is_some())
    {
        Some("Rename saved layout")
    } else if state.editing.is_some() {
        Some("Name this layout")
    } else if state.pending.is_some_and(|(_, op)| op == Operation::Open) {
        Some("Loading layouts…")
    } else if state
        .pending
        .is_some_and(|(_, op)| op == Operation::Preview)
    {
        Some("Showing preview…")
    } else if let Some(columns) = state
        .saved()
        .and_then(|choice| choice.warning_columns(geometry))
    {
        label(
            scene,
            layout.instruction,
            format!("Window too narrow, {columns} letters"),
            muted,
            text,
            false,
        );
        None
    } else {
        Some("Arrow keys show it behind this card")
    };
    if let Some(status) = status {
        let bounds = if state.open.is_some() && state.editing.is_none() {
            layout.instruction
        } else {
            layout.status
        };
        label(scene, bounds, status, muted, text, false);
    }
    for (bounds, hit) in &layout.controls {
        match hit {
            Hit::Preset(index) => {
                if let Some(item) = state
                    .open
                    .as_ref()
                    .and_then(|offer| offer.presets.get(*index))
                {
                    draw_tile(
                        scene,
                        *bounds,
                        *index,
                        state.focus.as_ref() == Some(hit),
                        item,
                        item.warning_columns(geometry),
                        colors,
                    );
                }
            }
            Hit::Field => {
                chrome::shape(
                    scene,
                    *bounds,
                    5.0,
                    tokens::field(colors.dark),
                    colors.accent,
                );
                if let (Some(line), Some(field)) = (state.line(&app.preedit), layout.field()) {
                    line.draw(scene, field, text, "", colors);
                }
            }
            _ => {
                let disabled = state.applying()
                    || *hit == Hit::Keep && state.editing.is_none() && !state.ready()
                    || *hit == Hit::NewTab && !state.can_open_new_tab();
                let words = control_label(hit, state, bounds[2], text);
                kit::pill_button(
                    scene,
                    *bounds,
                    &words,
                    kit::ButtonKind::Secondary,
                    kit::ButtonState {
                        focused: state.focus.as_ref() == Some(hit),
                        disabled,
                        ..Default::default()
                    },
                    None,
                    colors,
                );
            }
        }
    }
}

const A11Y_LAYOUT_PICKER: u64 = 0x7802_0000;
const A11Y_LAYOUT_TARGETS: u64 = 1 << 52;

fn control_id(state: &State, hit: &Hit) -> Option<u64> {
    let fixed = match hit {
        Hit::Preset(at) => 1 + *at as u64,
        Hit::Earlier => 16,
        Hit::Later => 17,
        Hit::Save => 18,
        Hit::Undo => 19,
        Hit::Keep => 20,
        Hit::NewTab => 21,
        Hit::Cancel => 22,
        Hit::Field => return None,
        Hit::Saved(_) | Hit::Rename | Hit::Delete => {
            let offer = state.open.as_ref()?;
            let (at, operation) = match (hit, &state.choice) {
                (Hit::Saved(at), _) => (*at, 0),
                (Hit::Rename, Some(Hit::Saved(at))) => (*at, 1),
                (Hit::Delete, Some(Hit::Saved(at))) => (*at, 2),
                _ => return None,
            };
            return Some(A11Y_LAYOUT_TARGETS + (offer.id << 16) + (at as u64 * 3) + operation);
        }
    };
    Some(A11Y_LAYOUT_PICKER + fixed)
}

impl App {
    pub(in crate::app) fn layout_picker_a11y(&self) -> panels::AccessiblePanel {
        let state = &self.layout_picker;
        let layout = Layout::for_app(self);
        let rows = layout
            .controls
            .iter()
            .filter_map(|(bounds, hit)| {
                let words = match hit {
                    Hit::Preset(at) => {
                        let item = state.open.as_ref()?.presets.get(*at)?;
                        format!(
                            "{}, {}",
                            PRESETS[*at].1,
                            tile_words(item, *at, item.warning_columns(self.geometry()))
                        )
                    }
                    Hit::Field => return None,
                    Hit::Saved(at) => {
                        let choice = state.open.as_ref()?.saved.get(*at)?;
                        format!(
                            "{}{}",
                            choice.id,
                            choice
                                .unavailable
                                .as_ref()
                                .map_or_else(String::new, |why| format!(". {why}"))
                        )
                    }
                    _ => control_label(hit, state, bounds[2], layout.text),
                };
                Some((
                    control_id(state, hit)?,
                    words,
                    state.focus.as_ref() == Some(hit),
                ))
            })
            .collect();
        panels::AccessiblePanel {
            id: A11Y_LAYOUT_PICKER,
            label: TITLE.into(),
            rows,
        }
    }

    pub(in crate::app) fn layout_picker_a11y_click(&mut self, node: u64) -> bool {
        if self.overlay != Overlay::ChooseLayout {
            return false;
        }
        let layout = Layout::for_app(self);
        let Some((_, hit)) = layout
            .controls
            .iter()
            .find(|(_, hit)| control_id(&self.layout_picker, hit) == Some(node))
        else {
            return false;
        };
        self.press_layout_control(hit.clone());
        true
    }
}
