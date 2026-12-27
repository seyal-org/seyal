//! The words of agent access: what each live grant of `token.list` (a local record) reaches on
//! saved hosts and Kubernetes contexts, for the Agent Access page, a host's tab and the count
//! beside it. What a grant reaches is the service's answer (`remote`); a service from before it
//! is read from the grant's lists, never for less, and worded as what may be.

use serde_json::Value;

/// How far a grant goes on hosts, or on contexts.
#[derive(Debug, PartialEq, Eq)]
enum Reach {
    All,
    /// Only these, exactly as the grant names them.
    Named(Vec<String>),
    Nothing,
}

impl Reach {
    fn has(&self, name: &str) -> bool {
        match self {
            Reach::All => true,
            Reach::Named(named) => named.iter().any(|n| n == name),
            Reach::Nothing => false,
        }
    }

    fn named(&self) -> &[String] {
        match self {
            Reach::Named(named) => named,
            _ => &[],
        }
    }
}

/// One live grant.
struct Grant {
    /// Exactly as the service says it: it is what Stop Access sends.
    token_id: String,
    label: String,
    hosts: Reach,
    contexts: Reach,
    host_families: Vec<String>,
    kube_families: Vec<String>,
    /// It may check, connect or disconnect a host.
    connects: bool,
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

const HOST_FAMILIES: [&str; 4] = ["exec", "open_pane", "forward", "copy"];
const KUBE_FAMILIES: [&str; 3] = ["kube.read", "kube.exec", "open_pane"];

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
    let (hosts, contexts, host_families, kube_families, connects, sure) = if remote.is_object() {
        let (hosts, hosts_sure) = said(&remote["hosts"], &grant["hosts"]);
        let (contexts, contexts_sure) = said(&remote["kube_contexts"], &grant["kube_contexts"]);
        (
            hosts,
            contexts,
            strings(&remote["host_families"]).unwrap_or_default(),
            strings(&remote["kube_families"]).unwrap_or_default(),
            remote["host_connects"] != false,
            hosts_sure && contexts_sure,
        )
    } else {
        // A service from before `remote`: a grant with no list at all reaches everything.
        let free = ["sessions", "panes", "hosts", "kube_contexts"]
            .iter()
            .all(|list| grant[*list].is_null());
        let reach = |list: &str| match strings(&grant[list]) {
            Some(named) => Reach::Named(named),
            None if free => Reach::All,
            None => Reach::Nothing,
        };
        let held = strings(&grant["families"]);
        let of = |families: &[&str]| -> Vec<String> {
            let has = |f: &&&str| held.as_ref().is_none_or(|h| h.iter().any(|x| x == **f));
            families
                .iter()
                .filter(has)
                .map(|f| (*f).to_owned())
                .collect()
        };
        (
            reach("hosts"),
            reach("kube_contexts"),
            of(&HOST_FAMILIES),
            of(&KUBE_FAMILIES),
            true,
            false,
        )
    };
    Some(Grant {
        token_id,
        label,
        hosts,
        contexts,
        host_families,
        kube_families,
        connects,
        protected: grant["protected"] == true,
        unprotected: grant["protected"] == false,
        expires: grant["expires"].as_u64(),
        sure,
    })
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
    grants(list).iter().filter(|g| g.hosts.has(host_id)).count()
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

fn picked(held: &[String], words: &[(&str, String)]) -> Vec<String> {
    words
        .iter()
        .filter(|(family, _)| held.iter().any(|h| h == family))
        .map(|(_, words)| words.clone())
        .collect()
}

impl Grant {
    fn can(&self) -> &'static str {
        if self.sure { "can" } else { "may" }
    }

    fn on_hosts(&self, user: &str) -> String {
        let run = if user.is_empty() {
            "run any command".to_owned()
        } else {
            format!("run any command as {user}")
        };
        let words = [
            ("exec", run),
            ("open_pane", "open panes".to_owned()),
            ("forward", "use forwards".to_owned()),
            ("copy", "copy files".to_owned()),
        ];
        let none = if self.connects {
            "check, connect and disconnect it only"
        } else {
            "look at its connection only"
        };
        listed(&picked(&self.host_families, &words), none)
    }

    fn on_contexts(&self) -> String {
        let words = [
            ("kube.read", "look at pods and logs".to_owned()),
            (
                "kube.exec",
                "run commands in pods and forward their ports".to_owned(),
            ),
            ("open_pane", "open panes".to_owned()),
        ];
        let picked = picked(&self.kube_families, &words);
        listed(&picked, "look at its connection only")
    }

    /// What Core refuses this grant on protected targets, of what its row names: commands and
    /// uploads on a protected host, everything on the pods of a protected context. Opening
    /// panes, forwards and downloads are not refused.
    fn refused(&self, on_hosts: bool, on_contexts: bool) -> Option<String> {
        if !self.unprotected {
            return None;
        }
        let host = |family: &str| on_hosts && self.host_families.iter().any(|f| f == family);
        let pods = self.kube_families.iter().any(|f| f.starts_with("kube."));
        let refused: Vec<&str> = [
            ("commands", host("exec")),
            ("uploads", host("copy")),
            ("pods", on_contexts && pods),
        ]
        .into_iter()
        .filter_map(|(what, held)| held.then_some(what))
        .collect();
        let what = match refused.as_slice() {
            [] => return None,
            [one] => (*one).to_owned(),
            [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
        };
        Some(format!("{what} not on Protected"))
    }

    /// `Can …`, or `May …`, then what else is true of the grant. `guarded` says whether the
    /// row stands for protected hosts, and protected contexts.
    fn row(&self, words: &str, also: Option<&str>, guarded: (bool, bool), now: u64) -> Row {
        let mut letters = words.chars();
        let first = letters.next().map(|c| c.to_ascii_uppercase());
        let mut detail: String = first.into_iter().chain(letters).collect();
        for more in also
            .into_iter()
            .map(str::to_owned)
            .chain(self.protected.then(|| "allowed on Protected".to_owned()))
            .chain(self.refused(guarded.0, guarded.1))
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

    fn host_row(&self, user: &str, also: Option<&str>, guarded: bool, now: u64) -> Row {
        let words = format!("{} {}", self.can(), self.on_hosts(user));
        self.row(&words, also, (guarded, false), now)
    }

    fn context_row(&self, guarded: bool, now: u64) -> Row {
        let words = format!("{} {}", self.can(), self.on_contexts());
        self.row(&words, None, (false, guarded), now)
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
        .filter(|g| g.hosts.has(host_id))
        .map(|g| {
            let every = (g.hosts == Reach::All).then_some("every host");
            g.host_row(user, every, guarded, now)
        })
        .collect()
}

/// A saved host as the page needs it: id, label, user, and whether its label is protected.
pub(super) type Saved<'a> = (&'a str, &'a str, &'a str, bool);

/// The page: the grants that reach everything, then each saved host, each
/// context a grant names, and the hosts it names that are not listed. Every live grant that
/// reaches a host or a context has at least one row.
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
    let on = protection.is_some_and(|p| p.on);
    let both = everywhere(true, true).map(|g| {
        let words = format!(
            "{} {} \u{b7} Kubernetes: {} {}",
            g.can(),
            g.on_hosts(""),
            g.can(),
            g.on_contexts()
        );
        g.row(&words, None, (on, on), now)
    });
    group(
        "every".into(),
        "Every host and context".into(),
        both.collect(),
    );
    let rows = everywhere(true, false).map(|g| g.host_row("", None, on, now));
    group("every-host".into(), "Every host".into(), rows.collect());
    let rows = everywhere(false, true).map(|g| g.context_row(on, now));
    group(
        "every-context".into(),
        "Every Kubernetes context".into(),
        rows.collect(),
    );
    for (id, label, user, guarded) in hosts {
        let rows = all
            .iter()
            .filter(|g| g.hosts.named().iter().any(|n| n == id))
            .map(|g| g.host_row(user, None, *guarded, now));
        group(format!("host {id}"), (*label).to_owned(), rows.collect());
    }
    let mut contexts: Vec<&String> = all.iter().flat_map(|g| g.contexts.named()).collect();
    contexts.sort();
    contexts.dedup();
    for context in contexts {
        let rows = all
            .iter()
            .filter(|g| g.contexts.named().contains(context))
            .map(|g| {
                let guarded = protection.is_some_and(|p| p.contexts.contains(context));
                g.context_row(guarded, now)
            });
        let title = format!("Kubernetes: {}", super::panels::plain(context, 253));
        group(format!("context {context}"), title, rows.collect());
    }
    let gone = all.iter().filter_map(|g| {
        let named: Vec<String> = g
            .hosts
            .named()
            .iter()
            .filter(|n| !hosts.iter().any(|(id, ..)| id == n))
            .map(|n| super::panels::plain(n, 64))
            .collect();
        (!named.is_empty()).then(|| {
            // Nothing is known of the label of a host that is not listed.
            let mut row = g.host_row("", None, false, now);
            row.detail = format!("{} \u{b7} {}", named.join(", "), row.detail);
            row
        })
    });
    let title = if hosts_unread {
        "Hosts that could not be read"
    } else {
        "Hosts no longer saved"
    };
    group("gone".into(), title.into(), gone.collect());
    groups
}

#[cfg(test)]
#[path = "connections_agents_tests.rs"]
mod tests;
