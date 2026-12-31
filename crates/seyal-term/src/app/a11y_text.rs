//! The caret and selection of a focused text editor (a form field, the comment box, the sheet's
//! message), for assistive technology: one text run per line under its node, each with the
//! length of its characters.

use std::ops::Range;

use accesskit::{Node, NodeId, Role, TextPosition, TextSelection};
use unicode_segmentation::UnicodeSegmentation;

/// The longest text described this way; the field's value is spoken either way.
const MAX_BYTES: usize = 4096;

/// The character lengths of `line`: its grapheme clusters, or its code points where a cluster is
/// longer than a length can say.
fn lengths(line: &str) -> Vec<u8> {
    let mut out = Vec::new();
    for g in line.graphemes(true) {
        match u8::try_from(g.len()) {
            Ok(n) => out.push(n),
            Err(_) => out.extend(g.chars().map(|c| c.len_utf8() as u8)),
        }
    }
    out
}

/// The line and character of byte `at`.
fn position(lines: &[&str], ids: &[NodeId], at: usize) -> TextPosition {
    let mut start = 0;
    let mut i = 0;
    // A position after a line break belongs to the next line.
    while i + 1 < lines.len() && at >= start + lines[i].len() {
        start += lines[i].len();
        i += 1;
    }
    let mut bytes = 0;
    let character_index = lengths(lines[i])
        .into_iter()
        .take_while(|n| {
            bytes += usize::from(*n);
            start + bytes <= at
        })
        .count();
    TextPosition {
        node: ids[i],
        character_index,
    }
}

/// Puts the lines of `text` under `node` as text runs (with the ids `ids`) and marks the caret
/// at byte `caret`, or the `selected` bytes it is at one end of. A text that is shown to the reader changed (escaped characters)
/// or is very long is left as a value alone, since positions in it would be wrong.
pub(super) fn describe(
    node: &mut Node,
    text: &str,
    caret: usize,
    selected: Option<Range<usize>>,
    ids: &[NodeId],
    nodes: &mut Vec<(NodeId, Node)>,
) {
    if text.len() > MAX_BYTES || super::text_safe::needs_clean(&text.replace('\n', "")) {
        return;
    }
    let mut lines: Vec<&str> = text.split_inclusive('\n').collect();
    if lines.is_empty() || text.ends_with('\n') {
        lines.push("");
    }
    if lines.len() != ids.len() {
        return;
    }
    for (line, id) in lines.iter().zip(ids) {
        let mut run = Node::new(Role::TextRun);
        run.set_value(*line);
        run.set_character_lengths(lengths(line));
        nodes.push((*id, run));
    }
    node.set_children(ids.to_vec());
    let (anchor, focus) = match selected {
        Some(r) if r.start == caret => (r.end, r.start),
        Some(r) => (r.start, r.end),
        None => (caret, caret),
    };
    node.set_text_selection(TextSelection {
        anchor: position(&lines, ids, anchor),
        focus: position(&lines, ids, focus),
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::form::{Control, Field};

    fn say(node: &mut Node, field: &Field, ids: &[NodeId], nodes: &mut Vec<(NodeId, Node)>) {
        let (caret, selected) = (field.caret(), field.selection());
        describe(node, &field.text, caret, selected, ids, nodes);
    }

    #[test]
    fn lines_become_runs_and_the_selection_counts_characters() {
        let mut field = Field::new(
            "n",
            "Note",
            Control::Multiline {
                max_bytes: 100,
                rows: 3,
            },
        );
        field.text = "né\n\u{1f469}\u{200d}\u{1f469}x\n".into();
        field.select_all();
        let ids = [NodeId(1), NodeId(2), NodeId(3)];
        let mut node = Node::new(Role::TextInput);
        let mut nodes = Vec::new();
        say(&mut node, &field, &ids, &mut nodes);
        assert_eq!(nodes.len(), 3);
        assert_eq!(nodes[0].1.character_lengths(), &[1, 2, 1]);
        assert_eq!(nodes[1].1.character_lengths(), &[11, 1, 1]);
        assert_eq!(node.children(), &ids);
        let selection = node.text_selection().expect("a selection");
        assert_eq!(selection.anchor.node, NodeId(1));
        assert_eq!(selection.focus.node, NodeId(3));
        assert_eq!(selection.focus.character_index, 0);
        // A text the reader hears escaped keeps only its value.
        field.text = "a\u{202e}b".into();
        let mut node = Node::new(Role::TextInput);
        say(&mut node, &field, &ids[..1], &mut nodes);
        assert!(node.text_selection().is_none());
    }
}
