//! Finished commands in the window (P19): time, result, Copy Output, Run Again. The shell's own
//! reports are read through Core's typed actions `session.command_results` and
//! `session.copy_command`; the window keeps no copy of any command text or output except what it
//! puts on the clipboard or in the prompt line on request.
//!
//! The buttons show only while the pointer is on a command or it is chosen with the keys
//! (`Command::PreviousPrompt`, `NextPrompt`), and only on cells that hold no text (`command_place`).

use super::*;
use super::command_results_draw::ROWS;
use std::collections::HashMap;

/// What a copy takes from a command.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Part {
    Output,
    Command,
    Both,
}

impl Part {
    fn wire(self) -> &'static str {
        match self {
            Part::Output => "output",
            Part::Command => "command",
            Part::Both => "both",
        }
    }
    pub(super) fn title(self) -> &'static str {
        match self {
            Part::Output => "Output",
            Part::Command => "Command",
            Part::Both => "Command and Output",
        }
    }
}

/// One finished command, as `session.command_results` lists it.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Item {
    pub id: u64,
    pub exit: i32,
    pub elapsed_ms: u64,
    pub first_row: Option<i64>,
    pub command_row: Option<i64>,
    pub last_row: i64,
    pub output_lines: usize,
    pub command_lines: Option<usize>,
}

impl Item {
    pub(super) fn parse(v: &Value) -> Option<Self> {
        let row = |key: &str| v[key].as_i64();
        Some(Self {
            id: v["id"].as_u64()?,
            exit: i32::try_from(v["exit"].as_i64()?).ok()?,
            elapsed_ms: v["elapsed_ms"].as_u64().unwrap_or(0),
            first_row: row("first_row"),
            command_row: row("command_row"),
            last_row: row("last_row")?,
            output_lines: v["output_lines"].as_u64().unwrap_or(0) as usize,
            command_lines: v["command_lines"].as_u64().map(|n| n as usize),
        })
    }

    /// (first, command, last) rows of the command in the view whose top row is `top`.
    pub(super) fn rows(&self, top: i64) -> (i64, i64, i64) {
        let first = self.first_row.or(self.command_row).unwrap_or(self.last_row);
        let command = self.command_row.unwrap_or(first);
        (first - top, command - top, self.last_row - top)
    }

    pub(super) fn lines(&self, part: Part) -> Option<usize> {
        match part {
            Part::Output => Some(self.output_lines),
            Part::Command => self.command_lines,
            Part::Both => self.command_lines.map(|c| c + self.output_lines),
        }
    }
}

/// What a copy brought back.
#[derive(Debug)]
pub(super) struct Copied {
    pub text: String,
    pub lines: usize,
    pub beginning_gone: bool,
    /// The command the lines belong to, for the notice (one line, bounded).
    pub command: Option<String>,
}

/// The open Copy Output dropdown.
pub(super) struct Menu {
    pub pane: String,
    pub id: u64,
    pub selected: usize,
}

#[derive(Default)]
pub(super) struct State {
    pub(super) cache: HashMap<String, (CacheKey, Vec<Item>)>,
    pub(super) refresh: super::command_results_sync::Refresh,
    pub hover: Option<(String, u64)>,
    pub chosen: Option<(String, u64)>,
    /// `commands_finished` of the session when `chosen` was set: a newer command ends the choice.
    pub chosen_at: u64,
    pub menu: Option<Menu>,
    /// The Open Output view while it is up (`output_view`).
    pub output: Option<super::output_view::OutputView>,
    /// The command the right-click menu was opened on: session and id, kept until it is used.
    pub menu_pick: Option<(String, u64)>,
    /// What the accessibility tree says about the strip now (set when it is drawn).
    pub a11y: Option<super::command_results_a11y::Shown>,
}

/// What moves a session's finished commands: finished count, history, columns, rows.
/// The last is whether the shell is at its prompt line (no command is running).
pub(super) type CacheKey = (u64, u64, u16, u16, u64, bool);

/// A command the window is showing buttons for.
pub(super) struct Target {
    pub view: PaneView,
    pub geo: PaneGeometry,
    pub screen: Arc<Screen>,
    pub item: Item,
}

/// Moves whenever a prompt mark appears, goes or moves (Ctrl+L, clear, a command starting), which
/// the finished count and the history do not always show.
fn marks_key(screen: &Screen) -> u64 {
    screen.marks.iter().fold(screen.marks.len() as u64, |h, m| {
        h.wrapping_mul(1_000_003)
            .wrapping_add(u64::from(m.row) << 8 | u64::from(m.exit.is_some()))
    })
}

pub(super) fn cache_key(screen: &Screen) -> CacheKey {
    (
        screen.commands_finished,
        screen.scroll.history,
        screen.cols,
        screen.rows.len() as u16,
        marks_key(screen),
        screen.input_start.is_some(),
    )
}

pub(super) fn viewport_top(screen: &Screen) -> i64 {
    screen
        .scroll
        .history
        .saturating_sub(screen.scroll.offset)
        .min(i64::MAX as u64) as i64
}

impl App {
    /// Whether this pane's commands get buttons and keys: a shell that reports its commands, on its
    /// own screen. A full-screen program, an agent's screen and a shell that says nothing get none.
    pub(super) fn command_pane_ok(&self, pane: &str, screen: &Screen) -> bool {
        !screen.alt_screen
            && !screen.mouse
            && (screen.commands_finished > 0 || !screen.marks.is_empty())
            && !self
                .panels
                .pane_metadata(pane)
                .is_some_and(|row| row.agent.is_some())
    }

    fn command_target_of(&mut self, session: &str, id: u64) -> Option<Target> {
        let view = self.views.iter().find(|v| v.session == session)?.clone();
        let (screen, _) = self.rt.screen(session)?;
        if !self.command_pane_ok(&view.pane, &screen) {
            return None;
        }
        let item = self
            .command_items(session, &screen)
            .into_iter()
            .find(|i| i.id == id)?;
        let geo = self.geometry().view(&view);
        Some(Target {
            view,
            geo,
            screen,
            item,
        })
    }

    /// The command under the pointer, if the pointer is on a command of a pane that reports them.
    pub(super) fn command_under_pointer(&mut self) -> Option<Target> {
        if self.mouse_drag.is_some() || self.selecting.is_some() || self.pane_drag.is_some() {
            return None;
        }
        let point = self.logical_pointer();
        // The buttons of the command shown stay while the pointer is on them.
        if let Some((session, id)) = self.commands.hover.clone()
            && let Some(target) = self.command_target_of(&session, id)
            && super::command_results_draw::lay_out(self, &target)
                .is_some_and(|laid| contains(laid.rect, point))
        {
            return Some(target);
        }
        let (view, geo, point) = self.pane_at(point).map(|(v, g, p)| (v.clone(), g, p))?;
        if !contains(geo.content, point) {
            return None;
        }
        let (_, row) = self.geometry().terminal_cell(&geo, point);
        let (screen, _) = self.rt.screen(&view.session)?;
        if !self.command_pane_ok(&view.pane, &screen) {
            return None;
        }
        let top = viewport_top(&screen);
        let item = self
            .command_items(&view.session, &screen)
            .into_iter()
            .find(|item| {
                let (first, _, last) = item.rows(top);
                (first..=last).contains(&i64::from(row))
            })?;
        Some(Target {
            view,
            geo,
            screen,
            item,
        })
    }

    /// What the window shows buttons for now: the open menu's command, else the one under the
    /// pointer, else the one chosen with the keys.
    pub(super) fn command_target(&mut self) -> Option<Target> {
        if self.overlay != Overlay::None || self.cx_open() {
            self.commands.menu = None;
            return None;
        }
        self.close_stale_menu();
        if let Some(menu) = &self.commands.menu {
            let session = self
                .views
                .iter()
                .find(|v| v.pane == menu.pane)?
                .session
                .clone();
            let id = menu.id;
            let target = self.command_target_of(&session, id);
            // Nowhere to draw the dropdown's buttons now: it closes, and takes no key or click.
            if target
                .as_ref()
                .is_none_or(|t| super::command_results_draw::lay_out(self, t).is_none())
            {
                self.commands.menu = None;
                self.force_dirty = true;
                return None;
            }
            return target;
        }
        if let Some(target) = self.command_under_pointer() {
            return Some(target);
        }
        let (session, id) = self.chosen_now()?;
        self.command_target_of(&session, id)
    }

    /// An open dropdown whose command is gone, or whose pane no longer shows buttons, closes.
    fn close_stale_menu(&mut self) {
        let Some((pane, id)) = self.commands.menu.as_ref().map(|m| (m.pane.clone(), m.id)) else {
            return;
        };
        let alive = self
            .views
            .iter()
            .find(|v| v.pane == pane)
            .map(|v| v.session.clone())
            .is_some_and(|session| self.command_target_of(&session, id).is_some());
        if !alive {
            self.commands.menu = None;
            self.force_dirty = true;
        }
    }

    /// The pointer moved: draw again only when the command it is on changed.
    pub(super) fn command_hover_moved(&mut self) {
        let target = self.command_under_pointer();
        let words = target.as_ref().map(super::command_results_draw::spoken);
        let now = target.map(|t| (t.view.session, t.item.id));
        if self.commands.menu.is_some() {
            self.command_menu_hover();
        }
        if now != self.commands.hover {
            self.commands.hover = now;
            if let Some(words) = words {
                self.announce(words);
            }
            self.force_dirty = true;
            self.sync();
        }
    }

    /// Pressing a button of the command shown, or the dropdown. True when the press was used.
    pub(super) fn command_press(&mut self) -> bool {
        if self.overlay != Overlay::None || self.cx_open() {
            self.commands.menu = None;
            return false;
        }
        self.close_stale_menu();
        let point = self.logical_pointer();
        if self.commands.menu.is_some() {
            let hit = self
                .command_target()
                .and_then(|t| super::command_results_draw::menu_hit(self, &t, point));
            let Some(menu) = self.commands.menu.take() else {
                return false;
            };
            self.force_dirty = true;
            if let Some(row) = hit.flatten() {
                self.menu_chosen(&menu, row);
            }
            self.sync();
            return true;
        }
        let Some(target) = self
            .command_under_pointer()
            .filter(|_| self.overlay == Overlay::None)
        else {
            return false;
        };
        let Some(laid) = super::command_results_draw::lay_out(self, &target) else {
            return false;
        };
        let (session, id) = (target.view.session.clone(), target.item.id);
        if contains(laid.copy, point) {
            self.copy_part(&session, Some(id), Part::Output);
        } else if contains(laid.arrow, point) {
            self.commands.menu = Some(Menu {
                pane: target.view.pane.clone(),
                id,
                selected: 0,
            });
        } else if contains(laid.again, point) {
            self.run_again(&target.view.pane, &session, id);
        } else if laid.open.is_some_and(|r| contains(r, point)) {
            self.open_output(&session, &target.item);
        } else {
            return false;
        }
        self.force_dirty = true;
        self.sync();
        true
    }

    /// A row of the dropdown was chosen: one of the copies, or Open Output.
    pub(super) fn menu_chosen(&mut self, menu: &Menu, row: usize) {
        let Some(session) = self
            .views
            .iter()
            .find(|v| v.pane == menu.pane)
            .map(|v| v.session.clone())
        else {
            return;
        };
        if let Some(part) = PARTS.get(row) {
            self.copy_part(&session, Some(menu.id), *part);
        } else {
            self.open_command(&session, menu.id);
        }
    }

    fn command_menu_hover(&mut self) {
        let point = self.logical_pointer();
        let Some(target) = self.command_target() else {
            return;
        };
        if let Some(Some(row)) = super::command_results_draw::menu_hit(self, &target, point)
            && let Some(menu) = &mut self.commands.menu
        {
            menu.selected = row;
        }
    }

    /// Keys while the dropdown is open. True when the key was used.
    pub(super) fn command_menu_key(&mut self, key: &WinitKey) -> bool {
        if self.overlay != Overlay::None || self.cx_open() {
            self.commands.menu = None;
            return false;
        }
        self.close_stale_menu();
        let Some(menu) = &mut self.commands.menu else {
            return false;
        };
        match key {
            WinitKey::Named(
                NamedKey::Shift
                | NamedKey::Control
                | NamedKey::Alt
                | NamedKey::Super
                | NamedKey::Meta,
            ) => return true,
            WinitKey::Named(NamedKey::ArrowDown) => menu.selected = (menu.selected + 1) % ROWS,
            WinitKey::Named(NamedKey::ArrowUp) => menu.selected = (menu.selected + ROWS - 1) % ROWS,
            WinitKey::Named(NamedKey::Enter) => {
                let (chosen, row) = (std::mem::take(&mut menu.pane), menu.selected);
                let menu = Menu {
                    pane: chosen,
                    id: menu.id,
                    selected: row,
                };
                self.commands.menu = None;
                self.menu_chosen(&menu, row);
            }
            _ => self.commands.menu = None,
        }
        self.force_dirty = true;
        self.sync();
        true
    }

    /// A prompt jump just moved `session`'s view: the command whose prompt is at its top is the
    /// chosen one.
    pub(super) fn command_jumped(&mut self, session: &str) {
        self.commands.chosen = None;
        if let Some((screen, _)) = self.rt.screen(session) {
            let top = viewport_top(&screen);
            if let Some(item) = self
                .command_items_now(session, &screen)
                .into_iter()
                .find(|i| i.rows(top).0 == 0)
            {
                self.commands.chosen = Some((session.to_owned(), item.id));
                self.commands.chosen_at = screen.commands_finished;
            }
        }
        self.force_dirty = true;
    }

    /// The command chosen with the keys while the choice still holds: a newer command ended, or
    /// the view is back at the live bottom (typing goes there too), and it is forgotten.
    fn chosen_now(&mut self) -> Option<(String, u64)> {
        let (session, id) = self.commands.chosen.clone()?;
        let still = self.rt.screen(&session).is_some_and(|(screen, _)| {
            screen.commands_finished == self.commands.chosen_at && screen.scroll.offset > 0
        });
        if !still {
            self.commands.chosen = None;
            self.force_dirty = true;
            return None;
        }
        Some((session, id))
    }

    /// The command the keys mean in the focused pane: the chosen one, else the newest.
    pub(super) fn command_for_keys(&mut self) -> Option<(String, u64)> {
        let session = self.active_session()?.to_owned();
        let (screen, _) = self.rt.screen(&session)?;
        let pane = self.focused.clone();
        if !self.command_pane_ok(&pane, &screen) {
            return None;
        }
        let items = self.command_items_now(&session, &screen);
        if let Some((s, id)) = self.chosen_now()
            && s == session
            && items.iter().any(|i| i.id == id)
        {
            return Some((session, id));
        }
        items.first().map(|i| (session.clone(), i.id))
    }

    /// Shift-Cmd-C (no selected text) and Option-Shift-Cmd-C. True when the key was used.
    pub(super) fn command_copy_key(&mut self, copy: keys::window::CommandCopy) -> bool {
        use keys::window::CommandCopy;
        if self.composer_focused() || self.cx_open() {
            return false;
        }
        if copy == CommandCopy::Output && self.has_terminal_selection() {
            return false;
        }
        match self.command_for_keys() {
            Some((session, id)) => {
                let part = if copy == CommandCopy::Both {
                    Part::Both
                } else {
                    Part::Output
                };
                self.copy_part(&session, Some(id), part);
                true
            }
            None => false,
        }
    }

    /// The menu bar's Copy Command Output and Copy Command and Output.
    #[cfg(target_os = "macos")]
    pub(super) fn copy_chosen_command(&mut self, part: Part) {
        match self.command_for_keys() {
            Some((session, id)) => self.copy_part(&session, Some(id), part),
            None => {
                self.confirm("No command here reported its result, so there is nothing to copy")
            }
        }
    }

    fn has_terminal_selection(&mut self) -> bool {
        let Some(session) = self.active_session().map(str::to_owned) else {
            return false;
        };
        self.call("session.selection", json!({"session":session}))["text"]
            .as_str()
            .is_some_and(|t| !t.is_empty())
    }

    /// Reads all of one part of a command from Core, page by page.
    pub(super) fn read_command(
        &mut self,
        session: &str,
        id: Option<u64>,
        part: Part,
    ) -> Result<Copied, seyal_protocol::ErrorBody> {
        read_all(&mut |m, p| self.rt.call(m, p), session, id, part)
    }

    /// Puts one part of a command on the clipboard and says what was copied.
    pub(super) fn copy_part(&mut self, session: &str, id: Option<u64>, part: Part) {
        match self.read_command(session, id, part) {
            Ok(mut copied) => {
                let what = part.title();
                if part != Part::Command
                    && let Some(id) = id
                    && let Ok(c) = self.read_command(session, Some(id), Part::Command)
                {
                    copied.command = c
                        .text
                        .lines()
                        .next()
                        .map(|l| crate::app::panels::plain(l.trim(), 48))
                        .filter(|l| !l.is_empty());
                }
                if self.copy_text(&mut crate::clipboard::RealClipboard, what, &copied.text) {
                    self.confirm(copied_notice(what, &copied));
                }
            }
            Err(_) => self.failed(
                "Couldn\u{2019}t copy",
                "That command\u{2019}s text or output is no longer kept",
            ),
        }
    }

    /// Puts the command's text in the prompt line of the same pane, without Return. The text goes
    /// through the same check as any paste, so a protected or remote shell asks first.
    pub(super) fn run_again(&mut self, pane: &str, session: &str, id: u64) {
        let text = match self.read_command(session, Some(id), Part::Command) {
            Ok(c) if !c.text.trim().is_empty() => c.text,
            _ => {
                return self.failed(
                    "Couldn\u{2019}t run again",
                    "The shell did not report this command\u{2019}s text",
                );
            }
        };
        let text = text.trim_end_matches(['\n', '\r']).to_owned();
        if self.focused != pane {
            self.terminal_input("pane.focus", json!({"pane":pane}));
            self.focused = pane.to_owned();
        }
        let result = seyal_client::bulk::paste(
            &mut |method, params| self.rt.call(method, params),
            session,
            &text,
            false,
        );
        self.finish_paste(session.to_owned(), Some(text), result);
    }
}

/// The one read of a command's text: Copy Output, Run Again and Open Output all use it. `call`
/// is the window's own or a worker's.
pub(super) fn read_all(
    call: &mut dyn FnMut(&str, Value) -> backend::CallResult,
    session: &str,
    id: Option<u64>,
    part: Part,
) -> Result<Copied, seyal_protocol::ErrorBody> {
    let mut params = json!({"session":session,"part":part.wire()});
    if let Some(id) = id {
        params["id"] = json!(id);
    }
    let mut joined = String::new();
    let mut first: Option<Value> = None;
    loop {
        let reply = call("session.copy_command", params.clone())?;
        joined += reply["text"].as_str().unwrap_or("");
        let next = reply["next_offset"].as_u64();
        first.get_or_insert_with(|| reply.clone());
        let Some(offset) = next else { break };
        params["id"] = reply["result"]["id"].clone();
        params["offset"] = json!(offset);
        params["revision"] = reply["revision"].clone();
    }
    let first = first.unwrap_or(Value::Null);
    Ok(Copied {
        lines: first["lines"].as_u64().unwrap_or(0) as usize,
        beginning_gone: first["beginning_gone"].as_bool().unwrap_or(false),
        text: joined,
        command: None,
    })
}

pub(super) const PARTS: [Part; 3] = [Part::Output, Part::Command, Part::Both];

fn lines_word(n: usize) -> String {
    if n == 1 {
        "1 line".into()
    } else {
        format!("{n} lines")
    }
}

/// The words after a copy. A result whose beginning was no longer kept says so.
pub(super) fn copied_notice(what: &str, copied: &Copied) -> String {
    let mut base = format!("Copied {what}, {}", lines_word(copied.lines));
    if let Some(command) = &copied.command {
        base += &format!(" of {command}");
    }
    if copied.beginning_gone {
        format!(
            "{base}. The beginning is gone: Seyal keeps only the latest output \
             (Settings, term.scrollback_bytes)"
        )
    } else {
        base
    }
}

/// "0.9 s", "38 s", "2 min 5 s", with ", failed" after a non-zero exit.
pub(super) fn time_text(elapsed_ms: u64, exit: i32) -> String {
    let secs = elapsed_ms / 1000;
    let mut words = if elapsed_ms < 100 {
        "under 0.1 s".to_owned()
    } else if elapsed_ms < 10_000 {
        format!("{:.1} s", elapsed_ms as f64 / 1000.0)
    } else if secs < 60 {
        format!("{secs} s")
    } else {
        format!("{} min {} s", secs / 60, secs % 60)
    };
    if exit != 0 {
        words += ", failed";
    }
    words
}

pub(super) fn lines_label(n: Option<usize>) -> String {
    n.map_or_else(|| "not reported".into(), lines_word)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn time_and_result_words() {
        assert_eq!(time_text(40, 0), "under 0.1 s");
        assert_eq!(time_text(900, 0), "0.9 s");
        assert_eq!(time_text(38_400, 0), "38 s");
        assert_eq!(time_text(125_000, 1), "2 min 5 s, failed");
    }

    #[test]
    fn a_cut_beginning_is_named_in_the_notice() {
        let c = Copied {
            text: String::new(),
            lines: 1,
            beginning_gone: false,
            command: None,
        };
        assert_eq!(copied_notice("Output", &c), "Copied Output, 1 line");
        let named = Copied {
            command: Some("npm run build".into()),
            text: String::new(),
            ..c
        };
        assert_eq!(
            copied_notice("Output", &named),
            "Copied Output, 1 line of npm run build"
        );
        let c = named;
        let c = Copied {
            lines: 8000,
            beginning_gone: true,
            ..c
        };
        let words = copied_notice("Output", &c);
        assert!(words.contains("8000 lines") && words.contains("beginning is gone"));
    }

    #[test]
    fn rows_map_to_the_view() {
        let item = Item {
            id: 1,
            exit: 0,
            elapsed_ms: 0,
            first_row: Some(10),
            command_row: Some(11),
            last_row: 15,
            output_lines: 4,
            command_lines: Some(1),
        };
        assert_eq!(item.rows(8), (2, 3, 7));
        assert_eq!(item.lines(Part::Both), Some(5));
    }
}
