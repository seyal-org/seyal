//! The Connections popover's list (CONN-003): saved hosts as `host.list` reports them, the
//! sections an empty query shows them in, and the ranked rows of a search.
//!
//! Nothing here asks Core for anything: favorites, groups, tags and the last opened time are
//! the profile's own fields, read with the rest of `host.list` (no network access). Rows that
//! are not hosts (Kubernetes contexts, recent remote activity) come from their own modules.

use std::cmp::Reverse;

use serde_json::Value;

use super::App;
use super::chrome::LOCAL_HOST;
use super::connections::Link;
use super::palette;

/// One saved host as `host.list` reports it.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct HostEntry {
    pub id: String,
    pub label: String,
    /// The ssh destination, `user@host` (what `remote.session` takes and a pane row names).
    pub destination: String,
    pub transport: String,
    pub link: Link,
    /// Why the host is not connected, from Core's typed error code.
    pub reason: Option<String>,
    pub group: Option<String>,
    pub tags: Vec<String>,
    pub favorite: bool,
    /// When a pane was last opened from the profile (Unix ms).
    pub last_opened: Option<u64>,
    /// Forwards open on the host now, and its saved forward rules (CONN-005).
    pub forwards_open: usize,
    pub forward_rules: usize,
    /// Active agent grants that name the host (`connections_agents.rs`).
    pub agents: usize,
}

/// The short reason a typed failure code stands for.
fn reason_for(code: &str, message: &str) -> String {
    match code {
        "host_key" => "Host key unknown or changed".to_owned(),
        "connection_dropped" => "The connection was lost".to_owned(),
        "auth_failed" => "Sign-in failed".to_owned(),
        "network" => "Host unreachable".to_owned(),
        "timeout" => "Timed out".to_owned(),
        _ => {
            let text = super::panels::plain(message, 80);
            if text.is_empty() {
                "Connection failed".to_owned()
            } else {
                text
            }
        }
    }
}

pub(super) fn parse_hosts(list: &Value) -> Vec<HostEntry> {
    list.as_array()
        .into_iter()
        .flatten()
        .filter_map(|host| {
            let id = super::panels::plain(host["host_id"].as_str()?, 32);
            let name = super::panels::plain(host["host"].as_str()?, 255);
            let destination = match host["user"].as_str().filter(|u| !u.is_empty()) {
                Some(user) => format!("{}@{name}", super::panels::plain(user, 64)),
                None => name.clone(),
            };
            let label = super::panels::plain(host["label"].as_str().unwrap_or(""), 64);
            let code = host["error"]["code"].as_str().unwrap_or("");
            let (link, reason) = match host["state"].as_str() {
                Some("connected") => (Link::Connected, None),
                Some("failed" | "auth_failed") => {
                    let link = match code {
                        "host_key" => Link::KeyRejected,
                        "connection_dropped" => Link::Lost,
                        _ => Link::Failed,
                    };
                    let message = host["error"]["message"].as_str().unwrap_or("");
                    (link, Some(reason_for(code, message)))
                }
                _ => (Link::Saved, None),
            };
            let text = |key: &str, max: usize| {
                host[key]
                    .as_str()
                    .map(|s| super::panels::plain(s, max))
                    .filter(|s| !s.is_empty())
            };
            Some(HostEntry {
                label: if label.is_empty() {
                    name.clone()
                } else {
                    label
                },
                id,
                destination,
                transport: super::panels::plain(host["transport"].as_str().unwrap_or("ssh"), 16),
                link,
                reason,
                group: text("group", 48),
                tags: host["tags"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .map(|t| super::panels::plain(t, 24))
                    .filter(|t| !t.is_empty())
                    .take(8)
                    .collect(),
                favorite: host["favorite"].as_bool().unwrap_or(false),
                last_opened: host["last_opened_ms"].as_u64(),
                forwards_open: host["forwards_open"].as_u64().unwrap_or(0).min(999) as usize,
                forward_rules: host["forward_rules"].as_u64().unwrap_or(0).min(999) as usize,
                agents: 0,
            })
        })
        .collect()
}

// ---------------------------------------------------------------- rows and actions

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Action {
    /// Switch to a pane that runs on the host.
    Focus,
    /// Open a new pane on the host.
    OpenPane,
    /// Connect a saved host.
    Connect,
    /// Ask again after a lost transport.
    Reconnect,
    /// Ask again after a failure or a rejected host key, saying the person asked (`force`).
    Retry,
    /// Show the host's saved forwards and open ones (`connections_forwards.rs`).
    Forwards,
    /// Show the agent grants that reach the host, each with Revoke (`connections_agents.rs`).
    Agents,
    /// Show the pods of a Kubernetes context (`connections_pods.rs`).
    Pods,
}

impl Action {
    pub(super) fn label(self) -> &'static str {
        match self {
            Action::Focus => "Focus",
            Action::OpenPane => "Open Pane",
            Action::Connect => "Connect",
            Action::Reconnect => "Reconnect",
            Action::Retry => "Retry",
            Action::Forwards => "Forwards",
            Action::Agents => "Agents",
            Action::Pods => "Pods\u{2026}",
        }
    }
}

/// The section a row is listed under. Rows of one section are adjacent; an empty title (the
/// rows of a search) draws no caption.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct Section {
    /// Position among the sections shown, so two sections with the same title stay apart.
    pub order: u16,
    pub title: String,
}

/// What a row stands for.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Kind {
    /// This machine or a saved host.
    #[default]
    Host,
    /// A Kubernetes context (`connections_kube.rs`).
    Context,
    /// A line that only says something, such as why a section cannot be listed.
    Note,
    /// A record of remote activity (`connections_activity.rs`).
    Record(Outcome),
}

/// How a recorded call ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Outcome {
    Done,
    Failed,
    Uncertain,
}

/// One row of the popover.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Item {
    pub kind: Kind,
    /// `None` is this machine. A row that is not a host has an id of its own kind
    /// (`context/NAME`, `record/SEQ`), which no host id can equal.
    pub id: Option<String>,
    pub label: String,
    pub destination: String,
    pub link: Link,
    pub subtitle: String,
    /// Panes that run here, the first of them is what Focus goes to.
    pub panes: Vec<String>,
    pub section: Section,
    pub favorite: bool,
    pub group: Option<String>,
    pub last_opened: Option<u64>,
    /// What a search finds the row by besides its label: destination (an OpenSSH alias saved as
    /// the host is found here), group, tags.
    pub keywords: Vec<String>,
    /// Forwards open on the host, and its saved forward rules.
    pub forwards_open: usize,
    pub forward_rules: usize,
    /// Active agent grants that name the host.
    pub agents: usize,
}

impl Item {
    pub(super) fn actions(&self) -> Vec<Action> {
        match self.kind {
            Kind::Host => {}
            Kind::Context => return vec![Action::OpenPane, Action::Pods],
            Kind::Note | Kind::Record(_) => return Vec::new(),
        }
        let mut out = self.link_actions();
        // A connected saved host, or one with forwards, offers its Forwards view.
        if self.id.is_some()
            && (self.link == Link::Connected || self.forward_rules > 0 || self.forwards_open > 0)
        {
            out.push(Action::Forwards);
        }
        if self.id.is_some() && self.agents > 0 {
            out.push(Action::Agents);
        }
        out
    }

    fn link_actions(&self) -> Vec<Action> {
        match self.link {
            Link::Local => vec![Action::Focus],
            Link::Connected if self.panes.is_empty() => vec![Action::OpenPane],
            Link::Connected => vec![Action::Focus, Action::OpenPane],
            Link::Connecting => vec![Action::OpenPane],
            Link::Lost => vec![Action::Reconnect, Action::OpenPane],
            Link::KeyRejected | Link::Failed => vec![Action::Retry, Action::OpenPane],
            Link::Saved => vec![Action::OpenPane, Action::Connect],
        }
    }

    pub(super) fn live(&self) -> bool {
        self.link.live()
    }
}

fn panes_on(app: &App, host: Option<&HostEntry>) -> Vec<String> {
    let Some(host) = host else {
        return app
            .panels
            .rows
            .iter()
            // A pane whose location Core does not know is not one of this machine's (#431).
            .filter(|row| row.host.is_none() && !row.endpoint_unknown)
            .map(|row| row.pane.clone())
            .collect();
    };
    let unambiguous = app
        .conn
        .hosts
        .iter()
        .filter(|candidate| candidate.destination == host.destination)
        .count()
        == 1;
    app.panels
        .rows
        .iter()
        .filter(|row| {
            row.host.is_some()
                && (row
                    .saved_host
                    .as_ref()
                    .is_some_and(|saved| saved.id == host.id)
                    || (unambiguous
                        && row.saved_host.is_none()
                        && row.host.as_deref() == Some(host.destination.as_str())))
        })
        .map(|row| row.pane.clone())
        .collect()
}

fn count_word(count: usize, one: &str, many: &str) -> String {
    match count {
        0 => String::new(),
        1 => format!(" \u{b7} 1 {one}"),
        n => format!(" \u{b7} {n} {many}"),
    }
}

/// This machine and every saved host, in Core's order, before sections or a search sort them.
fn pool(app: &App) -> Vec<Item> {
    let workspaces = app.last_layout["model"]["workspaces"]
        .as_array()
        .map_or(0, Vec::len);
    let local = Item {
        id: None,
        label: LOCAL_HOST.to_owned(),
        link: Link::Local,
        subtitle: format!(
            "local service{}",
            count_word(workspaces, "workspace", "workspaces")
        ),
        panes: panes_on(app, None),
        keywords: vec!["local".to_owned()],
        ..Item::default()
    };
    let mut all = vec![local];
    for host in &app.conn.hosts {
        let link = if app.conn.connecting.contains(&host.id) {
            Link::Connecting
        } else {
            host.link
        };
        let panes = panes_on(app, Some(host));
        let mut subtitle = format!(
            "{} \u{b7} {} \u{b7} {}",
            host.destination,
            host.transport,
            link.word().to_lowercase()
        );
        if let Some(reason) = host
            .reason
            .as_deref()
            .filter(|_| !link.live() || link == Link::Lost)
        {
            subtitle = format!("{reason} \u{b7} {subtitle}");
        } else {
            subtitle.push_str(&count_word(panes.len(), "pane", "panes"));
            subtitle.push_str(&count_word(host.forwards_open, "forward", "forwards"));
        }
        let keywords = [&host.destination]
            .into_iter()
            .chain(&host.group)
            .chain(&host.tags)
            .cloned()
            .collect();
        all.push(Item {
            id: Some(host.id.clone()),
            label: host.label.clone(),
            destination: host.destination.clone(),
            link,
            subtitle,
            panes,
            favorite: host.favorite,
            group: host.group.clone(),
            last_opened: host.last_opened,
            keywords,
            section: Section::default(),
            forwards_open: host.forwards_open,
            forward_rules: host.forward_rules,
            kind: Kind::Host,
            agents: host.agents,
        });
    }
    all.extend(super::connections_kube::rows(app));
    all.extend(super::connections_activity::rows(app));
    all
}

/// The rows the popover lists: in sections when nothing is typed, else the matches, best first.
pub(super) fn items(app: &App) -> Vec<Item> {
    let query = palette::normalize(app.query.trim());
    if query.is_empty() {
        sectioned(app, pool(app))
    } else {
        ranked(pool(app), &query)
    }
}

pub(super) const LIVE: &str = "Live";
pub(super) const FAVORITES: &str = "Favorites";
pub(super) const RECENT: &str = "Recent";
pub(super) const SAVED: &str = "Saved";
/// How many recently opened hosts the Recent section lists.
pub(super) const RECENT_COUNT: usize = 5;

/// The sections an empty query shows, in order. Each row is listed once, in the first section
/// that claims it, so a connected favorite is under Live. A later section (saved forwards, keys,
/// clusters, activity) is one more line here, in its own module.
fn sectioned(app: &App, mut pool: Vec<Item>) -> Vec<Item> {
    let mut out = Vec::new();
    claim(&mut pool, &mut out, LIVE, Item::live);
    claim(&mut pool, &mut out, FAVORITES, |item| item.favorite);
    recent(&mut pool, &mut out);
    groups(&mut pool, &mut out);
    claim(&mut pool, &mut out, SAVED, |item| item.kind == Kind::Host);
    super::connections_kube::section(&mut pool, &mut out);
    super::connections_activity::section(app, &mut pool, &mut out);
    out
}

/// Moves the rows `keep` accepts, in their order, from `pool` to `out` under `title`.
pub(super) fn claim(
    pool: &mut Vec<Item>,
    out: &mut Vec<Item>,
    title: &str,
    keep: impl Fn(&Item) -> bool,
) {
    let order = out.last().map_or(0, |item| item.section.order + 1);
    let (taken, rest): (Vec<Item>, Vec<Item>) = std::mem::take(pool).into_iter().partition(keep);
    *pool = rest;
    out.extend(taken.into_iter().map(|mut item| {
        item.section = Section {
            order,
            title: title.to_owned(),
        };
        item
    }));
}

/// The last [`RECENT_COUNT`] hosts a pane was opened from, newest first.
fn recent(pool: &mut Vec<Item>, out: &mut Vec<Item>) {
    let mut opened: Vec<(u64, usize)> = pool
        .iter()
        .enumerate()
        .filter_map(|(at, item)| Some((item.last_opened?, at)))
        .collect();
    opened.sort_by_key(|(when, _)| Reverse(*when));
    opened.truncate(RECENT_COUNT);
    let mut newest: Vec<Item> = Vec::new();
    for (_, at) in &opened {
        newest.push(pool[*at].clone());
    }
    let ids: Vec<Option<String>> = newest.iter().map(|item| item.id.clone()).collect();
    pool.retain(|item| !ids.contains(&item.id));
    *pool = newest.into_iter().chain(std::mem::take(pool)).collect();
    claim(pool, out, RECENT, |item| ids.contains(&item.id));
}

/// One section per group, in name order; names that differ only in case are one group (as in
/// `host.list {group}`), titled as the first host spells it.
fn groups(pool: &mut Vec<Item>, out: &mut Vec<Item>) {
    let mut names: Vec<String> = Vec::new();
    for name in pool.iter().filter_map(|item| item.group.as_ref()) {
        if !names
            .iter()
            .any(|seen| seen.to_lowercase() == name.to_lowercase())
        {
            names.push(name.clone());
        }
    }
    names.sort_by_key(|name| name.to_lowercase());
    for name in names {
        let key = name.to_lowercase();
        claim(pool, out, &name, |item| {
            item.group
                .as_deref()
                .is_some_and(|g| g.to_lowercase() == key)
        });
    }
}

/// The rows a lowercased query matches, best first. The label counts most; the
/// destination, group and tags find a row too. Within a rank favorites come first, then the most
/// recently opened, then Core's order.
fn ranked(pool: Vec<Item>, query: &str) -> Vec<Item> {
    let words = palette::query_words(query);
    let mut scored: Vec<(u8, Item)> = pool
        .into_iter()
        .filter_map(|item| Some((score(&item, query, &words)?, item)))
        .collect();
    scored.sort_by_key(|(rank, item)| (*rank, !item.favorite, Reverse(item.last_opened)));
    scored.into_iter().map(|(_, item)| item).collect()
}

/// A row's rank for a query (lower is better), from [`palette::text_rank`] of its label and of
/// its other words: a label that starts with the query beats a destination that does, and any
/// close match beats letters scattered in order.
pub(super) fn score(item: &Item, query: &str, words: &str) -> Option<u8> {
    let label = palette::text_rank(&item.label, query, words).map(|rank| match rank {
        0 => 0,
        1 => 1,
        2 => 3,
        3 => 4,
        _ => 7,
    });
    let other = item
        .keywords
        .iter()
        .filter_map(|word| palette::text_rank(word, query, words))
        .min()
        .map(|rank| match rank {
            0 | 1 => 2,
            2 => 5,
            3 => 6,
            _ => 8,
        });
    label.into_iter().chain(other).min()
}

#[cfg(test)]
#[path = "connections_list_tests.rs"]
mod tests;
