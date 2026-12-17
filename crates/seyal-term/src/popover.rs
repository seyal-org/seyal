use super::approval;
use super::chrome::LOCAL_HOST;
use super::confirm::Layout as ConfirmLayout;
use super::gpu::{UiColor, UiRect, UiScene, UiShape, UiText};
use super::palette::palette_window;
use super::{App, Overlay, active_workspace_tabs};
use serde_json::Value;

#[path = "popover_quit.rs"]
mod quit_draw;
#[path = "popover_strip.rs"]
mod strip_draw;

/// The inline close strip of a pane and the undo toast, over the terminal.
pub(super) fn draw_pane_close(app: &App, scene: &mut UiScene, geometry: &super::scene::Geometry) {
    if app.strip.is_some() || app.undo_toast.is_some() {
        strip_draw::draw(app, scene, geometry, &Colors::for_app(app));
    }
}

const ROW: f32 = 30.0;
const GUTTER: f32 = 12.0;
const MARGIN: f32 = 16.0;
const PAD: f32 = 14.0;
const CLEAR: UiColor = [0; 4];

struct Colors {
    surface: UiColor,
    border: UiColor,
    inset: UiColor,
    primary: UiColor,
    muted: UiColor,
    blue: UiColor,
    on_blue: UiColor,
    on_blue_muted: UiColor,
    blue_tint: UiColor,
    blue_text: UiColor,
    backdrop: UiColor,
}

impl Colors {
    fn for_app(app: &App) -> Self {
        let chrome = app.chrome_colors();
        if !chrome.dark {
            Self {
                surface: chrome.surface,
                border: chrome.border,
                inset: chrome.canvas,
                primary: chrome.text,
                muted: chrome.muted,
                blue: [29, 94, 195, 255],
                on_blue: [255; 4],
                on_blue_muted: [226, 239, 255, 255],
                blue_tint: [224, 236, 255, 255],
                blue_text: [29, 82, 167, 255],
                backdrop: [20, 30, 48, 70],
            }
        } else {
            Self {
                surface: chrome.surface,
                border: chrome.border,
                inset: chrome.canvas,
                primary: chrome.text,
                muted: chrome.muted,
                blue: [125, 177, 250, 255],
                on_blue: [18, 31, 50, 255],
                on_blue_muted: [31, 49, 75, 255],
                blue_tint: [40, 59, 89, 255],
                blue_text: [166, 201, 255, 255],
                backdrop: [7, 10, 16, 112],
            }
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
        shape(scene, self.rect, colors.surface, colors.border, 15.0, 22.0);
    }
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
            shadow,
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

/// Approval title and rows: drawn like `text`, but the renderer must not cut them.
fn approval_text(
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
            must_fit: true,
            ..Default::default()
        },
    );
}

fn paint_text(scene: &mut UiScene, mut label: UiText) {
    if nonempty(label.rect) && (label.caret || !label.text.is_empty()) {
        if label.text.chars().any(char::is_control) {
            label.text = label
                .text
                .chars()
                .map(|c| if c.is_control() { ' ' } else { c })
                .collect();
        }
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
    if value.is_empty() {
        text(
            scene,
            column(label, 5.0, label[2]),
            placeholder,
            colors.muted,
            14.0,
            false,
        );
    }
    paint_text(
        scene,
        UiText {
            rect: label,
            text: value,
            color: colors.primary,
            size: 14.0,
            caret: true,
            ..Default::default()
        },
    );
}

fn row_capacity(height: f32, fixed_height: f32, max_rows: usize) -> usize {
    (((height - 2.0 * (MARGIN + PAD) - fixed_height) / ROW).floor() as usize).min(max_rows)
}

fn row_color(scene: &mut UiScene, rect: UiRect, selected: bool, colors: &Colors) -> UiColor {
    if selected {
        shape(scene, inset(rect, 0.0, 1.0), colors.blue, CLEAR, 7.0, 0.0);
        colors.on_blue
    } else {
        colors.primary
    }
}

const PALETTE_TOP: f32 = 76.0;
const PALETTE_FOOT: f32 = 28.0;

fn palette_layout(app: &App, width: f32, height: f32) -> (Panel, usize, usize, f32) {
    let capacity = row_capacity(height, PALETTE_TOP + PALETTE_FOOT, 10);
    let (first, count) = palette_window(app.filtered.len(), app.selected, capacity);
    let visible = if app.filtered.is_empty() {
        capacity.min(1)
    } else {
        count
    };
    let bottom = PALETTE_TOP + visible as f32 * ROW;
    (
        Panel::centered(width, height, 640.0, bottom + PALETTE_FOOT),
        first,
        count,
        bottom,
    )
}

pub(super) fn palette_hit(
    app: &App,
    width: f32,
    height: f32,
    pointer: super::scene::Point,
) -> Option<usize> {
    let (panel, first, count, _) = palette_layout(app, width, height);
    (0..count)
        .find(|index| {
            super::scene::contains(panel.band(PALETTE_TOP + *index as f32 * ROW, ROW), pointer)
        })
        .map(|index| first + index)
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

fn draw_palette(app: &App, scene: &mut UiScene, width: f32, height: f32, colors: &Colors) {
    let (panel, first, count, bottom) = palette_layout(app, width, height);
    panel.draw(scene, colors);
    heading(scene, panel.band(0.0, 25.0), "Actions", colors);
    input(
        scene,
        panel.band(30.0, 36.0),
        &app.query,
        &app.preedit,
        "Filter actions…",
        colors,
    );
    if app.filtered.is_empty() && bottom > PALETTE_TOP {
        text(
            scene,
            inset(panel.band(PALETTE_TOP, ROW), GUTTER, 0.0),
            "No matching actions",
            colors.muted,
            13.0,
            false,
        );
    }
    for (index, action) in app.filtered.iter().enumerate().skip(first).take(count) {
        let rect = panel.band(PALETTE_TOP + (index - first) as f32 * ROW, ROW);
        let selected = index == app.selected;
        let primary = row_color(scene, rect, selected, colors);
        let muted = if selected {
            colors.on_blue_muted
        } else {
            colors.muted
        };
        let label = inset(rect, GUTTER, 0.0);
        let hint = if selected && label[2] > 180.0 {
            24.0
        } else {
            0.0
        };
        let setting_preset = matches!(
            action["run"]["action"].as_str(),
            Some("settings.set" | "theme.apply")
        );
        let name_width = if setting_preset {
            (label[2] - hint).max(0.0)
        } else {
            (label[2] * 0.38).min(192.0)
        };
        text(
            scene,
            column(label, 0.0, name_width),
            action_title(field(action, "name", "")),
            primary,
            14.0,
            true,
        );
        if !setting_preset {
            text(
                scene,
                column(
                    label,
                    name_width + GUTTER,
                    (label[2] - name_width - GUTTER - hint).max(0.0),
                ),
                field(action, "description", ""),
                muted,
                13.0,
                false,
            );
        }
        if hint > 0.0 {
            paint_text(
                scene,
                UiText {
                    rect: column(label, label[2] - hint, hint),
                    text: "↵".into(),
                    color: muted,
                    size: 13.0,
                    align_right: true,
                    ..Default::default()
                },
            );
        }
    }
    text(
        scene,
        inset(panel.band(bottom + 4.0, 24.0), 2.0, 0.0),
        "↑ ↓  Select     ↵  Run",
        colors.muted,
        12.0,
        false,
    );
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
        colors.blue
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
            colors.blue_tint,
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
        let primary = index == 1 && enabled;
        let fill = if primary { colors.blue } else { colors.inset };
        let ink = if primary {
            colors.on_blue
        } else if index == 1 {
            colors.muted
        } else {
            colors.primary
        };
        shape(
            scene,
            rect,
            fill,
            if primary { fill } else { colors.border },
            7.0,
            0.0,
        );
        if app.selected == index + 1 {
            shape(scene, inset(rect, -2.0, -2.0), CLEAR, colors.blue, 9.0, 0.0);
        }
        paint_text(
            scene,
            UiText {
                rect: inset(rect, 4.0, 0.0),
                text: title.into(),
                color: ink,
                size: 13.0,
                weight: true,
                align_center: true,
                ..Default::default()
            },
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

#[derive(Debug, PartialEq, Eq)]
pub(super) enum SessionTarget {
    Session(String),
    NewSession,
    AddRemoteHost,
}

#[derive(Debug, PartialEq)]
pub(super) struct SessionHit {
    pub(super) rect: UiRect,
    pub(super) target: SessionTarget,
}

struct SessionLayout {
    panel: Panel,
    tabs: Vec<Value>,
    first: usize,
    count: usize,
    footer: f32,
}

impl SessionLayout {
    const GROUP: f32 = 74.0;
    const TOP: f32 = 98.0;
    const FOOT: f32 = 40.0;

    fn new(app: &App, width: f32, height: f32) -> Self {
        let tabs = filtered_session_tabs(app);
        let capacity = row_capacity(height, Self::TOP + Self::FOOT, 9);
        let (first, count) = palette_window(tabs.len(), app.selected, capacity);
        let visible = if tabs.is_empty() {
            capacity.min(1)
        } else {
            count
        };
        let footer = Self::TOP + ROW * visible as f32;
        let panel = Panel::centered(width, height, 520.0, footer + Self::FOOT);
        Self {
            panel,
            tabs,
            first,
            count,
            footer,
        }
    }

    fn rows(&self) -> impl Iterator<Item = (usize, &Value, UiRect)> {
        self.tabs
            .iter()
            .enumerate()
            .skip(self.first)
            .take(self.count)
            .map(|(index, tab)| {
                let rect = self
                    .panel
                    .band(Self::TOP + (index - self.first) as f32 * ROW, ROW);
                (index, tab, rect)
            })
    }

    fn buttons(&self) -> [(UiRect, SessionTarget); 2] {
        let footer = self.panel.band(self.footer + 9.0, ROW);
        let width = (footer[2] - 8.0).max(0.0) * 0.5;
        [
            (column(footer, 0.0, width), SessionTarget::NewSession),
            (
                column(footer, width + 8.0, width),
                SessionTarget::AddRemoteHost,
            ),
        ]
    }
}

pub(super) fn filtered_session_tabs(app: &App) -> Vec<Value> {
    let query = app.query.to_lowercase();
    active_workspace_tabs(&app.last_layout)
        .iter()
        .enumerate()
        .filter_map(|(index, tab)| {
            let title = super::tabstrip::tab_title(tab, index);
            if !query.is_empty() && !title.to_lowercase().contains(&query) {
                return None;
            }
            let mut tab = tab.clone();
            tab["name"] = Value::String(title);
            Some(tab)
        })
        .collect()
}

pub(super) fn session_switcher_hits(app: &App, width: f32, height: f32) -> Vec<SessionHit> {
    if app.overlay != Overlay::Sessions {
        return Vec::new();
    }
    let layout = SessionLayout::new(app, width, height);
    layout
        .rows()
        .filter_map(|(_, tab, rect)| {
            Some((rect, SessionTarget::Session(tab["id"].as_str()?.into())))
        })
        .chain(layout.buttons())
        .filter(|(rect, _)| nonempty(*rect))
        .map(|(rect, target)| SessionHit { rect, target })
        .collect()
}

fn draw_sessions(app: &App, scene: &mut UiScene, width: f32, height: f32, colors: &Colors) {
    let layout = SessionLayout::new(app, width, height);
    let panel = layout.panel;
    panel.draw(scene, colors);
    heading(scene, panel.band(0.0, 25.0), "Switch Session", colors);
    input(
        scene,
        panel.band(30.0, 36.0),
        &app.query,
        &app.preedit,
        "Filter or create…",
        colors,
    );
    let group = panel.band(SessionLayout::GROUP, 22.0);
    text(
        scene,
        column(group, GUTTER, group[2]),
        LOCAL_HOST,
        colors.muted,
        12.0,
        true,
    );
    if layout.tabs.is_empty() && layout.footer > SessionLayout::TOP {
        let row = panel.band(SessionLayout::TOP, ROW);
        text(
            scene,
            inset(row, GUTTER, 0.0),
            "No matching sessions",
            colors.muted,
            13.0,
            false,
        );
    }
    for (index, tab, rect) in layout.rows() {
        let selected = index == app.selected;
        let primary = row_color(scene, rect, selected, colors);
        let label = inset(rect, GUTTER, 0.0);
        let hint_width = if index < 9 {
            32.0_f32.min(label[2] * 0.25)
        } else {
            0.0
        };
        if tab["id"].as_str() == Some(app.tab.as_str()) {
            text(scene, column(label, 0.0, 18.0), "✓", primary, 14.0, true);
        }
        text(
            scene,
            column(label, 22.0, (label[2] - 22.0 - hint_width).max(0.0)),
            field(tab, "name", "Terminal"),
            primary,
            14.0,
            true,
        );
        if index < 9 {
            paint_text(
                scene,
                UiText {
                    rect: column(label, label[2] - hint_width, hint_width),
                    text: format!("⌘{}", index + 1),
                    color: if selected {
                        colors.on_blue_muted
                    } else {
                        colors.muted
                    },
                    size: 12.0,
                    align_right: true,
                    ..Default::default()
                },
            );
        }
    }
    shape(
        scene,
        panel.band(layout.footer + 3.0, 1.0),
        colors.border,
        CLEAR,
        0.0,
        0.0,
    );
    for (rect, target) in layout.buttons() {
        let (label, color) = match target {
            SessionTarget::NewSession => ("New Session", colors.blue_text),
            _ => ("Add Remote Host…", colors.primary),
        };
        shape(scene, rect, colors.inset, CLEAR, 7.0, 0.0);
        let label_rect = inset(rect, 9.0, 0.0);
        let key_width = if target == SessionTarget::NewSession && rect[2] >= 130.0 {
            31.0
        } else {
            0.0
        };
        text(
            scene,
            column(label_rect, 0.0, (label_rect[2] - key_width).max(0.0)),
            label,
            color,
            13.0,
            true,
        );
        if key_width > 0.0 {
            paint_text(
                scene,
                UiText {
                    rect: column(label_rect, label_rect[2] - key_width, key_width),
                    text: "⌘N".into(),
                    color: colors.muted,
                    size: 12.0,
                    align_right: true,
                    ..Default::default()
                },
            );
        }
    }
}

fn field<'a>(value: &'a Value, key: &str, fallback: &'a str) -> &'a str {
    value[key].as_str().unwrap_or(fallback)
}

fn draw_attention(app: &App, scene: &mut UiScene, width: f32, height: f32, colors: &Colors) {
    let request = app.eligible_request();
    let kind = request.map_or("", |r| field(r, "kind", ""));
    if kind == "approve"
        && let Some(request) = request
    {
        // Record what this frame shows in full: a request that was never drawn (or that no longer
        // fits) cannot be approved.
        {
            let mut drawn = app.drawn_approval.borrow_mut();
            if approval_review(request, width, height).reviewable {
                let id = field(request, "id", "");
                // The wait starts at the first frame that showed it in full.
                if drawn.as_ref().is_none_or(|(d, _)| d != id) {
                    *drawn = Some((id.to_owned(), std::time::Instant::now()));
                }
            } else {
                *drawn = None;
            }
        }
        draw_approval(scene, width, height, request, colors);
        return;
    }
    let options = request
        .filter(|_| kind == "pick")
        .and_then(|request| request["options"].as_array())
        .map_or(&[][..], Vec::as_slice);
    let (first, count) = palette_window(options.len(), app.selected, row_capacity(height, 84.0, 9));
    let body_height = match kind {
        "prompt" => 124.0,
        "pick" => 84.0 + ROW * count as f32,
        _ => 76.0,
    };
    let panel = Panel::centered(width, height, 532.0, body_height);
    panel.draw(scene, colors);
    heading(scene, panel.band(0.0, 24.0), "Pending Request", colors);
    let Some(request) = request else {
        text(
            scene,
            panel.band(30.0, ROW),
            "No pending requests",
            colors.muted,
            14.0,
            false,
        );
        return;
    };
    request_title(scene, panel, request, colors);
    text(
        scene,
        panel.band(55.0, 24.0),
        field(request, "detail", ""),
        colors.muted,
        14.0,
        false,
    );
    for (index, option) in options.iter().enumerate().skip(first).take(count) {
        let rect = panel.band(84.0 + (index - first) as f32 * ROW, ROW);
        let color = row_color(scene, rect, index == app.selected, colors);
        text(
            scene,
            inset(rect, GUTTER, 0.0),
            option.as_str().unwrap_or(""),
            color,
            14.0,
            false,
        );
    }
    if kind == "prompt" {
        input(
            scene,
            panel.band(82.0, 36.0),
            &app.attention_query,
            &app.preedit,
            "",
            colors,
        );
    }
}

/// The confirmation card: question, what it is about, what will end, and two buttons. The action
/// button is red; the focused button has a blue outline.
fn draw_confirm(app: &App, scene: &mut UiScene, width: f32, height: f32, colors: &Colors) {
    let Some(card) = &app.confirm else {
        return;
    };
    let layout = ConfirmLayout::new(width, height, &card.label);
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
        let [x, y, _, h] = layout.checkbox;
        let size = 14.0;
        let boxed = [x, y + (h - size) * 0.5, size, size];
        shape(
            scene,
            boxed,
            if card.dont_ask {
                colors.blue
            } else {
                colors.inset
            },
            if card.dont_ask {
                colors.blue
            } else {
                colors.border
            },
            4.0,
            0.0,
        );
        if card.dont_ask {
            text(
                scene,
                inset(boxed, 2.0, -1.0),
                "✓",
                colors.inset,
                11.0,
                true,
            );
        }
        text(
            scene,
            column(layout.checkbox, size + 8.0, layout.checkbox[2] - size - 8.0),
            "Don't ask again",
            colors.muted,
            12.0,
            false,
        );
    }
    let light = colors.surface[0] > 200;
    let (danger, on_danger) = if light {
        ([196, 43, 58, 255], [255; 4])
    } else {
        ([236, 108, 118, 255], [38, 14, 18, 255])
    };
    for (index, rect, label, fill, ink) in [
        (0, layout.cancel, "Cancel", colors.inset, colors.primary),
        (1, layout.accept, card.label.as_str(), danger, on_danger),
    ] {
        let border = if card.focus == index {
            colors.blue
        } else if index == 0 {
            colors.border
        } else {
            fill
        };
        shape(scene, rect, fill, border, 7.0, 0.0);
        if card.focus == index {
            shape(scene, inset(rect, -2.0, -2.0), CLEAR, colors.blue, 9.0, 0.0);
        }
        text(scene, inset(rect, GUTTER, 0.0), label, ink, 13.0, true);
    }
}

fn request_title(scene: &mut UiScene, panel: Panel, request: &Value, colors: &Colors) {
    text(
        scene,
        panel.band(29.0, 25.0),
        field(request, "title", "Request"),
        colors.primary,
        15.0,
        true,
    );
}

/// The detail of a request as the rows the approval popover will show for this window.
pub(super) fn approval_review(request: &Value, width: f32, height: f32) -> approval::Review {
    let text_w = (width - 2.0 * MARGIN).clamp(0.0, APPROVAL_W) - 2.0 * PAD - 2.0 * GUTTER;
    approval::review(
        field(request, "title", "Request"),
        field(request, "detail", ""),
        text_w,
        height,
    )
}

const APPROVAL_W: f32 = 540.0;

fn draw_approval(scene: &mut UiScene, width: f32, height: f32, request: &Value, colors: &Colors) {
    let review = approval_review(request, width, height);
    // A request that cannot be read in full here is not approvable here.
    let rows: Vec<&str> = if review.reviewable {
        review.rows.iter().map(String::as_str).collect()
    } else {
        approval::REFUSAL.to_vec()
    };
    let detail_h = rows.len() as f32 * approval::ROW_H;
    let panel = Panel::centered(
        width,
        height,
        APPROVAL_W,
        approval::CHROME_H - 16.0 + detail_h,
    );
    panel.draw(scene, colors);
    heading(scene, panel.band(0.0, 24.0), "Approval Required", colors);
    // The title is escaped and bounded like the rows; one that cannot be shown whole is not shown.
    approval_text(
        scene,
        panel.band(29.0, 25.0),
        if review.reviewable {
            review.title.as_str()
        } else {
            "Request too long to review here"
        },
        colors.primary,
        15.0,
        true,
    );
    for (i, row) in rows.iter().enumerate() {
        approval_text(
            scene,
            inset(
                panel.band(55.0 + i as f32 * approval::ROW_H, approval::ROW_H),
                GUTTER,
                0.0,
            ),
            *row,
            if review.reviewable {
                colors.muted
            } else {
                colors.primary
            },
            approval::SIZE,
            false,
        );
    }
    let row = panel.band(55.0 + detail_h + 8.0, ROW);
    let button_width = ((row[2] - 8.0) * 0.5).clamp(0.0, 124.0);
    let buttons: &[(f32, &str)] = if review.reviewable {
        &[(0.0, "Y   Approve"), (button_width + 8.0, "N   Deny")]
    } else {
        &[(0.0, "N   Deny")]
    };
    for (x, label) in buttons {
        let rect = column(row, *x, button_width);
        shape(scene, rect, colors.inset, colors.border, 7.0, 0.0);
        text(
            scene,
            inset(rect, GUTTER, 0.0),
            *label,
            colors.primary,
            13.0,
            true,
        );
    }
    text(
        scene,
        panel.band(55.0 + detail_h + 8.0 + ROW + 5.0, 26.0),
        "Safety checks apply · approval never captures terminal input",
        colors.muted,
        12.0,
        false,
    );
}

fn draw_legacy(app: &App, scene: &mut UiScene, width: f32, height: f32, colors: &Colors) {
    let (title, footer, items, top) = match app.overlay {
        Overlay::Keymap => ("Keymap", "↑ ↓  Inspect", &app.key_bindings, 30.0),
        Overlay::Search => (
            "Search Panes",
            "↑ ↓  Select     ↵  Focus",
            &app.search_results,
            75.0,
        ),
        Overlay::Hints => (
            "Hints",
            "↑ ↓  Select     ↵ / 1–9  Copy     O  Open URL",
            &app.hint_results,
            30.0,
        ),
        _ => return,
    };
    let conflict = app
        .key_conflicts
        .first()
        .filter(|_| app.overlay == Overlay::Keymap);
    let foot = if conflict.is_some() { 54.0 } else { 28.0 };
    let capacity = row_capacity(height, top + foot, 10);
    let start = app.selected.min(items.len());
    let count = items.len().saturating_sub(start).min(capacity);
    let empty = items.is_empty() && capacity > 0;
    let bottom = top + ROW * if empty { 1.0 } else { count as f32 };
    let panel = Panel::centered(width, height, 600.0, bottom + foot);
    panel.draw(scene, colors);
    heading(scene, panel.band(0.0, 25.0), title, colors);
    if app.overlay == Overlay::Search {
        input(
            scene,
            panel.band(30.0, 36.0),
            &app.query,
            &app.preedit,
            "Filter panes…",
            colors,
        );
    }
    if empty {
        let label = match app.overlay {
            Overlay::Search => "No matching panes",
            Overlay::Hints => "No visible URLs, paths or hashes",
            _ => "No key bindings",
        };
        text(
            scene,
            inset(panel.band(top, ROW), GUTTER, 0.0),
            label,
            colors.muted,
            13.0,
            false,
        );
    }
    for (offset, item) in items.iter().skip(start).take(count).enumerate() {
        let rect = panel.band(top + offset as f32 * ROW, ROW);
        let selected = offset == 0 && app.overlay != Overlay::Keymap;
        let color = row_color(scene, rect, selected, colors);
        let text_value = match app.overlay {
            Overlay::Keymap => format!(
                "{} → {} · {}",
                field(item, "chord", ""),
                field(item, "action", ""),
                if item["default"] == true {
                    "default"
                } else {
                    "custom"
                }
            ),
            Overlay::Search => super::search_preview(item, false).trim_start().to_owned(),
            _ => format!(
                "[{}] {}",
                field(item, "kind", "hint"),
                field(item, "text", "")
            ),
        };
        text(
            scene,
            inset(rect, GUTTER, 0.0),
            text_value,
            color,
            14.0,
            false,
        );
    }
    text(
        scene,
        panel.band(bottom + 3.0, 24.0),
        footer,
        colors.muted,
        12.0,
        false,
    );
    if let Some(conflict) = conflict {
        text(
            scene,
            panel.band(bottom + 29.0, 24.0),
            format!(
                "Conflict: {} shadows {}",
                field(conflict, "action", ""),
                field(conflict, "shadows_global", "")
            ),
            colors.muted,
            12.0,
            false,
        );
    }
}

pub(super) fn draw_overlay(app: &App, scene: &mut UiScene, width: f32, height: f32) {
    if matches!(app.overlay, Overlay::None | Overlay::Work | Overlay::Find)
        || width <= 0.0
        || height <= 0.0
    {
        return;
    }
    if app.overlay == Overlay::WorkspaceMenu {
        if let Some(menu) = &app.panels.workspace_menu {
            scene.start_overlay();
            scene.start_popover();
            let colors = app.chrome_colors();
            super::panels::draw_workspace_menu(scene, menu, width, height, app.selected, colors);
        }
        return;
    }
    if app.overlay == Overlay::Settings {
        scene.start_overlay();
        scene.start_popover();
        app.draw_settings(scene);
        return;
    }
    if app.overlay == Overlay::Bell {
        scene.start_overlay();
        scene.start_popover();
        let chrome = app.chrome_colors();
        super::panels::draw_bell(
            scene,
            width,
            &app.panels.bell,
            app.selected,
            app.logical_pointer(),
            chrome,
        );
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
        Overlay::Palette if app.pending_action.is_some() => {
            draw_parameters(app, scene, width, height, &colors)
        }
        Overlay::Palette => draw_palette(app, scene, width, height, &colors),
        Overlay::Sessions => draw_sessions(app, scene, width, height, &colors),
        Overlay::Attention => draw_attention(app, scene, width, height, &colors),
        Overlay::Confirm => draw_confirm(app, scene, width, height, &colors),
        Overlay::Quit => quit_draw::draw(app, scene, width, height, &colors),
        _ => draw_legacy(app, scene, width, height, &colors),
    }
}

pub(super) fn draw_activity_sidebar(app: &App, scene: &mut UiScene, rect: UiRect, agents: &Value) {
    if !nonempty(rect) {
        return;
    }
    let colors = Colors::for_app(app);
    let panel = Panel::new(rect);
    shape(scene, rect, colors.inset, colors.border, 12.0, 0.0);
    text(
        scene,
        panel.band(0.0, 24.0),
        "Activity",
        colors.primary,
        15.0,
        true,
    );

    let mut y = 33.0;
    let items = agents.as_array().map_or(&[][..], Vec::as_slice);
    let mut has_items = false;
    for (heading, state) in [
        ("Blocked", "blocked"),
        ("Working", "working"),
        ("Done", "done"),
        ("Failed", "failed"),
    ] {
        let mut group = items
            .iter()
            .filter(|item| item["state"] == state)
            .take(4)
            .peekable();
        if group.peek().is_none() {
            continue;
        }
        has_items = true;
        if panel.band(y, 22.0 + 78.0)[3] < 100.0 {
            break;
        }
        text(
            scene,
            panel.band(y, 22.0),
            heading,
            colors.muted,
            12.0,
            true,
        );
        y += 22.0;
        for item in group {
            let card = panel.band(y, 78.0);
            if card[3] < 78.0 {
                return;
            }
            draw_agent(scene, card, item, state, &colors);
            y += 84.0;
        }
        y += 6.0;
    }
    if !has_items {
        text(
            scene,
            panel.band(y, 24.0),
            "No agent activity",
            colors.muted,
            13.0,
            false,
        );
    }
}

fn draw_agent(scene: &mut UiScene, rect: UiRect, agent: &Value, state: &str, colors: &Colors) {
    shape(scene, rect, colors.surface, colors.border, 9.0, 0.0);
    let [x, y, w, _] = inset(rect, 9.0, 0.0);
    let dot = if state == "blocked" {
        colors.blue
    } else {
        colors.muted
    };
    shape(scene, [x, y + 13.0, 6.0, 6.0], dot, CLEAR, 3.0, 0.0);

    let age = agent["state_secs"]
        .as_u64()
        .or_else(|| agent["age_secs"].as_u64())
        .map(activity_age);
    let age_width = if age.is_some() {
        30.0_f32.min(w * 0.25)
    } else {
        0.0
    };
    text(
        scene,
        column([x, y + 5.0, w, 20.0], 13.0, (w - 13.0 - age_width).max(0.0)),
        field(agent, "agent", "Agent"),
        colors.primary,
        13.0,
        true,
    );
    if let Some(age) = age {
        paint_text(
            scene,
            UiText {
                rect: column([x, y + 5.0, w, 20.0], w - age_width, age_width),
                text: age,
                color: colors.muted,
                size: 11.0,
                align_right: true,
                ..Default::default()
            },
        );
    }

    let (evidence, fill, color) = match field(agent, "source", "unknown") {
        "observed" => ("Observed", colors.blue_tint, colors.blue_text),
        "claimed" | "reported" => ("Claimed", colors.inset, colors.muted),
        other => (other, colors.inset, colors.muted),
    };
    let chip_width = 69.0_f32.min(w * 0.55);
    let chip = [x, y + 28.0, chip_width, 20.0];
    shape(scene, chip, fill, CLEAR, 6.0, 0.0);
    text(scene, inset(chip, 7.0, 0.0), evidence, color, 11.0, true);
    let host = agent["host"]
        .as_str()
        .or_else(|| agent["host_id"].as_str())
        .unwrap_or(LOCAL_HOST);
    text(
        scene,
        column([x, y + 28.0, w, 20.0], chip_width + 7.0, w),
        host,
        colors.muted,
        11.0,
        false,
    );

    let fallback = match (state, super::agent_ui::Wait::parse(&agent["wait"])) {
        ("blocked", Some(wait)) => wait.headline(),
        ("blocked", None) => "Waiting for input".to_owned(),
        ("working", _) => "Working".to_owned(),
        _ => "Finished".to_owned(),
    };
    let detail = agent["message"]
        .as_str()
        .or_else(|| {
            (matches!(evidence, "Claimed") && agent["report"]["stale"] != true)
                .then(|| agent["reported_message"].as_str())
                .flatten()
        })
        .filter(|detail| !detail.is_empty())
        .unwrap_or(&fallback);
    text(
        scene,
        [x, y + 51.0, w, 20.0],
        detail,
        colors.primary,
        12.0,
        false,
    );
}

fn activity_age(seconds: u64) -> String {
    match seconds {
        0..60 => "now".into(),
        60..3600 => format!("{}m", seconds / 60),
        3600..86400 => format!("{}h", seconds / 3600),
        _ => format!("{}d", seconds / 86400),
    }
}

#[cfg(test)]
#[path = "app/popover_tests.rs"]
mod tests;
