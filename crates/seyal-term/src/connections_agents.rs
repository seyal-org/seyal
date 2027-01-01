//! The words of agent access: what each live grant of `token.list` (a local record) reaches on
//! saved hosts, ssh destinations and Kubernetes contexts, for the Agent Access page, a host's tab
//! and the count beside it. What a grant reaches and can do there is the service's answer
//! (`remote`); a service from before it is read from the grant's lists, never for less, and
//! worded as what may be.

use serde_json::Value;

/// How far a grant goes on hosts, or on contexts.
#[derive(Debug, Default, PartialEq, Eq)]
enum Reach {
    All,
    /// Only these, exactly as the grant names them.
    Named(Vec<String>),
    #[default]
    Nothing,
}

impl Reach {
    fn named(&self) -> &[String] {
        match self {
            Reach::Named(named) => named,
            _ => &[],
        }
    }
}

/// An ssh destination a grant names, as the service says it.
struct Destination {
    to: String,
    /// The saved hosts on the machine it names.
    host_ids: Vec<String>,
    /// Those of them it names as they are saved.
    own_ids: Vec<String>,
    /// It is protected now, whether or not it is one of them.
    protected: bool,
    /// The entry is shaped like a saved host's id as well: it is that host's row, or a removed
    /// host's, besides being an ssh name.
    literal: bool,
}

/// One live grant.
#[derive(Default)]
struct Grant {
    /// Exactly as the service says it: it is what Stop Access sends.
    token_id: String,
    label: String,
    hosts: Reach,
    contexts: Reach,
    /// What it can do on a saved host, in a context, and on an ssh destination.
    host_can: Vec<String>,
    kube_can: Vec<String>,
    destination_can: Vec<String>,
    /// The entries of its host list that are ssh destinations.
    destinations: Vec<Destination>,
    protected: bool,
    /// The service says it may not reach protected targets.
    unprotected: bool,
    expires: Option<u64>,
    /// The service said what it reaches; else the words are what may be.
    sure: bool,
}

/// One row: the grant to stop, its name and what it may do there.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Row {
    pub token_id: String,
    pub label: String,
    pub detail: String,
}

/// The rows under one heading of the page.
#[derive(Debug)]
pub(super) struct Group {
    /// Which group this is, apart from its title: two names may be drawn alike.
    pub key: String,
    pub title: String,
    pub rows: Vec<Row>,
}

fn strings(value: &Value) -> Option<Vec<String>> {
    value.as_array().map(|all| {
        all.iter()
            .filter_map(|v| v.as_str().map(str::to_owned))
            .collect()
    })
}

/// `remote`'s word for hosts or contexts, with the grant's own list. A word or a list that does
/// not read is taken for everything.
fn said(word: &Value, named: &Value) -> (Reach, bool) {
    match (word.as_str(), strings(named)) {
        (Some("none"), _) => (Reach::Nothing, true),
        (Some("listed"), Some(named)) => (Reach::Named(named), true),
        (Some("all"), _) => (Reach::All, true),
        _ => (Reach::All, false),
    }
}

fn parse(grant: &Value) -> Option<Grant> {
    let live = grant["active"] == true && grant["revoked"] != true;
    let token_id = grant["token_id"].as_str().filter(|_| live)?.to_owned();
    let label = super::panels::plain(grant["label"].as_str().unwrap_or(""), 64);
    let label = if label.is_empty() {
        "Agent grant".to_owned()
    } else {
        label
    };
    let remote = &grant["remote"];
    let mut read = if remote["host_can"].is_array() {
        from_remote(grant)
    } else {
        from_lists(grant)
    };
    read.token_id = token_id;
    read.label = label;
    read.protected = grant["protected"] == true;
    read.unprotected = grant["protected"] == false;
    read.expires = grant["expires"].as_u64();
    Some(read)
}

/// What the service says the grant reaches; the rest is filled in by [`parse`].
fn from_remote(grant: &Value) -> Grant {
    let remote = &grant["remote"];
    let (hosts, hosts_sure) = said(&remote["hosts"], &grant["hosts"]);
    let (contexts, contexts_sure) = said(&remote["kube_contexts"], &grant["kube_contexts"]);
    let destinations = remote["destinations"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|d| {
            let to = d["to"].as_str()?.to_owned();
            Some(Destination {
                to,
                host_ids: strings(&d["host_ids"]).unwrap_or_default(),
                own_ids: strings(&d["own_ids"]).unwrap_or_default(),
                protected: d["protected"] == true,
                literal: d["literal"] == true,
            })
        })
        .collect();
    Grant {
        hosts,
        contexts,
        host_can: strings(&remote["host_can"]).unwrap_or_default(),
        kube_can: strings(&remote["kube_can"]).unwrap_or_default(),
        destination_can: strings(&remote["destination_can"]).unwrap_or_default(),
        destinations,
        sure: hosts_sure && contexts_sure,
        ..Grant::default()
    }
}

/// A service from before `remote` says what it reaches: a grant with no list at all reaches
/// everything, and its families say what it may do.
fn from_lists(grant: &Value) -> Grant {
    let free = ["sessions", "panes", "hosts", "kube_contexts"]
        .iter()
        .all(|list| grant[*list].is_null());
    let reach = |list: &str| match strings(&grant[list]) {
        Some(named) => Reach::Named(named),
        None if free => Reach::All,
        None => Reach::Nothing,
    };
    let held = strings(&grant["families"]);
    let holds = |family: &str| held.as_ref().is_none_or(|h| h.iter().any(|x| x == family));
    let of = |words: &[(&str, &str)]| -> Vec<String> {
        words
            .iter()
            .filter(|(_, family)| holds(family))
            .map(|(word, _)| (*word).to_owned())
            .collect()
    };
    let mut host_can = of(&[
        ("exec", "exec"),
        ("open_pane", "open_pane"),
        ("forward", "forward"),
        ("copy", "copy"),
    ]);
    host_can.push("connect".to_owned());
    if held.is_none() {
        host_can.push("edit".to_owned());
    }
    let (hosts, destination_can) = (
        reach("hosts"),
        of(&[
            ("exec", "exec"),
            ("files", "exec"),
            ("open_pane", "open_pane"),
        ]),
    );
    Grant {
        // Destinations are not told apart from saved hosts by such a service.
        destination_can: if hosts == Reach::All {
            destination_can
        } else {
            Vec::new()
        },
        hosts,
        contexts: reach("kube_contexts"),
        host_can,
        kube_can: of(&[
            ("pods", "kube.read"),
            ("logs", "kube.read"),
            ("exec", "kube.exec"),
            ("port_forward", "kube.exec"),
            ("open_pane", "open_pane"),
        ]),
        ..Grant::default()
    }
}

fn grants(list: &Value) -> Vec<Grant> {
    list.as_array()
        .into_iter()
        .flatten()
        .filter_map(parse)
        .collect()
}

/// How many live grants reach `host_id`, from a `token.list` answer.
pub(super) fn count_for(list: &Value, host_id: &str) -> usize {
    grants(list)
        .iter()
        .filter(|g| g.on(host_id).is_some())
        .count()
}

/// How many live grants reach a host or a context: those the page has a row for.
pub(super) fn count_reaching(list: &Value) -> usize {
    let reaches = |r: &Reach| *r == Reach::All || !r.named().is_empty();
    grants(list)
        .iter()
        .filter(|g| reaches(&g.hosts) || reaches(&g.contexts))
        .count()
}

// ---------------------------------------------------------------- protected targets

/// What is known of the protected targets, as the labels apply now (the switch included).
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Protection {
    /// Protection is on.
    on: bool,
    /// The contexts whose label is protected.
    contexts: Vec<String>,
}

impl Protection {
    /// From a `connections.environments` answer; `None` when it says nothing, so that nothing
    /// is guessed.
    pub(super) fn parse(reply: &Value) -> Option<Self> {
        let on = reply["protection"].as_bool()?;
        let mut seen: Vec<&str> = Vec::new();
        let mut contexts = Vec::new();
        // The first label that lists a context is its label, as Core takes it.
        for label in reply["labels"].as_array()? {
            let named = label["contexts"].as_array().into_iter().flatten();
            for context in named.filter_map(Value::as_str) {
                if !seen.contains(&context) {
                    seen.push(context);
                    if label["protected"] == true {
                        contexts.push(context.to_owned());
                    }
                }
            }
        }
        Some(Self { on, contexts })
    }
}

// ---------------------------------------------------------------- the page's words

/// `48 min left`, from the expiry and the current time (both Unix seconds).
pub(super) fn left_words(expires: u64, now: u64) -> String {
    let left = expires.saturating_sub(now);
    match left {
        0 => "expired".to_owned(),
        1..=59 => "under a minute left".to_owned(),
        60..=3599 => format!("{} min left", left / 60),
        3600..=86_399 => format!("{} h left", left / 3600),
        86_400..=172_799 => "1 day left".to_owned(),
        _ => format!("{} days left", left / 86_400),
    }
}

fn listed(parts: &[String], none: &str) -> String {
    match parts {
        [] => none.to_owned(),
        [one] => one.clone(),
        [first, last] => format!("{first}, and {last}"),
        [rest @ .., last] => format!("{}, and {last}", rest.join(", ")),
    }
}

/// How a grant reaches one saved host: by its id, and as an ssh destination it names.
#[derive(Clone, Copy)]
struct On {
    by_id: bool,
    by_destination: bool,
}

/// Every host: its id and any ssh destination.
const EVERY: On = On {
    by_id: true,
    by_destination: true,
};

/// Whether a row stands for protected targets, of each kind; `None` where that is not read yet.
#[derive(Clone, Copy)]
struct Guarded {
    /// Saved hosts, reached by their id.
    hosts: Option<bool>,
    destinations: Option<bool>,
    contexts: Option<bool>,
}

impl Guarded {
    /// A row on hosts.
    fn hosts(hosts: Option<bool>, destinations: Option<bool>) -> Self {
        Self {
            hosts,
            destinations,
            contexts: Some(false),
        }
    }
}

fn holds(held: &[String], word: &str) -> bool {
    held.iter().any(|h| h == word)
}

impl Grant {
    fn can(&self) -> &'static str {
        if self.sure { "can" } else { "may" }
    }

    /// How this grant reaches the saved host `id`, if it does.
    fn on(&self, id: &str) -> Option<On> {
        if self.hosts == Reach::All {
            return Some(EVERY);
        }
        let by_id = self.hosts.named().iter().any(|n| n == id);
        let by_destination = self
            .destinations
            .iter()
            .any(|d| d.host_ids.iter().any(|n| n == id));
        (by_id || by_destination).then_some(On {
            by_id,
            by_destination,
        })
    }

    /// What it can do on hosts reached as `on` says. `this` is how the host is named after
    /// "change or remove".
    fn on_hosts(&self, on: On, user: &str, this: &str) -> String {
        let host = |word: &str| on.by_id && holds(&self.host_can, word);
        let to = |word: &str| on.by_destination && holds(&self.destination_can, word);
        // As the saved host's user only, unless a destination may name another.
        let run = if user.is_empty() || to("exec") {
            "run commands".to_owned()
        } else {
            format!("run commands as {user}")
        };
        let words: Vec<String> = [
            (host("exec") || to("exec"), run),
            (host("open_pane"), "open panes".to_owned()),
            (to("open_pane"), "open ssh sessions".to_owned()),
            (host("forward"), "use forwards".to_owned()),
            (host("copy"), "copy files".to_owned()),
            (
                to("files") && !host("copy"),
                "read and write files".to_owned(),
            ),
            (host("edit"), format!("change or remove {this}")),
        ]
        .into_iter()
        .filter_map(|(held, words)| held.then_some(words))
        .collect();
        let none = if host("connect") {
            "check, connect and disconnect it only"
        } else {
            "look at its connection only"
        };
        listed(&words, none)
    }

    fn on_contexts(&self) -> String {
        let has = |word: &str| holds(&self.kube_can, word);
        let looking = match (has("pods"), has("logs")) {
            (true, true) => "list pods and look at logs",
            (true, false) => "list pods",
            _ => "look at logs",
        };
        let words: Vec<String> = [
            (has("namespaces"), "list namespaces"),
            (has("pods") || has("logs"), looking),
            (has("exec"), "run commands in pods"),
            (has("port_forward"), "forward pod ports"),
            (has("open_pane"), "open panes"),
        ]
        .into_iter()
        .filter(|(held, _)| *held)
        .map(|(_, words)| words.to_owned())
        .collect();
        listed(&words, "look at its connection only")
    }

    /// What Core refuses this grant on protected targets, of what its row names: commands and
    /// uploads on a protected host or destination, everything on the pods of a protected
    /// context. Opening panes, forwards and downloads are not refused. While the labels are not
    /// read, only that is said.
    fn refused(&self, hosts: Option<On>, contexts: bool, guarded: Guarded) -> Option<String> {
        if !self.unprotected {
            return None;
        }
        // For one thing to do: by id and as a destination, each with what is known there.
        let does = |host: &str, to: &str| {
            let by_id = hosts.is_some_and(|on| on.by_id && holds(&self.host_can, host));
            let by_to =
                hosts.is_some_and(|on| on.by_destination && holds(&self.destination_can, to));
            [(by_id, guarded.hosts), (by_to, guarded.destinations)]
        };
        let namespaces = contexts && holds(&self.kube_can, "namespaces");
        let pods = contexts
            && self
                .kube_can
                .iter()
                .any(|w| w != "open_pane" && w != "namespaces");
        let named = [
            ("commands", does("exec", "exec")),
            ("uploads", does("copy", "files")),
            (
                "namespaces",
                [(namespaces, guarded.contexts), (false, None)],
            ),
            ("pods", [(pods, guarded.contexts), (false, None)]),
        ];
        let unread = |sides: &[(bool, Option<bool>); 2]| {
            sides.iter().any(|(held, known)| *held && known.is_none())
        };
        if named.iter().any(|(_, sides)| unread(sides)) {
            return Some("Protected limits not read".to_owned());
        }
        let refused: Vec<&str> = named
            .iter()
            .filter(|(_, sides)| {
                sides
                    .iter()
                    .any(|(held, known)| *held && *known == Some(true))
            })
            .map(|(what, _)| *what)
            .collect();
        let what = match refused.as_slice() {
            [] => return None,
            [one] => (*one).to_owned(),
            [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
        };
        Some(format!("{what} not on Protected"))
    }

    /// What a row under the host `id` says of the destinations on its machine that are not
    /// written as it is saved: another user or name.
    fn as_given(&self, id: &str) -> Option<String> {
        let other: Vec<&String> = self
            .destinations
            .iter()
            .filter(|d| d.host_ids.iter().any(|n| n == id) && !d.own_ids.iter().any(|n| n == id))
            .map(|d| &d.to)
            .collect();
        a_few(&other, 253).map(|names| format!("as {names}"))
    }

    /// Whether any of the destinations it names that `which` picks is protected.
    fn protected_among(&self, which: impl Fn(&Destination) -> bool) -> bool {
        self.destinations.iter().any(|d| d.protected && which(d))
    }

    /// `Can …`, or `May …`, then what else is true of the grant.
    fn row(&self, words: &str, also: Option<&str>, refused: Option<String>, now: u64) -> Row {
        let mut letters = words.chars();
        let first = letters.next().map(|c| c.to_ascii_uppercase());
        let mut detail: String = first.into_iter().chain(letters).collect();
        for more in also
            .into_iter()
            .map(str::to_owned)
            .chain(self.protected.then(|| "allowed on Protected".to_owned()))
            .chain(refused)
            .chain(self.expires.map(|expires| left_words(expires, now)))
        {
            detail.push_str(&format!(" \u{b7} {more}"));
        }
        Row {
            token_id: self.token_id.clone(),
            label: self.label.clone(),
            detail,
        }
    }

    fn host_row(
        &self,
        (on, user, this): (On, &str, &str),
        also: Option<&str>,
        guarded: Guarded,
        now: u64,
    ) -> Row {
        let words = format!("{} {}", self.can(), self.on_hosts(on, user, this));
        let refused = self.refused(Some(on), false, guarded);
        self.row(&words, also, refused, now)
    }

    fn context_row(&self, guarded: Option<bool>, now: u64) -> Row {
        let words = format!("{} {}", self.can(), self.on_contexts());
        let known = Guarded {
            hosts: Some(false),
            destinations: Some(false),
            contexts: guarded,
        };
        let refused = self.refused(None, true, known);
        self.row(&words, None, refused, now)
    }
}

/// The first three of `names`, cleaned for drawing, and how many more there are.
fn a_few(names: &[&String], max: usize) -> Option<String> {
    let shown: Vec<String> = names
        .iter()
        .take(3)
        .map(|n| super::panels::plain(n, max))
        .collect();
    let shown = shown.join(", ");
    match names.len() {
        0 => None,
        1..=3 => Some(shown),
        more => Some(format!("{shown} and {} more", more - 3)),
    }
}

/// The rows of one host's tab: the grants that reach it, those that reach every host saying so.
pub(super) fn host_rows(
    list: &Value,
    host_id: &str,
    user: &str,
    guarded: bool,
    now: u64,
) -> Vec<Row> {
    grants(list)
        .iter()
        .filter_map(|g| {
            let on = g.on(host_id)?;
            let every = (g.hosts == Reach::All).then_some("every host");
            // A grant for every host has no destinations of its own: the host's label holds.
            let to = every.is_some() && guarded
                || g.protected_among(|d| d.host_ids.iter().any(|id| id == host_id));
            let known = Guarded::hosts(Some(guarded), Some(to));
            let also = every.map(str::to_owned).or_else(|| g.as_given(host_id));
            Some(g.host_row((on, user, "this host"), also.as_deref(), known, now))
        })
        .collect()
}

/// A saved host as the page needs it, and whether its label is protected.
pub(super) struct Saved<'a> {
    pub id: &'a str,
    pub label: &'a str,
    pub user: &'a str,
    pub address: &'a str,
    pub protected: bool,
}

/// The page: the grants that reach everything, then each saved host, each context a grant
/// names, the ssh destinations that are no saved host, and the hosts it names that are not
/// listed. Every live grant that reaches a host or a context has at least one row.
pub(super) fn page_groups(
    list: &Value,
    hosts: &[Saved<'_>],
    protection: Option<&Protection>,
    hosts_unread: bool,
    now: u64,
) -> Vec<Group> {
    let all = grants(list);
    let mut groups = Vec::new();
    let mut group = |key: String, title: String, rows: Vec<Row>| {
        if !rows.is_empty() {
            groups.push(Group { key, title, rows });
        }
    };
    let everywhere = |on_hosts: bool, on_contexts: bool| {
        all.iter().filter(move |g| {
            (g.hosts == Reach::All) == on_hosts && (g.contexts == Reach::All) == on_contexts
        })
    };
    // Whether the groups of everything hold protected targets, when that is known.
    let on = protection.map(|p| p.on);
    let both = everywhere(true, true).map(|g| {
        let words = format!(
            "{} {} \u{b7} Kubernetes: {} {}",
            g.can(),
            g.on_hosts(EVERY, "", "hosts"),
            g.can(),
            g.on_contexts()
        );
        let known = Guarded {
            hosts: on,
            destinations: on,
            contexts: on,
        };
        let refused = g.refused(Some(EVERY), true, known);
        g.row(&words, None, refused, now)
    });
    group(
        "every".into(),
        "Every host and context".into(),
        both.collect(),
    );
    let rows = everywhere(true, false)
        .map(|g| g.host_row((EVERY, "", "hosts"), None, Guarded::hosts(on, on), now));
    group("every-host".into(), "Every host".into(), rows.collect());
    let rows = everywhere(false, true).map(|g| g.context_row(on, now));
    group(
        "every-context".into(),
        "Every Kubernetes context".into(),
        rows.collect(),
    );
    for host in hosts {
        let rows = all
            .iter()
            .filter(|g| g.hosts != Reach::All)
            .filter_map(|g| {
                let on = g.on(host.id)?;
                let how = (on, host.user, "this host");
                let to = g.protected_among(|d| d.host_ids.iter().any(|id| id == host.id));
                let known = Guarded::hosts(Some(host.protected), Some(to));
                Some(g.host_row(how, g.as_given(host.id).as_deref(), known, now))
            });
        // Two hosts may be called alike: then the address tells them apart.
        let twice = hosts.iter().filter(|h| h.label == host.label).count() > 1;
        let title = if twice {
            let address = super::panels::plain(host.address, 253);
            format!("{} ({address})", host.label)
        } else {
            host.label.to_owned()
        };
        group(format!("host {}", host.id), title, rows.collect());
    }
    let mut contexts: Vec<&String> = all.iter().flat_map(|g| g.contexts.named()).collect();
    contexts.sort();
    contexts.dedup();
    for context in contexts {
        let rows = all
            .iter()
            .filter(|g| g.contexts.named().contains(context))
            .map(|g| {
                let guarded = protection.map(|p| p.on && p.contexts.contains(context));
                g.context_row(guarded, now)
            });
        let title = format!("Kubernetes: {}", super::panels::plain(context, 253));
        group(format!("context {context}"), title, rows.collect());
    }
    let saved = |id: &String| hosts.iter().any(|h| h.id == id);
    // The entries of each grant's list that have no heading of their own: what it can do
    // there, then their names.
    let unlisted = |destinations: bool| {
        let rows = all.iter().filter_map(move |g| {
            let named: Vec<&String> = g
                .hosts
                .named()
                .iter()
                .filter(|n| match g.destinations.iter().find(|d| d.to == **n) {
                    Some(d) if destinations => !d.host_ids.iter().any(saved),
                    // As a host it is gone too, unless it is only ever an ssh name.
                    Some(d) => d.literal && !saved(n),
                    None => !destinations && !saved(n),
                })
                .collect();
            let names = a_few(&named, if destinations { 253 } else { 64 })?;
            let on = On {
                by_id: !destinations,
                by_destination: destinations,
            };
            // Nothing is known of the label of a host that is not listed.
            let to = g.protected_among(|d| named.iter().any(|n| **n == d.to));
            let known = Guarded::hosts(Some(false), Some(to));
            Some(g.host_row((on, "", "hosts"), Some(&names), known, now))
        });
        rows.collect::<Vec<Row>>()
    };
    group(
        "destinations".into(),
        "Other ssh destinations".into(),
        unlisted(true),
    );
    let title = if hosts_unread {
        "Hosts that could not be read"
    } else {
        "Hosts no longer saved"
    };
    group("gone".into(), title.into(), unlisted(false));
    groups
}

#[cfg(test)]
#[path = "connections_agents_tests.rs"]
mod tests;
