use super::*;

/// The "Jump to anything" field: a tray-filled capsule with a search glyph, its text and the
/// palette chord at the right.
fn draw_jump(scene: &mut UiScene, [x, y, w, h]: Rect, hot: bool, colors: ChromeColors) {
    let t3 = super::tokens::text_tertiary(colors.dark);
    shape(
        scene,
        [x, y, w, h],
        11.0,
        if hot {
            super::tokens::hover(colors.dark)
        } else {
            super::tokens::tray(colors.dark)
        },
        NONE,
    );
    icon(
        scene,
        [
            x + 11.0 + super::super::icon_metrics::SEARCH_GLYPH * 0.5,
            y + h * 0.5,
        ],
        Icon::Search,
        t3,
    );
    let chord = super::kit::format_chord(JUMP_CHORD, super::kit::MAC);
    let chord_w = super::kit::text_width(&chord, 11.0) + 4.0;
    label(
        scene,
        [
            x + 11.0 + super::super::icon_metrics::SEARCH_GLYPH + 8.0,
            y,
            (w - 10.0 - chord_w - 33.0 - 8.0).max(0.0),
            h,
        ],
        "Jump to anything",
        12.5,
        super::tokens::text_on_tray(colors.dark),
        false,
    );
    label(
        scene,
        [x + w - 10.0 - chord_w, y, chord_w, h],
        &chord,
        11.0,
        t3,
        false,
    );
}

/// The palette's shortcut as the key table writes it (the field shows it, formatted).
const JUMP_CHORD: &str = if cfg!(target_os = "macos") {
    "cmd+shift+p"
} else {
    "ctrl+shift+p"
};

/// An icon button: the hover wash only under the pointer; `lit` (an open popover or a shown
/// panel) darkens the icon.
fn button(scene: &mut UiScene, rect: Rect, kind: Icon, hot: bool, lit: bool, colors: ChromeColors) {
    if hot {
        shape(scene, rect, 9.0, super::tokens::hover(colors.dark), NONE);
    }
    icon(
        scene,
        [rect[0] + rect[2] * 0.5, rect[1] + rect[3] * 0.5],
        kind,
        if hot || lit {
            colors.text
        } else {
            super::tokens::text_secondary(colors.dark)
        },
    );
}

#[derive(Clone, PartialEq, Eq)]
pub(in crate::app) enum Tool {
    /// The workspace button: opens the workspace dropdown.
    Workspaces,
    /// The tab overflow list.
    Sessions,
    Sidebar,
    Attention,
    Panel,
    NewTab,
    /// The "Jump to anything" field: opens the command palette.
    Jump,
    Tab(String),
    TabClose(String),
    /// The quiet tile of an empty rail (no hit in the bar: it only carries a tooltip).
    RailEmpty,
    /// The rail's host tile.
    HostChip,
}

/// Icon buttons in the title bar are 30 pt squares, centred on the bar.
const BUTTON: f32 = 30.0;
const BUTTON_GAP: f32 = 2.0;
/// The "Jump to anything" field (the approved design): 190 x 32 pt before the bell, 8 pt from it.
pub(super) const JUMP_WIDTH: f32 = 190.0;
const JUMP_HEIGHT: f32 = 32.0;
const JUMP_GAP: f32 = 8.0;
/// The room kept between the workspace button and the field.
const JUMP_CLEAR: f32 = 24.0;
const BAR_PAD_RIGHT: f32 = 14.0;
/// A capsule's padding (left, right) around its tile, name and the room kept for the close
/// button; the gap between those parts.
const CAPSULE_PAD_LEFT: f32 = 8.0;
const CAPSULE_PAD_RIGHT: f32 = 12.0;
const CAPSULE_GAP: f32 = 8.0;
const CAPSULE_TILE: f32 = super::super::icon_metrics::TILE_COMPACT;

#[cfg(test)]
mod environment_tests {
    use super::*;

    #[test]
    fn protected_tab_at_110_points_reduces_label_to_lock_first() {
        let colors = crate::app::appearance::Appearance::default().colors(true, false);
        let tag = crate::app::environment_tag::EnvTag {
            name: "production".into(),
            display: "production".into(),
            color: None,
            protected: true,
        };
        let mut narrow = UiScene::default();
        let title_x = CAPSULE_PAD_LEFT + CAPSULE_TILE + CAPSULE_GAP;
        let end = tab_environment(
            &mut narrow,
            &tag,
            "pay",
            title_x,
            110.0 - CAPSULE_PAD_RIGHT,
            0.0,
            34.0,
            colors,
        );
        assert_eq!(end, 110.0 - CAPSULE_PAD_RIGHT - 15.0);
        assert_eq!(narrow.shapes().len(), 2, "shackle and lock body only");
        assert!(
            narrow.texts().is_empty(),
            "no half-visible environment name"
        );
        assert_eq!(
            super::kit::fit_title("pay", 13.0, super::kit::Weight::Medium, end - title_x,),
            "pay",
            "the lock fits without cutting the title"
        );
        let mut wide = UiScene::default();
        let end = tab_environment(
            &mut wide, &tag, "payments", title_x, 300.0, 0.0, 34.0, colors,
        );
        assert!(end < 300.0 - 15.0);
        assert!(wide.texts().iter().any(|t| t.text == "production"));
    }
}
/// Space between the tray and the "+" / "⋯" buttons beside it.
const TRAY_BUTTONS_GAP: f32 = 6.0;

fn centered(x: f32, w: f32, h: f32) -> Rect {
    [x, (TITLE_HEIGHT - h) * 0.5, w, h]
}

/// A capsule's natural width: padding, tile and name, with the room kept for the close button
/// (shown on the active capsule and the one under the pointer, so the name never shortens for
/// it). It has no path: the pane header and the hover card carry the context.
fn capsule_width(title: &str) -> f32 {
    let name = super::kit::text_width_w(title, 13.0, super::kit::Weight::Medium);
    let lead = CAPSULE_PAD_LEFT + CAPSULE_TILE + CAPSULE_GAP + name;
    lead + CAPSULE_PAD_RIGHT.max(CLOSE_SIZE + 6.0)
}

/// A crowded tab reduces its protected environment to the lock before cutting its name.
#[allow(clippy::too_many_arguments)]
fn tab_environment(
    scene: &mut UiScene,
    tag: &crate::app::environment_tag::EnvTag,
    title: &str,
    title_x: f32,
    text_end: f32,
    y: f32,
    h: f32,
    colors: ChromeColors,
) -> f32 {
    let title_room = super::kit::text_width_w(title, 13.0, super::kit::Weight::Medium);
    let free = (text_end - title_x - title_room - 5.0).max(0.0);
    let badge = crate::app::environment_tag::compact_width(tag);
    if free >= badge {
        crate::app::environment_tag::draw(scene, [text_end - badge, y, badge, h], tag, colors);
        text_end - badge - 5.0
    } else if tag.protected && text_end - title_x >= 15.0 {
        crate::app::environment_tag::draw_tab_lock(
            scene,
            [text_end - 10.0, y + h * 0.5],
            tag,
            colors,
        );
        text_end - 15.0
    } else {
        text_end
    }
}

/// Where the title-bar strip stands: the clipped viewport, the whole content and each
/// capsule's place along it.
#[derive(Clone, Debug, Default)]
pub(in crate::app) struct StripInfo {
    /// The part of the bar the capsules show in.
    pub view: Rect,
    pub content: f32,
    pub offset: f32,
    /// `(start, width)` of every tab along the content.
    pub spans: Vec<(f32, f32)>,
    pub active: usize,
    /// The tabs at their minimum widths do not fit, so the strip scrolls. Set from the widths
    /// alone, never from the scroll offset.
    pub scrolls: bool,
}

impl StripInfo {
    pub(in crate::app) fn max_offset(&self) -> f32 {
        (self.content - self.view[2]).max(0.0)
    }
}

pub(in crate::app) struct Toolbar {
    controls: Vec<(Rect, Tool)>,
    /// `(hit rect, index, tab, whole capsule)`: a capsule scrolled partly out of view is hit only
    /// where it shows, and drawn whole under a clip.
    tabs: Vec<(Rect, usize, Value, Rect)>,
    strip: Option<StripInfo>,
    /// The rounded tray behind the title-bar tab capsules, when tabs are in the title bar.
    tray: Option<Rect>,
    /// `(first shown, count shown, total)` tabs.
    #[cfg_attr(not(test), allow(dead_code))]
    window: Option<(usize, usize, usize)>,
}

/// The tray and the capsules in it (`docs/design/design-system.md` §3, §5).
const TRAY_HEIGHT: f32 = 42.0;
const TRAY_Y: f32 = (TITLE_HEIGHT - TRAY_HEIGHT) * 0.5;
const TRAY_PAD: f32 = 4.0;
const CAPSULE_Y: f32 = TRAY_Y + TRAY_PAD;
const CAPSULE_HEIGHT: f32 = TRAY_HEIGHT - 2.0 * TRAY_PAD;

/// Tabs are in the title bar when `ui.tabs` says so, and whenever there is no sidebar to hold
/// them: it is hidden or the window is too narrow for it.
pub(in crate::app) fn tabs_in_titlebar(app: &App) -> bool {
    app.panels.tabs_titlebar || app.geometry().left_panel.is_none()
}

impl Toolbar {
    /// The title bar's controls. The "Jump to anything" field shows when the bar has room for it
    /// beside the workspace button; tabs in the title bar keep priority over it.
    pub(crate) fn new(app: &App, width: f32) -> Self {
        let with = Self::build(app, width, true);
        if !with.has_jump() || !tabs_in_titlebar(app) {
            return with;
        }
        let without = Self::build(app, width, false);
        // The field gives way when, with it, the tabs would scroll (a tab clipped or out of
        // view), the strip has no room at all, or the new-tab button is pushed out. Scrolling is
        // decided from the bar width and the tabs' minimum widths, so the choice never depends
        // on the strip's scroll offset or on titles changing while a pane prints output.
        if with
            .strip
            .as_ref()
            .map_or(without.strip.is_some(), |strip| strip.scrolls)
            || (without.control_rect(&Tool::NewTab).is_some()
                && with.control_rect(&Tool::NewTab).is_none())
        {
            without
        } else {
            with
        }
    }

    /// Whether the "Jump to anything" field is in the bar.
    pub(crate) fn has_jump(&self) -> bool {
        self.control_rect(&Tool::Jump).is_some()
    }

    pub(crate) fn build(app: &App, width: f32, jump: bool) -> Self {
        let mut controls = Vec::new();
        let pointer = app.logical_pointer();
        // Left: the sidebar toggle, then the workspace button (traffic lights come before).
        let mut x = title_start(app);
        controls.push((centered(x, BUTTON, BUTTON), Tool::Sidebar));
        x += BUTTON + 8.0;
        let workspace =
            super::workspaces::button_rect(app, app.chrome_colors(), x, (width * 0.3).min(260.0));
        controls.push((workspace, Tool::Workspaces));
        let left_end = workspace[0] + workspace[2];
        // Right, from the edge in: the right-panel toggle, then the bell. The palette has no
        // button: it opens on its shortcut and from the menu.
        let mut tools_left = width - BAR_PAD_RIGHT;
        let place = |tools_left: &mut f32, size: f32, floor: f32| {
            (*tools_left - size >= floor).then(|| {
                *tools_left -= size;
                *tools_left
            })
        };
        if let Some(at) = place(&mut tools_left, BUTTON, left_end + 8.0) {
            controls.push((centered(at, BUTTON, BUTTON), Tool::Panel));
            tools_left -= BUTTON_GAP;
        }
        if let Some(at) = place(&mut tools_left, BUTTON, left_end + 8.0) {
            controls.push((centered(at, BUTTON, BUTTON), Tool::Attention));
            tools_left -= JUMP_GAP;
            if jump && let Some(at) = place(&mut tools_left, JUMP_WIDTH, left_end + JUMP_CLEAR) {
                controls.push((centered(at, JUMP_WIDTH, JUMP_HEIGHT), Tool::Jump));
                tools_left -= JUMP_GAP;
            }
        }
        if !tabs_in_titlebar(app) {
            return Self {
                controls,
                tabs: Vec::new(),
                strip: None,
                tray: None,
                window: None,
            };
        }
        // Tabs are in the title bar: a tray after the workspace button holds resizable
        // capsules, and the "+" and "⋯" buttons follow it, outside the tray.
        let tray_start = left_end + 8.0;
        let region_end = tools_left - 6.0;
        let tabs = active_workspace_tabs(&app.last_layout);
        let active = tabs
            .iter()
            .position(|tab| tab["id"] == app.tab)
            .unwrap_or(0);
        let natural: Vec<f32> = tabs
            .iter()
            .enumerate()
            .map(|(index, tab)| capsule_width(&super::tab_jump::title_of(app, tab, index)))
            .collect();
        let mins: Vec<f32> = (0..tabs.len())
            .map(|index| {
                if index == active {
                    TAB_MIN_ACTIVE
                } else {
                    TAB_MIN_WIDTH
                }
            })
            .collect();
        let gaps = |n: usize| TAB_GAP * n.saturating_sub(1) as f32;
        let room = (region_end - tray_start - 2.0 * TRAY_PAD - TRAY_BUTTONS_GAP - BUTTON).max(0.0);
        // The tabs share the room, down to their minimums. Past that the strip scrolls, and the
        // "⋯" button (all tabs) takes a slot of its own.
        let scrolls = !tabs.is_empty() && mins.iter().sum::<f32>() + gaps(tabs.len()) > room;
        let room = if scrolls { room - BUTTON } else { room }.max(0.0);
        let widths = super::tabstrip::fit_widths(&natural, &mins, room);
        let content = widths.iter().sum::<f32>() + gaps(tabs.len());
        let view_x = tray_start + TRAY_PAD;
        let view_w = if scrolls { room } else { content.min(room) };
        let max_offset = (content - view_w).max(0.0);
        let offset = app
            .tab_strip
            .offset(std::time::Instant::now())
            .clamp(0.0, max_offset);
        let mut x = view_x - offset;
        let mut slots = Vec::new();
        let mut spans = Vec::new();
        let (mut first_seen, mut seen) = (0, 0);
        if room >= TAB_MIN_WIDTH {
            let view = [view_x, CAPSULE_Y, view_w, CAPSULE_HEIGHT];
            for (index, tab) in tabs.iter().enumerate() {
                let each = widths[index];
                spans.push((x - view_x + offset, each));
                let whole = [x, CAPSULE_Y, each, CAPSULE_HEIGHT];
                let shown_from = x.max(view_x);
                let shown_to = (x + each).min(view_x + view_w);
                x += each + TAB_GAP;
                if shown_to - shown_from < 1.0 {
                    continue;
                }
                if seen == 0 {
                    first_seen = index;
                }
                seen += 1;
                let bounds = [shown_from, CAPSULE_Y, shown_to - shown_from, CAPSULE_HEIGHT];
                let whole_in_view =
                    whole[0] >= view[0] - 0.5 && whole[0] + whole[2] <= view[0] + view[2] + 0.5;
                if let Some(id) = tab["id"].as_str() {
                    // The close button shows on the active tab and the one under the pointer.
                    if whole_in_view && (index == active || contains(bounds, pointer)) {
                        let close = [
                            whole[0] + each - CLOSE_SIZE - 6.0,
                            CAPSULE_Y + (CAPSULE_HEIGHT - CLOSE_SIZE) * 0.5,
                            CLOSE_SIZE,
                            CLOSE_SIZE,
                        ];
                        controls.push((close, Tool::TabClose(id.to_owned())));
                    }
                    controls.push((bounds, Tool::Tab(id.to_owned())));
                }
                slots.push((bounds, index, tab.clone(), whole));
            }
        }
        let window = (seen > 0).then_some((first_seen, seen, tabs.len()));
        let strip = (!tabs.is_empty() && room >= TAB_MIN_WIDTH).then_some(StripInfo {
            view: [view_x, CAPSULE_Y, view_w, CAPSULE_HEIGHT],
            content,
            offset,
            spans,
            active,
            scrolls,
        });
        let x = view_x + view_w + TAB_GAP;
        // The tray hugs what it holds; with nothing laid out there is none.
        let tray = strip.as_ref().map(|_| {
            [
                tray_start,
                TRAY_Y,
                (x - TAB_GAP + TRAY_PAD - tray_start).max(0.0),
                TRAY_HEIGHT,
            ]
        });
        let mut at = tray.map_or(tray_start, |t| t[0] + t[2] + TRAY_BUTTONS_GAP);
        // The strip already reserved these slots. Rebuilding the coordinates can round an
        // exactly filled strip a fraction of a pixel past its budget at fractional scales.
        let button_fits = |at: f32| at + BUTTON <= region_end + 0.01;
        if button_fits(at) {
            controls.push((centered(at, BUTTON, BUTTON), Tool::NewTab));
            at += BUTTON;
        }
        if scrolls && button_fits(at) {
            controls.push((centered(at, BUTTON, BUTTON), Tool::Sessions));
        }
        Self {
            controls,
            tabs: slots,
            strip,
            tray,
            window,
        }
    }

    /// How the strip sits, when tabs are in the title bar and there is room for them.
    pub(crate) fn strip(&self) -> Option<&StripInfo> {
        self.strip.as_ref()
    }

    /// The tray's rectangle, when tabs are in the title bar.
    pub(crate) fn tray(&self) -> Option<Rect> {
        self.tray
    }

    /// `(first shown, count shown, total)` tabs when the title bar holds tabs.
    #[cfg(test)]
    pub(crate) fn tab_window(&self) -> Option<(usize, usize, usize)> {
        self.window
    }

    /// The "⋯" button's rect, when tabs overflow the title bar.
    pub(crate) fn sessions_button(&self) -> Option<Rect> {
        self.controls
            .iter()
            .find_map(|(rect, tool)| matches!(tool, Tool::Sessions).then_some(*rect))
    }

    /// The rect of a button (not a tab).
    pub(crate) fn control_rect(&self, wanted: &Tool) -> Option<Rect> {
        self.controls
            .iter()
            .find_map(|(rect, tool)| (tool == wanted).then_some(*rect))
    }

    /// The workspace button's rect.
    pub(crate) fn workspace_button(&self) -> Option<Rect> {
        self.controls
            .iter()
            .find_map(|(rect, tool)| matches!(tool, Tool::Workspaces).then_some(*rect))
    }

    /// Where the visible tabs are, left to right.
    pub(crate) fn tab_slots(&self) -> Vec<(Rect, String)> {
        self.tabs
            .iter()
            .filter_map(|(rect, _, tab, _)| Some((*rect, tab["id"].as_str()?.to_owned())))
            .collect()
    }

    pub(crate) fn hit(&self, pointer: Point) -> Option<&Tool> {
        self.controls
            .iter()
            .find_map(|(rect, tool)| contains(*rect, pointer).then_some(tool))
    }

    pub(crate) fn draw(&self, scene: &mut UiScene, app: &App, width: f32, colors: ChromeColors) {
        let geometry = app.geometry();
        shape(
            scene,
            [0.0, 0.0, width, TITLE_HEIGHT],
            0.0,
            colors.bar,
            NONE,
        );
        shape(
            scene,
            [0.0, TITLE_HEIGHT - 1.0, width, 1.0],
            0.0,
            super::tokens::line(colors.dark),
            NONE,
        );
        draw_bottom_margin(scene, geometry.status_line(), colors);
        if app.snapshot_mode {
            // Stand-ins for the system's traffic lights in captures.
            for (index, fill) in [[255, 95, 87, 255], [254, 188, 46, 255], [40, 200, 64, 255]]
                .into_iter()
                .enumerate()
            {
                shape(
                    scene,
                    [
                        20.0 + index as f32 * 20.0,
                        (TITLE_HEIGHT - 12.0) * 0.5,
                        12.0,
                        12.0,
                    ],
                    6.0,
                    fill,
                    NONE,
                );
            }
        }
        let pointer = app.logical_pointer();
        for &(rect, ref tool) in &self.controls {
            let hot = contains(rect, pointer);
            let kind = match tool {
                Tool::Workspaces => {
                    super::workspaces::draw_button(scene, app, rect, colors);
                    continue;
                }
                Tool::Sidebar => Icon::Sidebar,
                Tool::Sessions => Icon::Overflow,
                Tool::Attention => {
                    let count = app.attention_count();
                    let on = hot || app.overlay == Overlay::Bell;
                    button(scene, rect, Icon::Bell, hot, on, colors);
                    if count > 0 {
                        let text = if count > 9 {
                            "9+".to_owned()
                        } else {
                            count.to_string()
                        };
                        // The needs-you colour, like the workspace button's pip, with a 2 pt ring in
                        // the window colour so it reads as cut out of the bar.
                        let pill = [rect[0] + rect[2] - 16.0, rect[1] - 3.0, 20.0, 20.0];
                        scene.shape(UiShape {
                            rect: pill,
                            fill: colors.status_color(Status::AwaitingInput),
                            border: colors.canvas,
                            border_width: Some(2.0),
                            radii: [10.0; 4],
                            ..Default::default()
                        });
                        scene.text(UiText {
                            rect: pill,
                            text,
                            color: [255; 4],
                            size: 9.5,
                            weight: true,
                            align_center: true,
                            ..UiText::default()
                        });
                    }
                    continue;
                }
                Tool::Jump => {
                    draw_jump(scene, rect, hot, colors);
                    continue;
                }
                Tool::Panel => Icon::PanelRight,
                Tool::NewTab => Icon::Add,
                Tool::Tab(_) | Tool::TabClose(_) | Tool::RailEmpty | Tool::HostChip => continue,
            };
            // A panel toggle keeps its quiet ink while its panel is shown, as in the design; only
            // an open popover darkens its button.
            let selected = match tool {
                Tool::Sessions => app.overlay == Overlay::Sessions,
                _ => false,
            };
            button(scene, rect, kind, hot, selected, colors);
        }
        let tray_start = scene.len();
        if let Some(tray) = self.tray {
            shape(scene, tray, 15.0, super::tokens::tray(colors.dark), NONE);
        }
        let tabs_start = scene.len();
        for (hit, index, tab, rect) in &self.tabs {
            let [x, y, w, h] = *rect;
            let active = tab["id"] == app.tab;
            let hot = contains(*hit, pointer);
            let tab_id = tab["id"].as_str();
            let status = tab_id
                .and_then(|id| app.panels.tab_status(id))
                .filter(|status| app.appearance.show_status && super::kit::has_state_mark(*status));
            let title = super::tab_jump::title_of(app, tab, *index);
            let drop = app
                .drop_preview
                .as_ref()
                .is_some_and(|(target, edge)| tab["id"] == *target && edge == "tab");
            let surface = if active {
                super::tokens::raised(colors.dark).0
            } else {
                colors.bar
            };
            if active {
                scene.shape(super::gpu::UiShape {
                    lens: super::gpu::LensKind::Tabs,
                    ..super::tokens::raised_shape(*rect, 11.0, colors.dark)
                });
            } else if hot || drop {
                shape(scene, *rect, 11.0, super::tokens::hover(colors.dark), NONE);
            }
            if drop {
                shape(scene, *rect, 11.0, NONE, colors.accent);
            }
            // Keep the process tile separate from the trailing lifecycle mark.
            let tile = CAPSULE_TILE;
            super::process_tile::draw(
                scene,
                [x + 8.0, y + (h - tile) * 0.5],
                tile,
                tab_id
                    .and_then(|id| app.panels.tab_tile(id))
                    .filter(|_| app.appearance.show_process_icon),
                None,
                surface,
                colors,
            );
            let title_x = x + CAPSULE_PAD_LEFT + tile + CAPSULE_GAP;
            let shows_close = active || hot;
            // The close button sits at the right end; the name ends before it.
            let mut text_end = x + w
                - if shows_close {
                    CLOSE_SIZE + 6.0 + CAPSULE_GAP
                } else {
                    CAPSULE_PAD_RIGHT
                };
            let mark = super::kit::MarkSize::Tab.points();
            super::kit::state_mark_option(
                scene,
                [text_end - mark * 0.5, y + h * 0.5],
                status,
                super::kit::MarkSize::Tab,
                colors,
            );
            if status.is_some() {
                text_end -= mark + 5.0;
            }
            // Keep a protected target's label if it fits without touching the title. Otherwise
            // it reduces to the lock before a single letter of the title is surrendered.
            if let Some(tag) = tab_id.and_then(|id| {
                app.panels.navigator.iter().find_map(|row| match row {
                    crate::app::panels::NavigatorRow::Tab(row) if row.id == id => {
                        row.environment.as_ref()
                    }
                    _ => None,
                })
            }) {
                text_end = tab_environment(scene, tag, &title, title_x, text_end, y, h, colors);
            }
            scene.text(UiText {
                rect: [title_x, y, (text_end - title_x).max(0.0), h],
                text: super::kit::fit_title(
                    &title,
                    13.0,
                    super::kit::Weight::Medium,
                    (text_end - title_x).max(0.0),
                ),
                size: 13.0,
                color: if active { colors.text } else { colors.muted },
                medium: true,
                ellipsize_middle: false,
                ..UiText::default()
            });
        }
        if let Some(strip) = &self.strip {
            // Capsules scrolled partly out of view are cut at the strip's edge, and a fade there
            // says that more tabs wait beyond it.
            scene.clip_from(tabs_start, strip.view);
            strip_fades(scene, strip, colors.bar, super::tokens::tray(colors.dark));
        }
        for &(rect, ref tool) in &self.controls {
            if matches!(tool, Tool::TabClose(_)) {
                let hot = contains(rect, pointer);
                if hot {
                    shape(scene, rect, 6.0, super::tokens::hover(colors.dark), NONE);
                }
                icon(
                    scene,
                    [rect[0] + rect[2] * 0.5, rect[1] + rect[3] * 0.5],
                    Icon::Close,
                    if hot {
                        colors.text
                    } else {
                        super::tokens::text_tertiary(colors.dark)
                    },
                );
            }
        }
        app.panels.slide_spans[0].set((tabs_start, scene.len()));
        // `tin`: the tab tray drops in on the spring, rising from 6 pt above, when the tabs
        // move to the title bar.
        if let (Some(tray), Some(at)) = (self.tray, app.tray_at)
            && app.motion_allowed()
        {
            let age = at.elapsed();
            if age < super::motion::TRAY {
                let t = super::motion::Curve::SPRING
                    .at(age.as_secs_f32() / super::motion::TRAY.as_secs_f32());
                scene.fade_from(tray_start, t.clamp(0.0, 1.0));
                scene.transform_from(tray_start, [tray[0], tray[1]], -6.0 * (1.0 - t), 1.0);
            }
        }
    }
}

/// The width of the fade at a scrolled strip's edge.
const STRIP_FADE: f32 = 22.0;

/// Fades the strip's edges into the tray where tabs hide beyond them (stacked bands: a
/// horizontal gradient is not a shape the renderer has).
fn strip_fades(scene: &mut UiScene, strip: &StripInfo, bar: UiColor, tray: UiColor) {
    const BANDS: usize = 11;
    // The tray is a veil over the bar: the fade needs the colour the eye sees there.
    let a = f32::from(tray[3]) / 255.0;
    let tray: UiColor = std::array::from_fn(|i| {
        if i == 3 {
            255
        } else {
            (f32::from(bar[i]) * (1.0 - a) + f32::from(tray[i]) * a).round() as u8
        }
    });
    let [x, y, w, h] = strip.view;
    let width = STRIP_FADE.min(w * 0.3);
    let band = width / BANDS as f32;
    let mut paint = |at: f32, alpha: f32| {
        let mut fill = tray;
        fill[3] = (255.0 * alpha) as u8;
        shape(scene, [at, y, band + 0.5, h], 0.0, fill, NONE);
    };
    for i in 0..BANDS {
        // Opaque at the edge, clear toward the middle.
        let alpha = (1.0 - (i as f32 + 0.5) / BANDS as f32).powf(1.3);
        if strip.offset > 0.5 {
            paint(x + i as f32 * band, alpha);
        }
        if strip.offset < strip.max_offset() - 0.5 {
            paint(x + w - (i as f32 + 1.0) * band, alpha);
        }
    }
}

/// Fills the margin under the pane grid with the chrome colour. The window has no status row:
/// the pane count is on the workspace row.
fn draw_bottom_margin(scene: &mut UiScene, bounds: Rect, colors: ChromeColors) {
    let [x, y, w, h] = bounds;
    if w > 0.0 && h > 0.0 {
        shape(scene, [x, y, w, h], 0.0, colors.sidebar, NONE);
    }
}

fn title_start(app: &App) -> f32 {
    if cfg!(target_os = "macos") || app.snapshot_mode {
        // Clear of the three traffic lights (20 pt in, 20 pt apart).
        88.0
    } else {
        14.0
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::app) enum PaneControl {
    SplitRight,
    SplitDown,
    Zoom,
    Close,
    /// Lifts the pane out of the tiling, or puts it back (Pop In). Only on a tab with more than
    /// one pane, and the first control to drop out of a narrow header.
    PopOut,
}
