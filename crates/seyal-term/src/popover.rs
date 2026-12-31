#[path = "popover_card.rs"]
mod card;

use super::appearance::ChromeColors;
use super::confirm::Layout as ConfirmLayout;
use super::gpu::{UiColor, UiRect, UiScene, UiShape, UiText};
use super::tokens;
use super::{App, Overlay};
use serde_json::Value;

#[path = "popover_confirm.rs"]
mod confirm_draw;
#[path = "popover_overflow.rs"]
pub(super) mod overflow;
#[path = "popover_quit.rs"]
mod quit_draw;
#[path = "popover_strip.rs"]
mod strip_draw;

/// The inline close strip of a pane and the undo toast, over the terminal.
pub(super) fn draw_pane_close(app: &App, scene: &mut UiScene, geometry: &super::scene::Geometry) {
    app.recovery_draw_all(scene, geometry);
    if app.strip.is_some() || app.undo_toast.is_some() {
        strip_draw::draw(app, scene, geometry, &Colors::for_app(app));
    }
}

const ROW: f32 = 30.0;
const GUTTER: f32 = 12.0;
const MARGIN: f32 = 16.0;
const PAD: f32 = 14.0;
/// Where the palette-style list overlays hang from the top of the window.
const DROP_TOP: f32 = 74.0;
/// The width of those overlays (the palette's).
const DROP_WIDTH: f32 = 560.0;
/// The room of an overlay's empty state.
const DROP_EMPTY: f32 = 150.0;
const CLEAR: UiColor = [0; 4];

struct Colors {
    chrome: ChromeColors,
    surface: UiColor,
    border: UiColor,
    inset: UiColor,
    primary: UiColor,
    muted: UiColor,
    backdrop: UiColor,
}

/// `over` blended `amount` of the way toward `tint`, opaque.
fn blend(over: UiColor, tint: UiColor, amount: f32) -> UiColor {
    let mix = |a: u8, b: u8| (f32::from(a) + (f32::from(b) - f32::from(a)) * amount).round() as u8;
    [
        mix(over[0], tint[0]),
        mix(over[1], tint[1]),
        mix(over[2], tint[2]),
        255,
    ]
}

impl Colors {
    /// Every colour derives from the finish's tokens, so a dialog follows Porcelain, Graphite
    /// and the other finishes (and the user's accent) instead of carrying its own blues.
    fn for_app(app: &App) -> Self {
        let chrome = app.chrome_colors();
        let fill = super::tokens::popover_fill(chrome.dark);
        Self {
            chrome,
            surface: fill,
            border: super::tokens::popover_ring(chrome.dark),
            inset: super::tokens::field(chrome.dark),
            primary: chrome.text,
            muted: super::tokens::text_secondary(chrome.dark),
            backdrop: super::tokens::scrim(chrome.dark),
        }
    }
}

#[derive(Clone, Copy)]
struct Panel {
    rect: UiRect,
    content: UiRect,
}

impl Panel {
    fn centered(width: f32, height: f32, preferred: f32, content_height: f32) -> Self {
        let w = (width - 2.0 * MARGIN).max(0.0).min(preferred);
        let h = (height - 2.0 * MARGIN)
            .max(0.0)
            .min(content_height + 2.0 * PAD);
        Self::new([(width - w) * 0.5, (height - h) * 0.5, w, h])
    }

    /// A panel hung from the top like the palette: `preferred` wide, `DROP_TOP` from the top.
    fn dropped(width: f32, height: f32, preferred: f32, content_height: f32) -> Self {
        let w = (width - 2.0 * MARGIN).max(0.0).min(preferred);
        let h = (height - DROP_TOP - MARGIN)
            .max(0.0)
            .min(content_height + 2.0 * PAD);
        Self::new([(width - w) * 0.5, DROP_TOP.min(height * 0.25), w, h])
    }

    fn new(rect: UiRect) -> Self {
        Self {
            rect,
            content: inset(rect, PAD, PAD),
        }
    }

    fn band(self, offset: f32, height: f32) -> UiRect {
        let [x, y, width, h] = self.content;
        [x, y + offset, width, height.min(h - offset).max(0.0)]
    }

    fn draw(self, scene: &mut UiScene, colors: &Colors) {
        dialog_surface(scene, self.rect, colors);
    }
}

/// A dialog's surface: the kit's floating surface at the dialog radius (18).
fn dialog_surface(scene: &mut UiScene, rect: UiRect, colors: &Colors) {
    super::kit::popover_surface(scene, rect, super::kit::Radius::Dialog, colors.chrome);
}

/// A dialog button on the kit: primary, destructive or secondary, with the accent focus ring
/// when `focused`. The label is drawn by the kit.
fn button(
    scene: &mut UiScene,
    rect: UiRect,
    label: &str,
    kind: super::kit::ButtonKind,
    focused: bool,
    disabled: bool,
    colors: &Colors,
) {
    // A button that cannot be pressed yet never wears the primary fill.
    let kind = if disabled {
        super::kit::ButtonKind::Secondary
    } else {
        kind
    };
    super::kit::pill_button(
        scene,
        rect,
        label,
        kind,
        super::kit::ButtonState {
            focused,
            disabled,
            ..Default::default()
        },
        None,
        colors.chrome,
    );
}

fn inset([x, y, w, h]: UiRect, dx: f32, dy: f32) -> UiRect {
    [
        x + dx,
        y + dy,
        (w - 2.0 * dx).max(0.0),
        (h - 2.0 * dy).max(0.0),
    ]
}

fn column([x, y, w, h]: UiRect, start: f32, width: f32) -> UiRect {
    [x + start, y, (w - start).max(0.0).min(width), h]
}

fn nonempty(rect: UiRect) -> bool {
    rect[2] > 0.0 && rect[3] > 0.0
}

/// A surface that asked for a shadow floats: it takes the floating elevation tier.
pub(super) fn floating(shadow: f32, fill: UiColor) -> [super::gpu::UiShadow; 2] {
    if shadow > 0.0 {
        super::tokens::elevation(
            super::tokens::Elevation::Floating,
            super::tokens::is_dark(fill),
        )
    } else {
        Default::default()
    }
}

fn shape(
    scene: &mut UiScene,
    rect: UiRect,
    fill: UiColor,
    border: UiColor,
    radius: f32,
    shadow: f32,
) {
    if nonempty(rect) {
        let radius = radius.min(rect[2].min(rect[3]) * 0.5);
        scene.shape(UiShape {
            rect,
            fill,
            border,
            radii: [radius; 4],
            shadows: floating(shadow, fill),
            ..Default::default()
        });
    }
}

fn text(
    scene: &mut UiScene,
    rect: UiRect,
    value: impl Into<String>,
    color: UiColor,
    size: f32,
    weight: bool,
) {
    paint_text(
        scene,
        UiText {
            rect,
            text: value.into(),
            color,
            size,
            weight,
            ..Default::default()
        },
    );
}

fn paint_text(scene: &mut UiScene, mut label: UiText) {
    if nonempty(label.rect) && (label.caret || !label.text.is_empty()) {
        label.text = super::text_safe::clean(&label.text);
        scene.text(label);
    }
}

fn heading(scene: &mut UiScene, rect: UiRect, title: &str, colors: &Colors) {
    let rect = inset(rect, 2.0, 0.0);
    let end = rect[2];
    text(
        scene,
        column(rect, 0.0, end.max(0.0)),
        title,
        colors.primary,
        15.0,
        true,
    );
}

fn input(
    scene: &mut UiScene,
    rect: UiRect,
    query: &str,
    preedit: &str,
    placeholder: &str,
    colors: &Colors,
) {
    shape(scene, rect, colors.inset, colors.border, 8.0, 0.0);
    let label = inset(rect, GUTTER, 0.0);
    let value = format!("{query}{preedit}");
    let field = UiText {
        rect: label,
        text: value.clone(),
        color: colors.primary,
        size: 14.0,
        caret: true,
        ..Default::default()
    };
    if value.is_empty() {
        scene.caret_and_hint(field, placeholder, colors.muted);
    } else {
        paint_text(scene, field);
    }
}

/// How many `row`-tall rows fit under `fixed_height` of other content in a window `height` tall.
fn row_capacity(height: f32, fixed_height: f32, row: f32, max_rows: usize) -> usize {
    (((height - 2.0 * (MARGIN + PAD) - fixed_height) / row).floor() as usize).min(max_rows)
}

#[path = "form_ui.rs"]
pub(super) mod form_ui;
#[path = "palette_ui.rs"]
mod palette_ui;
pub(super) use form_ui::Hit as FormHit;
pub(super) use palette_ui::Hit as PaletteHit;

/// The long list of the open form under the pointer: field, first row drawn, rows drawn.
pub(super) fn form_wheel_target(
    app: &App,
    width: f32,
    height: f32,
    pointer: super::scene::Point,
) -> Option<(usize, usize, usize)> {
    form_ui::wheel_target(app, width, height, pointer)
}

pub(super) fn form_hit(
    app: &App,
    width: f32,
    height: f32,
    pointer: super::scene::Point,
) -> Option<FormHit> {
    form_ui::hit(app, width, height, pointer)
}

pub(super) fn palette_hit(
    app: &App,
    width: f32,
    height: f32,
    pointer: super::scene::Point,
) -> Option<PaletteHit> {
    palette_ui::hit(app, width, height, pointer)
}

/// The title a palette row shows. A registry name such as `session.send_text` reads as
/// "Session · Send text"; the name itself still drives search and is what scripts use. Names
/// that are already words (presets, sidebar entries) are shown as they are.
pub(super) fn action_title(name: &str) -> std::borrow::Cow<'_, str> {
    if name.contains(' ') || !name.contains('.') {
        return std::borrow::Cow::Borrowed(name);
    }
    let part = |part: &str| {
        let spaced = part.replace('_', " ");
        let mut chars = spaced.chars();
        chars
            .next()
            .map(|first| first.to_uppercase().chain(chars).collect::<String>())
            .unwrap_or_default()
    };
    std::borrow::Cow::Owned(
        name.split('.')
            .map(part)
            .collect::<Vec<_>>()
            .join(" \u{b7} "),
    )
}

pub(super) struct WorkspaceRenameLayout {
    panel: Panel,
    pub(super) field: UiRect,
    scale: f32,
    pub(super) buttons: [UiRect; 2],
}

impl WorkspaceRenameLayout {
    pub(super) fn new(width: f32, height: f32) -> Self {
        let panel = Panel::centered(width, height, 380.0, 151.0);
        let scale = panel.content[3] / 151.0;
        let footer = panel.band(116.0 * scale, 34.0 * scale);
        let gap = GUTTER.min(footer[2] * 0.15);
        let button_width = ((footer[2] - gap) * 0.5).min(94.0);
        let start = footer[2] - button_width * 2.0 - gap;
        Self {
            panel,
            field: panel.band(56.0 * scale, 36.0 * scale),
            scale,
            buttons: [
                column(footer, start, button_width),
                column(footer, start + button_width + gap, button_width),
            ],
        }
    }
}

/// The in-place rename field: the card fill, a 2 pt accent ring, and the name selected.
fn draw_inline_rename(app: &App, scene: &mut UiScene, field: UiRect) {
    let colors = app.chrome_colors();
    let radius = 7.0;
    // The ring sits outside the field, so the text does not move when it appears.
    scene.shape(UiShape {
        rect: field,
        fill: super::tokens::popover_fill(colors.dark),
        border: colors.accent,
        border_width: Some(2.0),
        radii: [radius; 4],
        ..UiShape::default()
    });
    let mut name = app.query.clone();
    let mut caret = app.workspace_name_caret.min(name.len());
    if !app.preedit.is_empty() {
        if app.workspace_name_selected {
            name.clone_from(&app.preedit);
            caret = name.len();
        } else {
            name.insert_str(caret, &app.preedit);
            caret += app.preedit.len();
        }
    }
    let text_rect = inset(field, 8.0, 0.0);
    if app.workspace_name_selected && app.preedit.is_empty() && !name.is_empty() {
        // Typing replaces the selected name: show it selected.
        let width = (name.chars().count() as f32 * 7.2 + 2.0).min(text_rect[2]);
        let mut wash = colors.accent;
        wash[3] = 70;
        scene.shape(UiShape {
            rect: [text_rect[0] - 1.0, field[1] + 4.0, width, field[3] - 8.0],
            fill: wash,
            radii: [3.0; 4],
            ..UiShape::default()
        });
    }
    paint_text(
        scene,
        UiText {
            rect: text_rect,
            text: name,
            color: colors.text,
            size: 13.0,
            weight: true,
            caret: !app.workspace_name_selected || !app.preedit.is_empty(),
            caret_index: Some(caret),
            ..Default::default()
        },
    );
}

fn draw_workspace_rename(app: &App, scene: &mut UiScene, width: f32, height: f32, colors: &Colors) {
    let layout = WorkspaceRenameLayout::new(width, height);
    layout.panel.draw(scene, colors);
    let (title, field) = app.sidebar_rename_labels();
    heading(
        scene,
        layout.panel.band(0.0, 25.0 * layout.scale),
        title,
        colors,
    );
    text(
        scene,
        layout.panel.band(32.0 * layout.scale, 20.0 * layout.scale),
        field,
        colors.muted,
        12.0,
        true,
    );
    let field_border = if app.selected == 0 {
        colors.chrome.accent
    } else {
        colors.border
    };
    shape(scene, layout.field, colors.inset, field_border, 7.0, 0.0);
    let caption = inset(layout.field, 10.0, 0.0);
    let mut name = app.query.clone();
    let mut caret = app.workspace_name_caret;
    if !app.preedit.is_empty() {
        if app.workspace_name_selected {
            name.clone_from(&app.preedit);
            caret = name.len();
        } else {
            name.insert_str(caret, &app.preedit);
            caret += app.preedit.len();
        }
    }
    if app.workspace_name_selected && app.selected == 0 && app.preedit.is_empty() {
        // Color the edit field to signal that typing replaces the prefilled name.
        shape(
            scene,
            inset(layout.field, 3.0, 3.0),
            tokens::accent_tint(colors.surface, colors.chrome.accent),
            CLEAR,
            4.0,
            0.0,
        );
    }
    paint_text(
        scene,
        UiText {
            rect: caption,
            text: name,
            color: colors.primary,
            size: 14.0,
            caret: app.selected == 0 && (!app.workspace_name_selected || !app.preedit.is_empty()),
            caret_index: Some(caret),
            ..Default::default()
        },
    );
    let enabled = app.sidebar_edit_can_apply();
    let action = if app.editing_workspace_color() {
        "Apply"
    } else {
        "Rename"
    };
    for (index, (rect, title)) in layout
        .buttons
        .into_iter()
        .zip(["Cancel", action])
        .enumerate()
    {
        let primary = index == 1;
        button(
            scene,
            rect,
            title,
            if primary {
                super::kit::ButtonKind::Primary
            } else {
                super::kit::ButtonKind::Secondary
            },
            app.selected == index + 1,
            primary && !enabled,
            colors,
        );
    }
}

fn draw_parameters(app: &App, scene: &mut UiScene, width: f32, height: f32, colors: &Colors) {
    let current = app.param_fields.get(app.param_index);
    let action = app.pending_action.as_deref().unwrap_or("Parameters");
    let label = if let Some(field) = current {
        let optional = if field.optional { " (optional)" } else { "" };
        let hint = field
            .hint
            .as_ref()
            .map_or_else(String::new, |hint| format!(" [{hint}]"));
        format!("{}{optional}{hint}", field.name)
    } else {
        "Parameters".into()
    };
    let panel = Panel::centered(width, height, 500.0, 124.0);
    panel.draw(scene, colors);
    heading(scene, panel.band(0.0, 24.0), action, colors);
    text(
        scene,
        inset(panel.band(27.0, 24.0), 2.0, 0.0),
        label,
        colors.primary,
        14.0,
        false,
    );
    input(
        scene,
        panel.band(56.0, 36.0),
        &app.query,
        &app.preedit,
        "",
        colors,
    );
    text(
        scene,
        inset(panel.band(98.0, 24.0), 2.0, 0.0),
        "↵  Accept",
        colors.muted,
        12.0,
        false,
    );
}

pub(super) use overflow::{
    SessionTarget, filtered_tabs as filtered_session_tabs, hits as session_switcher_hits,
};

fn field<'a>(value: &'a Value, key: &str, fallback: &'a str) -> &'a str {
    value[key].as_str().unwrap_or(fallback)
}

fn draw_attention(app: &App, scene: &mut UiScene, width: f32, height: f32, colors: &Colors) {
    card::draw_request(app, scene, width, height, colors);
}

/// The "Don't ask again" box and its label, the same in every close question. `rect` holds both.
fn remember_box(scene: &mut UiScene, rect: UiRect, ticked: bool, focused: bool, colors: &Colors) {
    let [x, y, _, h] = rect;
    let size = 14.0;
    let boxed = [x, y + (h - size) * 0.5, size, size];
    let (fill, border) = if ticked {
        (colors.chrome.accent, colors.chrome.accent)
    } else {
        (colors.inset, colors.border)
    };
    shape(scene, boxed, fill, border, 4.0, 0.0);
    if ticked {
        text(
            scene,
            inset(boxed, 2.0, -1.0),
            "✓",
            tokens::ink_on(colors.chrome.accent),
            11.0,
            true,
        );
    }
    text(
        scene,
        column(rect, size + 8.0, rect[2] - size - 8.0),
        super::pane_close::REMEMBER_LABEL,
        colors.muted,
        12.0,
        false,
    );
    if focused {
        super::kit::focus_ring(scene, rect, colors.chrome);
    }
}

/// The confirmation card: question, what it is about, what will end, and two buttons. The action
/// button is red; the focused button has the accent ring.
fn draw_confirm(app: &App, scene: &mut UiScene, width: f32, height: f32, colors: &Colors) {
    let Some(card) = &app.confirm else {
        return;
    };
    let layout = ConfirmLayout::of(card, width, height);
    if card.rich.is_some() {
        confirm_draw::draw(scene, card, &layout, colors);
        return;
    }
    let panel = Panel::new(layout.panel);
    panel.draw(scene, colors);
    heading(scene, panel.band(0.0, 24.0), &card.title, colors);
    text(
        scene,
        panel.band(29.0, 25.0),
        &card.subject,
        colors.primary,
        15.0,
        true,
    );
    text(
        scene,
        panel.band(55.0, 24.0),
        &card.detail,
        colors.muted,
        13.0,
        false,
    );
    if let Some(agents) = &card.agents {
        text(
            scene,
            panel.band(79.0, 24.0),
            agents,
            colors.muted,
            13.0,
            false,
        );
    }
    if card.remember.is_some() {
        remember_box(scene, layout.checkbox, card.dont_ask, false, colors);
    }
    button(
        scene,
        layout.cancel,
        "Cancel",
        super::kit::ButtonKind::Secondary,
        card.focus == 0,
        false,
        colors,
    );
    button(
        scene,
        layout.accept,
        card.label.as_str(),
        super::kit::ButtonKind::Destructive,
        card.focus == 1,
        false,
        colors,
    );
}

fn draw_legacy(app: &App, scene: &mut UiScene, width: f32, height: f32, colors: &Colors) {
    use super::kit::{self, HeaderStyle, RowSpec, RowState};
    let (title, keys, items, top) = match app.overlay {
        Overlay::Keymap => (
            "Keymap",
            &[("\u{2191}\u{2193}", "inspect")][..],
            &app.key_bindings,
            30.0,
        ),
        Overlay::Search => (
            "Search Panes",
            &[("\u{2191}\u{2193}", "select"), ("\u{21b5}", "focus")][..],
            &app.search_results,
            75.0,
        ),
        Overlay::Hints => (
            "Hints",
            &[
                ("\u{2191}\u{2193}", "select"),
                ("\u{21b5}", "copy"),
                ("O", "open URL"),
            ][..],
            &app.hint_results,
            30.0,
        ),
        _ => return,
    };
    // Every conflict is marked on its rows; the footer counts them and names the first binding a
    // file asked for that was not applied.
    let note = (app.overlay == Overlay::Keymap)
        .then(|| super::overlay_rows::keymap_footer(app.key_conflicts.len(), &app.key_problems))
        .flatten();
    let foot = if note.is_some() { 62.0 } else { 38.0 };
    let row = kit::ROW_PALETTE;
    let capacity = row_capacity(height - DROP_TOP, top + foot, row, 8);
    let start = app.selected.min(items.len());
    let count = items.len().saturating_sub(start).min(capacity);
    let empty = items.is_empty() && capacity > 0;
    let bottom = top
        + if empty {
            DROP_EMPTY
        } else {
            row * count as f32
        };
    let panel = Panel::dropped(width, height, DROP_WIDTH, bottom + foot);
    panel.draw(scene, colors);
    kit::section_header(
        scene,
        panel.band(0.0, 25.0),
        title,
        Some(items.len()),
        None,
        HeaderStyle::Group,
        colors.chrome,
    );
    if app.overlay == Overlay::Search {
        kit::filter_field(
            scene,
            panel.band(28.0, kit::FIELD_HEIGHT),
            &app.query,
            &app.preedit,
            "Filter panes\u{2026}",
            colors.chrome,
        );
    }
    if empty {
        let searched = !app.query.trim().is_empty();
        let (head, detail) = match app.overlay {
            Overlay::Search if searched => ("No matching panes", "Try a different word."),
            Overlay::Search => ("No panes yet", "Open a terminal and it is listed here."),
            Overlay::Hints => (
                "No visible URLs, paths or hashes",
                "Hints appear for what is on screen.",
            ),
            _ => ("No key bindings", "Bindings you set show up here."),
        };
        let tile = match app.overlay {
            Overlay::Search => super::process_tile::TileKind::Process(None),
            Overlay::Keymap => super::process_tile::TileKind::Action("command"),
            _ => super::process_tile::TileKind::Notice,
        };
        kit::empty_state(
            scene,
            panel.band(top, DROP_EMPTY),
            tile,
            head,
            detail,
            None,
            colors.chrome,
        );
    }
    for (offset, item) in items.iter().skip(start).take(count).enumerate() {
        let rect = panel.band(top + offset as f32 * row, row);
        // The lens is on the first row shown: the list scrolls with the selection.
        let state = if offset == 0 {
            RowState::Selected
        } else {
            RowState::Normal
        };
        let tile_token = (app.overlay == Overlay::Search)
            .then(|| app.panels.pane_tile(item["pane"].as_str().unwrap_or("")))
            .flatten();
        let (title, hint, subtitle, leading) = match app.overlay {
            Overlay::Keymap => {
                let named = field(item, "title", "");
                let detail = field(item, "detail", "");
                let custom = (item["default"] != true).then_some("custom");
                let conflict = super::overlay_rows::conflict_mark(item, &app.key_conflicts);
                let notes: Vec<&str> = [Some(detail).filter(|d| !d.is_empty()), custom]
                    .into_iter()
                    .flatten()
                    .chain(conflict.as_deref())
                    .collect();
                (
                    if named.is_empty() {
                        field(item, "action", "").to_owned()
                    } else {
                        named.to_owned()
                    },
                    String::new(),
                    (!notes.is_empty()).then(|| notes.join(" \u{b7} ")),
                    kit::Leading::None,
                )
            }
            Overlay::Search => (
                // A pane with no title of its own is named for what runs in it.
                Some(field(item, "title", "").trim())
                    .filter(|t| !t.is_empty())
                    .map(str::to_owned)
                    .or_else(|| tile_token.map(super::process_tile::program_name))
                    .filter(|t| !t.is_empty())
                    .unwrap_or_else(|| "Terminal".to_owned()),
                String::new(),
                Some(
                    [
                        Some(field(item, "objective_match", ""))
                            .filter(|text| !text.is_empty())
                            .map(|text| {
                                let label = if item["objective_source"] == "assignment" {
                                    "Assignment"
                                } else if item["objective_historical"] == true {
                                    "Historical objective"
                                } else {
                                    "Objective"
                                };
                                format!("{label}: {text}")
                            }),
                        [
                            field(item, "tab_name", ""),
                            field(item, "workspace_name", ""),
                        ]
                        .iter()
                        .filter(|text| !text.is_empty())
                        .copied()
                        .map(str::to_owned)
                        .reduce(|a, b| format!("{a} \u{b7} {b}")),
                    ]
                    .into_iter()
                    .flatten()
                    .collect::<Vec<_>>()
                    .join(" \u{b7} "),
                )
                .filter(|t| !t.is_empty()),
                kit::Leading::Tile(super::process_tile::TileKind::Process(tile_token)),
            ),
            _ => (
                field(item, "text", "").to_owned(),
                field(item, "kind", "hint").to_owned(),
                None,
                kit::Leading::None,
            ),
        };
        kit::menu_row(
            scene,
            rect,
            &RowSpec {
                hint: Some(hint.as_str()).filter(|h| !h.is_empty()),
                subtitle: subtitle.as_deref(),
                leading,
                ..RowSpec::new(&super::text_safe::clean(&title))
            },
            state,
            colors.chrome,
        );
        if app.overlay == Overlay::Keymap {
            keymap_caps(scene, rect, field(item, "chord", ""), state, colors);
        }
    }
    if count > 0 {
        // The thumb rides in the panel's margin, clear of the selected row's lens.
        let [lx, ly, lw, lh] = panel.band(top, row * count as f32);
        kit::scroll_affordance(
            scene,
            [lx, ly, lw + PAD, lh],
            start,
            count,
            items.len(),
            kit::surface_fill(colors.chrome),
            colors.chrome,
        );
    }
    let [rx, ry, rw, _] = panel.band(bottom + 6.0, 1.0);
    scene.shape(UiShape {
        rect: [rx - PAD, ry, rw + 2.0 * PAD, 1.0],
        fill: tokens::line(colors.chrome.dark),
        border_width: Some(0.0),
        ..UiShape::default()
    });
    footer_keys(scene, panel.band(bottom + 12.0, 24.0), keys, colors);
    if let Some(note) = note {
        text(
            scene,
            panel.band(bottom + 38.0, 24.0),
            note,
            colors.muted,
            12.0,
            false,
        );
    }
}

/// A binding's chord as one cap per step, right-aligned on the row so the keys line up in a
/// column whatever the title is.
fn keymap_caps(
    scene: &mut UiScene,
    rect: UiRect,
    chord: &str,
    state: super::kit::RowState,
    colors: &Colors,
) {
    use super::kit::{CapSurface, RowState, format_chord, keycap, keycap_width};
    let surface = if state == RowState::Selected {
        CapSurface::OnPrimary
    } else {
        CapSurface::Plain
    };
    let mut right = rect[0] + rect[2] - 12.0;
    for step in chord.split_whitespace().rev() {
        let label = format_chord(step, cfg!(target_os = "macos"));
        right -= keycap_width(&label);
        keycap(
            scene,
            right,
            rect[1] + rect[3] * 0.5,
            &label,
            surface,
            colors.chrome,
        );
        right -= 4.0;
    }
}

/// A footer line of keycaps, each followed by what it does.
fn footer_keys(scene: &mut UiScene, rect: UiRect, keys: &[(&str, &str)], colors: &Colors) {
    let mid = rect[1] + rect[3] * 0.5;
    let mut x = rect[0] + 2.0;
    for (cap, label) in keys {
        x += super::kit::keycap(
            scene,
            x,
            mid,
            cap,
            super::kit::CapSurface::Plain,
            colors.chrome,
        ) + 6.0;
        let w = super::kit::text_width(label, 11.0) + 10.0;
        text(
            scene,
            [x, rect[1], w, rect[3]],
            *label,
            tokens::text_tertiary(colors.chrome.dark),
            11.0,
            false,
        );
        x += w + 12.0;
    }
}

pub(super) fn draw_overlay(app: &App, scene: &mut UiScene, width: f32, height: f32) {
    if app.cx_draws() && width > 0.0 && height > 0.0 {
        app.cx_draw(scene, width, height);
        return;
    }
    if (app.cx_is_under() || app.cx_review_is_under()) && width > 0.0 && height > 0.0 {
        app.cx_draw_under(scene, width, height);
    }
    if matches!(app.overlay, Overlay::None | Overlay::Find) || width <= 0.0 || height <= 0.0 {
        return;
    }
    if app.overlay == Overlay::WorkspaceMenu {
        if let Some(menu) = &app.panels.workspace_menu {
            scene.start_overlay();
            scene.start_popover();
            let colors = app.chrome_colors();
            let lit = if app.menu_lens {
                app.selected
            } else {
                usize::MAX
            };
            super::panels::draw_workspace_menu(scene, menu, width, height, lit, colors);
        }
        return;
    }
    if app.overlay == Overlay::Settings {
        // The sheet floats over the dimmed window and opens and closes like the palette.
        scene.start_overlay();
        shape(
            scene,
            [0.0, 0.0, width, height],
            super::tokens::scrim(app.chrome_colors().dark),
            CLEAR,
            0.0,
            0.0,
        );
        scene.start_popover();
        app.draw_settings(scene);
        return;
    }
    if app.overlay == Overlay::Bell {
        scene.start_overlay();
        scene.start_popover();
        let chrome = app.chrome_colors();
        let entries = app.inbox_entries();
        super::panels::draw_inbox(
            scene,
            (width, height),
            &super::panels::InboxView {
                entries: &entries,
                keyed: app.menu_lens,
                selected: app.selected,
                act: app.inbox_act,
                pointer: app.logical_pointer(),
                first: app.inbox_first,
                leaving: app.inbox_leaving.as_ref().and_then(|(entry, rect, at)| {
                    let t = at.elapsed().as_secs_f32() / super::motion::SLIDE_OUT.as_secs_f32();
                    (t < 1.0).then(|| (entry.clone(), *rect, super::motion::Curve::EASE_OUT.at(t)))
                }),
            },
            chrome,
        );
        return;
    }
    if app.overlay == Overlay::Workspaces {
        // A dropdown anchored to its button: no backdrop, it slides from the title bar.
        scene.start_popover();
        super::workspaces::draw(app, scene, width, height);
        return;
    }
    if app.overlay == Overlay::Sessions {
        // The tab overflow hangs from its "⋯" button, like the workspace dropdown: no backdrop.
        scene.start_popover();
        overflow::draw(app, scene, width, height);
        return;
    }
    if app.overlay == Overlay::Palette
        && app.renaming_sidebar_item()
        && let Some(field) = app.inline_rename_rect()
    {
        // The name is edited where it is shown: no backdrop, no dialog.
        scene.start_overlay();
        scene.start_popover();
        draw_inline_rename(app, scene, field);
        return;
    }
    let colors = Colors::for_app(app);
    scene.start_overlay();
    shape(
        scene,
        [0.0, 0.0, width, height],
        colors.backdrop,
        CLEAR,
        0.0,
        0.0,
    );
    scene.start_popover();
    match app.overlay {
        Overlay::Palette if app.renaming_sidebar_item() => {
            draw_workspace_rename(app, scene, width, height, &colors)
        }
        Overlay::Palette if app.form.is_some() => form_ui::draw(app, scene, width, height, &colors),
        Overlay::Palette if app.pending_action.is_some() => {
            draw_parameters(app, scene, width, height, &colors)
        }
        Overlay::Palette => palette_ui::draw(app, scene, width, height),
        Overlay::Attention => draw_attention(app, scene, width, height, &colors),
        Overlay::Confirm => draw_confirm(app, scene, width, height, &colors),
        Overlay::Quit => quit_draw::draw(app, scene, width, height, &colors),
        Overlay::Paste => card::draw_paste(app, scene, width, height, &colors),
        _ => draw_legacy(app, scene, width, height, &colors),
    }
}

#[cfg(test)]
#[path = "app/popover_tests.rs"]
mod tests;
