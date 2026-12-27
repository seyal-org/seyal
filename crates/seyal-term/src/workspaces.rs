//! The title-bar workspace button and its dropdown (`docs/design/design-system.md` §5): the
//! workspace orb, name and host, a pip counting what needs you in the other workspaces, and a
//! filterable list grouped by host with the existing ⌥⌘1–9 and ⇧⌘N commands. Every row runs an
//! existing action: `workspace.activate`, `workspace.create`, `host.add`.

use super::chrome::{self, ChromeColors, Icon, LOCAL_HOST};
use super::gpu::{UiColor, UiRect, UiScene, UiShape, UiText};
use super::kit::{self, Leading, RowSpec, RowState};
use super::tokens;
use super::{App, Overlay};
use std::time::Instant;

/// One workspace as the button and the dropdown show it.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Entry {
    pub id: String,
    pub name: String,
    pub color: UiColor,
    pub active: bool,
    /// Tabs in this workspace whose verified status needs the person.
    pub waiting: usize,
    /// The workspace's position in the list.
    pub slot: usize,
    /// Its ⌥⌘N quick slot, when it has one (Core assigns the next free one on creation).
    pub quick_slot: Option<u8>,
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
                quick_slot: workspace["quick_slot"]
                    .as_u64()
                    .and_then(|n| u8::try_from(n).ok())
                    .filter(|n| (1..=9).contains(n)),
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
}

/// The row of `len` that `selected` is on. Just past the last one is none of them: nothing was
/// chosen for what is typed. Further, the list got shorter under the person.
fn held(selected: usize, len: usize) -> usize {
    if selected == len {
        len
    } else {
        selected.min(len.saturating_sub(1))
    }
}

/// The keyboard-selectable rows in order: the matching workspaces, then "Create" for a query
/// that names no workspace exactly.
pub(super) fn rows(app: &App, colors: ChromeColors) -> Vec<(Target, Option<Entry>)> {
    let query = crate::app::form::trim_spaces(&app.query);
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

use super::kit::{Weight, text_width, text_width_w};

const BUTTON_HEIGHT: f32 = super::icon_metrics::WORKSPACE_BUTTON_HEIGHT;
const ORB: f32 = super::icon_metrics::ORB;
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
        + super::icon_metrics::TILE_LABEL_GAP
        + text_width_w(name, NAME_SIZE, Weight::Semibold).max(text_width(LOCAL_HOST, HOST_SIZE))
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
pub(super) fn pip(
    scene: &mut UiScene,
    [x, y]: [f32; 2],
    count: usize,
    colors: ChromeColors,
) -> f32 {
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
        color: super::tokens::ink_on(fill),
        size: 10.0,
        weight: true,
        align_center: true,
        ..UiText::default()
    });
    w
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
    let text_x = x + 8.0 + ORB + super::icon_metrics::TILE_LABEL_GAP;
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
        tokens::text_secondary(colors.dark),
        false,
    );
    if others > 0 {
        let _ = pip(scene, [x + w - trailing + 4.0, y + h * 0.5], others, colors);
    }
    // The chevron turns over as the dropdown opens and back as it closes.
    let (progress, opening) = app.popover_progress(Instant::now());
    let turn = match (open, app.popover_transition) {
        (true, Some(_)) if opening => progress,
        (_, Some(_)) => 1.0 - progress,
        (true, None) => 1.0,
        (false, None) => 0.0,
    };
    chrome::chevron_turned(
        scene,
        [x + w - 11.0, y + h * 0.5],
        turn,
        tokens::text_tertiary(colors.dark),
    );
}

/// The dropdown's geometry below the button.
pub(super) struct Dropdown {
    pub panel: UiRect,
    pub field: UiRect,
    pub group: UiRect,
    pub rows: Vec<(UiRect, Target, Option<Entry>)>,
    /// The top of the margin above the footer's rule.
    pub rule: f32,
    pub footer: [(UiRect, Target); 1],
}

const WIDTH: f32 = 300.0;
const PAD: f32 = kit::SURFACE_PADDING;
const ROW: f32 = kit::ROW_MENU;

impl Dropdown {
    pub(super) fn new(app: &App, width: f32, height: f32) -> Self {
        let colors = app.chrome_colors();
        let anchor = super::chrome::Toolbar::new(app, width).workspace_button();
        let x = anchor
            .map_or(8.0, |r| r[0])
            .min((width - WIDTH - 8.0).max(8.0));
        let y = anchor.map_or(super::scene::TITLE_HEIGHT, |r| r[1] + r[3]) + 6.0;
        let all = rows(app, colors);
        let fixed =
            PAD * 2.0 + kit::FIELD_HEIGHT + 8.0 + kit::CAPTION_HEIGHT + kit::RULE_HEIGHT + ROW;
        let room = ((height - y - 8.0 - fixed) / ROW).floor().max(1.0) as usize;
        let selected = held(app.selected, all.len());
        let first = selected.saturating_sub(room.saturating_sub(1));
        let shown: Vec<_> = all.into_iter().skip(first).take(room).collect();
        let mut top = y + PAD;
        let field = [
            x + PAD + 2.0,
            top + 2.0,
            WIDTH - 2.0 * PAD - 4.0,
            kit::FIELD_HEIGHT,
        ];
        top += kit::FIELD_HEIGHT + 8.0;
        let group = [x + PAD, top, WIDTH - 2.0 * PAD, kit::CAPTION_HEIGHT];
        top += kit::CAPTION_HEIGHT;
        let rows = shown
            .into_iter()
            .map(|(target, entry)| {
                let rect = [x + PAD, top, WIDTH - 2.0 * PAD, ROW];
                top += ROW;
                (rect, target, entry)
            })
            .collect();
        // The rule sits between the list and the footer rows; `rule` is the top of its margin.
        let rule = top.max(group[1] + group[3] + ROW);
        top = rule + kit::RULE_HEIGHT;
        // Adding a host lives in the connections popover and the palette, as in the design.
        let footer = [([x + PAD, top, WIDTH - 2.0 * PAD, ROW], Target::New)];
        top += ROW + PAD;
        Self {
            panel: [x, y, WIDTH, top - y],
            field,
            group,
            rows,
            rule,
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

/// The keyboard index of the workspace row under `point`, for hover-selects-row.
pub(super) fn row_at(app: &App, width: f32, height: f32, point: [f32; 2]) -> Option<usize> {
    let d = Dropdown::new(app, width, height);
    let (_, target, _) = d
        .rows
        .iter()
        .find(|(rect, ..)| super::scene::contains(*rect, point))?;
    rows(app, app.chrome_colors())
        .iter()
        .position(|(t, _)| t == target)
}

pub(super) fn draw(app: &App, scene: &mut UiScene, width: f32, height: f32) {
    let colors = app.chrome_colors();
    let d = Dropdown::new(app, width, height);
    kit::popover_surface(scene, d.panel, kit::Radius::Popover, colors);
    kit::filter_field(
        scene,
        d.field,
        &app.query,
        &app.preedit,
        "Filter or create\u{2026}",
        colors,
    );
    kit::section_header(
        scene,
        d.group,
        LOCAL_HOST,
        None,
        None,
        kit::HeaderStyle::Caption(None),
        colors,
    );
    let all = rows(app, colors);
    let selected = held(app.selected, all.len());
    let pointer = app.logical_pointer();
    // The lens is on one row: the footer row under the pointer, else the selected workspace row.
    let on_footer = d
        .footer
        .iter()
        .any(|(r, _)| super::scene::contains(*r, pointer));
    for (rect, target, entry) in &d.rows {
        let index = all
            .iter()
            .position(|(t, _)| t == target)
            .unwrap_or(usize::MAX);
        let state = if index == selected && !on_footer {
            RowState::Selected
        } else {
            RowState::Normal
        };
        match (target, entry) {
            (Target::Workspace(_), Some(e)) => {
                let hint = e
                    .quick_slot
                    .and_then(|n| app.command_chord(super::keys::Command::WorkspaceSlot(n)));
                kit::menu_row(
                    scene,
                    *rect,
                    &RowSpec {
                        leading: Leading::Orb {
                            color: e.color,
                            checked: e.active,
                        },
                        hint: hint.as_deref(),
                        badge: (e.waiting > 0).then_some(e.waiting),
                        ..RowSpec::new(&e.name)
                    },
                    state,
                    colors,
                );
            }
            (Target::Create(name), _) => {
                let title = format!("Create \u{201c}{name}\u{201d}");
                kit::menu_row(
                    scene,
                    *rect,
                    &RowSpec {
                        leading: Leading::Icon(Icon::Add),
                        ..RowSpec::new(&title)
                    },
                    state,
                    colors,
                );
            }
            _ => {}
        }
    }
    if d.rows.is_empty() {
        let [x, y, w, _] = d.group;
        chrome::label(
            scene,
            [x + 12.0, y + kit::CAPTION_HEIGHT, w - 24.0, ROW],
            "No matching workspaces",
            12.5,
            colors.muted,
            false,
        );
    }
    kit::menu_rule(scene, d.panel[0], d.rule, WIDTH, colors);
    for (rect, _) in &d.footer {
        let hint = kit::format_chord("cmd+shift+n", kit::MAC);
        let hot = super::scene::contains(*rect, pointer);
        kit::menu_row(
            scene,
            *rect,
            &RowSpec {
                leading: Leading::Icon(Icon::Add),
                hint: Some(&hint),
                ..RowSpec::new("New Workspace")
            },
            if hot {
                RowState::Selected
            } else {
                RowState::Normal
            },
            colors,
        );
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
        }
        self.query.clear();
    }

    /// The row Enter runs.
    pub(super) fn selected_workspace_target(&self) -> Option<Target> {
        let colors = self.chrome_colors();
        let all = rows(self, colors);
        all.get(held(self.selected, all.len()))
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

    #[test]
    fn the_title_bar_workspace_orb_matches_the_row_tile() {
        assert_eq!(BUTTON_HEIGHT, 40.0);
        let app = app();
        let colors = app.chrome_colors();
        let rect = button_rect(&app, colors, 88.0, 240.0);
        assert_eq!(rect[3], 40.0);
        let mut scene = crate::app::gpu::UiScene::default();
        draw_button(&mut scene, &app, rect, colors);
        let orbs: Vec<_> = scene
            .shapes()
            .into_iter()
            .filter(|s| s.radial.is_some())
            .collect();
        assert_eq!(
            orbs.len(),
            1,
            "the title-bar button draws one workspace orb"
        );
        let orb = orbs[0];
        assert!(
            (orb.rect[2] - crate::app::icon_metrics::TILE_ROW).abs() < 0.01
                && (orb.rect[3] - crate::app::icon_metrics::TILE_ROW).abs() < 0.01,
            "the drawn orb is the 18 pt row tile, not another 18 pt shape"
        );
        let mid = rect[1] + rect[3] * 0.5;
        assert!((orb.rect[1] + orb.rect[3] * 0.5 - mid).abs() < 0.01);
        assert!((orb.rect[0] - (rect[0] + 8.0)).abs() < 0.01);
    }
}
