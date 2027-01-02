use accesskit::{Node, NodeId, Role, TreeUpdate};

use super::accessibility::{A11Y_CONFIRM_BODY, A11Y_SETTINGS_FIRST};
use super::{App, Overlay, a11y_text, accessibility::safe_text};

const PALETTE_INPUT: NodeId = NodeId(2);
const RENAME_INPUT: NodeId = NodeId(12);
const CONFIRM_INPUT: NodeId = NodeId(A11Y_CONFIRM_BODY + 101);
const FIND_INPUT: NodeId = NodeId(0x7D00_4000);
const LAYOUT_INPUT: NodeId = NodeId(0x7D00_4100);
const LINE_RUN_BASE: u64 = 1 << 60;

impl App {
    pub(super) fn describe_focused_line(&self, tree: &mut TreeUpdate) {
        let line = match self.overlay {
            Overlay::Palette if matches!(tree.focus, PALETTE_INPUT | RENAME_INPUT) => {
                self.query_line(true)
            }
            Overlay::Confirm if tree.focus == CONFIRM_INPUT => {
                let Some(typed) = self
                    .confirm
                    .as_ref()
                    .and_then(|card| card.rich.as_ref()?.typed.as_ref())
                else {
                    return;
                };
                typed.line("")
            }
            Overlay::Settings if tree.focus.0 >= A11Y_SETTINGS_FIRST => {
                let Some(line) = self
                    .settings_sheet
                    .as_ref()
                    .and_then(|sheet| sheet.focused_line())
                else {
                    return;
                };
                line
            }
            Overlay::ChooseLayout => {
                let Some(line) = self.layout_picker_editable_line() else {
                    return;
                };
                if let Some((_, root)) = tree.nodes.iter_mut().find(|(id, _)| *id == NodeId(0)) {
                    let mut children = root.children().to_vec();
                    children.push(LAYOUT_INPUT);
                    root.set_children(children);
                }
                let mut field = Node::new(Role::TextInput);
                field.set_label("Layout name");
                if let Some(([x, y, w, h], _)) = self.chrome.field_hit {
                    let px = |v: f32| f64::from(v * self.scale);
                    field.set_bounds(accesskit::Rect::new(px(x), px(y), px(x + w), px(y + h)));
                }
                tree.focus = LAYOUT_INPUT;
                tree.nodes.push((LAYOUT_INPUT, field));
                line
            }
            Overlay::Find => {
                let Some(find) = &self.find else {
                    return;
                };
                if let Some((_, root)) = tree.nodes.iter_mut().find(|(id, _)| *id == NodeId(0)) {
                    let mut children = root.children().to_vec();
                    children.push(FIND_INPUT);
                    root.set_children(children);
                }
                let mut field = Node::new(Role::TextInput);
                field.set_label("Find in terminal");
                if let Some(([x, y, w, h], _)) = self.chrome.field_hit {
                    let px = |v: f32| f64::from(v * self.scale);
                    field.set_bounds(accesskit::Rect::new(px(x), px(y), px(x + w), px(y + h)));
                }
                tree.focus = FIND_INPUT;
                tree.nodes.push((FIND_INPUT, field));
                find.query.line("")
            }
            _ => return,
        };
        let Some((_, node)) = tree
            .nodes
            .iter_mut()
            .find(|(id, node)| *id == tree.focus && node.role() == Role::TextInput)
        else {
            return;
        };
        node.set_value(safe_text(line.text, 4096));
        // Key the run under its field so AccessKit never sees a child move between parents.
        let run = NodeId(LINE_RUN_BASE + tree.focus.0);
        let mut runs = Vec::new();
        a11y_text::describe(
            node,
            line.text,
            line.edit.caret(line.text),
            line.edit.selection(line.text),
            &[run],
            &mut runs,
        );
        tree.nodes.extend(runs);
    }
}
