//! What fits this place (I1.1): with nothing typed, search first lists up to five commands that
//! suit where the person is (a plain shell, an agent pane, a cluster pane, a server pane or the
//! Connections page). The commands are data: one table per place, a documented default. The rows
//! themselves are Core's, so availability and the denial text are Core's; a command that cannot
//! run here is never listed first, and a command never stands twice.

use serde_json::{Value, json};

use super::palette_rows::key_of;

/// Most rows under the place's heading.
pub(super) const HERE_ROWS: usize = 5;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Place {
    Shell,
    Agent,
    /// A pane opened on a Kubernetes context (its name, when known).
    Cluster(Option<String>),
    Server,
    Connections,
}

/// The commands of each place, best first. Every id is a typed Core action (or a palette row key).
const SHELL: &[&str] = &[
    "agent.start",
    "pane.split",
    "worktree.create",
    "session.find",
];
const AGENT: &[&str] = &[
    "agent.handover",
    "agent.rename",
    "agent.snooze",
    "agent.interrupt",
];
const CLUSTER: &[&str] = &[
    "kube.pods",
    "kube.logs_pane",
    "kube.exec_pane",
    "kube.port_forward",
    "pane.split",
];
const SERVER: &[&str] = &[
    "host.copy_to",
    "host.copy_from",
    "forward.open",
    "host.disconnect",
    "pane.split",
];
const CONNECTIONS: &[&str] = &[
    "host.add",
    "host.check",
    "host.connect",
    "forward.open",
    "host.import_ssh_config",
];

impl Place {
    pub(super) fn commands(&self) -> &'static [&'static str] {
        match self {
            Place::Shell => SHELL,
            Place::Agent => AGENT,
            Place::Cluster(_) => CLUSTER,
            Place::Server => SERVER,
            Place::Connections => CONNECTIONS,
        }
    }

    /// The heading over the rows.
    pub(super) fn heading(&self) -> String {
        match self {
            Place::Shell => "For this shell".into(),
            Place::Agent => "For this agent".into(),
            Place::Cluster(Some(context)) => format!("For {context}"),
            Place::Cluster(None) => "For this cluster".into(),
            Place::Server => "For this server".into(),
            Place::Connections => "For Connections".into(),
        }
    }
}

/// Whether a command interrupts, stops, closes, deletes, sends or asks first. Such a command
/// never stands first: Return by habit must not do harm.
pub(super) fn risky(id: &str, row: &Value) -> bool {
    const WORDS: &[&str] = &[
        "interrupt",
        "close",
        "stop",
        "terminate",
        "delete",
        "remove",
        "send",
        "broadcast",
        "reset",
        "disconnect",
        "kill",
        "cancel",
        "revert",
        "clear",
        "quit",
        "shutdown",
    ];
    WORDS.iter().any(|w| id.contains(w))
        || row["confirm"] == true
        || row["args"]
            .as_array()
            .is_some_and(|args| args.iter().any(|a| a["name"] == "confirm"))
}

/// The rows of `place` among `rows` (Core's and the window's), each under the place's heading.
/// `taken` are the keys already listed higher up (Favorites, Recent), which are not repeated.
pub(super) fn rows(place: &Place, rows: &[Value], taken: &[String]) -> Vec<Value> {
    let heading = place.heading();
    let mut out: Vec<Value> = Vec::new();
    for id in place.commands() {
        if out.len() == HERE_ROWS {
            break;
        }
        let Some(row) = rows.iter().find(|row| {
            key_of(row) == *id
                && row["available"] != false
                && row["more"] != true
                && row["palette_destination"].is_null()
        }) else {
            continue;
        };
        if taken.iter().any(|key| key == id) {
            continue;
        }
        let mut row = row.clone();
        row["section"] = json!(heading);
        // The place names it, so it is listed here although browsing otherwise hides advanced
        // commands; it is not an advanced row under this heading.
        row["advanced"] = json!(false);
        out.push(row);
    }
    // Harmless rows first, in table order; a risky one is only ever listed after them.
    out.sort_by_key(|row| risky(key_of(row), row));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pool() -> Vec<Value> {
        [
            "agent.start",
            "pane.split",
            "worktree.create",
            "session.find",
            "x.y",
            "agent.handover",
            "agent.interrupt",
            "kube.pods",
            "host.copy_to",
        ]
        .iter()
        .map(|id| json!({"name": id, "title": id, "available": true}))
        .collect()
    }

    #[test]
    fn each_place_lists_its_own_commands_under_its_heading_at_most_five() {
        let pool = pool();
        let shell = rows(&Place::Shell, &pool, &[]);
        assert_eq!(shell.len(), 4);
        assert!(shell.iter().all(|r| r["section"] == "For this shell"));
        assert_eq!(shell[0]["name"], "agent.start");
        let agent = rows(&Place::Agent, &pool, &[]);
        assert_eq!(agent[0]["name"], "agent.handover");
        assert_eq!(agent[0]["section"], "For this agent");
        let cluster = rows(&Place::Cluster(Some("prod-eu".into())), &pool, &[]);
        assert_eq!(cluster[0]["section"], "For prod-eu");
        assert_eq!(cluster[0]["name"], "kube.pods");
        assert_eq!(rows(&Place::Server, &pool, &[])[0]["name"], "host.copy_to");
        assert_eq!(Place::Connections.heading(), "For Connections");
    }

    #[test]
    fn no_place_ever_lists_a_risky_command_first() {
        for place in [
            Place::Shell,
            Place::Agent,
            Place::Cluster(None),
            Place::Server,
            Place::Connections,
        ] {
            let pool: Vec<Value> = place
                .commands()
                .iter()
                .rev()
                .map(|id| json!({"name": id, "title": id, "available": true}))
                .collect();
            let listed = rows(&place, &pool, &[]);
            assert!(!listed.is_empty());
            assert!(
                !risky(key_of(&listed[0]), &listed[0]),
                "{place:?} starts with {}",
                key_of(&listed[0])
            );
        }
        let agent = rows(
            &Place::Agent,
            &Place::Agent
                .commands()
                .iter()
                .map(|id| json!({"name": id, "available": true}))
                .collect::<Vec<_>>(),
            &[],
        );
        assert_eq!(key_of(agent.last().unwrap()), "agent.interrupt");
        let asks = json!({"name":"x.y","args":[{"name":"confirm"}]});
        assert!(risky("x.y", &asks));
    }

    #[test]
    fn what_cannot_run_is_not_listed_and_a_command_never_stands_twice() {
        let mut pool = pool();
        pool[0]["available"] = json!(false);
        let shell = rows(&Place::Shell, &pool, &["pane.split".into()]);
        let names: Vec<_> = shell.iter().filter_map(|r| r["name"].as_str()).collect();
        assert_eq!(names, ["worktree.create", "session.find"]);
    }
}
