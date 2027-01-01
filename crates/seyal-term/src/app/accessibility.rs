use super::request_layout::{Control, ControlKind, Target};
use super::*;
use accesskit::Toggled;
use seyal_protocol::limits::SETTING_TEXT_BYTES;

pub(super) struct AccessiblePane {
    pub(super) id: String,
    pub(super) screen: Arc<Screen>,
    pub(super) header: Rect,
    /// Whether Pop Out is offered (more than one pane in the tab), and if so whether the pane
    /// floats now.
    pub(super) pop_out: Option<bool>,
    pub(super) zoomed: bool,
    /// What the pane is called to a reader (already plain text; escaped again on the way out).
    pub(super) title: String,
    /// The title of the tab holding the pane.
    pub(super) tab: String,
    pub(super) process_description: Option<String>,
}
/// The side panels and the tab strip, as a screen reader sees them.
#[derive(Clone, Copy)]
pub(super) struct AccessibleLists<'a> {
    pub(super) panels: &'a [panels::AccessiblePanel],
    pub(super) tabs: &'a [AccessibleTab],
}
/// A tab as a screen reader sees it.
pub(super) struct AccessibleTab {
    /// The tab's id: the node is keyed on it, so reordering or closing another tab keeps focus.
    pub(super) key: String,
    pub(super) label: String,
    pub(super) selected: bool,
    pub(super) status: Option<String>,
}
/// Node ids of the tab strip (below the pane id range, clear of the panels' ranges).
pub(super) const A11Y_TABS: u64 = 0x7000_C000;
/// The lead, rows, warning and typed field of a confirmation card.
pub(super) const A11Y_CONFIRM_BODY: u64 = 0x7400_0000;
/// The pop-up list and its rows.
pub(super) const A11Y_POPUPS: u64 = 0x7500_0000;
/// The inbox's rows and their buttons: four ids for each entry, the row then its buttons.
pub(super) const A11Y_INBOX: u64 = 0x7700_0000;
/// The parts of the request card and of the paste prompt.
pub(super) const A11Y_CARD: u64 = 0x7600_0000;
const MAX_TABS: usize = 0x3fff;

// The navigation list has its own range below the pane IDs (which start at 1 << 32).
const A11Y_ACTIVITY: u64 = 0x7900_0000;
const A11Y_ACTIVITY_TARGETS: u64 = A11Y_ACTIVITY + 0x1000;
/// Run controls have their own range below the pane IDs.
const A11Y_RUN_CONTROLS: u64 = 0x7e00_0000;
pub(super) const A11Y_NAVIGATION: u64 = 0x7100_0000;
pub(super) const A11Y_SIDEBAR_MENU_FIRST: u64 = 0x7001_0001;
/// Node ids of the palette's form.
pub(super) const A11Y_FORM: u64 = 0x7200_0000;
pub(super) const A11Y_RENAME_CANCEL: NodeId = NodeId(13);
pub(super) const A11Y_RENAME_ACCEPT: NodeId = NodeId(14);
pub(super) const A11Y_RUN_BACK: NodeId = NodeId(15);
/// Node ids of the Settings sheet's controls.
pub(super) const A11Y_SETTINGS_FIRST: u64 = 0x7300_0000;
pub(super) const A11Y_NEW_TAB: NodeId = NodeId(A11Y_NAVIGATION + 1);
const A11Y_NAVIGATION_LIMIT: u64 = 1 << 32;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(super) enum NavigationTarget {
    Workspace(String),
    Tab(String),
    Pane(String),
    /// The sidebar's own space, for its menu.
    Sidebar,
    /// The tray behind the title-bar tabs, for its menu.
    TabTray,
    /// An agent in the sidebar’s pinned section.
    Agent(String),
}

/// Text from a terminal, a program or a remote host, made safe for a screen reader: control,
/// bidirectional, zero-width and other format characters become their code point `<U+XXXX>` (the
/// convention of the approval popover), and the length is bounded.
pub(super) fn safe_text(text: &str, max_chars: usize) -> String {
    // Plain text of an allowed length (the usual case) is one scan and one copy.
    if text.len() <= max_chars && !super::text_safe::needs_clean(text) {
        return text.to_owned();
    }
    let mut out = String::with_capacity(text.len().min(max_chars.saturating_mul(4)));
    for (n, (c, bad)) in super::text_safe::flags(text).into_iter().enumerate() {
        if n >= max_chars {
            out.push('…');
            break;
        }
        if bad {
            out.push_str(&format!("<U+{:04X}>", c as u32));
        } else {
            out.push(c);
        }
    }
    out
}
#[derive(Default)]
pub(super) struct AccessibilityIds {
    pub(super) panes: HashMap<String, u64>,
    /// Tab id to its slot in the tab id range (the next free one in turn: ids of live tabs never move).
    pub(super) tabs: HashMap<String, u64>,
    next_tab: u64,
    navigation: HashMap<NavigationTarget, u64>,
    next_navigation: u64,
    activity: HashMap<(String, panels::Place), u64>,
    next_activity: u64,
    run_scope: Option<(String, panels::RunView)>,
    run_controls: Vec<(u64, panels::RunControlState)>,
    next_run_control: u64,
    pub(super) next: u64,
}
pub(super) enum AccessibleOverlay<'a> {
    None,
    /// The Settings sheet: its controls in tab order, and which one holds the focus.
    Settings {
        controls: &'a [super::settings_sheet::SheetHit],
        focused: Option<usize>,
        /// Notices and warnings drawn as text.
        notes: &'a [String],
    },
    Palette {
        query: &'a str,
        actions: &'a [Value],
        selected: usize,
        /// Choosing one thing in place: "Open Saved Layout, choosing a saved layout". The list
        /// is then that thing's choices.
        choosing: Option<String>,
    },
    /// The palette's parameter form.
    Form(&'a super::form::Form),
    /// The request card or the paste prompt: its text, and every control it draws.
    Attention {
        approval_text: &'a str,
        controls: &'a [Control],
        /// The control that has the card's keyboard focus.
        focus: Target,
        /// The card is a dialog about a question, not an approval.
        question: bool,
        focused: bool,
    },
    Confirm(&'a confirm::Confirm),
    Quit(&'a quit::Dialog),
    /// The inline close strip of a pane (not modal; shown only with no other overlay).
    Strip(&'a pane_close::Strip),
    SidebarMenu(&'a panels::SidebarMenu, usize),
    WorkspaceRename {
        labels: (&'a str, &'a str),
        name: &'a str,
        selected: usize,
        action: &'static str,
        enabled: bool,
    },
}
#[cfg(test)]
pub(super) fn accessibility_tree(
    ids: &mut AccessibilityIds,
    panes: &[AccessiblePane],
    focused: &str,
    scale: f32,
    overlay: AccessibleOverlay<'_>,
    announcement: &str,
    lists: AccessibleLists<'_>,
) -> TreeUpdate {
    accessibility_tree_with_keys(
        ids,
        panes,
        focused,
        scale,
        overlay,
        announcement,
        lists,
        &|_| None,
    )
}

#[allow(clippy::too_many_arguments)]
pub(super) fn accessibility_tree_with_keys(
    ids: &mut AccessibilityIds,
    panes: &[AccessiblePane],
    focused: &str,
    scale: f32,
    overlay: AccessibleOverlay<'_>,
    announcement: &str,
    lists: AccessibleLists<'_>,
    command_chord: &dyn Fn(super::keys::Command) -> Option<String>,
) -> TreeUpdate {
    let AccessibleLists { panels, tabs } = lists;
    let root = NodeId::from(0u64);
    let mut nodes = Vec::new();
    let mut children = Vec::new();
    let mut focus = root;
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
            if let Some(key) = command_chord(control.command()) {
                button.set_keyboard_shortcut(key);
            }
            button.add_action(Action::Click);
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
            focus = pane_id;
        }
    }
    let mut root_node = Node::new(Role::Window);
    root_node.set_label(seyal_client::channel::WINDOW_TITLE);
    match overlay {
        AccessibleOverlay::Palette {
            query,
            actions,
            selected,
            choosing,
        } => {
            let input_id = NodeId::from(2u64);
            let list_id = NodeId::from(3u64);
            let mut input = Node::new(Role::TextInput);
            // A scope pill names the field through its first row.
            let pill = actions.first().and_then(|a| a["field_label"].as_str());
            input.set_label(match choosing.as_deref().or(pill) {
                Some(words) => safe_text(words, 200),
                None => "Action search".to_owned(),
            });
            input.set_value(safe_text(query, 200));
            nodes.push((input_id, input));
            children.push(input_id);
            let option_ids: Vec<_> = (0..actions.len())
                .map(|index| NodeId::from(16 + index as u64))
                .collect();
            let mut list = Node::new(Role::ListBox);
            list.set_label(if choosing.is_some() {
                "Choices"
            } else {
                "Action results"
            });
            list.set_children(option_ids.clone());
            nodes.push((list_id, list));
            children.push(list_id);
            for (i, (id, action)) in option_ids.into_iter().zip(actions).enumerate() {
                let mut option = Node::new(Role::ListBoxOption);
                let title = action["title"].as_str().unwrap_or("");
                let title = if title.is_empty() {
                    super::popover::action_title(action["name"].as_str().unwrap_or("")).into_owned()
                } else {
                    title.to_owned()
                };
                // A jump row is a tab: say so, and name the shortcut it has in this workspace.
                let jump = action["tab"].is_object();
                option.set_label(safe_text(
                    &if jump {
                        format!("Tab {title}")
                    } else {
                        title.clone()
                    },
                    200,
                ));
                let available = action["available"] != false;
                let detail = if action["note"] == true {
                    String::new()
                } else if available {
                    action["description"].as_str().unwrap_or("").to_owned()
                } else {
                    format!(
                        "Unavailable: {}",
                        action["reason"]
                            .as_str()
                            .unwrap_or("not possible right now")
                    )
                };
                let mut keys: String = action["chips"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|c| c.as_str())
                    .collect::<Vec<_>>()
                    .join(" ");
                if let Some(slot) = action["tab"]["slot"].as_u64() {
                    keys = super::kit::format_chord(&format!("cmd+{slot}"), super::kit::MAC);
                }
                let detail = if keys.is_empty() {
                    detail
                } else {
                    format!("{detail} Shortcut {keys}")
                };
                // A choice may carry a state of its own ("Ready", "Not installed").
                let detail = match action["badge"].as_str().filter(|b| !b.is_empty()) {
                    Some(badge) => format!("{badge}. {detail}"),
                    None => detail,
                };
                option.set_description(safe_text(&detail, 400));
                option.set_selected(i == selected);
                if !available {
                    option.set_disabled();
                }
                nodes.push((id, option));
            }
            focus = input_id;
        }
        AccessibleOverlay::Form(form) => {
            let dialog_id = NodeId(A11Y_FORM);
            let mut members = Vec::new();
            let mut focus_node = None;
            let mut next = A11Y_FORM + 16;
            let mut take = || {
                next += 1;
                NodeId(next)
            };
            for (index, field) in form.fields.iter().enumerate() {
                use super::form::Control;
                let id = take();
                let mut after = None;
                let mut node = match &field.control {
                    Control::Text | Control::Folder | Control::Multiline { .. } => {
                        let mut n = Node::new(Role::TextInput);
                        n.set_value(safe_text(
                            &field.text,
                            if matches!(field.control, Control::Multiline { .. }) {
                                4096
                            } else {
                                400
                            },
                        ));
                        n
                    }
                    // A result line: its label and value are read as they are.
                    Control::Value => {
                        let mut n = Node::new(Role::Label);
                        n.set_value(safe_text(&field.text, 1000));
                        n
                    }
                    // The folder box; the repositories under it follow as their own list.
                    Control::Repository(options) => {
                        let mut n = Node::new(Role::TextInput);
                        n.set_value(safe_text(&field.text, 400));
                        let chosen = field.repository_at();
                        let list = take();
                        let mut list_node = Node::new(Role::ListBox);
                        list_node.set_label("Known repositories");
                        let mut kids = Vec::new();
                        for (i, option) in options.iter().enumerate() {
                            let kid = take();
                            let mut o = Node::new(Role::ListBoxOption);
                            let path = option.detail.as_deref().unwrap_or("");
                            o.set_label(safe_text(&format!("{}, {path}", option.label), 500));
                            if let Some(badge) = &option.badge {
                                o.set_description(safe_text(badge, 200));
                            }
                            o.set_selected(chosen == Some(i));
                            nodes.push((kid, o));
                            kids.push(kid);
                        }
                        list_node.set_children(kids);
                        nodes.push((list, list_node));
                        after = Some(list);
                        n
                    }
                    Control::Number { min, max, .. } => {
                        let mut n = Node::new(Role::SpinButton);
                        if let Ok(v) = field.text.trim().parse::<f64>() {
                            n.set_numeric_value(v);
                        }
                        n.set_value(safe_text(&field.text, 40));
                        if let Some(m) = min {
                            n.set_min_numeric_value(*m);
                        }
                        if let Some(m) = max {
                            n.set_max_numeric_value(*m);
                        }
                        n
                    }
                    Control::Toggle => {
                        let mut n = Node::new(Role::Switch);
                        n.set_toggled(if field.on {
                            Toggled::True
                        } else {
                            Toggled::False
                        });
                        n
                    }
                    Control::Choice(options) | Control::Pick(options) => {
                        let group = matches!(field.control, Control::Choice(_));
                        let mut n = Node::new(if group {
                            Role::RadioGroup
                        } else {
                            Role::ListBox
                        });
                        let mut kids = Vec::new();
                        for (i, option) in options.iter().enumerate() {
                            let kid = take();
                            let mut o = Node::new(if group {
                                Role::RadioButton
                            } else {
                                Role::ListBoxOption
                            });
                            o.set_label(safe_text(&option.label, 200));
                            if let Some(badge) = &option.badge {
                                o.set_description(safe_text(badge, 200));
                            }
                            if group {
                                o.set_toggled(if i == field.index {
                                    Toggled::True
                                } else {
                                    Toggled::False
                                });
                            }
                            o.set_selected(i == field.index);
                            if option.disabled {
                                o.set_disabled();
                            }
                            nodes.push((kid, o));
                            kids.push(kid);
                        }
                        n.set_children(kids);
                        n
                    }
                };
                node.set_label(safe_text(&field.label, 200));
                if !field.optional {
                    node.set_required();
                }
                // The note drawn under the field, in the order the form picks it.
                let note = super::popover::form_ui::option_note(field)
                    .or(field.help.as_deref())
                    .or(matches!(&field.control, Control::Pick(o) if o.is_empty())
                        .then_some(super::popover::form_ui::NOTHING_TO_CHOOSE));
                if let Some(error) = &field.error {
                    node.set_invalid(Invalid::True);
                    node.set_description(safe_text(error, 200));
                } else if let Some(note) = note {
                    node.set_description(safe_text(note, 200));
                }
                if form.focus == index {
                    focus_node = Some(id);
                    // The focused text field says where its caret and selection are.
                    if field.accepts_text() && !form.on_choose {
                        let lines = field.text.split_inclusive('\n').count().max(1)
                            + usize::from(field.text.ends_with('\n'));
                        let ids: Vec<NodeId> = (0..lines).map(|_| take()).collect();
                        let all = form.selected.then_some(0..field.text.len());
                        let selected = all.or_else(|| field.selection());
                        let (text, caret) = (&field.text, field.caret());
                        super::a11y_text::describe(
                            &mut node, text, caret, selected, &ids, &mut nodes,
                        );
                    }
                }
                nodes.push((id, node));
                members.push(id);
                members.extend(after);
            }
            // Sentences drawn on their own: the description before the fields, and the line
            // under a forward's sentence after them.
            let under = crate::app::cx::forward_form::line_under(form);
            let refusal = crate::app::cx::forward_form::refusal(form);
            let lines = [
                (true, form.description.clone()),
                (false, under),
                (false, refusal),
            ];
            for (first, words) in lines {
                let Some(words) = words else {
                    continue;
                };
                let id = take();
                let mut line = Node::new(Role::Label);
                line.set_label(safe_text(&words, 400));
                nodes.push((id, line));
                members.insert(if first { 0 } else { members.len() }, id);
            }
            let cancel = take();
            let run = take();
            let mut c = Node::new(Role::Button);
            c.set_label(safe_text(&form.cancel, 80));
            let mut r = Node::new(Role::Button);
            r.set_label(safe_text(&form.submit, 80));
            if form.busy {
                r.set_disabled();
                r.set_description("Working");
            }
            if let Some(reason) = &form.blocked {
                r.set_disabled();
                r.set_description(safe_text(reason, 200));
            }
            if form.focus == form.cancel_stop() {
                focus_node = Some(cancel);
            } else if form.focus == form.submit_stop() {
                focus_node = Some(run);
            }
            nodes.push((cancel, c));
            members.push(cancel);
            if let Some(label) = &form.also {
                let id = take();
                let mut also = Node::new(Role::Button);
                also.set_label(safe_text(label, 80));
                if Some(form.focus) == form.also_stop() {
                    focus_node = Some(id);
                }
                nodes.push((id, also));
                members.push(id);
            }
            nodes.push((run, r));
            members.push(run);
            let mut dialog = Node::new(Role::Dialog);
            dialog.set_label(safe_text(&form.title, 200));
            dialog.set_children(members);
            nodes.push((dialog_id, dialog));
            children.push(dialog_id);
            focus = focus_node.unwrap_or(dialog_id);
        }
        AccessibleOverlay::Attention {
            approval_text,
            controls,
            focus: focused_target,
            question,
            focused,
        } => {
            let dialog_id = NodeId::from(4u64);
            let label_id = NodeId::from(5u64);
            let mut dialog = Node::new(if question {
                Role::Dialog
            } else {
                Role::AlertDialog
            });
            dialog.set_label(if question {
                "Question"
            } else {
                "Approval needed"
            });
            let mut label = Node::new(Role::Label);
            label.set_value(safe_text(approval_text, 4000));
            let mut members = vec![label_id];
            nodes.push((label_id, label));
            for (i, control) in controls.iter().enumerate() {
                let id = NodeId::from(A11Y_CARD + i as u64);
                let mut node = Node::new(match control.kind {
                    ControlKind::Button => Role::Button,
                    ControlKind::Radio => Role::RadioButton,
                    ControlKind::Check => Role::CheckBox,
                    ControlKind::Text => Role::TextInput,
                });
                node.set_label(safe_text(&control.label, 400));
                if let Some(value) = &control.value {
                    node.set_value(safe_text(value, 400));
                }
                if matches!(control.kind, ControlKind::Radio | ControlKind::Check) {
                    node.set_toggled(if control.checked {
                        Toggled::True
                    } else {
                        Toggled::False
                    });
                }
                if control.enabled {
                    // Pressing a radio button or a check box selects or toggles it.
                    if control.kind != ControlKind::Text {
                        node.add_action(Action::Click);
                    }
                } else {
                    node.set_disabled();
                }
                match control.target {
                    Target::Allow => node.set_keyboard_shortcut("Y"),
                    Target::Deny => node.set_keyboard_shortcut("N"),
                    Target::NotNow => node.set_keyboard_shortcut("Escape"),
                    _ => {}
                }
                if focused && control.target == focused_target && control.enabled {
                    focus = id;
                }
                members.push(id);
                nodes.push((id, node));
            }
            dialog.set_children(members);
            nodes.push((dialog_id, dialog));
            children.push(dialog_id);
            if focused && focus == NodeId::from(0u64) {
                focus = label_id;
            }
        }
        AccessibleOverlay::WorkspaceRename {
            labels,
            name,
            selected,
            action,
            enabled,
        } => {
            let dialog_id = NodeId(11);
            let input_id = NodeId(12);
            let fields = [input_id, A11Y_RENAME_CANCEL, A11Y_RENAME_ACCEPT];
            let mut dialog = Node::new(Role::Dialog);
            dialog.set_label(labels.0);
            dialog.set_children(fields);
            let mut input = Node::new(Role::TextInput);
            input.set_label(labels.1);
            input.set_value(safe_text(name, 200));
            let mut cancel = Node::new(Role::Button);
            cancel.set_label("Cancel");
            cancel.add_action(Action::Click);
            let mut rename = Node::new(Role::Button);
            rename.set_label(action);
            if !enabled {
                rename.set_disabled();
            } else {
                rename.add_action(Action::Click);
            }
            nodes.extend([
                (dialog_id, dialog),
                (input_id, input),
                (A11Y_RENAME_CANCEL, cancel),
                (A11Y_RENAME_ACCEPT, rename),
            ]);
            children.push(dialog_id);
            focus = fields[selected.min(2)];
        }
        AccessibleOverlay::SidebarMenu(context, selected) => {
            let menu_id = NodeId(8);
            let mut menu = Node::new(Role::Menu);
            menu.set_label(match context.target {
                NavigationTarget::Workspace(_) => "Workspace actions",
                NavigationTarget::Tab(_) => "Tab actions",
                NavigationTarget::Pane(_) => "Pane actions",
                NavigationTarget::Sidebar => "Sidebar actions",
                NavigationTarget::TabTray => "Tab placement",
                NavigationTarget::Agent(_) => "Agent actions",
            });
            let options: Vec<_> = context
                .actions
                .iter()
                .enumerate()
                .map(|(index, action)| {
                    let id = NodeId(A11Y_SIDEBAR_MENU_FIRST + index as u64);
                    let mut item = Node::new(Role::MenuItem);
                    item.set_label(action.label());
                    item.add_action(Action::Click);
                    nodes.push((id, item));
                    id
                })
                .collect();
            focus = options.get(selected).copied().unwrap_or(menu_id);
            menu.set_children(options);
            nodes.push((menu_id, menu));
            children.push(menu_id);
        }
        AccessibleOverlay::Confirm(card) => {
            let dialog_id = NodeId::from(7u64);
            let cancel_id = NodeId::from(8u64);
            let accept_id = NodeId::from(9u64);
            let mut dialog = Node::new(Role::AlertDialog);
            dialog.set_label(safe_text(&card.title, 200));
            let spoken = [card.subject.as_str(), card.detail.as_str()]
                .into_iter()
                .filter(|part| !part.is_empty())
                .collect::<Vec<_>>()
                .join(". ");
            dialog.set_description(safe_text(&spoken, 1000));
            // What the card says, read in order: the lead, each row, the warning, the typed word.
            let mut kids: Vec<NodeId> = vec![];
            if let Some(rich) = &card.rich {
                let mut push = |id: u64, role: Role, text: String, kids: &mut Vec<NodeId>| {
                    let mut item = Node::new(role);
                    item.set_label(safe_text(&text, 4200));
                    kids.push(NodeId::from(id));
                    nodes.push((NodeId::from(id), item));
                };
                push(A11Y_CONFIRM_BODY, Role::Label, rich.lead.clone(), &mut kids);
                for (i, (label, value)) in rich.rows.iter().enumerate().take(64) {
                    let text = if value.is_empty() {
                        label.clone()
                    } else {
                        format!("{label}: {value}")
                    };
                    push(
                        A11Y_CONFIRM_BODY + 1 + i as u64,
                        Role::ListItem,
                        text,
                        &mut kids,
                    );
                }
                if let Some(review) = &rich.review {
                    for (i, (label, value)) in review.sections.iter().enumerate().take(16) {
                        push(
                            A11Y_CONFIRM_BODY + 200 + i as u64,
                            Role::ListItem,
                            format!("{label}: {value}"),
                            &mut kids,
                        );
                    }
                }
                if let Some(note) = &rich.note {
                    push(
                        A11Y_CONFIRM_BODY + 100,
                        Role::Label,
                        format!("Warning. {}", note.replace('\n', ". ")),
                        &mut kids,
                    );
                }
                if let Some(typed) = &rich.typed {
                    let id = NodeId::from(A11Y_CONFIRM_BODY + 101);
                    let mut field = Node::new(Role::TextInput);
                    field.set_label(safe_text(&typed.prompt, 200));
                    field.set_value(safe_text(&typed.input, 100));
                    kids.push(id);
                    nodes.push((id, field));
                }
            }
            kids.extend([cancel_id, accept_id]);
            dialog.set_children(kids);
            let mut cancel = Node::new(Role::Button);
            cancel.set_label(card.cancel_label());
            cancel.set_keyboard_shortcut("Escape");
            let mut accept = Node::new(Role::Button);
            accept.set_label(safe_text(&card.label, 100));
            if !card.accept_enabled() {
                accept.set_disabled();
                accept.set_description("Turns on when the word matches");
            }
            nodes.extend([
                (dialog_id, dialog),
                (cancel_id, cancel),
                (accept_id, accept),
            ]);
            children.push(dialog_id);
            let typing = card.rich.as_ref().is_some_and(|r| r.typed.is_some());
            focus = if typing && !card.accept_enabled() {
                // Keys go to the word field until the word matches.
                NodeId::from(A11Y_CONFIRM_BODY + 101)
            } else if card.focus == 0 {
                cancel_id
            } else {
                accept_id
            };
        }
        AccessibleOverlay::Settings {
            controls,
            focused,
            notes,
        } => {
            let dialog_id = NodeId::from(7u64);
            let mut dialog = Node::new(Role::Dialog);
            dialog.set_label("Settings");
            let mut kids = Vec::new();
            for (index, hit) in controls.iter().enumerate() {
                let id = NodeId(A11Y_SETTINGS_FIRST + index as u64);
                let mut node = Node::new(match hit.kind {
                    super::settings_sheet::HitKind::Button => Role::Button,
                    super::settings_sheet::HitKind::Slider => Role::Slider,
                    super::settings_sheet::HitKind::Switch => Role::Switch,
                    super::settings_sheet::HitKind::Option
                    | super::settings_sheet::HitKind::FontOption => Role::ListBoxOption,
                    super::settings_sheet::HitKind::Radio => Role::RadioButton,
                    super::settings_sheet::HitKind::Tab => Role::Tab,
                    super::settings_sheet::HitKind::Combo => Role::ComboBox,
                    super::settings_sheet::HitKind::TextInput => Role::TextInput,
                });
                let label_limit = if hit.kind == super::settings_sheet::HitKind::FontOption {
                    SETTING_TEXT_BYTES
                } else {
                    200
                };
                node.set_label(safe_text(&hit.label, label_limit));
                if !hit.value.is_empty() {
                    node.set_value(safe_text(&hit.value, SETTING_TEXT_BYTES));
                }
                if !hit.description.is_empty() {
                    node.set_description(safe_text(&hit.description, 600));
                }
                match (hit.kind, hit.checked) {
                    (
                        super::settings_sheet::HitKind::Tab
                        | super::settings_sheet::HitKind::Option
                        | super::settings_sheet::HitKind::FontOption,
                        Some(selected),
                    ) => node.set_selected(selected),
                    (_, Some(on)) => node.set_toggled(if on {
                        accesskit::Toggled::True
                    } else {
                        accesskit::Toggled::False
                    }),
                    _ => {}
                }
                if hit.disabled {
                    node.set_disabled();
                } else {
                    node.add_action(Action::Click);
                }
                let [x, y, w, h] = hit.rect;
                let px = |v: f32| f64::from(v * scale);
                node.set_bounds(accesskit::Rect::new(px(x), px(y), px(x + w), px(y + h)));
                nodes.push((id, node));
                kids.push(id);
            }
            // The combo keeps the option highlight while its filter takes the text keys.
            focus = controls
                .iter()
                .position(|hit| hit.target == super::settings_sheet::Target::OptionFilter)
                .or(focused)
                .and_then(|i| kids.get(i).copied())
                .unwrap_or(dialog_id);
            // Notices and warnings, so they are heard with the controls they belong to.
            for (index, note) in notes.iter().enumerate() {
                let id = NodeId(A11Y_SETTINGS_FIRST + 0x10_0000 + index as u64);
                let mut node = Node::new(Role::Status);
                node.set_live(Live::Polite);
                node.set_value(safe_text(note, 800));
                nodes.push((id, node));
                kids.push(id);
            }
            dialog.set_children(kids);
            nodes.push((dialog_id, dialog));
            children.push(dialog_id);
        }
        AccessibleOverlay::Quit(dialog) => {
            let ids = [20u64, 21, 22, 23, 24].map(NodeId::from);
            let [dialog_id, keep_id, stop_id, link_id, cancel_id] = ids;
            let mut node = Node::new(Role::AlertDialog);
            node.set_label(safe_text(&dialog.title(), 200));
            let mut description = dialog.summary();
            if let Some(idle) = dialog.idle_line() {
                description.push_str(&format!(" {idle}."));
            }
            node.set_description(safe_text(&description, 1000));
            // Each listed program or agent is its own item, so it is read by name.
            let mut kids: Vec<NodeId> = vec![];
            let mut list_nodes = vec![];
            for (i, row) in dialog.rows.iter().enumerate() {
                let id = NodeId::from(30u64 + i as u64);
                let mut item = Node::new(Role::ListItem);
                item.set_label(safe_text(&row.spoken(), 400));
                kids.push(id);
                list_nodes.push((id, item));
            }
            if dialog.more > 0 {
                let id = NodeId::from(30u64 + dialog.rows.len() as u64);
                let mut item = Node::new(Role::ListItem);
                item.set_label(format!("and {} more", dialog.more));
                kids.push(id);
                list_nodes.push((id, item));
            }
            nodes.extend(list_nodes);
            kids.extend([keep_id, stop_id, link_id, cancel_id]);
            node.set_children(kids);
            let mut keep = Node::new(Role::Button);
            keep.set_label(safe_text(&dialog.keep_title(), 100));
            keep.set_description(quit::Dialog::KEEP_NOTE);
            let mut stop = Node::new(Role::Button);
            stop.set_label(quit::Dialog::STOP_TITLE);
            stop.set_description(safe_text(&dialog.stop_note(), 400));
            let mut link = Node::new(Role::Link);
            link.set_label("Change this in Settings");
            let mut cancel = Node::new(Role::Button);
            cancel.set_label("Cancel");
            cancel.set_keyboard_shortcut("Escape");
            nodes.extend([
                (dialog_id, node),
                (keep_id, keep),
                (stop_id, stop),
                (link_id, link),
                (cancel_id, cancel),
            ]);
            children.push(dialog_id);
            focus = match dialog.focus {
                quit::Focus::Keep => keep_id,
                quit::Focus::Stop => stop_id,
                quit::Focus::Settings => link_id,
                quit::Focus::Cancel => cancel_id,
            };
        }
        AccessibleOverlay::Strip(strip) => {
            let ids = [40u64, 41, 42, 43].map(NodeId::from);
            let [strip_id, keep_id, close_id, remember_id] = ids;
            let mut node = Node::new(Role::AlertDialog);
            node.set_label(safe_text(&strip.title, 200));
            let mut description = strip.lead.clone();
            for (label, body) in &strip.rows {
                description.push_str(&format!(" {label}: {body}"));
            }
            if let Some(request) = &strip.request {
                description.push_str(&format!(" {request}"));
            }
            node.set_description(safe_text(&description, 1000));
            let mut kids = vec![keep_id, close_id];
            let mut keep = Node::new(Role::Button);
            keep.set_label("Keep");
            keep.set_description("Leaves the pane and its program running");
            keep.set_keyboard_shortcut("Escape");
            let mut close = Node::new(Role::Button);
            close.set_label(safe_text(&strip.close_label, 100));
            let mut list = vec![(keep_id, keep), (close_id, close)];
            if strip.can_skip {
                let mut remember = Node::new(Role::CheckBox);
                remember.set_label(pane_close::REMEMBER_LABEL);
                remember.set_description("Closing also turns off Ask before closing a pane");
                remember.set_toggled(if strip.dont_ask {
                    Toggled::True
                } else {
                    Toggled::False
                });
                kids.push(remember_id);
                list.push((remember_id, remember));
            }
            node.set_children(kids);
            nodes.push((strip_id, node));
            nodes.extend(list);
            children.push(strip_id);
            focus = match strip.focus {
                pane_close::Focus::Keep => keep_id,
                pane_close::Focus::Close => close_id,
                pane_close::Focus::Remember => remember_id,
            };
        }
        AccessibleOverlay::None => {}
    }
    let status_id = NodeId::from(1u64);
    let mut status = Node::new(Role::Status);
    status.set_live(Live::Polite);
    status.set_value(safe_text(announcement, 400));
    nodes.push((status_id, status));
    children.push(status_id);
    let navigation_nodes: HashSet<_> = ids.navigation.values().copied().collect();
    for panel in panels {
        let id = NodeId::from(panel.id);
        let mut group = Node::new(Role::List);
        group.set_label(safe_text(&panel.label, 120));
        if super::cx::owns(panel.id) {
            // An open overlay holds the keyboard: the reader is put on it.
            // The comment box's or the sheet's control with the keys comes before a chosen
            // view mode or file.
            let writing = |row: &&(u64, String, bool)| {
                matches!(
                    super::panels::review_node(row.0),
                    Some(super::panels::ReviewHit::Card(_) | super::panels::ReviewHit::Sheet(_))
                )
            };
            let at = panel
                .rows
                .iter()
                .filter(|row| row.2)
                .find(writing)
                .or_else(|| panel.rows.iter().find(|row| row.2))
                .map_or(panel.id, |row| row.0);
            focus = NodeId::from(at);
        }
        let mut rows = Vec::new();
        let mut run_tabs = Vec::new();
        for (row_id, text, selected) in &panel.rows {
            let row = NodeId::from(*row_id);
            let run_control = ids.run_control(row);
            let role = match run_control.map(|control| control.action) {
                Some(panels::RunControl::Segment(_)) => Role::Tab,
                Some(_) => Role::Button,
                None if row == A11Y_RUN_BACK => Role::Button,
                None => Role::ListItem,
            };
            let mut node = Node::new(role);
            node.set_label(safe_text(text, 600));
            if let Some(control) = run_control {
                if let Some(selected) = control.selected {
                    node.set_selected(selected);
                }
                if let Some(expanded) = control.expanded {
                    node.set_expanded(expanded);
                }
                if control.disabled {
                    node.set_disabled();
                } else if control.selected != Some(true) {
                    node.add_action(Action::Click);
                }
            } else if row == A11Y_RUN_BACK {
                node.add_action(Action::Click);
            } else {
                node.set_selected(*selected);
                if panel.id != panels::A11Y_RUN_PANEL
                    && (panel.id != A11Y_ACTIVITY || *row_id >= A11Y_ACTIVITY_TARGETS)
                {
                    node.add_action(Action::Click);
                }
            }
            if navigation_nodes.contains(row_id) {
                node.add_action(Action::ShowContextMenu);
            }
            nodes.push((row, node));
            if role == Role::Tab {
                run_tabs.push(row);
            } else {
                rows.push(row);
            }
        }
        if !run_tabs.is_empty() {
            let tab_list_id = NodeId(panels::A11Y_RUN_PANEL + 1);
            let mut tabs = Node::new(Role::TabList);
            tabs.set_label("Run views");
            tabs.set_children(run_tabs);
            nodes.push((tab_list_id, tabs));
            rows.insert(1, tab_list_id);
        }
        group.set_children(rows);
        nodes.push((id, group));
        children.push(id);
    }
    if !tabs.is_empty() {
        let list_id = NodeId::from(A11Y_TABS);
        let mut list = Node::new(Role::TabList);
        list.set_label("Tabs");
        let mut child_ids = Vec::with_capacity(tabs.len());
        ids.tabs
            .retain(|key, _| tabs.iter().any(|tab| &tab.key == key));
        for tab in tabs.iter().take(MAX_TABS) {
            let id = NodeId::from(A11Y_TABS + 1 + ids.tab_slot(&tab.key));
            let mut node = Node::new(Role::Tab);
            node.set_label(safe_text(&tab.label, 120));
            node.set_selected(tab.selected);
            if let Some(status) = tab.status.as_deref() {
                node.set_description(status);
            }
            node.add_action(Action::Click);
            nodes.push((id, node));
            child_ids.push(id);
        }
        list.set_children(child_ids);
        nodes.push((list_id, list));
        children.insert(0, list_id);
    }
    root_node.set_children(children);
    nodes.insert(0, (root, root_node));
    TreeUpdate {
        nodes,
        tree: Some(TreeInfo::new(root)),
        tree_id: TreeId::ROOT,
        focus,
    }
}
pub(super) fn latest_nonempty_line(screen: &Screen) -> Option<String> {
    screen.rows.iter().rev().find_map(|row| {
        let text = row
            .iter()
            .map(|cell| cell.text.as_str())
            .collect::<String>();
        let text = text.trim().to_owned();
        (!text.is_empty()).then_some(text)
    })
}
pub(super) fn announcement_flush_deadline(
    last_announcement_at: Instant,
    pending: bool,
) -> Option<Instant> {
    pending.then_some(last_announcement_at + Duration::from_millis(500))
}
pub(super) fn throttle_announcement(
    current: &str,
    pending: Option<String>,
    last_at: Instant,
    candidate: String,
    now: Instant,
) -> (String, Option<String>, Instant) {
    if candidate == current {
        return (current.to_owned(), pending, last_at);
    }
    if now.saturating_duration_since(last_at) >= Duration::from_millis(500) {
        (candidate, None, now)
    } else {
        (current.to_owned(), Some(candidate), last_at)
    }
}
pub(super) fn text_index_at_cell(row: &[Cell], cell_index: usize) -> usize {
    row.iter()
        .take(cell_index)
        .map(|cell| safe_text(&cell.text, usize::MAX).chars().count())
        .sum()
}

// Reserve the upper half of a pane's ID range for header controls so that their
// identities stay fixed when the terminal resizes and the text rows change.
pub(super) const PANE_CONTROL_ID_OFFSET: u64 = 1 << 31;

impl AccessibilityIds {
    pub(super) fn navigation_panel(
        &mut self,
        state: &panels::PanelsState,
        appearance: Appearance,
    ) -> panels::AccessiblePanel {
        let mut previous = std::mem::take(&mut self.navigation);
        let mut rows = vec![(A11Y_NEW_TAB.0, "New tab".into(), false)];
        for row in &state.navigator {
            let (target, text, active) = match row {
                panels::NavigatorRow::Workspace(w) => {
                    let state = if w.expanded { "expanded" } else { "collapsed" };
                    let tabs = if w.tab_count == 1 { "tab" } else { "tabs" };
                    let mut name = format!("Workspace {}, {state}, {} {tabs}", w.name, w.tab_count);
                    // The pip and dot carry these by colour; say them in words too.
                    if appearance.show_status {
                        if w.waiting > 0 {
                            name.push_str(&format!(", {} need you", w.waiting));
                        } else if let Some(status) = w.status.filter(|s| s.priority() >= 2) {
                            name.push_str(&format!(", {}", status.label()));
                        }
                    }
                    (row.target(), name, w.active)
                }
                panels::NavigatorRow::Tab(tab) => {
                    let mut name = if tab.pane_count > 1 {
                        let state = if tab.expanded {
                            "expanded"
                        } else {
                            "collapsed"
                        };
                        format!("Tab {}, {state}, {} panes", tab.title, tab.pane_count)
                    } else {
                        format!("Tab {}", tab.title)
                    };
                    // Nested under a workspace header: name the workspace it belongs to.
                    if state.tree_depth == panels::TreeDepth::Workspaces
                        && let Some(workspace) = state.workspace_name(&tab.workspace)
                    {
                        name.push_str(&format!(", in {workspace}"));
                    }
                    if appearance.show_process
                        && let Some(process) = &tab.process
                    {
                        name.push_str(&format!(", {process}"));
                    }
                    if let Some(tag) = &tab.environment {
                        name.push_str(&format!(", {}", tag.words()));
                    }
                    if appearance.show_status
                        && let Some(word) = state.tab_spoken_word(tab)
                    {
                        name.push_str(&format!(", {word}"));
                    }
                    (row.target(), name, tab.active)
                }
                panels::NavigatorRow::Pane(pane) => {
                    let title = pane.label(appearance.show_cwd);
                    let mut name = format!("{title}, workspace {}", pane.workspace);
                    if let Some(row) = state.pane_metadata(&pane.id) {
                        if let Some(process) =
                            row.process_description(appearance.show_process, appearance.show_status)
                        {
                            name.push_str(&format!(", {process}"));
                        }
                        if appearance.show_cwd && row.folder != title && pane.has_custom_title {
                            name.push_str(&format!(", {}", row.folder));
                        }
                        if let Some(branch) = &row.branch {
                            name.push_str(&format!(", branch {branch}"));
                        }
                    }
                    (NavigationTarget::Pane(pane.id.clone()), name, pane.focused)
                }
            };
            let id = previous.remove(&target).unwrap_or_else(|| {
                let id = A11Y_NAVIGATION + 2 + self.next_navigation;
                self.next_navigation += 1;
                id
            });
            if id >= A11Y_NAVIGATION_LIMIT {
                continue;
            }
            rows.push((id, text, active));
            self.navigation.insert(target, id);
        }
        // The pinned Agents section.
        let labels = state.agent_labels();
        for (key, item) in state.activity_items() {
            let Some(text) = state.item_description_with(item, &labels) else {
                continue;
            };
            let target = NavigationTarget::Agent(key);
            let id = previous.remove(&target).unwrap_or_else(|| {
                let id = A11Y_NAVIGATION + 2 + self.next_navigation;
                self.next_navigation += 1;
                id
            });
            if id >= A11Y_NAVIGATION_LIMIT {
                continue;
            }
            rows.push((id, text, false));
            self.navigation.insert(target, id);
        }
        panels::AccessiblePanel {
            id: A11Y_NAVIGATION,
            label: "Workspaces".into(),
            rows,
        }
    }

    pub(super) fn navigation_target(&self, node: NodeId) -> Option<NavigationTarget> {
        self.navigation
            .iter()
            .find_map(|(target, &id)| (id == node.0).then(|| target.clone()))
    }

    pub(super) fn clear_navigation(&mut self) {
        self.navigation.clear();
    }

    pub(super) fn activity_panel(
        &mut self,
        state: &panels::PanelsState,
    ) -> panels::AccessiblePanel {
        let mut previous = std::mem::take(&mut self.activity);
        let mut rows = Vec::new();
        for (index, row) in state.act_rows().into_iter().enumerate() {
            let key = row.key.zip(row.place);
            let id = if let Some(key) = key {
                let id = previous.remove(&key).unwrap_or_else(|| {
                    let id = A11Y_ACTIVITY_TARGETS + self.next_activity;
                    self.next_activity += 1;
                    id
                });
                self.activity.insert(key, id);
                id
            } else {
                A11Y_ACTIVITY + 1 + index as u64
            };
            let status = row
                .chip
                .as_ref()
                .map_or(String::new(), |chip| format!(", {}", chip.0));
            rows.push((
                id,
                format!("{}{status}, {}", row.name, row.sub),
                index == state.act_sel,
            ));
        }
        panels::AccessiblePanel {
            id: A11Y_ACTIVITY,
            label: "Activity".into(),
            rows,
        }
    }

    pub(super) fn set_run_scope(&mut self, run: Option<&panels::RunEvidence>) {
        let same = run
            .zip(self.run_scope.as_ref())
            .is_some_and(|(run, (id, view))| run.run_id == *id && run.view == *view);
        if !same {
            self.run_scope = run.map(|run| (run.run_id.clone(), run.view));
            self.run_controls.clear();
        }
    }

    pub(super) fn run_control_id(&mut self, state: panels::RunControlState) -> u64 {
        if let Some((id, control)) = self
            .run_controls
            .iter_mut()
            .find(|(_, control)| control.action == state.action)
        {
            *control = state;
            return *id;
        }
        let id = A11Y_RUN_CONTROLS + self.next_run_control;
        self.next_run_control += 1;
        self.run_controls.push((id, state));
        id
    }

    pub(super) fn run_control(&self, node: NodeId) -> Option<panels::RunControlState> {
        self.run_controls
            .iter()
            .find_map(|(id, control)| (*id == node.0).then_some(*control))
    }

    pub(super) fn run_target(
        &self,
        node: NodeId,
        run: &panels::RunEvidence,
    ) -> Option<panels::RunControl> {
        let (id, view) = self.run_scope.as_ref()?;
        (run.run_id == *id && run.view == *view)
            .then(|| self.run_control(node))
            .flatten()
            .filter(|control| !control.disabled && control.selected != Some(true))
            .map(|control| control.action)
    }

    pub(super) fn clear_activity(&mut self) {
        self.activity.clear();
    }

    pub(super) fn activity_target(&self, node: NodeId) -> Option<&panels::Place> {
        self.activity
            .iter()
            .find_map(|((_, place), id)| (*id == node.0).then_some(place))
    }

    /// The node slot of a tab: stable while the tab lives, the next free one when it appears.
    fn tab_slot(&mut self, tab: &str) -> u64 {
        if let Some(slot) = self.tabs.get(tab) {
            return *slot;
        }
        let used: HashSet<u64> = self.tabs.values().copied().collect();
        // Round robin, so a closed tab's slot is not handed to the next tab at once (a click
        // aimed at the closed one must not land on a new tab).
        let slot = (0..MAX_TABS as u64)
            .map(|i| (self.next_tab + i) % MAX_TABS as u64)
            .find(|s| !used.contains(s))
            .unwrap_or(0);
        self.next_tab = slot + 1;
        self.tabs.insert(tab.to_owned(), slot);
        slot
    }

    /// The id of the tab a node names, if it is a tab node of the last tree.
    pub(super) fn tab_of_node(&self, node: NodeId) -> Option<&str> {
        let slot = node.0.checked_sub(A11Y_TABS + 1)?;
        self.tabs
            .iter()
            .find_map(|(tab, s)| (*s == slot).then_some(tab.as_str()))
    }

    pub(super) fn pane_base(&mut self, pane: &str) -> u64 {
        *self.panes.entry(pane.to_owned()).or_insert_with(|| {
            self.next += 1;
            self.next << 32
        })
    }

    pub(super) fn pane_control(&self, target: NodeId) -> Option<(&str, PaneControl)> {
        let base = (target.0 >> 32) << 32;
        let index = target.0.checked_sub(base + PANE_CONTROL_ID_OFFSET)?;
        let control = PaneControl::ALL
            .into_iter()
            .chain([PaneControl::PopOut])
            .find(|control| *control as u64 == index)?;
        self.panes
            .iter()
            .find_map(|(pane, &id)| (id == base).then_some((pane.as_str(), control)))
    }
}
