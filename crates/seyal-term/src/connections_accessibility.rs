//! Accessible connection rows and actions.

use super::*;

impl super::super::App {
    /// The accessibility rows: each row, then each of its actions, then Add Host.
    pub(crate) fn accessible_connections(&self) -> super::super::panels::AccessiblePanel {
        let all = items(self);
        let mut rows = Vec::new();
        let mut nodes = self.conn.nodes.borrow_mut();
        nodes.row_ids.retain(|(id, connection), _| {
            id.as_ref().is_none_or(|id| {
                self.conn
                    .hosts
                    .iter()
                    .any(|host| &host.id == id && &host.connection == connection)
            })
        });
        for (index, item) in all.iter().enumerate() {
            let place = match item.panes.len() {
                0 => String::new(),
                1 => ", 1 pane".to_owned(),
                n => format!(", {n} panes"),
            };
            let name = if item.id.is_none() {
                format!("{}, local, {}{place}", item.label, item.link.word())
            } else {
                format!(
                    "{}, {}, {}, {}{place}",
                    item.label,
                    item.destination,
                    item.link.word(),
                    item.subtitle.split(" \u{b7} ").next().unwrap_or("")
                )
            };
            let key = (item.id.clone(), item.connection.clone());
            let base = if let Some(id) = nodes.row_ids.get(&key) {
                *id
            } else {
                let id = A11Y_CONNECTIONS_ROWS + nodes.next;
                if id >= A11Y_CONNECTIONS_ROWS_END {
                    continue;
                }
                nodes.next += 8;
                nodes.row_ids.insert(key, id);
                id
            };
            rows.push((base, name, index == self.selected));
            for action in item.actions() {
                rows.push((
                    base + 1 + action as u64,
                    format!("{}: {}", action.label(), item.label),
                    false,
                ));
            }
        }
        rows.push((
            A11Y_CONNECTIONS_ADD,
            "Add Host".to_owned(),
            self.selected == all.len(),
        ));
        rows.push((
            A11Y_CONNECTIONS_SSH,
            "Open SSH Pane Here".to_owned(),
            self.selected == all.len() + 1,
        ));
        super::super::panels::AccessiblePanel {
            id: A11Y_CONNECTIONS,
            label: "Connections".into(),
            rows,
        }
    }

    /// The host chip as one accessibility row.
    pub(crate) fn accessible_host_chip(&self) -> super::super::panels::AccessiblePanel {
        let chip = self.host_chip();
        super::super::panels::AccessiblePanel {
            id: A11Y_HOST_CHIP - 1,
            label: "Host".into(),
            rows: vec![(
                A11Y_HOST_CHIP,
                format!("Host {}. Opens Connections", chip.label),
                self.overlay == Overlay::Connections,
            )],
        }
    }

    /// A screen reader's press on a row, an action or Add Host. True when it was one of ours.
    pub(crate) fn accessible_connections_click(&mut self, node: accesskit::NodeId) -> bool {
        if node.0 == A11Y_HOST_CHIP {
            self.toggle_connections();
            self.sync();
            return true;
        }
        if self.overlay != Overlay::Connections {
            return false;
        }
        if node.0 == A11Y_CONNECTIONS_ADD {
            self.run_connection_target(Target::AddHost);
            self.sync();
            return true;
        }
        if node.0 == A11Y_CONNECTIONS_SSH {
            self.run_connection_target(Target::SshPane);
            self.sync();
            return true;
        }
        let Some(target) = self.accessible_connection_target(node) else {
            return false;
        };
        self.run_connection_target(target);
        self.sync();
        true
    }

    pub(super) fn accessible_connection_target(&self, node: accesskit::NodeId) -> Option<Target> {
        let offset = node.0 % 8;
        let base = node.0 - offset;
        let nodes = self.conn.nodes.borrow();
        let ((id, connection), _) = nodes.row_ids.iter().find(|(_, value)| **value == base)?;
        let row = items(self)
            .into_iter()
            .find(|item| &item.id == id && &item.connection == connection)?;
        let mut actions = row.actions().into_iter();
        let action = if offset == 0 {
            actions.next()
        } else {
            actions.find(|action| 1 + *action as u64 == offset)
        }?;
        Some(Target::RunObserved {
            id: row.id,
            connection: row.connection,
            action,
        })
    }
}
