use super::*;

impl App {
    /// The accessibility tree of the current frame.
    pub(in crate::app) fn accessible_tree(
        &self,
        ids: &mut AccessibilityIds,
        accessible_panes: &[AccessiblePane],
        geometry: &Geometry,
    ) -> TreeUpdate {
        if self.overlay == Overlay::ChooseLayout {
            let panel = self.layout_picker_a11y();
            let focus = panel
                .rows
                .iter()
                .find(|row| row.2)
                .map_or(panel.id, |row| row.0);
            let mut tree = accessibility_tree_with_keys(
                &mut AccessibilityIds::default(),
                &[],
                "",
                self.scale,
                AccessibleOverlay::None,
                self.layout_picker_a11y_status(),
                AccessibleLists {
                    panels: &[panel],
                    tabs: &[],
                },
                &|command| self.command_chord(command),
            );
            tree.focus = NodeId::from(focus);
            self.describe_focused_line(&mut tree);
            return tree;
        }
        // The same request the popover draws and the keys answer; the screen reader gets the
        // same escaped text, in reading order.
        let shown = self.eligible_request().map(|request| {
            let [_, _, w, h] = geometry.viewport;
            let (card, laid) = self.lay_out_card(request, w, h);
            let text = laid
                .items
                .iter()
                .filter_map(|item| match item {
                    super::request_layout::Item::Text { text, .. } if !text.is_empty() => {
                        Some(text.as_str())
                    }
                    _ => None,
                })
                .collect::<Vec<_>>()
                .join(". ");
            let drawn = self
                .drawn_approval
                .borrow()
                .as_ref()
                .is_some_and(|(d, _)| d == request["id"].as_str().unwrap_or(""));
            let question = !matches!(
                card.kind,
                super::request_card::Kind::Approve(_) | super::request_card::Kind::AgentPrompt(_)
            );
            let _ = drawn;
            (text, laid.controls, question)
        });
        let (approval_text, card_controls, question) =
            shown.unwrap_or((String::new(), vec![], false));
        // The paste prompt is read the same way: its text and its two buttons.
        let paste = (self.overlay == Overlay::Paste)
            .then_some(self.paste_summary.as_ref())
            .flatten()
            .map(|summary| {
                let [_, _, w, h] = geometry.viewport;
                let laid = super::paste_card::lay_out(summary, self.paste_focus, (w, h));
                let text = laid
                    .items
                    .iter()
                    .filter_map(|item| match item {
                        super::request_layout::Item::Text { text, .. } if !text.is_empty() => {
                            Some(text.as_str())
                        }
                        _ => None,
                    })
                    .collect::<Vec<_>>()
                    .join(". ");
                (text, laid.controls)
            });
        // The wide view covers the right panel: a screen reader meets the view instead.
        let right = geometry.right_panel.is_some() && self.overlay != Overlay::ReviewView;
        let mut panel_nodes = panels::accessible_panels(&self.panels, right, ids);
        if right {
            panel_nodes.extend(panels::accessible_review(&self.panels));
        }
        // Pop-ups that are up: one row each (press it to dismiss), so a reader can reach them.
        let popups = self.popup_layout();
        if !popups.is_empty() {
            panel_nodes.push(panels::AccessiblePanel {
                id: accessibility::A11Y_POPUPS,
                label: "Notifications".into(),
                rows: popups
                    .iter()
                    .enumerate()
                    .flat_map(|(i, p)| {
                        let first = (
                            accessibility::A11Y_POPUPS + 1 + i as u64,
                            format!(
                                "{}. {} Press to {}.",
                                p.title,
                                p.rows.join(" "),
                                if p.attention {
                                    "close it for later"
                                } else {
                                    "dismiss"
                                }
                            ),
                            false,
                        );
                        let jump = p.jump.map(|_| {
                            (
                                accessibility::A11Y_POPUPS + 9 + i as u64,
                                format!("Jump to the agent: {}", p.rows.join(" ")),
                                false,
                            )
                        });
                        let settings = p.agent_settings.map(|_| {
                            (
                                accessibility::A11Y_POPUPS + 9 + i as u64,
                                "Open Agent Settings".to_owned(),
                                false,
                            )
                        });
                        std::iter::once(first).chain(jump).chain(settings)
                    })
                    .collect(),
            });
        }
        if let Some(shown) = &self.commands.a11y {
            panel_nodes.push(panels::AccessiblePanel {
                id: super::command_results_a11y::A11Y_COMMANDS,
                label: shown.label.clone(),
                rows: shown.rows.clone(),
            });
        }
        if let Some(shown) = &self.waiting.a11y {
            panel_nodes.push(panels::AccessiblePanel {
                id: super::waiting_a11y::A11Y_WAITING,
                label: shown.label.clone(),
                rows: shown.rows.clone(),
            });
        }
        if self.overlay == Overlay::Bell {
            panel_nodes.push(self.accessible_inbox());
        }
        if let Some(panel) = self.accessible_away() {
            panel_nodes.push(panel);
        }
        if let Some(panel) = self.cx_or_recovery_accessible() {
            panel_nodes.push(panel);
        }
        let window_controls = chrome::window_control_rows(self);
        if !window_controls.is_empty() {
            panel_nodes.push(panels::AccessiblePanel {
                id: chrome::A11Y_WINDOW_CONTROLS,
                label: "Window controls".into(),
                rows: window_controls,
            });
        }
        if geometry
            .left_panel
            .is_some_and(|rect| self.panels.sidebar_view(rect).host[2] > 0.0)
        {
            panel_nodes.push(self.accessible_host_chip());
        }
        if let Some(rect) = geometry.left_panel
            && self.panels.rail_shown()
            && self.panels.sidebar_view(rect).agents.empty.is_some()
        {
            // The rail's quiet tile has no text: say what it stands for.
            panel_nodes.push(panels::AccessiblePanel {
                id: A11Y_RAIL_EMPTY - 1,
                label: "Agents".into(),
                rows: vec![(A11Y_RAIL_EMPTY, RAIL_EMPTY_TEXT.into(), false)],
            });
        }
        if geometry.left_panel.is_some() {
            panel_nodes.insert(0, ids.navigation_panel(&self.panels, self.appearance));
        } else {
            ids.clear_navigation();
        }
        let accessible_tabs: Vec<AccessibleTab> = active_workspace_tabs(&self.last_layout)
            .iter()
            .enumerate()
            .filter_map(|(index, tab)| {
                let selected = tab["id"] == self.tab.as_str();
                Some(AccessibleTab {
                    key: tab["id"].as_str()?.to_owned(),
                    label: super::tab_jump::title_of(self, tab, index),
                    selected,
                    status: self
                        .panels
                        .tab_status(tab["id"].as_str()?)
                        .filter(|_| self.appearance.show_status)
                        .map(super::appearance::Status::label),
                })
            })
            .collect();
        let (settings_controls, settings_notes) = if self.overlay == Overlay::Settings {
            self.settings_tree()
        } else {
            (Vec::new(), Vec::new())
        };
        let settings_focus = self.settings_sheet.as_ref().and_then(|sheet| {
            settings_controls
                .iter()
                .position(|hit| hit.target == sheet.focus)
        });
        // A closed pane's undo notice is announced like any other status change.
        let toast_announcement = self.undo_toast.as_ref().map(|t| {
            let undo = if t.toast.can_undo {
                " Undo is available."
            } else {
                ""
            };
            format!("{}. {}{undo}", t.toast.title, t.toast.body)
        });
        let mut tree = accessibility_tree_with_keys(
            ids,
            accessible_panes,
            &self.focused,
            self.scale,
            match self.overlay {
                Overlay::Palette if self.renaming_sidebar_item() => {
                    AccessibleOverlay::WorkspaceRename {
                        labels: self.sidebar_rename_labels(),
                        action: if self.editing_workspace_color() {
                            "Apply"
                        } else {
                            "Rename"
                        },
                        enabled: self.sidebar_edit_can_apply(),
                        name: &self.query,
                        selected: self.selected,
                    }
                }
                Overlay::Palette if self.form.is_some() => self
                    .form
                    .as_ref()
                    .map_or(AccessibleOverlay::None, AccessibleOverlay::Form),
                Overlay::Palette => AccessibleOverlay::Palette {
                    query: &self.query,
                    actions: &self.filtered,
                    selected: self.selected,
                    choosing: self.pick.as_ref().map(|p| p.announcement()),
                },
                Overlay::Attention => AccessibleOverlay::Attention {
                    approval_text: if approval_text.is_empty() {
                        "Request"
                    } else {
                        &approval_text
                    },
                    controls: &card_controls,
                    focus: self.card_focus,
                    question,
                    focused: self.attention_focused,
                },
                Overlay::Paste => match &paste {
                    Some((text, controls)) => AccessibleOverlay::Attention {
                        approval_text: text,
                        controls,
                        focus: self.paste_focus,
                        question: false,
                        focused: true,
                    },
                    None => AccessibleOverlay::None,
                },
                Overlay::WorkspaceMenu => self
                    .panels
                    .workspace_menu
                    .as_ref()
                    .map_or(AccessibleOverlay::None, |menu| {
                        AccessibleOverlay::SidebarMenu(menu, self.selected)
                    }),
                Overlay::Settings => AccessibleOverlay::Settings {
                    controls: &settings_controls,
                    focused: settings_focus,
                    notes: &settings_notes,
                },
                Overlay::Quit => self
                    .quit
                    .as_ref()
                    .map_or(AccessibleOverlay::None, AccessibleOverlay::Quit),
                Overlay::Confirm => self
                    .confirm
                    .as_ref()
                    .map_or(AccessibleOverlay::None, AccessibleOverlay::Confirm),
                _ => self
                    .strip
                    .as_ref()
                    .filter(|s| self.views.iter().any(|v| v.pane == s.pane))
                    .map_or(AccessibleOverlay::None, AccessibleOverlay::Strip),
            },
            toast_announcement
                .as_deref()
                .unwrap_or_else(|| self.announcement_now()),
            AccessibleLists {
                panels: &panel_nodes,
                tabs: &accessible_tabs,
            },
            &|command| self.command_chord(command),
        );
        self.describe_editors(&mut tree);
        tree
    }
}
