//! The title-bar workspace button and its dropdown (`docs/design/design-system.md` §5): the
//! workspace orb, name and host, a pip counting what needs you in the other workspaces, and a
//! filterable list grouped by host with the existing ⌥⌘1–9 and ⇧⌘N commands. Every row runs an
//! existing action: `workspace.activate`, `workspace.create`, `host.add`.

use super::chrome::{self, ChromeColors, Icon, LOCAL_HOST};
use super::gpu::{UiColor, UiRect, UiScene, UiShape, UiText};
use super::tokens::{self, Elevation};
use super::{App, Overlay};

/// One workspace as the button and the dropdown show it.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Entry {
    pub id: String,
    pub name: String,
    pub color: UiColor,
    pub active: bool,
    /// Tabs in this workspace whose verified status needs the person.
    pub waiting: usize,
    /// The workspace's position, for its ⌥⌘ slot.
    pub slot: usize,
}

pub(super) fn entries(app: &App, colors: ChromeColors) -> Vec<Entry> {
    let model = &app.last_layout["model"];
    let active = model["active_workspace"].as_u64().unwrap_or(0) as usize;
    model["workspaces"]
        .as_array()
        .into_iter()
        .flatten()
        .enumerate()
        .filter_map(|(slot, workspace)| {
            let id = workspace["id"].as_str()?.to_owned();
            let waiting = workspace["tabs"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|tab| tab["id"].as_str())
                .filter(|tab| {
                    app.panels
                        .tab_status(tab)
                        .is_some_and(|status| status.needs_you())
                })
                .count();
            Some(Entry {
                id,
                name: workspace["name"]
                    .as_str()
                    .filter(|n| !n.trim().is_empty())
                    .unwrap_or(super::DEFAULT_WORKSPACE_NAME)
                    .to_owned(),
                color: workspace["color"]
                    .as_str()
                    .and_then(super::appearance::hex_color)
                    .unwrap_or_else(|| colors.workspace_color(slot)),
                active: slot == active,
                waiting,
                slot,
            })
        })
        .collect()
}

/// What a dropdown row does.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Target {
    Workspace(String),
    Create(String),
    New,
    AddHost,
}

/// The keyboard-selectable rows in order: the matching workspaces, then "Create" for a query
/// that names no workspace exactly.
pub(super) fn rows(app: &App, colors: ChromeColors) -> Vec<(Target, Option<Entry>)> {
    let query = app.query.trim();
    let lower = query.to_lowercase();
    let all = entries(app, colors);
    let exact = all.iter().any(|e| e.name.to_lowercase() == lower);
    let mut out: Vec<_> = all
        .into_iter()
        .filter(|e| lower.is_empty() || e.name.to_lowercase().contains(&lower))
        .map(|e| (Target::Workspace(e.id.clone()), Some(e)))
        .collect();
    if !query.is_empty() && !exact {
        out.push((Target::Create(query.to_owned()), None));
    }
    out
}

/// Estimated width of `text` at `size`, for sizing the button before the text is shaped. The
/// label itself ellipsizes, so an underestimate never overflows.
fn text_width(text: &str, size: f32) -> f32 {
    text.chars().count() as f32 * size * 0.56
}

const BUTTON_HEIGHT: f32 = 40.0;
const ORB: f32 = 22.0;
const NAME_SIZE: f32 = 13.0;
const HOST_SIZE: f32 = 11.0;
const PIP: f32 = 16.0;

/// The button's rect at `x`, sized to the workspace name within `max_width`.
pub(super) fn button_rect(app: &App, colors: ChromeColors, x: f32, max_width: f32) -> UiRect {
    let entries = entries(app, colors);
    let active = entries.iter().find(|e| e.active);
    let name = active.map_or(super::DEFAULT_WORKSPACE_NAME, |e| e.name.as_str());
    let others = other_waiting(&entries);
    let width = 8.0
        + ORB
        + 9.0
        + text_width(name, NAME_SIZE).max(text_width(LOCAL_HOST, HOST_SIZE))
        + if others > 0 { PIP + 8.0 } else { 0.0 }
        + 20.0;
    [
        x,
        (super::scene::TITLE_HEIGHT - BUTTON_HEIGHT) * 0.5,
        width.clamp(96.0, max_width.max(96.0)),
        BUTTON_HEIGHT,
    ]
}

fn other_waiting(entries: &[Entry]) -> usize {
    entries
        .iter()
        .filter(|e| !e.active)
        .map(|e| e.waiting)
        .sum()
}

/// A workspace orb: a lit sphere in the workspace colour. A radial gradient centred up and to
/// the left (34%, 28% of the box) runs from a white specular spot through a lightened colour
/// and the colour itself to a darkened rim, with a soft shade along the bottom edge.
pub(super) fn orb(scene: &mut UiScene, [cx, cy]: [f32; 2], d: f32, color: UiColor) {
    let light = mix(color, [255, 255, 255, 255], 0.45);
    let dark = mix(color, [0, 0, 0, 255], 0.30);
    // The specular stop is 95% white over what lies beneath it.
    let specular = mix(light, [255, 255, 255, 255], 0.95);
    scene.shape(UiShape {
        rect: [cx - d * 0.5, cy - d * 0.5, d, d],
        radii: [d * 0.5; 4],
        radial: Some(super::gpu::Radial {
            center: [0.34 - 0.5, 0.28 - 0.5],
            stops: [specular, light, color, dark],
        }),
        shadows: [
            super::gpu::UiShadow {
                color: [0, 0, 0, 64],
                offset: [0.0, 1.0],
                blur: 1.0,
                spread: 0.0,
            },
            Default::default(),
        ],
        ..UiShape::default()
    });
}

fn mix(a: UiColor, b: UiColor, t: f32) -> UiColor {
    std::array::from_fn(|i| {
        (f32::from(a[i]) + (f32::from(b[i]) - f32::from(a[i])) * t).round() as u8
    })
}

/// A count pip: the needs-you colour with white numerals.
fn pip(scene: &mut UiScene, [x, y]: [f32; 2], count: usize, colors: ChromeColors) {
    let text = if count > 9 {
        "9+".to_owned()
    } else {
        count.to_string()
    };
    let w = if count > 9 { PIP + 4.0 } else { PIP };
    let fill = colors.status_color(super::appearance::Status::AwaitingInput);
    chrome::shape(scene, [x, y - PIP * 0.5, w, PIP], PIP * 0.5, fill, [0; 4]);
    scene.text(UiText {
        rect: [x, y - PIP * 0.5, w, PIP],
        text,
        color: [255; 4],
        size: 10.0,
        weight: true,
        align_center: true,
        ..UiText::default()
    });
}

pub(super) fn draw_button(scene: &mut UiScene, app: &App, rect: UiRect, colors: ChromeColors) {
    let entries = entries(app, colors);
    let active = entries.iter().find(|e| e.active);
    let [x, y, w, h] = rect;
    let open = app.overlay == Overlay::Workspaces;
    if open || super::scene::contains(rect, app.logical_pointer()) {
        chrome::shape(scene, rect, 10.0, tokens::hover(colors.dark), [0; 4]);
    }
    let color = active.map_or(colors.workspace_color(0), |e| e.color);
    orb(scene, [x + 8.0 + ORB * 0.5, y + h * 0.5], ORB, color);
    let text_x = x + 8.0 + ORB + 9.0;
    let others = other_waiting(&entries);
    let trailing = 20.0 + if others > 0 { PIP + 8.0 } else { 0.0 };
    let text_w = (w - (text_x - x) - trailing).max(0.0);
    chrome::name_label(
        scene,
        [text_x, y + 1.0, text_w, NAME_SIZE + 4.0],
        active.map_or(super::DEFAULT_WORKSPACE_NAME, |e| e.name.as_str()),
        NAME_SIZE,
        colors.text,
        true,
    );
    chrome::label(
        scene,
        [text_x, y + NAME_SIZE + 4.0, text_w, HOST_SIZE + 3.0],
        LOCAL_HOST,
        HOST_SIZE,
        colors.muted,
        false,
    );
    if others > 0 {
        pip(scene, [x + w - trailing + 4.0, y + h * 0.5], others, colors);
    }
    chrome::icon(
        scene,
        [x + w - 11.0, y + h * 0.5],
        Icon::ChevronDown,
        colors.muted,
    );
}

/// The dropdown's geometry below the button.
pub(super) struct Dropdown {
    pub panel: UiRect,
    pub field: UiRect,
    pub group: UiRect,
    pub rows: Vec<(UiRect, Target, Option<Entry>)>,
    pub footer: [(UiRect, Target); 2],
}

const WIDTH: f32 = 320.0;
const PAD: f32 = 6.0;
const FIELD: f32 = 36.0;
const GROUP: f32 = 24.0;
const ROW: f32 = 34.0;

impl Dropdown {
    pub(super) fn new(app: &App, width: f32, height: f32) -> Self {
        let colors = app.chrome_colors();
        let anchor = super::chrome::Toolbar::new(app, width).workspace_button();
        let x = anchor
            .map_or(8.0, |r| r[0])
            .min((width - WIDTH - 8.0).max(8.0));
        let y = anchor.map_or(super::scene::TITLE_HEIGHT, |r| r[1] + r[3]) + 6.0;
        let all = rows(app, colors);
        let room = ((height - y - 8.0 - (PAD * 2.0 + FIELD + GROUP + 2.0 * ROW + 9.0)) / ROW)
            .floor()
            .max(1.0) as usize;
        let selected = app.selected.min(all.len().saturating_sub(1));
        let first = selected.saturating_sub(room.saturating_sub(1));
        let shown: Vec<_> = all.into_iter().skip(first).take(room).collect();
        let mut top = y + PAD;
        let field = [x + PAD, top, WIDTH - 2.0 * PAD, FIELD - 4.0];
        top += FIELD;
        let group = [x + PAD, top, WIDTH - 2.0 * PAD, GROUP];
        top += GROUP;
        let rows = shown
            .into_iter()
            .map(|(target, entry)| {
                let rect = [x + PAD, top, WIDTH - 2.0 * PAD, ROW];
                top += ROW;
                (rect, target, entry)
            })
            .collect();
        top += 9.0;
        let footer = [
            ([x + PAD, top, WIDTH - 2.0 * PAD, ROW], Target::New),
            (
                [x + PAD, top + ROW, WIDTH - 2.0 * PAD, ROW],
                Target::AddHost,
            ),
        ];
        top += 2.0 * ROW + PAD;
        Self {
            panel: [x, y, WIDTH, top - y],
            field,
            group,
            rows,
            footer,
        }
    }

    pub(super) fn hit(&self, point: [f32; 2]) -> Option<Target> {
        self.rows
            .iter()
            .map(|(r, t, _)| (r, t))
            .chain(self.footer.iter().map(|(r, t)| (r, t)))
            .find(|(r, _)| super::scene::contains(**r, point))
            .map(|(_, t)| t.clone())
    }
}

pub(super) fn draw(app: &App, scene: &mut UiScene, width: f32, height: f32) {
    let colors = app.chrome_colors();
    let d = Dropdown::new(app, width, height);
    let menu = if colors.dark {
        [38, 39, 44, 255]
    } else {
        [255, 255, 255, 255]
    };
    scene.shape(UiShape {
        rect: d.panel,
        fill: menu,
        border: if colors.dark {
            [255, 255, 255, 26]
        } else {
            [0, 0, 0, 22]
        },
        border_width: Some(0.5),
        radii: [16.0; 4],
        shadows: tokens::elevation(Elevation::Floating, colors.dark),
        ..UiShape::default()
    });
    // The filter field.
    let field_fill = if colors.dark {
        [255, 255, 255, 18]
    } else {
        [0, 0, 0, 13]
    };
    chrome::shape(scene, d.field, 10.0, field_fill, [0; 4]);
    let [fx, fy, fw, fh] = d.field;
    chrome::icon(
        scene,
        [fx + 15.0, fy + fh * 0.5],
        Icon::Search,
        colors.muted,
    );
    let empty = app.query.is_empty() && app.preedit.is_empty();
    scene.text(UiText {
        rect: [fx + 30.0, fy, fw - 40.0, fh],
        text: if empty {
            "Filter or create…".to_owned()
        } else {
            format!("{}{}", app.query, app.preedit)
        },
        color: if empty { colors.muted } else { colors.text },
        size: 13.0,
        caret: true,
        ..UiText::default()
    });
    let [gx, gy, gw, gh] = d.group;
    chrome::label(
        scene,
        [gx + 10.0, gy, gw - 20.0, gh],
        LOCAL_HOST,
        11.0,
        colors.muted,
        true,
    );
    let all = rows(app, colors);
    let selected = app.selected.min(all.len().saturating_sub(1));
    let pointer = app.logical_pointer();
    for (rect, target, entry) in &d.rows {
        let index = all
            .iter()
            .position(|(t, _)| t == target)
            .unwrap_or(usize::MAX);
        let [x, y, w, h] = *rect;
        if index == selected {
            scene.shape(tokens::menu_lens_shape(*rect, 10.0, colors.accent));
        } else if super::scene::contains(*rect, pointer) {
            chrome::shape(scene, *rect, 10.0, tokens::hover(colors.dark), [0; 4]);
        }
        let on_lens = index == selected;
        let (text_color, muted_color) = if on_lens {
            (tokens::ON_LENS, tokens::ON_LENS_MUTED)
        } else {
            (colors.text, colors.muted)
        };
        let mid = y + h * 0.5;
        match (target, entry) {
            (Target::Workspace(_), Some(e)) => {
                if e.active {
                    scene.text(UiText {
                        rect: [x + 6.0, y, 16.0, h],
                        text: "✓".into(),
                        color: if on_lens {
                            tokens::ON_LENS
                        } else {
                            colors.accent
                        },
                        size: 13.0,
                        weight: true,
                        ..UiText::default()
                    });
                }
                orb(scene, [x + 32.0, mid], 16.0, e.color);
                let hint = if e.slot < 9 {
                    format!("⌥⌘{}", e.slot + 1)
                } else {
                    String::new()
                };
                let hint_w = if hint.is_empty() { 0.0 } else { 40.0 };
                let pip_w = if e.waiting > 0 { PIP + 8.0 } else { 0.0 };
                scene.text(UiText {
                    rect: [x + 48.0, y, (w - 58.0 - hint_w - pip_w).max(0.0), h],
                    text: e.name.clone(),
                    color: text_color,
                    size: 13.0,
                    medium: true,
                    ellipsize_middle: true,
                    ..UiText::default()
                });
                if e.waiting > 0 {
                    pip(scene, [x + w - 10.0 - hint_w - PIP, mid], e.waiting, colors);
                }
                if !hint.is_empty() {
                    scene.text(UiText {
                        rect: [x + w - 10.0 - hint_w, y, hint_w, h],
                        text: hint,
                        color: muted_color,
                        size: 11.5,
                        align_right: true,
                        ..UiText::default()
                    });
                }
            }
            (Target::Create(name), _) => {
                chrome::icon(
                    scene,
                    [x + 32.0, mid],
                    Icon::Add,
                    if on_lens {
                        tokens::ON_LENS
                    } else {
                        colors.accent
                    },
                );
                scene.text(UiText {
                    rect: [x + 48.0, y, w - 58.0, h],
                    text: format!("Create “{name}”"),
                    color: text_color,
                    size: 13.0,
                    medium: true,
                    ..UiText::default()
                });
            }
            _ => {}
        }
    }
    if d.rows.is_empty() {
        let [x, y, w, _] = d.group;
        chrome::label(
            scene,
            [x + 10.0, y + GROUP, w - 20.0, ROW],
            "No matching workspaces",
            12.5,
            colors.muted,
            false,
        );
    }
    let [rx, ry, rw, _] = d.footer[0].0;
    chrome::shape(
        scene,
        [rx + 4.0, ry - 5.0, rw - 8.0, 1.0],
        0.0,
        colors.border,
        [0; 4],
    );
    for (rect, target) in &d.footer {
        let [x, y, w, h] = *rect;
        if super::scene::contains(*rect, pointer) {
            chrome::shape(scene, *rect, 10.0, tokens::hover(colors.dark), [0; 4]);
        }
        let (text, key) = match target {
            Target::New => (
                "New Workspace",
                if cfg!(target_os = "macos") {
                    "⇧⌘N"
                } else {
                    "Ctrl+⇧N"
                },
            ),
            _ => ("Add Remote Host…", ""),
        };
        chrome::icon(scene, [x + 32.0, y + h * 0.5], Icon::Add, colors.muted);
        scene.text(UiText {
            rect: [x + 48.0, y, w - 100.0, h],
            text: text.into(),
            color: colors.text,
            size: 13.0,
            medium: true,
            ..UiText::default()
        });
        if !key.is_empty() {
            scene.text(UiText {
                rect: [x + w - 70.0, y, 60.0, h],
                text: key.into(),
                color: colors.muted,
                size: 11.5,
                align_right: true,
                ..UiText::default()
            });
        }
    }
}

impl App {
    /// Opens the workspace dropdown, or closes it when it is open.
    pub(super) fn toggle_workspaces(&mut self) {
        let closing = matches!(self.popover_transition, Some((_, false)));
        if self.overlay == Overlay::Workspaces && !closing {
            self.set_overlay(Overlay::None);
            return;
        }
        if closing && self.overlay == Overlay::Workspaces {
            // Reopen from the fade-out: start the opening transition afresh.
            self.overlay = Overlay::None;
            self.popover_transition = None;
        }
        self.query.clear();
        self.preedit.clear();
        let colors = self.chrome_colors();
        self.selected = rows(self, colors)
            .iter()
            .position(|(_, e)| e.as_ref().is_some_and(|e| e.active))
            .unwrap_or(0);
        self.set_overlay(Overlay::Workspaces);
    }

    /// Runs a dropdown row and closes the dropdown.
    pub(super) fn run_workspace_target(&mut self, target: Target) {
        self.set_overlay(Overlay::None);
        match target {
            Target::Workspace(id) => {
                self.action("workspace.activate", serde_json::json!({"workspace": id}));
            }
            Target::Create(name) => {
                self.new_workspace_named(Some(&name));
            }
            Target::New => {
                self.new_workspace();
            }
            Target::AddHost => self.open_palette_for("host.add"),
        }
        self.query.clear();
    }

    /// The row Enter runs.
    pub(super) fn selected_workspace_target(&self) -> Option<Target> {
        let colors = self.chrome_colors();
        let all = rows(self, colors);
        all.get(self.selected.min(all.len().saturating_sub(1)))
            .map(|(t, _)| t.clone())
    }

    pub(super) fn workspace_row_count(&self) -> usize {
        rows(self, self.chrome_colors()).len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn app() -> App {
        let mut app = App::with_runtime(None, super::super::Runtime::new());
        app.last_layout = json!({"model":{"active_workspace":1,"workspaces":[
            {"id":"w1","name":"shy-valley","tabs":[{"id":"t1"}]},
            {"id":"w2","name":"seyal","tabs":[{"id":"t2"}]},
            {"id":"w3","name":"sunlit-canyon","color":"#112233","tabs":[]}
        ]}});
        app
    }

    #[test]
    fn entries_follow_the_model_with_slots_colours_and_the_active_workspace() {
        let app = app();
        let colors = app.chrome_colors();
        let all = entries(&app, colors);
        assert_eq!(
            all.iter().map(|e| e.name.as_str()).collect::<Vec<_>>(),
            ["shy-valley", "seyal", "sunlit-canyon"]
        );
        assert!(all[1].active && !all[0].active);
        assert_eq!(all[2].slot, 2);
        assert_eq!(all[2].color, [0x11, 0x22, 0x33, 255]);
        assert_eq!(all[0].color, colors.workspace_color(0));
    }

    #[test]
    fn the_filter_matches_names_and_offers_create_only_for_a_new_name() {
        let mut app = app();
        let colors = app.chrome_colors();
        app.query = "s".into();
        assert_eq!(rows(&app, colors).len(), 4, "three matches and Create “s”");
        app.query = "SEYAL".into();
        let found = rows(&app, colors);
        assert_eq!(found.len(), 1, "an exact name, any case, offers no Create");
        assert_eq!(found[0].0, Target::Workspace("w2".into()));
        app.query = "  deploy ".into();
        assert_eq!(
            rows(&app, colors),
            vec![(Target::Create("deploy".into()), None)]
        );
    }

    #[test]
    fn opening_selects_the_active_workspace_and_enter_runs_it() {
        let mut app = app();
        app.toggle_workspaces();
        assert_eq!(app.overlay, Overlay::Workspaces);
        assert_eq!(
            app.selected_workspace_target(),
            Some(Target::Workspace("w2".into()))
        );
        app.toggle_workspaces();
        let closing = matches!(app.popover_transition, Some((_, false)));
        assert!(
            app.overlay == Overlay::None || closing,
            "closes, fading out"
        );
        app.toggle_workspaces();
        assert_eq!(
            app.overlay,
            Overlay::Workspaces,
            "a click while fading reopens"
        );
        assert!(!matches!(app.popover_transition, Some((_, false))));
    }

    #[test]
    fn the_dropdown_hits_rows_and_footer_buttons() {
        let mut app = app();
        app.viewport_size = (1200, 800);
        app.toggle_workspaces();
        let d = Dropdown::new(&app, 1200.0, 800.0);
        assert_eq!(d.rows.len(), 3);
        let [x, y, w, h] = d.rows[2].0;
        assert_eq!(
            d.hit([x + w * 0.5, y + h * 0.5]),
            Some(Target::Workspace("w3".into()))
        );
        let [x, y, w, h] = d.footer[0].0;
        assert_eq!(d.hit([x + w * 0.5, y + h * 0.5]), Some(Target::New));
        assert!(d.panel[1] > 0.0 && d.panel[3] > 0.0);
    }
}
