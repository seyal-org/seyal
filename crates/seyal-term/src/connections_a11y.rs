//! The Connections popover for a screen reader: its rows, the host chip, and presses on them.

use super::{
    A11Y_CONNECTIONS, A11Y_CONNECTIONS_ADD, A11Y_CONNECTIONS_IMPORT, A11Y_CONNECTIONS_IMPORT_VIEW,
    A11Y_CONNECTIONS_KEYS, A11Y_CONNECTIONS_SEARCH, A11Y_CONNECTIONS_SSH, A11Y_HOST_CHIP,
    A11Y_STRIDE, App, FAVORITE_SLOT, Kind, Overlay, Target, items,
};

impl App {
    /// The accessibility rows: each row, then each of its actions, then Add Host.
    pub(in crate::app) fn accessible_connections(&self) -> crate::app::panels::AccessiblePanel {
        if let Some(view) = &self.conn.agents {
            return self.accessible_agents(view);
        }
        if let Some(view) = &self.conn.import {
            return crate::app::panels::AccessiblePanel {
                id: A11Y_CONNECTIONS,
                label: "Import from SSH Config".into(),
                rows: self.accessible_ssh_import(view, A11Y_CONNECTIONS_IMPORT_VIEW),
            };
        }
        if self.conn.keys.open {
            return self.accessible_keys();
        }
        if let Some(view) = &self.conn.forwards {
            return self.accessible_forwards(view);
        }
        if let Some(view) = &self.conn.pods {
            return self.accessible_pods(view);
        }
        let all = items(self);
        let mut rows = Vec::new();
        for (index, item) in all.iter().enumerate() {
            let place = match item.panes.len() {
                0 => String::new(),
                1 => ", 1 pane".to_owned(),
                n => format!(", {n} panes"),
            };
            let mut name = if item.kind != Kind::Host {
                // A context or a record: its words say what it is.
                let what = match item.kind {
                    Kind::Context => "Kubernetes context ",
                    _ => "",
                };
                format!("{what}{}, {}", item.label, item.subtitle)
            } else if item.id.is_none() {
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
            if item.favorite {
                name.push_str(", favorite");
            }
            if let Some(group) = &item.group {
                name.push_str(&format!(", group {group}"));
            }
            if !item.section.title.is_empty() {
                name.push_str(&format!(", in {}", item.section.title));
            }
            let base = A11Y_CONNECTIONS + 1 + (index as u64) * A11Y_STRIDE;
            rows.push((base, name, index == self.selected));
            for (k, action) in item.actions().into_iter().enumerate() {
                rows.push((
                    base + 1 + k as u64,
                    format!("{}: {}", action.label(), item.label),
                    false,
                ));
            }
            // The last slot of a saved host's row is its favorite toggle (rows offer at most
            // three actions).
            if item.id.is_some() && item.kind == Kind::Host {
                let verb = if item.favorite {
                    "Remove from Favorites"
                } else {
                    "Add to Favorites"
                };
                rows.push((
                    base + FAVORITE_SLOT,
                    format!("{verb}: {}", item.label),
                    false,
                ));
            }
        }
        rows.insert(
            0,
            (
                A11Y_CONNECTIONS_SEARCH,
                format!("Search hosts, groups and tags: {}", self.query),
                false,
            ),
        );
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
        rows.push((
            A11Y_CONNECTIONS_IMPORT,
            "Import from SSH Config".to_owned(),
            self.selected == all.len() + 2,
        ));
        rows.push((
            A11Y_CONNECTIONS_KEYS,
            "SSH Keys".to_owned(),
            self.selected == all.len() + 3,
        ));
        crate::app::panels::AccessiblePanel {
            id: A11Y_CONNECTIONS,
            label: "Connections".into(),
            rows,
        }
    }

    /// The host chip as one accessibility row.
    pub(in crate::app) fn accessible_host_chip(&self) -> crate::app::panels::AccessiblePanel {
        let chip = self.host_chip();
        crate::app::panels::AccessiblePanel {
            id: A11Y_HOST_CHIP - 1,
            label: "Host".into(),
            rows: vec![(
                A11Y_HOST_CHIP,
                match chip.forwards {
                    0 => format!("Host {}. Opens Connections", chip.label),
                    1 => format!(
                        "Host {}. 1 forward open on saved hosts. Opens Connections",
                        chip.label
                    ),
                    n => format!(
                        "Host {}. {n} forwards open on saved hosts. Opens Connections",
                        chip.label
                    ),
                },
                self.overlay == Overlay::Connections,
            )],
        }
    }

    /// A screen reader's press on a row, an action or Add Host. True when it was one of ours.
    pub(in crate::app) fn accessible_connections_click(&mut self, node: accesskit::NodeId) -> bool {
        if node.0 == A11Y_HOST_CHIP {
            self.toggle_connections();
            self.sync();
            return true;
        }
        if self.overlay != Overlay::Connections {
            return false;
        }
        if self.conn.agents.is_some() {
            let took = self.accessible_agents_click(node);
            self.sync();
            return took;
        }
        if self.conn.keys.open {
            return self.accessible_keys_click(node);
        }
        if node.0 == A11Y_CONNECTIONS_KEYS {
            self.run_connection_target(Target::Keys);
            self.sync();
            return true;
        }
        if node.0 == A11Y_CONNECTIONS_SEARCH {
            return true;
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
        if node.0 == A11Y_CONNECTIONS_IMPORT {
            self.run_connection_target(Target::ImportSshConfig);
            self.sync();
            return true;
        }
        if self.conn.forwards.is_some() {
            let took = self.accessible_forwards_click(node);
            self.sync();
            return took;
        }
        if self.conn.pods.is_some() {
            let took = self.accessible_pods_click(node);
            self.sync();
            return took;
        }
        if self.conn.import.is_some() {
            if let Some(slot) = node.0.checked_sub(A11Y_CONNECTIONS_IMPORT_VIEW) {
                self.accessible_ssh_import_click(slot);
                self.sync();
            }
            return true;
        }
        let Some(slot) = node.0.checked_sub(A11Y_CONNECTIONS + 1) else {
            return false;
        };
        let all = items(self);
        let Some(item) = all.get((slot / A11Y_STRIDE) as usize) else {
            return false;
        };
        let actions = item.actions();
        let k = (slot % A11Y_STRIDE) as usize;
        if k == FAVORITE_SLOT as usize {
            if let Some(id) = item.id.clone() {
                self.toggle_connection_favorite(&id);
                self.sync();
            }
            return true;
        }
        let action = if k == 0 {
            actions.first().copied()
        } else {
            actions.get(k - 1).copied()
        };
        if let Some(action) = action {
            self.run_connection_target(Target::Run {
                id: item.id.clone(),
                action,
            });
            self.sync();
        }
        true
    }
}
