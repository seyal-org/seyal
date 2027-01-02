//! Things that appear after a pause: the shortcut badges shown while the command key is held
//! alone (`ui.shortcut_hints`), control tooltips, and hover cards for agents and tabs
//! (`hover_card.rs`). Each is a dwell: a target the person is on, the moment they
//! got there, and a deadline. Nothing polls; the event loop wakes at the next deadline, and with
//! no target pending an idle window draws no frames. Any other input, a click or leaving the
//! window ends them. Their entry animations honor reduced motion.

use super::chrome::{Tool, Toolbar};
use super::keys::Command;
use super::scene::contains;
use super::*;
use winit::keyboard::ModifiersState;

/// How long the pointer rests on a control or agent row before its details show.
pub(super) const TOOLTIP_DELAY: Duration = Duration::from_millis(450);
/// The settings the hints follow.
pub(super) const HINT_KEYS: &[&str] = &[
    "ui.shortcut_hints",
    "ui.shortcut_hints_delay_ms",
    "ui.tab_hover_delay_ms",
];
const ARRANGE_DELAY: Duration = Duration::from_millis(500);
const DEFAULT_HINT_DELAY_MS: u64 = 450;
pub(super) const DEFAULT_CARD_DELAY_MS: u64 = 600;

/// A target being waited on.
pub(super) struct Dwell<T> {
    target: Option<T>,
    since: Option<Instant>,
    shown: bool,
    /// When it began showing, for its entry motion.
    shown_at: Option<Instant>,
    /// Ended by input: it stays off until the target changes.
    dismissed: bool,
}

impl<T> Default for Dwell<T> {
    fn default() -> Self {
        Self {
            target: None,
            since: None,
            shown: false,
            shown_at: None,
            dismissed: false,
        }
    }
}

impl<T: PartialEq> Dwell<T> {
    /// Moves to `target`. Returns true when something that was showing is gone.
    pub(super) fn set(&mut self, target: Option<T>, now: Instant) -> bool {
        if self.target == target {
            return false;
        }
        let was = self.shown;
        self.since = target.as_ref().map(|_| now);
        self.target = target;
        self.shown = false;
        self.shown_at = None;
        self.dismissed = false;
        was
    }

    /// Ends what shows (or waits) until the target changes. Returns true if it was showing.
    pub(super) fn dismiss(&mut self) -> bool {
        let was = self.shown;
        self.shown = false;
        self.dismissed = true;
        was
    }

    /// Starts showing once `delay` has passed. Returns true at that moment.
    pub(super) fn tick(&mut self, delay: Duration, now: Instant) -> bool {
        match self.deadline(delay) {
            Some(due) if due <= now => {
                self.shown = true;
                self.shown_at = Some(now);
                true
            }
            _ => false,
        }
    }

    /// When it is due to show, if it is waiting.
    pub(super) fn deadline(&self, delay: Duration) -> Option<Instant> {
        if self.shown || self.dismissed || self.target.is_none() {
            return None;
        }
        self.since.map(|since| since + delay)
    }

    /// How long it has been showing, while that is under `span`: it is still arriving.
    pub(super) fn arriving(&self, now: Instant, span: Duration) -> Option<Duration> {
        self.shown_at
            .filter(|_| self.shown)
            .map(|at| now.saturating_duration_since(at))
            .filter(|age| *age < span)
    }

    pub(super) fn shown(&self) -> Option<&T> {
        self.target.as_ref().filter(|_| self.shown)
    }
}

#[derive(PartialEq)]
pub(super) enum Tip {
    Control(Tool),
    Agent(String),
    /// The whole path of a changed file whose name is cut off.
    Path(String),
}

pub(super) struct Hints {
    /// The command key is held alone.
    pub hold: Dwell<()>,
    arrange: Dwell<()>,
    pub tip: Dwell<Tip>,
    /// The tab (by id) the pointer rests on.
    pub card: Dwell<String>,
    /// `ui.shortcut_hints`.
    pub enabled: bool,
    pub hold_delay: Duration,
    pub card_delay: Duration,
}

impl Default for Hints {
    fn default() -> Self {
        Self {
            hold: Dwell::default(),
            arrange: Dwell::default(),
            tip: Dwell::default(),
            card: Dwell::default(),
            enabled: true,
            hold_delay: Duration::from_millis(DEFAULT_HINT_DELAY_MS),
            card_delay: Duration::from_millis(DEFAULT_CARD_DELAY_MS),
        }
    }
}

/// Whether exactly the platform's command modifier is down: Command on macOS, Ctrl+Shift (the
/// leader of the default keys) elsewhere.
pub(super) fn leader_alone(state: ModifiersState) -> bool {
    if cfg!(target_os = "macos") {
        state.super_key() && !state.control_key() && !state.alt_key() && !state.shift_key()
    } else {
        state.control_key() && state.shift_key() && !state.alt_key() && !state.super_key()
    }
}

/// The tooltip a title-bar button shows: its name, and the chords from the key table.
fn tool_tip(app: &App, tool: &Tool) -> Option<(&'static str, Option<String>)> {
    let chord = |command| app.command_chord(command);
    let with = |label: &str, command| chord(command).map(|c| format!("{c} {label}"));
    let join = |parts: Vec<Option<String>>| {
        let parts: Vec<String> = parts.into_iter().flatten().collect();
        (!parts.is_empty()).then(|| parts.join(", "))
    };
    Some(match tool {
        Tool::Sidebar => (
            "Sidebar",
            join(vec![
                with("rail", Command::CompactSidebar),
                with("hide", Command::ToggleSidebar),
            ]),
        ),
        Tool::Jump => (
            "Search",
            Some(kit::format_chord(
                &keys::window::palette_shortcut(kit::MAC),
                kit::MAC,
            )),
        ),
        Tool::Attention => ("Bell", chord(Command::ToggleInbox)),
        Tool::Panel => (
            "Right panel",
            join(vec![
                with("changes", Command::ToggleChanges),
                with("files", Command::ToggleFiles),
            ]),
        ),
        Tool::NewTab => ("New tab", chord(Command::NewTab)),
        Tool::Sessions => ("All tabs", None),
        Tool::RailEmpty => ("No agents to show", None),
        Tool::HostChip => ("Connections", chord(Command::OpenConnections)),
        _ => return None,
    })
}

impl App {
    /// Where a tooltip's control is: in the title bar, the sidebar's host chip, or one of the
    /// rail's two tiles.
    fn tip_rect(
        &self,
        toolbar: &Toolbar,
        geometry: &scene::Geometry,
        tool: &Tool,
    ) -> Option<[f32; 4]> {
        match tool {
            Tool::RailEmpty | Tool::HostChip => {
                let layout = self.panels.sidebar_view(geometry.left_panel?);
                if matches!(tool, Tool::HostChip) {
                    Some(layout.host)
                } else {
                    layout.agents.empty
                }
            }
            _ => toolbar_rect(toolbar, tool),
        }
    }

    /// The key written beside a sidebar or pane menu item: the person's own key for the command
    /// it runs, else the default that item has always shown.
    pub(super) fn workspace_menu_chord(
        &self,
        action: super::panels::SidebarMenuAction,
    ) -> Option<String> {
        use super::panels::SidebarMenuAction as A;
        let command = match action {
            A::NewTab => Some(Command::NewTab),
            A::FindInPane => Some(Command::Find),
            A::SplitPaneRight => Some(Command::SplitRight),
            A::SplitPaneDown => Some(Command::SplitDown),
            A::ZoomPane => Some(Command::ZoomPane),
            A::ClosePane => Some(Command::ClosePane),
            A::MovePaneToTab | A::MoveTab => Some(Command::MovePane),
            A::CollapseToRail | A::ExpandSidebar => Some(Command::CompactSidebar),
            _ => None,
        };
        command
            .and_then(|command| self.command_chord(command))
            .or_else(|| {
                action
                    .chord()
                    .map(|chord| kit::format_chord(chord, kit::MAC))
            })
    }

    pub(super) fn command_chord(&self, command: Command) -> Option<String> {
        self.effective_command_key(command, kit::MAC)
            .map(|chord| kit::format_chord(&chord, kit::MAC))
    }

    pub(super) fn header_control_chord(&self, pane: &str, command: Command) -> Option<String> {
        (pane == self.focused)
            .then(|| self.command_chord(command))
            .flatten()
    }

    /// Resolve only bindings that can actually run from the ordinary window context.
    pub(super) fn effective_command_key(&self, command: Command, mac: bool) -> Option<String> {
        self.effective_window_key(mac, keys::chord_of_command(mac, command), |binding| {
            keys::command_equivalent(command)
                .is_some_and(|(action, fixed)| self.binding_matches_control(binding, action, fixed))
        })
    }

    pub(super) fn binding_matches_control(
        &self,
        binding: &Value,
        action: &str,
        fixed: Option<(&str, &str)>,
    ) -> bool {
        let params = &binding["params"];
        if binding["action"] != action || fixed.is_some_and(|(key, value)| params[key] != value) {
            return false;
        }
        if params.is_null() {
            return true;
        }
        let scope = self.palette_scope();
        params.as_object().is_some_and(|params| {
            params.iter().all(|(key, value)| match key.as_str() {
                "pane" | "tab" | "workspace" | "session" => scope.get(key) == Some(value),
                "confirm" => action == "pane.close" && value == false,
                _ => fixed.is_some_and(|(name, expected)| key == name && value == expected),
            })
        })
    }

    pub(super) fn effective_window_key(
        &self,
        mac: bool,
        default: Option<(keys::Mods, keys::Key)>,
        matches: impl Fn(&Value) -> bool,
    ) -> Option<String> {
        use keyboard::{KeySequenceStep, key_sequence_step};
        let step = |chord: &str| key_sequence_step(&self.user_bindings, chord);
        let custom = self
            .user_bindings
            .iter()
            .filter(|binding| binding["default"] == false && matches(binding))
            .filter_map(|binding| binding["chord"].as_str())
            .filter(|chord| {
                if palette_rows::unavailable_binding(mac, chord) {
                    return false;
                }
                if let KeySequenceStep::Exact(binding) = step(chord) {
                    matches(&binding)
                        && chord.match_indices(' ').all(|(end, _)| {
                            matches!(step(&chord[..end]), KeySequenceStep::Prefix(_))
                        })
                } else {
                    false
                }
            });
        palette_rows::effective_key(
            custom,
            default,
            &|chord| {
                keyboard::window_chord_disabled(&self.user_bindings, chord)
                    || !matches!(step(chord), KeySequenceStep::None)
            },
            None,
        )
    }

    /// The window's list replaces the legacy symbolic Core defaults that it implements on its own.
    /// Keep Core's raw list for dispatch, config operations and other clients.
    pub(super) fn displayed_bindings(&self) -> Vec<Value> {
        let mac = kit::MAC;
        let commands = keys::default_commands(mac);
        let mut displayed: Vec<Value> = self
            .user_bindings
            .iter()
            .filter(|binding| binding["disabled"] != true)
            .filter(|binding| {
                let action = binding["action"].as_str().unwrap_or("");
                binding["default"] != true
                    || (action != "pane.zoom"
                        && !commands.iter().any(|(command, _, _)| {
                            keys::command_equivalent(*command).is_some_and(|(id, _)| id == action)
                        }))
            })
            .cloned()
            .collect();
        let mut shown = Vec::new();
        for &(command, _, _) in commands {
            if shown.contains(&command) {
                continue;
            }
            shown.push(command);
            let Some((id, fixed)) = keys::command_equivalent(command) else {
                continue;
            };
            let Some(chord) = self.effective_command_key(command, mac) else {
                continue;
            };
            if matches!(
                keyboard::key_sequence_step(&self.user_bindings, &chord),
                keyboard::KeySequenceStep::Exact(_)
            ) {
                continue;
            }
            let params = fixed.map_or(Value::Null, |(key, value)| json!({key:value}));
            displayed.push(json!({
                "action":id, "chord":chord, "default":true, "source":"default", "params":params,
                "context":"global", "title":keys::command_title(command), "window_default":true,
            }));
        }
        displayed
    }

    /// The command key went down or up (or another modifier changed).
    pub(super) fn hints_modifiers_changed(&mut self) {
        let hold = self.hints.enabled && self.window_focused && leader_alone(self.modifiers);
        if self.hints.hold.set(hold.then_some(()), Instant::now()) {
            self.force_dirty = true;
        }
    }

    /// Any other input: a key, a click, a scroll or leaving the window ends every hint.
    pub(super) fn dismiss_hints(&mut self) {
        let mut shown = self.hints.hold.dismiss();
        shown |= self.hints.tip.dismiss();
        shown |= self.hints.card.dismiss();
        if shown {
            self.force_dirty = true;
        }
    }

    /// What the pointer rests on, for the tooltip and the card.
    fn dwell_targets(&self) -> (Option<Tip>, Option<String>) {
        if self.overlay != Overlay::None
            || self.cx_open()
            || self.pane_drag.is_some()
            || self.resize_drag.is_some()
            || self.float_drag.is_some()
            || self.sidebar_drag.is_some()
            || self.right_drag.is_some()
            || self.tab_drag.is_some()
        {
            return (None, None);
        }
        let point = self.logical_pointer();
        let geometry = self.geometry();
        let toolbar = Toolbar::new(self, geometry.viewport[2]);
        if let Some(tool) = toolbar.hit(point) {
            return match tool {
                Tool::Tab(id) => (None, Some(id.clone())),
                tool if tool_tip(self, tool).is_some() => (Some(Tip::Control(tool.clone())), None),
                _ => (None, None),
            };
        }
        if let Some(rect) = geometry.left_panel.filter(|rect| contains(*rect, point)) {
            let layout = self.panels.sidebar_view(rect);
            if layout.host[2] > 0.0 && contains(layout.host, point) {
                return (Some(Tip::Control(Tool::HostChip)), None);
            }
            if self.panels.rail_shown()
                && layout
                    .agents
                    .empty
                    .is_some_and(|tile| contains(tile, point))
            {
                return (Some(Tip::Control(Tool::RailEmpty)), None);
            }
            if let Some((_, index)) = agent_row_at(&layout.agents, point)
                && let Some(agent) = self.panels.activity.agents.get(index)
            {
                return (Some(Tip::Agent(agent.name.clone())), None);
            }
            let tab = layout
                .rows
                .iter()
                .find(|(row, _)| !self.panels.rail_shown() && contains(*row, point))
                .and_then(|(_, index)| match self.panels.navigator.get(*index)? {
                    panels::NavigatorRow::Tab(tab) => Some(tab.id.clone()),
                    panels::NavigatorRow::Pane(_) | panels::NavigatorRow::Workspace(_) => None,
                });
            return (None, tab);
        }
        if let Some(rect) = geometry.right_panel.filter(|rect| contains(*rect, point)) {
            let layout = panels::panel_layout(rect, &self.panels);
            if let Some((path, _)) = panels::changes_cut_name(&layout, &self.panels, point) {
                return (Some(Tip::Path(path)), None);
            }
        }
        (None, None)
    }

    /// The pointer moved: follow what it rests on.
    pub(super) fn hints_pointer_moved(&mut self) {
        let (tool, tab) = self.dwell_targets();
        let now = Instant::now();
        let next_agent = matches!(tool, Some(Tip::Agent(_)))
            && matches!(self.hints.tip.shown(), Some(Tip::Agent(_)));
        let mut gone = self.hints.tip.set(tool, now);
        if next_agent {
            gone |= self.hints.tip.tick(Duration::ZERO, now);
        }
        gone |= self.hints.card.set(tab, now);
        if gone {
            self.force_dirty = true;
        }
    }

    pub(super) fn arrange_panes(&mut self) {
        match self.rt.call("keys.mode", json!({"mode":"pane"})) {
            Ok(answer) if answer["mode"] == "pane" => {
                self.set_overlay(Overlay::None);
                self.window_mode = true;
                self.arrange_input(Instant::now());
                self.force_dirty = true;
                self.sync();
            }
            Ok(_) => {}
            Err(error) => self.fail("keys.mode", &error.code, &error.message),
        }
    }

    /// Reset the idle dwell on input, and clear it when management mode no longer owns keys.
    pub(super) fn arrange_input(&mut self, now: Instant) {
        self.force_dirty |= self.hints.arrange.set(None, now);
        if self.arrange_has_keys() {
            self.hints.arrange.set(Some(()), now);
        }
    }

    fn arrange_has_keys(&self) -> bool {
        self.window_mode
            && !self.cx_open()
            && (self.overlay == Overlay::None
                || self.popover_transition.is_some_and(|(_, opening)| !opening))
    }

    pub(super) fn arrange_hint(&self) -> bool {
        self.window_mode
            && self.overlay == Overlay::None
            && !self.cx_open()
            && self.hints.arrange.shown().is_some()
    }

    pub(super) fn draw_arrange_hint(&self, scene: &mut UiScene, rect: Rect, colors: ChromeColors) {
        let [x, y, w, h] = rect;
        let width = (w - 16.0).clamp(0.0, 300.0);
        if width <= 20.0 {
            return;
        }
        let groups = keys::window::ARRANGE_GROUPS;
        let row = 24.0;
        let height = row * groups.len() as f32 + 12.0;
        if h < height + 8.0 {
            return;
        }
        let left = x + (w - width) * 0.5;
        let top = y + h - height - 8.0;
        kit::popover_surface(
            scene,
            [left, top, width, height],
            kit::Radius::HoverCard,
            colors,
        );
        for (i, (label, keys)) in groups.iter().enumerate() {
            let text = keys
                .iter()
                .map(|(key, _)| *key)
                .collect::<Vec<_>>()
                .join("  ");
            let y = top + 6.0 + i as f32 * row;
            chrome::label(
                scene,
                [left + 10.0, y, (width - 105.0).max(0.0), row],
                label,
                12.0,
                colors.text,
                false,
            );
            chrome::label(
                scene,
                [left + (width - 90.0).max(10.0), y, width.min(80.0), row],
                &text,
                12.0,
                colors.muted,
                false,
            );
        }
    }

    /// Shows what is due and answers when the next one is.
    pub(super) fn hints_tick(&mut self, now: Instant) -> Option<Instant> {
        let (hold, card) = (self.hints.hold_delay, self.hints.card_delay);
        let mut shown = self.hints.hold.tick(hold, now);
        shown |= self.hints.tip.tick(TOOLTIP_DELAY, now);
        shown |= self.hints.card.tick(card, now);
        if self.arrange_has_keys() {
            self.hints.arrange.set(Some(()), now);
            shown |= self.hints.arrange.tick(ARRANGE_DELAY, now);
        } else {
            shown |= self.hints.arrange.set(None, now);
        }
        if shown {
            self.force_dirty = true;
        }
        [
            self.hints.hold.deadline(hold),
            self.hints.tip.deadline(TOOLTIP_DELAY),
            self.hints.card.deadline(card),
            self.hints.arrange.deadline(ARRANGE_DELAY),
        ]
        .into_iter()
        .flatten()
        .min()
    }

    /// Applies `ui.shortcut_hints`, `ui.shortcut_hints_delay_ms` and `ui.tab_hover_delay_ms`.
    pub(super) fn apply_hint_settings(&mut self, values: &HashMap<&'static str, Value>) {
        let get = |key: &str| values.get(key).unwrap_or(&Value::Null);
        self.hints.enabled = get("ui.shortcut_hints").as_bool().unwrap_or(true);
        self.hints.hold_delay = Duration::from_millis(
            get("ui.shortcut_hints_delay_ms")
                .as_u64()
                .unwrap_or(DEFAULT_HINT_DELAY_MS),
        );
        self.hints.card_delay = Duration::from_millis(
            get("ui.tab_hover_delay_ms")
                .as_u64()
                .unwrap_or(DEFAULT_CARD_DELAY_MS),
        );
        if !self.hints.enabled {
            self.hints.hold.set(None, Instant::now());
        }
    }

    /// The badges, tooltip and card that are showing, drawn over the window.
    pub(super) fn draw_hints(
        &self,
        scene: &mut UiScene,
        toolbar: &Toolbar,
        geometry: &scene::Geometry,
        colors: ChromeColors,
    ) {
        if self.overlay != Overlay::None || self.cx_open() {
            return;
        }
        if self.hints.hold.shown().is_some() {
            for (center, chord) in self.hint_badges(toolbar, geometry) {
                kit::hint_badge(scene, center, &chord, geometry.viewport);
            }
        }
        if self.panels.focus == Some(panels::PanelFocus::Sidebar)
            && self.panels.keyboard_focus
            && let Some(agent) = &self.panels.agent_keyboard
            && self
                .draw_tip(
                    scene,
                    toolbar,
                    geometry,
                    &Tip::Agent(agent.name.clone()),
                    colors,
                )
                .is_some()
        {
            return;
        }
        let start = scene.len();
        if let Some(tip) = self.hints.tip.shown()
            && let Some(at) = self.draw_tip(scene, toolbar, geometry, tip, colors)
        {
            // `tipin`: 140 ms ease, rising 3 pt while it fades in.
            if let Some(age) = self
                .hints
                .tip
                .arriving(Instant::now(), motion::TIP)
                .filter(|_| self.motion_allowed())
            {
                let t = motion::Curve::EASE_OUT.at(age.as_secs_f32() / motion::TIP.as_secs_f32());
                scene.fade_from(start, t);
                scene.transform_from(start, at, 3.0 * (1.0 - t), 1.0);
            }
        }
        if let Some(tab) = self.hints.card.shown() {
            hover_card::draw(self, scene, toolbar, geometry, tab, colors);
        }
    }

    fn draw_tip(
        &self,
        scene: &mut UiScene,
        toolbar: &Toolbar,
        geometry: &scene::Geometry,
        tip: &Tip,
        colors: ChromeColors,
    ) -> Option<Point> {
        match tip {
            Tip::Control(tool) => {
                let rect = self.tip_rect(toolbar, geometry, tool)?;
                let (text, chord) = tool_tip(self, tool)?;
                // Rail tips open to the right. The host chip at the foot of a full sidebar
                // opens upward. Title-bar controls open downward.
                let at = if matches!(tool, Tool::HostChip) && !self.panels.rail_shown() {
                    [rect[0], rect[1] - 25.5 - 6.0]
                } else if matches!(tool, Tool::RailEmpty | Tool::HostChip) {
                    [rect[0] + rect[2] + 8.0, rect[1] + (rect[3] - 25.5) * 0.5]
                } else {
                    [rect[0], rect[1] + rect[3] + 6.0]
                };
                kit::tooltip(scene, at, text, chord.as_deref(), geometry.viewport);
                Some(at)
            }
            Tip::Path(path) => {
                let rect = geometry.right_panel?;
                let layout = panels::panel_layout(rect, &self.panels);
                let (found, row) =
                    panels::changes_cut_name(&layout, &self.panels, self.logical_pointer())?;
                if found != *path {
                    return None;
                }
                let at = [row[0] + 8.0, row[1] + row[3] + 2.0];
                kit::tooltip(scene, at, path, None, geometry.viewport);
                Some(at)
            }
            Tip::Agent(name) => {
                let layout = self.panels.sidebar_view(geometry.left_panel?);
                let keyed = self.panels.focus == Some(panels::PanelFocus::Sidebar)
                    && self.panels.keyboard_focus
                    && self
                        .panels
                        .agent_keyboard
                        .as_ref()
                        .is_some_and(|selected| selected.name == *name);
                let (row, index) = if keyed {
                    layout.agents.rows.iter().find_map(|(row, item)| {
                        let agent = self.panels.activity.agents.get(item.0)?;
                        self.panels
                            .agent_keyboard
                            .as_ref()?
                            .matches(agent)
                            .then_some((*row, item.0))
                    })?
                } else {
                    agent_row_at(&layout.agents, self.logical_pointer())?
                };
                let agent = self.panels.activity.agents.get(index)?;
                // Activity updates can reorder rows even while the pointer is still.
                if agent.name != *name {
                    return None;
                }
                let title = self.panels.agent_labels().into_iter().nth(index)?;
                let destination = agent.place.as_ref().and_then(|place| {
                    let workspaces = self.last_layout["model"]["workspaces"].as_array()?;
                    let workspace = workspaces.iter().find(|ws| ws["id"] == place.workspace)?;
                    let (index, tab) = workspace["tabs"]
                        .as_array()?
                        .iter()
                        .enumerate()
                        .find(|(_, tab)| tab["id"] == place.tab)?;
                    let mut panes = Vec::new();
                    super::tabstrip::collect(&tab["root"], &mut panes);
                    let pane_number = panes
                        .iter()
                        .position(|id| id == &place.pane)
                        .map(|index| index + 1);
                    Some((super::tab_jump::title_of(self, tab, index), pane_number))
                });
                let (tab, pane_number) = destination
                    .as_ref()
                    .map_or((None, None), |(title, pane)| (Some(title.as_str()), *pane));
                let details = self
                    .panels
                    .agent_hover_details(agent, tab, pane_number, &title);
                Some(hover_card::draw_agent(
                    scene,
                    row,
                    geometry.viewport,
                    &title,
                    self.panels.agent_card_state(agent),
                    &details,
                    colors,
                ))
            }
        }
    }

    /// The 1-based position of a tab among the active workspace's tabs.
    fn tab_ordinal(&self, id: &str) -> Option<u8> {
        let at = active_workspace_tabs(&self.last_layout)
            .iter()
            .position(|tab| tab["id"] == id)?;
        u8::try_from(at + 1).ok().filter(|n| *n <= 9)
    }

    /// Where each badge is centred and what it says.
    fn hint_badges(
        &self,
        toolbar: &Toolbar,
        geometry: &scene::Geometry,
    ) -> Vec<([f32; 2], String)> {
        let mut out = Vec::new();
        let tab_chord = |id: &str| self.command_chord(Command::TabAt(self.tab_ordinal(id)?));
        // Sidebar tab rows put the badge over the row's tile, where it covers no text; the rail's
        // items carry it at their top right corner like the title-bar controls.
        if let Some(rect) = geometry.left_panel {
            let layout = self.panels.sidebar_view(rect);
            let rail = self.panels.rail_shown();
            for &(row, index) in &layout.rows {
                // A workspace group header carries its quick slot's chord on its orb.
                if let Some(panels::NavigatorRow::Workspace(workspace)) =
                    self.panels.navigator.get(index)
                    && let Some(chord) = workspace
                        .quick_slot
                        .and_then(|slot| self.command_chord(Command::WorkspaceSlot(slot)))
                {
                    out.push(row_badge(row, chord));
                    continue;
                }
                let Some(panels::NavigatorRow::Tab(tab)) = self.panels.navigator.get(index) else {
                    continue;
                };
                let Some(chord) = tab_chord(&tab.id) else {
                    continue;
                };
                if rail {
                    out.push((
                        corner_badge(row, 6.0, 6.0, &chord, geometry.viewport),
                        chord,
                    ));
                } else {
                    let (center, chord) = row_badge(row, chord);
                    out.push((center, chord));
                }
            }
        }
        // Title-bar tabs and controls: one rule, the badge hangs off the top right corner and
        // never covers the glyph.
        for (rect, id) in toolbar.tab_slots() {
            if let Some(chord) = tab_chord(&id) {
                out.push((
                    corner_badge(rect, 6.0, HINT_RISE, &chord, geometry.viewport),
                    chord,
                ));
            }
        }
        // Where the bell's count pip is drawn, when there is a count.
        let pip = toolbar_rect(toolbar, &Tool::Attention)
            .filter(|_| self.attention_count() > 0)
            .map(super::chrome::bell_badge_rect);
        for (tool, command) in [
            (Tool::Sidebar, Command::CompactSidebar),
            (Tool::Panel, Command::ToggleChanges),
            (Tool::Attention, Command::ToggleInbox),
            (Tool::NewTab, Command::NewTab),
        ] {
            if let (Some(rect), Some(chord)) =
                (toolbar_rect(toolbar, &tool), self.command_chord(command))
            {
                // Leave four points between the bell's hint and its count badge.
                let reach = pip
                    .filter(|_| matches!(tool, Tool::Attention))
                    .map_or(6.0, |badge| badge[0] - (rect[0] + rect[2]) - 4.0);
                let mut center = corner_badge(rect, reach, HINT_RISE, &chord, geometry.viewport);
                if let Some(pip) = pip.filter(|_| !matches!(tool, Tool::Attention)) {
                    center = clear_of_pip(center, &chord, rect, pip);
                }
                out.push((center, chord));
            }
        }
        // The workspace button: the workspace's quick slot. Its name runs to the button's right
        // edge, so the badge starts just past that edge instead of hanging over the name.
        if let (Some(rect), Some(slot)) = (toolbar.workspace_button(), self.active_quick_slot())
            && let Some(chord) = self.command_chord(Command::WorkspaceSlot(slot))
        {
            out.push((
                corner_badge(
                    rect,
                    badge_width(&chord) + 2.0,
                    HINT_RISE,
                    &chord,
                    geometry.viewport,
                ),
                chord,
            ));
        }
        spread_apart(out, geometry.viewport)
    }

    /// The quick slot (1 to 9) of the active workspace.
    pub(super) fn active_quick_slot(&self) -> Option<u8> {
        let model = &self.last_layout["model"];
        let active = model["active_workspace"].as_u64()? as usize;
        let slot = model["workspaces"].get(active)?["quick_slot"].as_u64()?;
        u8::try_from(slot).ok().filter(|n| (1..=9).contains(n))
    }
}

fn agent_row_at(layout: &panels::agents::AgentsLayout, point: Point) -> Option<(Rect, usize)> {
    if layout.rail {
        return None;
    }
    layout
        .rows
        .iter()
        .find(|(row, _)| contains(*row, point))
        .map(|&(row, item)| (row, item.0))
}

/// A sidebar tab row's hint: centred over the row's tile, so it covers no title, subtitle or
/// status chip. A chord too wide for that (spelt-out modifiers) shows its last key only.
fn row_badge(row: [f32; 4], chord: String) -> ([f32; 2], String) {
    let tile = super::panels::draw::tab_row_tile(row);
    let text_edge = super::panels::draw::tab_row_text_x(row) - 2.0;
    let chord = if badge_width(&chord) > text_edge - row[0] {
        chord
            .rsplit(['+', '\u{2318}', '\u{2325}', '\u{21e7}', '\u{2303}'])
            .next()
            .unwrap_or(&chord)
            .to_owned()
    } else {
        chord
    };
    let half = badge_width(&chord) * 0.5;
    let x = (tile[0] + tile[2] * 0.5)
        .min(text_edge - half)
        .max(row[0] + half);
    ([x, tile[1] + tile[3] * 0.5], chord)
}

/// A badge that would sit on the bell's count pip hangs below its own button instead, where it
/// covers neither the pip nor the glyph.
fn clear_of_pip(center: [f32; 2], chord: &str, button: [f32; 4], pip: [f32; 4]) -> [f32; 2] {
    if overlaps(badge_rect(center, chord), pip) {
        [
            center[0],
            button[1] + button[3] + 2.0 + kit::HINT_BADGE_HEIGHT * 0.5,
        ]
    } else {
        center
    }
}

/// The rect of a badge centred at `center`.
fn badge_rect(center: [f32; 2], chord: &str) -> [f32; 4] {
    let (w, h) = (badge_width(chord), kit::HINT_BADGE_HEIGHT);
    [center[0] - w * 0.5, center[1] - h * 0.5, w, h]
}

fn overlaps(a: [f32; 4], b: [f32; 4]) -> bool {
    a[0] < b[0] + b[2] && b[0] < a[0] + a[2] && a[1] < b[1] + b[3] && b[1] < a[1] + a[3]
}

/// How far a badge rises above the top edge of a title-bar control.
const HINT_RISE: f32 = 9.0;

fn badge_width(chord: &str) -> f32 {
    (kit::text_width_w(chord, 10.5, kit::Weight::Semibold) + 12.0).max(kit::HINT_BADGE_HEIGHT)
}

/// The centre of a badge whose top right corner hangs `out` points right of and `rise` above the
/// top right corner of `rect`, kept inside the window.
fn corner_badge(rect: [f32; 4], out: f32, rise: f32, chord: &str, bounds: [f32; 4]) -> [f32; 2] {
    let w = badge_width(chord);
    let h = kit::HINT_BADGE_HEIGHT;
    let x = (rect[0] + rect[2] + out - w)
        .min(bounds[0] + bounds[2] - w - 2.0)
        .max(bounds[0] + 2.0);
    let y = (rect[1] - rise).max(bounds[1] + 2.0);
    [x + w * 0.5, y + h * 0.5]
}

/// Badges that would touch move left until they clear each other (the buttons at the right edge
/// are closer together than their badges are wide).
fn spread_apart(badges: Vec<([f32; 2], String)>, bounds: [f32; 4]) -> Vec<([f32; 2], String)> {
    let mut placed: Vec<[f32; 4]> = Vec::new();
    let mut out = Vec::new();
    for (center, chord) in badges {
        let w = (kit::text_width_w(&chord, 10.5, kit::Weight::Semibold) + 12.0)
            .max(kit::HINT_BADGE_HEIGHT);
        let h = kit::HINT_BADGE_HEIGHT;
        let mut x = (center[0] - w * 0.5)
            .min(bounds[0] + bounds[2] - w)
            .max(bounds[0]);
        let y = center[1] - h * 0.5;
        for taken in &placed {
            let apart = x + w + 6.0 <= taken[0]
                || taken[0] + taken[2] + 6.0 <= x
                || y + h <= taken[1]
                || taken[1] + taken[3] <= y;
            if !apart {
                x = taken[0] - w - 6.0;
            }
        }
        placed.push([x, y, w, h]);
        out.push(([x + w * 0.5, center[1]], chord));
    }
    out
}

fn toolbar_rect(toolbar: &Toolbar, tool: &Tool) -> Option<[f32; 4]> {
    toolbar.control_rect(tool)
}

/// Whether a key is only a modifier: holding the command key must not end its own hints.
pub(super) fn is_modifier_key(key: &winit::keyboard::Key) -> bool {
    use winit::keyboard::{Key, NamedKey};
    matches!(
        key,
        Key::Named(
            NamedKey::Super
                | NamedKey::Meta
                | NamedKey::Control
                | NamedKey::Shift
                | NamedKey::Alt
                | NamedKey::AltGraph
                | NamedKey::Hyper
                | NamedKey::CapsLock
                | NamedKey::Fn
        )
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_dwell_shows_after_its_delay_and_stays_off_once_dismissed() {
        let mut dwell: Dwell<u8> = Dwell::default();
        let t0 = Instant::now();
        let delay = Duration::from_millis(450);
        assert_eq!(
            dwell.deadline(delay),
            None,
            "nothing pending, nothing to wake for"
        );
        dwell.set(Some(1), t0);
        assert_eq!(dwell.deadline(delay), Some(t0 + delay));
        assert!(!dwell.tick(delay, t0 + Duration::from_millis(449)));
        assert!(dwell.tick(delay, t0 + delay));
        assert_eq!(dwell.shown(), Some(&1));
        assert_eq!(dwell.deadline(delay), None, "shown: no more wakes");
        assert!(dwell.dismiss());
        assert!(
            !dwell.tick(delay, t0 + delay * 3),
            "stays off for the same target"
        );
        dwell.set(Some(2), t0 + delay * 3);
        assert!(dwell.deadline(delay).is_some(), "a new target starts again");
        assert!(!dwell.set(None, t0 + delay * 3), "nothing was showing");
    }

    #[test]
    fn hovering_an_agent_row_reveals_its_title_status_and_location_after_the_delay() {
        let mut app = super::super::ui_tests::app_with_tabs(1);
        app.last_layout["model"]["workspaces"][0]["tabs"][0]["name"] = json!("Build");
        app.last_layout["model"]["workspaces"][0]["tabs"][0]["name_is_custom"] = json!(true);
        app.last_layout["model"]["workspaces"][0]["tabs"][0]["root"] =
            json!({"type":"split", "a":{"pane":"other"}, "b":{"pane":"p0"}});
        let title = format!(
            "{}Confirm that the close control stays reachable",
            "Review how title-bar tabs resize on compact and wide displays. ".repeat(3)
        );
        app.panels.activity = panels::parse_activity(&json!({
            "activity": {"agents": [{
                "agent": "codex-1234", "kind": "codex", "state": "working",
                "workspace": "w1", "tab": "t0", "pane": "p0"
            }]}
        }));
        app.panels.replace_pane_rows(panels::pane_rows(&json!({
            "rows": [{
                "pane": "p0", "title": title, "title_source": "manual",
                "cwd": "/work/project", "identity": {"connection":"local"},
                "branch": "topic"
            }]
        })));
        app.panels
            .workspace_names
            .insert("w1".into(), "Work".into());
        let geometry = app.geometry();
        let layout = app.panels.sidebar_view(geometry.left_panel.unwrap());
        let (row, _) = layout.agents.rows[0];
        let scale = f64::from(app.scale);
        let before_hover = Instant::now();
        app.move_pointer((
            f64::from(row[0] + row[2] / 2.0) * scale,
            f64::from(row[1] + row[3] / 2.0) * scale,
        ));
        let due = app
            .hints_tick(before_hover)
            .expect("the tooltip is pending");
        assert!(app.hints.tip.shown().is_none());
        app.hints_tick(due);

        let draw = |app: &App| {
            let mut scene = UiScene::default();
            let bar = Toolbar::new(app, geometry.viewport[2]);
            app.draw_hints(&mut scene, &bar, &geometry, app.chrome_colors());
            scene
        };
        let shown = draw(&app);
        let text: Vec<_> = shown.texts().iter().map(|row| row.text.as_str()).collect();
        let status = text.iter().position(|line| *line == "Working").unwrap();
        assert_eq!(text[..status].join(" "), title);
        let details = text[status + 1..].join(" ");
        assert!(details.contains("Agent · Codex (codex-1234)"), "{details}");
        assert!(
            details.contains("Workspace · Work › Build › Pane 2"),
            "{details}"
        );
        assert!(details.contains("/work/project"), "{details}");
        assert!(details.contains("Branch · topic"), "{details}");

        app.move_pointer((f64::from(row[0] + row[2] + 30.0) * scale, 0.0));
        assert!(draw(&app).texts().is_empty(), "moving away hides the card");
    }

    #[test]
    fn hints_come_from_the_key_table_and_a_bound_chord_replaces_the_default() {
        let mut app = App::with_runtime(None, crate::app::Runtime::new());
        assert_eq!(
            app.command_chord(Command::TabAt(2)).as_deref(),
            Some(if kit::MAC {
                "\u{2318}2"
            } else {
                "Ctrl+Shift+2"
            })
        );
        let chord = "ctrl+alt+y";
        app.rt
            .call("keys.bind", json!({"chord":chord,"action":"tab.create"}))
            .unwrap();
        app.reload_user_bindings();
        assert_eq!(
            app.command_chord(Command::NewTab).as_deref(),
            Some(kit::format_chord(chord, kit::MAC).as_str())
        );
    }

    #[test]
    fn a_shortcut_hint_requires_every_step_to_reach_the_binding() {
        let mut app = App::with_runtime(None, crate::app::Runtime::new());
        for (mac, chord, shown) in [
            (true, "ctrl+b cmd+v", false),
            (true, "ctrl+b cmd+shift+p x", false),
            (true, "ctrl+b ctrl+cmd+f", false),
            (true, "ctrl+b ctrl+escape", false),
            // F1 to F12 are reachable now; F13 is not.
            (true, "ctrl+b f13", false),
            (true, "ctrl+b f12", true),
            (true, "ctrl+b insert", false),
            (true, "ctrl+b delete", true),
            (true, "ctrl+b cmd+w", true),
            (false, "ctrl+b ctrl+shift+v", false),
            (false, "ctrl+b ctrl+shift+w", true),
        ] {
            app.user_bindings = vec![json!({
                "default":false, "chord":chord, "action":"pane.close",
            })];
            let expected = if shown {
                chord.to_owned()
            } else {
                let (mods, key) = keys::chord_of_command(mac, Command::ClosePane).unwrap();
                palette_rows::chord_string(mods, key)
            };
            assert_eq!(
                app.effective_command_key(Command::ClosePane, mac),
                Some(expected),
                "{chord}"
            );
        }
    }

    #[test]
    fn the_workspace_badge_starts_past_the_button_so_it_never_covers_the_name() {
        let rect = [130.0, 8.0, 120.0, 34.0];
        let chord = "\u{2325}\u{2318}1";
        let bounds = [0.0, 0.0, 610.0, 600.0];
        let w = badge_width(chord);
        let [cx, _] = corner_badge(rect, w + 2.0, HINT_RISE, chord, bounds);
        assert!(
            cx - w * 0.5 >= rect[0] + rect[2],
            "left edge clears the button"
        );
        // Still clamped inside a window the button sits against the edge of.
        let [cx, _] = corner_badge(rect, w + 2.0, HINT_RISE, chord, [0.0, 0.0, 260.0, 600.0]);
        assert!(cx + w * 0.5 <= 258.0);
    }

    fn rect_of(center: [f32; 2], chord: &str) -> [f32; 4] {
        let w = badge_width(chord);
        let h = kit::HINT_BADGE_HEIGHT;
        [center[0] - w * 0.5, center[1] - h * 0.5, w, h]
    }

    fn overlap(a: [f32; 4], b: [f32; 4]) -> bool {
        a[0] < b[0] + b[2] && b[0] < a[0] + a[2] && a[1] < b[1] + b[3] && b[1] < a[1] + a[3]
    }

    #[test]
    fn sidebar_row_badges_cover_no_text_chip_or_other_badge() {
        // Rows as the sidebar lays them out: 46 pt tall, 8 pt apart, 256 pt wide.
        let rows: Vec<[f32; 4]> = (0..5)
            .map(|i| [0.0, 40.0 + i as f32 * 54.0, 256.0, 46.0])
            .collect();
        for chord in [
            "\u{2318}1",
            "\u{2318}9",
            "Ctrl+Shift+3",
            "\u{21e7}\u{2318}5",
        ] {
            let mut placed = Vec::new();
            for &row in &rows {
                let (center, shown) = row_badge(row, chord.to_owned());
                let badge = rect_of(center, &shown);
                let text_x = super::super::panels::draw::tab_row_text_x(row);
                // The title, subtitle and chip all start at `text_x` or right of it.
                assert!(
                    badge[0] + badge[2] <= text_x - 2.0,
                    "{chord}: badge ends at {} but the text starts at {text_x}",
                    badge[0] + badge[2]
                );
                assert!(badge[0] >= row[0], "{chord}: inside the sidebar");
                assert!(
                    badge[1] >= row[1] && badge[1] + badge[3] <= row[1] + row[3],
                    "{chord}: inside the row"
                );
                assert!(placed.iter().all(|other| !overlap(*other, badge)));
                placed.push(badge);
            }
        }
    }

    #[test]
    fn the_bell_hint_stops_short_of_its_count_badge() {
        let button = [2000.0, 12.0, 24.0, 24.0];
        let pill = super::super::chrome::bell_badge_rect(button);
        let bounds = [0.0, 0.0, 2360.0, 740.0];
        let chord = "\u{21e7}\u{2318}B";
        let reach = pill[0] - (button[0] + button[2]) - 4.0;
        let center = corner_badge(button, reach, HINT_RISE, chord, bounds);
        assert!(!overlap(rect_of(center, chord), pill));
        // And the neighbouring panel button's badge, spread apart, clears both.
        let panel = [2050.0, 12.0, 30.0, 30.0];
        let g = "\u{21e7}\u{2318}G";
        let spread = spread_apart(
            vec![
                (corner_badge(panel, 6.0, HINT_RISE, g, bounds), g.to_owned()),
                (center, chord.to_owned()),
            ],
            bounds,
        );
        let (a, b) = (rect_of(spread[0].0, g), rect_of(spread[1].0, chord));
        assert!(!overlap(a, b) && !overlap(b, pill));
    }

    #[test]
    fn a_badge_that_would_cover_the_bell_count_pip_hangs_below_its_button() {
        let bell = [2000.0, 12.0, 24.0, 24.0];
        let pip = super::super::chrome::bell_badge_rect(bell);
        // The next button touches the bell, as in the narrow sidebar strip.
        let panel = [2024.0, 12.0, 24.0, 24.0];
        let bounds = [0.0, 0.0, 2052.0, 740.0];
        let g = "\u{21e7}\u{2318}G";
        let on_pip = corner_badge(panel, 6.0, HINT_RISE, g, bounds);
        assert!(overlap(rect_of(on_pip, g), pip), "the fixture collides");
        let moved = clear_of_pip(on_pip, g, panel, pip);
        let badge = rect_of(moved, g);
        assert!(!overlap(badge, pip));
        assert!(
            badge[1] >= panel[1] + panel[3],
            "below the button, not on its glyph"
        );
        // One that does not touch the pip stays where it is.
        let far = corner_badge([100.0, 12.0, 30.0, 30.0], 6.0, HINT_RISE, g, bounds);
        assert_eq!(clear_of_pip(far, g, panel, pip), far);
    }

    #[test]
    fn hold_hints_follow_the_command_key_and_the_setting() {
        let mut app = App::with_runtime(None, crate::app::Runtime::new());
        app.window_focused = true;
        app.modifiers = if cfg!(target_os = "macos") {
            ModifiersState::SUPER
        } else {
            ModifiersState::CONTROL | ModifiersState::SHIFT
        };
        app.hints_modifiers_changed();
        let due = app.hints_tick(Instant::now());
        assert!(
            due.is_some(),
            "a deadline wake is set while the key is held"
        );
        app.hints.hold_delay = Duration::ZERO;
        app.hints_tick(Instant::now());
        assert!(app.hints.hold.shown().is_some());
        app.dismiss_hints();
        assert!(app.hints.hold.shown().is_none());
        assert_eq!(app.hints_tick(Instant::now()), None, "idle again: no wake");
        // Another modifier is not "alone".
        app.modifiers |= ModifiersState::ALT;
        app.hints_modifiers_changed();
        assert_eq!(app.hints_tick(Instant::now()), None);
    }
}

#[cfg(test)]
#[test]
fn p08c_close_hint_requires_the_same_target_and_confirmation() {
    let mut app = App::with_runtime(None, crate::app::Runtime::new());
    app.focused = "focused".into();
    assert_eq!(app.header_control_chord("other", Command::ClosePane), None);
    for (params, expected) in [
        (json!({"pane":"other"}), Some("cmd+w")),
        (json!({"confirm":true}), Some("cmd+w")),
        (json!({"pane":"focused","confirm":false}), Some("cmd+u")),
        (json!({}), Some("cmd+u")),
    ] {
        app.user_bindings = vec![json!({
            "default":false, "action":"pane.close", "chord":"cmd+u", "params":params
        })];
        assert_eq!(
            app.effective_command_key(Command::ClosePane, true)
                .as_deref(),
            expected
        );
    }
    app.user_bindings = vec![json!({
        "default":false,"chord":"cmd+v","action":"pane.zoom_toggle"
    })];
    assert_ne!(
        app.effective_command_key(Command::ZoomPane, true)
            .as_deref(),
        Some("cmd+v")
    );
}

#[cfg(test)]
#[test]
fn p08c_arrange_starts_during_the_palette_closing_fade() {
    let mut app = App::with_runtime(None, crate::app::Runtime::new());
    app.overlay = Overlay::Palette;
    let start = Instant::now();
    app.popover_transition = Some((start, false));
    app.window_mode = true;
    app.arrange_input(start);
    assert_eq!(app.hints_tick(start), Some(start + ARRANGE_DELAY));
    app.overlay = Overlay::None;
    app.popover_transition = None;
    assert_eq!(app.hints_tick(start + ARRANGE_DELAY), None);
    assert!(app.arrange_hint());
}

#[cfg(test)]
#[test]
fn p08b_arrange_uses_one_idle_deadline() {
    let mut app = App::with_runtime(None, crate::app::Runtime::new());
    let start = Instant::now();
    app.window_mode = true;
    app.arrange_input(start);
    let fast = start + Duration::from_millis(499);
    assert_eq!(app.hints_tick(fast), Some(start + ARRANGE_DELAY));
    assert!(!app.arrange_hint());
    app.arrange_input(fast);
    assert_eq!(
        app.hints_tick(start + ARRANGE_DELAY),
        Some(fast + ARRANGE_DELAY)
    );
    assert!(!app.arrange_hint());
    app.force_dirty = false;
    assert_eq!(app.hints_tick(fast + ARRANGE_DELAY), None);
    assert!(app.arrange_hint() && app.force_dirty);
    app.force_dirty = false;
    assert_eq!(app.hints_tick(fast + ARRANGE_DELAY * 2), None);
    assert!(!app.force_dirty);
    app.window_mode = false;
    app.arrange_input(fast + ARRANGE_DELAY * 2);
    assert!(!app.arrange_hint() && app.force_dirty);
}
