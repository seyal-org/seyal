use super::*;

#[allow(clippy::too_many_arguments)]
pub(super) fn add_panes(
    ids: &mut AccessibilityIds,
    panes: &[AccessiblePane],
    focused: &str,
    scale: f32,
    command_chord: &dyn Fn(crate::app::keys::Command) -> Option<String>,
    nodes: &mut Vec<(NodeId, Node)>,
    children: &mut Vec<NodeId>,
    focus: &mut NodeId,
) {
    // IDs cannot migrate between parents when resize adds terminal rows.
    ids.panes
        .retain(|id, _| panes.iter().any(|pane| &pane.id == id));
    for AccessiblePane {
        id: name,
        screen,
        header,
        pop_out,
        zoomed,
        title,
        tab,
        process_description,
        pager,
        place_menu,
    } in panes
    {
        let base = ids.pane_base(name);
        let pane_id = NodeId::from(base);
        children.push(pane_id);
        let mut pane = Node::new(Role::Pane);
        pane.set_label(format!("Terminal pane {}", safe_text(name, 64)));
        // Where it is and what state it is in, as words.
        let mut state = vec![
            format!("Title {}", safe_text(title, 120)),
            format!("In tab {}", safe_text(tab, 120)),
            if name == focused {
                "Focused"
            } else {
                "Not focused"
            }
            .to_owned(),
        ];
        if *zoomed {
            state.push("Zoomed".to_owned());
        }
        if *pop_out == Some(true) {
            state.push("Floating above the tiles".to_owned());
        }
        if let Some(process) = process_description {
            state.push(safe_text(process, 160));
        }
        pane.set_description(state.join(". "));
        let row_ids: Vec<_> = (0..screen.rows.len())
            .map(|row| NodeId::from(base + 1 + row as u64))
            .collect();
        let mut pane_children = Vec::new();
        let mut controls = Vec::new();
        for ([x, y, w, h], control) in chrome::header_buttons(*header, pop_out.is_some()) {
            let id = NodeId(base + PANE_CONTROL_ID_OFFSET + control as u64);
            let mut button = Node::new(Role::Button);
            button.set_label(control.label_for(*zoomed, *pop_out == Some(true)));
            let chord = command_chord(control.command());
            if name == focused {
                if let Some(key) = chord {
                    button.set_keyboard_shortcut(key);
                }
            } else {
                button.set_description(match chord {
                    Some(key) => format!("Focus this pane first, then press {key}."),
                    None => "Focus this pane first to use its keyboard commands.".to_owned(),
                });
            }
            button.add_action(Action::Click);
            let px = |coord: f32| f64::from(coord * scale);
            button.set_bounds(accesskit::Rect::new(px(x), px(y), px(x + w), px(y + h)));
            pane_children.push(id);
            controls.push((id, button));
        }
        if let Some(arrows) = pager {
            for (rect, offset, label) in [
                (arrows[0], PAGER_PREVIOUS, "Show previous agent"),
                (arrows[1], PAGER_NEXT, "Show next agent"),
            ] {
                let id = NodeId(base + PANE_CONTROL_ID_OFFSET + offset);
                let mut button = Node::new(Role::Button);
                button.set_label(label);
                button.add_action(Action::Click);
                let [x, y, w, h] = rect;
                let px = |coord: f32| f64::from(coord * scale);
                button.set_bounds(accesskit::Rect::new(px(x), px(y), px(x + w), px(y + h)));
                pane_children.push(id);
                controls.push((id, button));
            }
        }
        if *place_menu {
            let id = NodeId(base + PANE_PLACE_ID_OFFSET);
            let mut button = Node::new(Role::Button);
            button.set_label("Change cluster or namespace");
            button.set_description("Opens a menu to move this pane to another cluster or namespace. Other panes and your kubeconfig do not change.");
            button.add_action(Action::Click);
            let [x, y, w, h] = *header;
            let px = |coord: f32| f64::from(coord * scale);
            button.set_bounds(accesskit::Rect::new(px(x), px(y), px(x + w), px(y + h)));
            pane_children.push(id);
            controls.push((id, button));
        }
        pane_children.extend(row_ids.iter().copied());
        pane.set_children(pane_children);
        nodes.push((pane_id, pane));
        nodes.extend(controls);
        for (row_index, (row, row_id)) in screen.rows.iter().zip(row_ids).enumerate() {
            let mut text = String::new();
            for cell in row {
                text.push_str(if cell.text.is_empty() {
                    " "
                } else {
                    &cell.text
                });
            }
            let visible_text = safe_text(text.trim_end(), usize::MAX);
            let mut run = Node::new(Role::TextRun);
            run.set_value(visible_text.clone());
            if name == focused
                && let Some(cursor) = screen.cursor
                && cursor.y as usize == row_index
            {
                let position = TextPosition {
                    node: row_id,
                    // Counted in the text the reader gets, where an escaped character is longer.
                    character_index: text_index_at_cell(row, cursor.x as usize)
                        .min(visible_text.chars().count()),
                };
                run.set_text_selection(TextSelection {
                    anchor: position,
                    focus: position,
                });
            }
            nodes.push((row_id, run));
        }
        if name == focused {
            *focus = pane_id;
        }
    }
}
