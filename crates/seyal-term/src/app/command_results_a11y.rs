//! The strip of a finished command as a screen reader meets it: a group named with the time and
//! result, and Copy Output, its options, Run Again, and (while it is open) the dropdown's rows as
//! buttons with the same names and the same press action as the mouse.

use super::command_results::{Item, Menu, PARTS, Part, Target, lines_label, time_text};
use super::command_results_draw::chord;
use super::*;

pub(super) const A11Y_COMMANDS: u64 = 0x7803_0000;
const COPY: u64 = 1;
const OPTIONS: u64 = 2;
const AGAIN: u64 = 3;
const FIRST_PART: u64 = 4;
const OPEN: u64 = 12;

pub(super) fn owns(id: u64) -> bool {
    (A11Y_COMMANDS..A11Y_COMMANDS + 16).contains(&id)
}

/// What the tree shows while the strip is on a command.
pub(super) struct Shown {
    pub pane: String,
    pub session: String,
    pub id: u64,
    pub item: Item,
    pub label: String,
    pub rows: Vec<(u64, String, bool)>,
}

pub(super) fn shown(app: &App, target: &Target) -> Shown {
    let item = &target.item;
    let mut rows = vec![
        (
            A11Y_COMMANDS + COPY,
            format!(
                "Copy Output, {}. Shortcut {}",
                lines_label(item.lines(Part::Output)),
                chord(Part::Output)
            ),
            false,
        ),
        (
            A11Y_COMMANDS + OPTIONS,
            "Copy Output options: Output, Command, Command and Output".to_owned(),
            false,
        ),
        (
            A11Y_COMMANDS + AGAIN,
            "Run Again. Puts the command in the prompt line and does not press Return".to_owned(),
            false,
        ),
        (
            A11Y_COMMANDS + OPEN,
            format!(
                "Open Output, {}. Shows the whole output in a read-only view",
                lines_label(item.lines(Part::Output))
            ),
            false,
        ),
    ];
    if let Some(Menu { id, selected, .. }) = &app.commands.menu
        && *id == item.id
    {
        for (i, part) in PARTS.iter().enumerate() {
            let keys = chord(*part);
            rows.push((
                A11Y_COMMANDS + FIRST_PART + i as u64,
                format!(
                    "{}, {}{}{}",
                    part.title(),
                    lines_label(item.lines(*part)),
                    if keys.is_empty() { "" } else { ". Shortcut " },
                    keys
                ),
                i == *selected,
            ));
        }
        rows.push((
            A11Y_COMMANDS + FIRST_PART + 3,
            format!("Open Output, {}", lines_label(Some(item.output_lines))),
            *selected == PARTS.len(),
        ));
    }
    Shown {
        pane: target.view.pane.clone(),
        session: target.view.session.clone(),
        id: item.id,
        item: item.clone(),
        label: format!(
            "Command finished, {}",
            time_text(item.elapsed_ms, item.exit)
        ),
        rows,
    }
}

impl App {
    /// A press on one of the strip's nodes. True when the node was one of them.
    pub(super) fn command_a11y_click(&mut self, node: accesskit::NodeId) -> bool {
        if !owns(node.0) {
            return false;
        }
        let Some((pane, session, id)) = self
            .commands
            .a11y
            .as_ref()
            .map(|s| (s.pane.clone(), s.session.clone(), s.id))
        else {
            return true;
        };
        match node.0 - A11Y_COMMANDS {
            COPY => self.copy_part(&session, Some(id), Part::Output),
            OPTIONS => {
                self.commands.menu = Some(Menu {
                    pane,
                    id,
                    selected: 0,
                });
            }
            AGAIN => self.run_again(&pane, &session, id),
            OPEN => {
                if let Some(item) = self.commands.a11y.as_ref().map(|s| s.item.clone()) {
                    self.open_output(&session, &item);
                }
            }
            n if n == FIRST_PART + 3 => {
                self.commands.menu = None;
                if let Some(item) = self.commands.a11y.as_ref().map(|s| s.item.clone()) {
                    self.open_output(&session, &item);
                }
            }
            n if (FIRST_PART..FIRST_PART + 3).contains(&n) => {
                self.commands.menu = None;
                self.copy_part(&session, Some(id), PARTS[(n - FIRST_PART) as usize]);
            }
            _ => {}
        }
        self.force_dirty = true;
        self.sync();
        true
    }
}
