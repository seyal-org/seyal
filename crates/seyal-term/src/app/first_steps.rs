//! The first open of a new profile (B6.1): four things to do, beside a working terminal.
//!
//! Window chrome over the bottom of the workspace; nothing is written into a pane. It takes no
//! keys, so typing goes to the terminal with the panel open. A card does what its shortcut does
//! (the same command), and Hide, or any card, ends it for good. It appears only for a profile
//! that had no layout when Seyal started: `notice.claim` keeps that fact in Core's state, so a
//! person who updates, or who opens this profile again, is never shown it.

use super::*;
use crate::app::{chrome, gpu::UiShape, tokens};
use keys::Command;

/// The one-time notice Core keeps for the panel (`notice.claim`).
pub(super) const NOTICE_ID: &str = "first-steps";

const TITLE: &str = "Type a command, or start with one of these";
const HIDE: &str = "Hide";
/// The command that does what the Hide button does, for the keyboard and screen readers.
pub(in crate::app) const HIDE_COMMAND: &str = "Hide First Steps";
const HIDE_HELP: &str = "Search the command palette for Hide First Steps to close them.";
/// Below this the terminal matters more than the panel.
const MIN_WIDTH: f32 = 300.0;
const MIN_HEIGHT: f32 = 300.0;
/// Four cards side by side from this width; two by two below it.
const WIDE: f32 = 720.0;
const MARGIN: f32 = 14.0;
const GAP: f32 = 12.0;
const HEADING_H: f32 = 28.0;
const CARD_H_WIDE: f32 = 132.0;
const CARD_H_NARROW: f32 = 54.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Step {
    AgentTask,
    Connect,
    Split,
    Find,
}

impl Step {
    const ALL: [Step; 4] = [Step::AgentTask, Step::Connect, Step::Split, Step::Find];

    fn title(self) -> &'static str {
        match self {
            Step::AgentTask => "Give an agent a task",
            Step::Connect => "Connect",
            Step::Split => "Split this pane",
            Step::Find => "Find anything",
        }
    }

    fn detail(self) -> &'static str {
        match self {
            Step::AgentTask => "It works in its own copy of your project.",
            Step::Connect => "To a server or a Kubernetes cluster.",
            Step::Split => "See two things side by side.",
            Step::Find => "Tabs, commands, servers and settings.",
        }
    }

    fn tile(self) -> process_tile::TileKind<'static> {
        match self {
            Step::AgentTask => process_tile::TileKind::Action("agent"),
            Step::Connect => process_tile::TileKind::Servers,
            Step::Split => process_tile::TileKind::Action("steps"),
            Step::Find => process_tile::TileKind::Action("command"),
        }
    }

    /// The window command the card stands for; Find opens the palette.
    fn command(self) -> Option<Command> {
        match self {
            Step::AgentTask => Some(Command::NewAgentTask),
            Step::Connect => Some(Command::ToggleConnections),
            Step::Split => Some(Command::SplitRight),
            Step::Find => None,
        }
    }
}

#[derive(Default)]
pub(super) struct State {
    visible: bool,
    /// The last frame left the panel out because the line being typed is close to it.
    cleared: std::cell::Cell<bool>,
}

#[derive(Debug, PartialEq)]
pub(super) struct Laid {
    pub panel: scene::Rect,
    pub hide: scene::Rect,
    pub cards: [scene::Rect; 4],
    /// Four across: room for the detail line.
    pub wide: bool,
}

/// Where the panel and its cards sit in `area` (the workspace). None when the area is too small
/// to keep a useful terminal above it.
pub(super) fn lay_out(area: scene::Rect) -> Option<Laid> {
    let [x, y, w, h] = area;
    if w < MIN_WIDTH || h < MIN_HEIGHT {
        return None;
    }
    let wide = w >= WIDE;
    let (cols, card_h) = if wide {
        (4, CARD_H_WIDE)
    } else {
        (2, CARD_H_NARROW)
    };
    let rows = 4 / cols;
    let inner = w - 2.0 * MARGIN;
    let card_w = (inner - GAP * (cols - 1) as f32) / cols as f32;
    let height = HEADING_H + rows as f32 * card_h + (rows - 1) as f32 * GAP;
    let top = y + h - MARGIN - height;
    if top < y + h * 0.5 {
        return None;
    }
    let mut cards = [[0.0; 4]; 4];
    for (i, card) in cards.iter_mut().enumerate() {
        let (col, row) = (i % cols, i / cols);
        *card = [
            x + MARGIN + col as f32 * (card_w + GAP),
            top + HEADING_H + row as f32 * (card_h + GAP),
            card_w,
            card_h,
        ];
    }
    let hide_w = kit::button_width(HIDE, None, true) - 8.0;
    Some(Laid {
        panel: [x + MARGIN, top, inner, height],
        hide: [x + w - MARGIN - hide_w, top, hide_w, HEADING_H - 4.0],
        cards,
        wide,
    })
}

/// The palette row while the panel is shown.
pub(in crate::app) fn palette_row() -> serde_json::Value {
    palette_rows::local_row(
        HIDE_COMMAND,
        "Close the four first-step cards for good.",
        "Help",
        serde_json::Value::Null,
    )
}

impl App {
    pub(in crate::app) fn first_steps_shown(&self) -> bool {
        self.first_steps.visible
    }

    /// The same as Hide: the palette command.
    pub(super) fn hide_first_steps(&mut self) {
        self.first_steps.visible = false;
        self.force_dirty = true;
    }

    /// A profile that started without a layout: shows the panel when Core has not recorded it.
    pub(super) fn begin_first_steps(&mut self) {
        let shown = self
            .rt
            .call("notice.claim", json!({"notice": NOTICE_ID}))
            .is_ok_and(|reply| reply["first"] == true);
        self.first_steps.visible = shown;
        if shown {
            self.announce(format!(
                "First steps: four things to start with. {HIDE_HELP}"
            ));
        }
        self.force_dirty = true;
    }

    /// The focused pane holds an agent: its screen is not a shell to start from, so the panel
    /// does not lie over it (it stays for the next shell pane).
    fn focused_pane_has_agent(&self) -> bool {
        self.panels.activity.agents.iter().any(|agent| {
            agent
                .place
                .as_ref()
                .is_some_and(|place| place.pane == self.focused)
        })
    }

    fn first_steps_laid(&self) -> Option<Laid> {
        (self.first_steps.visible
            && !self.window_mode
            && !self.first_steps.cleared.get()
            && !self.focused_pane_has_agent())
        .then(|| lay_out(self.geometry().workspace))
        .flatten()
    }

    /// The shortcut the card shows: the person's own key where they set one, else the default.
    fn step_chord(&self, step: Step) -> String {
        let mac = kit::MAC;
        let chord = match step.command() {
            Some(command) => self.effective_command_key(command, mac).or_else(|| {
                keys::chord_of_command(mac, command)
                    .map(|(mods, key)| palette_rows::chord_string(mods, key))
            }),
            None => Some(keys::window::palette_shortcut(mac)),
        };
        chord.map_or_else(String::new, |chord| kit::format_chord(&chord, mac))
    }

    /// `cursor_bottom`: the bottom edge (logical points) of the focused pane's cursor row. The
    /// panel never lies over the line being typed: while the cursor is within one row of its
    /// top it is left out, and it returns when the cursor moves back up.
    pub(super) fn draw_first_steps(
        &self,
        scene: &mut gpu::UiScene,
        colors: chrome::ChromeColors,
        cursor_bottom: Option<f32>,
    ) {
        let Some(laid) =
            (self.first_steps.visible && !self.window_mode && !self.focused_pane_has_agent())
                .then(|| lay_out(self.geometry().workspace))
                .flatten()
        else {
            return;
        };
        let row = (self.cell.1 / self.scale).max(8.0);
        let near = cursor_bottom.is_some_and(|bottom| bottom + row >= laid.panel[1]);
        self.first_steps.cleared.set(near);
        if near {
            return;
        }
        let (primary, secondary, tertiary) = (
            colors.text,
            tokens::text_secondary(colors.dark),
            tokens::text_tertiary(colors.dark),
        );
        chrome::label(
            scene,
            [
                laid.panel[0] + 2.0,
                laid.panel[1],
                laid.panel[2] - 80.0,
                HEADING_H - 4.0,
            ],
            TITLE,
            14.0,
            primary,
            true,
        );
        chrome::label(scene, laid.hide, HIDE, 13.0, secondary, false);
        for (step, rect) in Step::ALL.into_iter().zip(laid.cards) {
            scene.shape(UiShape {
                rect,
                fill: tokens::tray(colors.dark),
                border_width: Some(0.0),
                radii: [tokens::RADIUS_HOVER_CARD; 4],
                ..UiShape::default()
            });
            let [x, y, w, h] = rect;
            let tile = if laid.wide { 26.0 } else { 22.0 };
            kit::glyph_tile(
                scene,
                [x + 12.0, y + 12.0],
                tile,
                step.tile(),
                None,
                tokens::tray(colors.dark),
                colors,
            );
            let chord = self.step_chord(step);
            if laid.wide {
                chrome::label(
                    scene,
                    [x + 12.0, y + 44.0, w - 24.0, 20.0],
                    step.title(),
                    14.0,
                    primary,
                    true,
                );
                for (i, line) in kit::wrap_lines(step.detail(), w - 24.0, 12.0, 2)
                    .iter()
                    .enumerate()
                {
                    chrome::label(
                        scene,
                        [x + 12.0, y + 64.0 + 16.0 * i as f32, w - 24.0, 16.0],
                        line,
                        12.0,
                        secondary,
                        false,
                    );
                }
                chrome::label(
                    scene,
                    [x + 12.0, y + h - 24.0, w - 24.0, 16.0],
                    &chord,
                    12.0,
                    tertiary,
                    false,
                );
            } else {
                let left = x + 12.0 + tile + 10.0;
                chrome::label(
                    scene,
                    [left, y + 8.0, x + w - left - 8.0, 20.0],
                    step.title(),
                    13.0,
                    primary,
                    true,
                );
                chrome::label(
                    scene,
                    [left, y + 28.0, x + w - left - 8.0, 16.0],
                    &chord,
                    12.0,
                    tertiary,
                    false,
                );
            }
        }
    }

    /// A click on the panel. Hide, or a card, ends it for good; a card also does its thing. Other
    /// clicks on the panel are used up so they do not reach the terminal beneath.
    pub(super) fn first_steps_click(&mut self) -> bool {
        if self.overlay != Overlay::None {
            return false;
        }
        let Some(laid) = self.first_steps_laid() else {
            return false;
        };
        let point = self.logical_pointer();
        let step = Step::ALL
            .into_iter()
            .zip(laid.cards)
            .find_map(|(step, rect)| scene::contains(rect, point).then_some(step));
        let hide = scene::contains(laid.hide, point);
        if step.is_none() && !hide {
            return scene::contains(laid.panel, point);
        }
        self.first_steps.visible = false;
        self.force_dirty = true;
        if let Some(step) = step {
            match step.command() {
                Some(command) => self.run_command(command),
                None => self.open_palette_list(""),
            }
        }
        self.sync();
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn four_cards_across_on_a_wide_area_and_two_by_two_on_a_narrow_one() {
        let wide = lay_out([0.0, 0.0, 1000.0, 700.0]).unwrap();
        assert!(wide.wide);
        assert!(wide.cards.iter().all(|c| c[1] == wide.cards[0][1]));
        let narrow = lay_out([0.0, 0.0, 500.0, 480.0]).unwrap();
        assert!(!narrow.wide);
        assert_eq!(narrow.cards[0][1], narrow.cards[1][1]);
        assert!(narrow.cards[2][1] > narrow.cards[0][1]);
        for laid in [wide, narrow] {
            for c in laid.cards {
                assert!(
                    c[0] >= laid.panel[0] - 0.01
                        && c[0] + c[2] <= laid.panel[0] + laid.panel[2] + 0.01
                );
                assert!(c[1] + c[3] <= laid.panel[1] + laid.panel[3] + 0.01);
            }
            assert!(!scene::contains(
                laid.hide,
                [laid.cards[0][0] + 1.0, laid.cards[0][1] + 1.0]
            ));
        }
    }

    #[test]
    fn a_small_area_keeps_its_terminal_and_shows_no_panel() {
        assert_eq!(lay_out([0.0, 0.0, 250.0, 700.0]), None);
        assert_eq!(lay_out([0.0, 0.0, 1000.0, 250.0]), None);
        assert_eq!(
            lay_out([0.0, 0.0, 400.0, 320.0]),
            None,
            "would cover most of the terminal"
        );
    }

    fn window(dir: &str) -> App {
        let state = crate::test_support::unique_dir(dir).join("terminal-runtime.json");
        let mut app = App::with_runtime(None, Runtime::with_state(Some(state)));
        app.viewport_size = (1220, 1200);
        app.scale = 2.0;
        app
    }

    fn click_at(app: &mut App, point: [f32; 2]) -> bool {
        app.move_pointer((f64::from(point[0]) * 2.0, f64::from(point[1]) * 2.0));
        app.first_steps_click()
    }

    #[test]
    fn it_shows_once_per_profile_and_never_again_after_a_restart() {
        let dir = crate::test_support::unique_dir("first-steps-once");
        let state = dir.join("terminal-runtime.json");
        let mut first = App::with_runtime(None, Runtime::with_state(Some(state.clone())));
        assert!(matches!(
            first.take_bootstrap(),
            layout_boot::Bootstrap::Ready { created: Some(_) }
        ));
        first.begin_first_steps();
        assert!(first.first_steps.visible);
        drop(first);
        // An existing profile (or a second start) never reaches begin_first_steps, and if it did
        // Core has the claim already.
        let mut second = App::with_runtime(None, Runtime::with_state(Some(state)));
        assert_eq!(
            second.take_bootstrap(),
            layout_boot::Bootstrap::Ready { created: None }
        );
        second.begin_first_steps();
        assert!(!second.first_steps.visible);
    }

    #[test]
    fn a_click_outside_changes_nothing_hide_ends_it_and_a_card_does_its_thing() {
        let mut app = window("first-steps-click");
        app.take_bootstrap();
        app.refresh_layout();
        app.begin_first_steps();
        let laid = app.first_steps_laid().expect("panel");
        assert!(!click_at(
            &mut app,
            [laid.panel[0] + 2.0, laid.panel[1] - 40.0]
        ));
        assert!(app.first_steps.visible, "a click in the terminal keeps it");
        let c = laid.hide;
        assert!(click_at(&mut app, [c[0] + c[2] * 0.5, c[1] + c[3] * 0.5]));
        assert!(!app.first_steps.visible);
        assert!(app.first_steps_laid().is_none());

        app.first_steps.visible = true;
        let palette = laid.cards[3];
        assert!(click_at(&mut app, [palette[0] + 10.0, palette[1] + 10.0]));
        assert!(!app.first_steps.visible);
        assert_eq!(app.overlay, Overlay::Palette);
    }

    #[test]
    fn the_line_being_typed_is_never_under_the_panel_and_the_palette_can_hide_it() {
        let mut app = window("first-steps-cursor");
        app.take_bootstrap();
        app.refresh_layout();
        app.begin_first_steps();
        let colors = app.chrome_colors();
        let top = app.first_steps_laid().unwrap().panel[1];
        let mut scene = gpu::UiScene::default();
        app.draw_first_steps(&mut scene, colors, Some(top - 200.0));
        assert!(!scene.texts().is_empty());
        let mut near = gpu::UiScene::default();
        app.draw_first_steps(&mut near, colors, Some(top - 1.0));
        assert!(near.texts().is_empty(), "the cursor is at the panel");
        assert!(app.first_steps_laid().is_none(), "and it takes no clicks");
        app.draw_first_steps(&mut gpu::UiScene::default(), colors, Some(top - 200.0));
        assert!(
            app.first_steps_laid().is_some(),
            "back when the cursor moves up"
        );
        assert!(
            app.palette_extras()
                .iter()
                .any(|r| r["title"] == HIDE_COMMAND)
        );
        app.hide_first_steps();
        assert!(
            !app.palette_extras()
                .iter()
                .any(|r| r["title"] == HIDE_COMMAND)
        );
    }

    #[test]
    fn the_cards_say_their_shortcuts_and_the_panel_draws_its_words() {
        let mut app = window("first-steps-draw");
        app.take_bootstrap();
        app.refresh_layout();
        app.begin_first_steps();
        let colors = app.chrome_colors();
        let mut scene = gpu::UiScene::default();
        app.draw_first_steps(&mut scene, colors, None);
        let words: Vec<_> = scene.texts().iter().map(|t| t.text.clone()).collect();
        for want in [
            TITLE,
            HIDE,
            "Give an agent a task",
            "Connect",
            "Split this pane",
            "Find anything",
        ] {
            assert!(words.iter().any(|w| w == want), "{want}: {words:?}");
        }
        assert!(
            words.iter().any(|w| w.contains('D')),
            "split shows its key: {words:?}"
        );
        app.first_steps.visible = false;
        let mut quiet = gpu::UiScene::default();
        app.draw_first_steps(&mut quiet, colors, None);
        assert!(quiet.texts().is_empty());
    }

    #[test]
    fn the_panel_is_not_drawn_over_an_agents_pane() {
        use crate::app::panels::parse_activity;
        let mut app = window("first-steps-agent");
        app.take_bootstrap();
        app.refresh_layout();
        app.begin_first_steps();
        let colors = app.chrome_colors();
        let titles = |app: &App| {
            let mut scene = gpu::UiScene::default();
            app.draw_first_steps(&mut scene, colors, None);
            scene.texts().iter().any(|t| t.text == TITLE)
        };
        assert!(titles(&app), "a shell pane shows it");
        app.panels.activity = parse_activity(&json!({"activity": {"agents": [
            {"agent": "lead", "state": "working", "pane": app.focused.clone(), "tab": "t1", "workspace": "w1"}
        ], "background": []}}));
        assert!(!titles(&app), "an agent's pane does not");
        assert!(app.first_steps.visible, "it is only held back, not ended");
        assert!(app.first_steps_laid().is_none());
    }
}
