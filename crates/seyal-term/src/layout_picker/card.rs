//! The picker uses the window's popover surface, fields and controls. Its pictures are shapes.

use super::words;
use super::*;
use crate::app::{
    appearance::ChromeColors,
    gpu::{UiColor, UiText},
    kit, scene, tokens,
};

const PADDING: f32 = 14.0;
const GAP: f32 = 8.0;
const CLEAR: UiColor = [0; 4];
/// Room kept between the card and the edges of the workspace.
const MARGIN: f32 = 8.0;

pub(super) struct Layout {
    pub(super) panel: Rect,
    pub(super) text: f32,
    pub(super) columns: usize,
    pub(super) saved_visible: usize,
    /// The first shown row of the pictures, how many rows show, and how many there are.
    pub(super) scroll: (usize, usize, usize),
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
        let [x, y, workspace, height] = geometry.workspace;
        let [_, _, w, _] = geometry.viewport;
        // The card stays inside the workspace and below the pane headers.
        let top = y + scene::HEADER_HEIGHT + MARGIN;
        let bottom = y + height - MARGIN;
        Self::new(
            [x, workspace, w, top],
            bottom,
            app.appearance.metrics.text_size,
            &app.layout_picker,
        )
    }

    /// `[x, workspace width, window width, top]` and the lowest `bottom` the card may reach.
    pub(super) fn new(
        [x, workspace, w, top]: [f32; 4],
        bottom: f32,
        text: f32,
        state: &State,
    ) -> Self {
        let h = (bottom - top).max(0.0);
        let anchor = if workspace >= 320.0 { workspace } else { w };
        let width = (anchor - 24.0).clamp(0.0, 756.0);
        let x = if workspace >= 320.0 { x } else { 0.0 };
        let text = text.max(12.0);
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
        let inside_width =
            (content_width - (columns - 1) as f32 * GAP) / columns as f32 - 2.0 * GAP;
        let wanted_tile = reserve(inside_width, text) as f32 * (text + 5.0) + 2.0 * GAP + 48.0;
        let available = (h - fixed).max(0.0);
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
            top + ((h - height) / 2.0).max(0.0),
            width,
            height.min(h),
        ];
        let content = inset(panel, PADDING);
        let header = band(content, 0.0, line + GAP);
        let status = band(content, line + GAP, 2.0 * line);
        let mut controls = Vec::new();
        let mut saved_visible = 0;
        let mut scroll = (0, all_rows, all_rows);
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
                scroll = (first, rows, all_rows);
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
            scroll,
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

/// The size of a picture's description.
fn small(text: f32) -> f32 {
    (text - 1.0).max(12.0)
}

/// How many text lines every picture keeps under its drawing: the most any title or description
/// takes at this width, so the pictures in a row stay the same size.
fn reserve(width: f32, text: f32) -> usize {
    let title = PRESETS
        .iter()
        .map(|(_, title, _)| {
            words::lines(title, width, text, kit::Weight::Semibold, words::MAX_LINES).len()
        })
        .max()
        .unwrap_or(1);
    let narrowest = words::too_narrow(100);
    let overflow = "2 shown, 9 get their own tab".to_owned();
    let description = PRESETS
        .iter()
        .map(|(_, _, words)| words.to_string())
        .chain([narrowest, overflow])
        .map(|line| {
            words::lines(
                &line,
                width,
                small(text),
                kit::Weight::Regular,
                words::MAX_LINES,
            )
            .len()
        })
        .max()
        .unwrap_or(1);
    title + description
}

fn tile_words(item: &Choice, index: usize, narrow: Option<u64>) -> String {
    if let Some(columns) = narrow {
        words::too_narrow(columns)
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
    let text = colors.metrics.text_size.max(12.0);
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
    let line = text + 5.0;
    let picture_height = (inside[3] - reserve(inside[2], text) as f32 * line).max(0.0);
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
    let mut y = picture_height + 1.0;
    let title_ink = if narrow.is_some() { muted } else { colors.text };
    for words_line in words::lines(
        PRESETS[index].1,
        inside[2],
        text,
        kit::Weight::Semibold,
        words::MAX_LINES,
    ) {
        label(
            scene,
            band(inside, y, line),
            words_line,
            title_ink,
            text,
            true,
        );
        y += line;
    }
    let description = tile_words(item, index, narrow);
    for words_line in words::lines(
        &description,
        inside[2],
        small(text),
        kit::Weight::Regular,
        words::MAX_LINES,
    ) {
        label(
            scene,
            band(inside, y, line),
            words_line,
            muted,
            small(text),
            false,
        );
        y += line;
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
            words::too_narrow(columns),
            muted,
            text,
            false,
        );
        None
    } else {
        Some(if layout.scroll.1 < layout.scroll.2 {
            "Arrow keys or the wheel show more layouts, and one behind this card"
        } else {
            "Arrow keys show it behind this card"
        })
    };
    if let Some(status) = status {
        let bounds = if state.open.is_some() && state.editing.is_none() {
            layout.instruction
        } else {
            layout.status
        };
        label(scene, bounds, status, muted, text, false);
    }
    let (first, shown, all) = layout.scroll;
    if shown < all && state.open.is_some() && state.editing.is_none() {
        // A thin bar at the card's right edge: where the visible rows sit among all of them.
        let rows: Vec<_> = layout
            .controls
            .iter()
            .filter(|(_, hit)| matches!(hit, Hit::Preset(_)))
            .map(|(rect, _)| *rect)
            .collect();
        if let (Some(top), Some(bottom)) = (rows.first(), rows.last()) {
            let track = [
                layout.panel[0] + layout.panel[2] - 9.0,
                top[1],
                3.0,
                bottom[1] + bottom[3] - top[1],
            ];
            let thumb_h = track[3] * shown as f32 / all as f32;
            chrome::shape(
                scene,
                track,
                1.5,
                tokens::composite([muted[0], muted[1], muted[2], 48], colors.text),
                CLEAR,
            );
            chrome::shape(
                scene,
                [
                    track[0],
                    track[1] + (track[3] - thumb_h) * first as f32 / (all - shown) as f32,
                    3.0,
                    thumb_h,
                ],
                1.5,
                muted,
                CLEAR,
            );
        }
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
