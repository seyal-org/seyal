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

/// What a command needs that only the place can give.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Needs {
    Nothing,
    /// A saved host: the focused pane's, or the one selected on the Connections page.
    Host,
    /// A Kubernetes context: the focused pane's.
    Context,
}

/// One command of a place: its id, what it needs and whether Return opens something (a form, a
/// list or a view) rather than doing it at once.
#[derive(Clone, Copy, Debug)]
pub(super) struct Command {
    id: &'static str,
    needs: Needs,
    opens: bool,
}

const fn cmd(id: &'static str, needs: Needs, opens: bool) -> Command {
    Command { id, needs, opens }
}

/// The commands of each place, best first. Every id is a typed Core action (or a palette row key).
const SHELL: &[Command] = &[
    cmd("agent.start", Needs::Nothing, true),
    cmd("pane.split", Needs::Nothing, false),
    cmd("worktree.create", Needs::Nothing, true),
    cmd("session.find", Needs::Nothing, true),
];
const AGENT: &[Command] = &[
    cmd("agent.handover", Needs::Nothing, true),
    cmd("agent.rename", Needs::Nothing, true),
    cmd("agent.snooze", Needs::Nothing, true),
    cmd("agent.interrupt", Needs::Nothing, false),
];
const CLUSTER: &[Command] = &[
    cmd("kube.pods", Needs::Context, true),
    cmd("kube.logs_pane", Needs::Context, true),
    cmd("kube.exec_pane", Needs::Context, true),
    cmd("kube.port_forward", Needs::Context, true),
    cmd("pane.split", Needs::Nothing, false),
];
const SERVER: &[Command] = &[
    cmd("host.copy_to", Needs::Host, true),
    cmd("host.copy_from", Needs::Host, true),
    cmd("forward.open", Needs::Host, true),
    cmd("host.disconnect", Needs::Host, false),
    cmd("pane.split", Needs::Nothing, false),
];
const CONNECTIONS: &[Command] = &[
    cmd("host.add", Needs::Nothing, true),
    cmd("host.check", Needs::Host, false),
    cmd("host.connect", Needs::Host, false),
    cmd("forward.open", Needs::Host, true),
    cmd("host.import_ssh_config", Needs::Nothing, false),
];

/// What the focused pane or the Connections selection can give the place's commands.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct Target {
    pub host_id: Option<String>,
    pub host_label: Option<String>,
    pub context: Option<String>,
    pub namespace: Option<String>,
}

impl Place {
    fn table(&self) -> &'static [Command] {
        match self {
            Place::Shell => SHELL,
            Place::Agent => AGENT,
            Place::Cluster(_) => CLUSTER,
            Place::Server => SERVER,
            Place::Connections => CONNECTIONS,
        }
    }

    /// The ids of the place's commands, best first.
    pub(super) fn commands(&self) -> Vec<&'static str> {
        self.table().iter().map(|c| c.id).collect()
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

    /// The heading, naming the host the rows act on when there is one.
    fn heading_for(&self, target: &Target) -> String {
        match (self, target.host_label.as_deref()) {
            (Place::Server, Some(host)) => format!("For {host}"),
            (Place::Connections, Some(host)) => format!("For Connections: {host}"),
            _ => self.heading(),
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
/// A command that needs a host or context the place cannot give is left out; one that can get it
/// has it filled in, so it is never asked for. `opens` marks what Return opens rather than does.
pub(super) fn rows(place: &Place, rows: &[Value], taken: &[String], target: &Target) -> Vec<Value> {
    let heading = place.heading_for(target);
    let mut out: Vec<Value> = Vec::new();
    for command in place.table() {
        if out.len() == HERE_ROWS {
            break;
        }
        let id = command.id;
        let Some(row) = rows.iter().find(|row| {
            key_of(row) == id
                && row["available"] != false
                && row["more"] != true
                && row["palette_destination"].is_null()
        }) else {
            continue;
        };
        if taken.iter().any(|key| key == id) {
            continue;
        }
        let mut preset = row["preset"].as_object().cloned().unwrap_or_default();
        match command.needs {
            Needs::Nothing => {}
            Needs::Host => match &target.host_id {
                Some(host) => {
                    preset.insert("host_id".into(), json!(host));
                }
                None => continue,
            },
            Needs::Context => match &target.context {
                Some(context) => {
                    preset.insert("context".into(), json!(context));
                    if let Some(namespace) = &target.namespace {
                        preset.insert("namespace".into(), json!(namespace));
                    }
                }
                None => continue,
            },
        }
        let mut row = row.clone();
        row["preset"] = Value::Object(preset);
        row["section"] = json!(heading);
        // The place names it, so it is listed here although browsing otherwise hides advanced
        // commands; it is not an advanced row under this heading.
        row["advanced"] = json!(false);
        row["opens"] = json!(command.opens && row["form"] != "run" && !risky(id, &row));
        out.push(row);
    }
    // Harmless rows first, in table order; a risky one is only ever listed after them.
    out.sort_by_key(|row| risky(key_of(row), row));
    out
}

/// The row Return reaches first with nothing typed: the first row that opens a form, a list or a
/// view, or goes to a tab. Never one that acts at once, is risky or asks first. `None` leaves the
/// choice to the list's own first row.
pub(super) fn first_to_open(rows: &[Value], jump_section: &str) -> Option<usize> {
    rows.iter().position(|row| {
        row["available"] != false && (row["opens"] == true || row["section"] == jump_section)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn full() -> Target {
        Target {
            host_id: Some("h1".into()),
            host_label: Some("Prod".into()),
            context: Some("prod-eu".into()),
            namespace: None,
        }
    }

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
        let shell = rows(&Place::Shell, &pool, &[], &full());
        assert_eq!(shell.len(), 4);
        assert!(shell.iter().all(|r| r["section"] == "For this shell"));
        assert_eq!(shell[0]["name"], "agent.start");
        let agent = rows(&Place::Agent, &pool, &[], &full());
        assert_eq!(agent[0]["name"], "agent.handover");
        assert_eq!(agent[0]["section"], "For this agent");
        let cluster = rows(&Place::Cluster(Some("prod-eu".into())), &pool, &[], &full());
        assert_eq!(cluster[0]["section"], "For prod-eu");
        assert_eq!(cluster[0]["name"], "kube.pods");
        assert_eq!(
            rows(&Place::Server, &pool, &[], &full())[0]["name"],
            "host.copy_to"
        );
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
            let listed = rows(&place, &pool, &[], &full());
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
            &full(),
        );
        assert_eq!(key_of(agent.last().unwrap()), "agent.interrupt");
        let asks = json!({"name":"x.y","args":[{"name":"confirm"}]});
        assert!(risky("x.y", &asks));
    }

    #[test]
    fn what_cannot_run_is_not_listed_and_a_command_never_stands_twice() {
        let mut pool = pool();
        pool[0]["available"] = json!(false);
        let shell = rows(&Place::Shell, &pool, &["pane.split".into()], &full());
        let names: Vec<_> = shell.iter().filter_map(|r| r["name"].as_str()).collect();
        assert_eq!(names, ["worktree.create", "session.find"]);
    }

    #[test]
    fn what_needs_a_host_or_context_the_place_cannot_give_is_left_out() {
        let mut pool = pool();
        pool.push(json!({"name": "pane.split", "available": true, "form": "run"}));
        let none = Target::default();
        assert_eq!(
            rows(&Place::Server, &pool, &[], &none).len(),
            1,
            "only pane.split is left"
        );
        let cluster = rows(&Place::Cluster(None), &pool, &[], &full());
        assert_eq!(cluster[0]["preset"]["context"], "prod-eu");
        let server = rows(&Place::Server, &pool, &[], &full());
        assert_eq!(server[0]["preset"]["host_id"], "h1");
        assert_eq!(server[0]["section"], "For Prod");
    }

    #[test]
    fn the_first_row_to_open_is_never_one_that_runs_at_once() {
        let mut pool = pool();
        pool.push(json!({"name": "pane.split", "available": true, "form": "run"}));
        pool.insert(0, json!({"name": "agent.interrupt", "available": true}));
        let list = rows(&Place::Shell, &pool, &[], &full());
        assert_eq!(list[0]["name"], "agent.start");
        assert_eq!(first_to_open(&list, "Tabs"), Some(0));
        let only = [json!({"name": "pane.split", "available": true, "form": "run"})];
        let split = rows(&Place::Shell, &only, &[], &full());
        assert_eq!(key_of(&split[0]), "pane.split");
        assert_eq!(split[0]["opens"], false);
        assert_eq!(first_to_open(&split, "Tabs"), None);
    }
}
