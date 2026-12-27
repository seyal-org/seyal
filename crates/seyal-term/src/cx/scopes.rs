//! Scope pills: a word such as `ssh`, on its own, becomes a pill that narrows the palette or
//! Quick Connect to one kind of thing, a level at a time. This is the model: the words Core says
//! apply, the stack of pills, and the rows of each level below the host list (which is Quick
//! Connect's own, in `quick_scoped.rs`). Pure: nothing here asks Core or draws.

use serde_json::Value;

use super::panels::plain;
use super::quick::{Command, Item, Mark, Row, Target, Tile};
use crate::app::environment_tag::EnvTag;
use crate::app::kit;
use crate::app::row_actions::{MAX_LABEL, Menu};

pub(in crate::app) const HOSTS_PLACEHOLDER: &str = "Find a host, or type an address";
pub(in crate::app) const ACTIONS_PLACEHOLDER: &str = "Choose an action";
pub(in crate::app) const CONTEXTS_PLACEHOLDER: &str = "Find a context";
pub(in crate::app) const NAMESPACES_PLACEHOLDER: &str = "Filter";
pub(in crate::app) const FORWARD_PLACEHOLDER: &str = "Find a host";
pub(in crate::app) const PORT_PLACEHOLDER: &str = "Type a port";
/// Why `Remove Host` waits while the host has panes.
pub(in crate::app) const CLOSE_PANES_FIRST: &str = "Close panes first";

/// One kind of thing a scope word narrows to, as Core names them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::app) enum Kind {
    Ssh,
    Kubernetes,
    Forward,
}

impl Kind {
    fn from_id(id: &str) -> Option<Self> {
        match id {
            "ssh" => Some(Self::Ssh),
            "kubernetes" => Some(Self::Kubernetes),
            "forward" => Some(Self::Forward),
            _ => None,
        }
    }

    pub(in crate::app) fn title(self) -> &'static str {
        match self {
            Self::Ssh => "SSH",
            Self::Kubernetes => "Kubernetes",
            Self::Forward => "Forward",
        }
    }

    pub(in crate::app) fn level(self) -> Level {
        match self {
            Self::Ssh => Level::Hosts,
            Self::Kubernetes => Level::Contexts,
            Self::Forward => Level::ForwardHosts,
        }
    }
}

/// The words that apply now (`palette.scopes`).
#[derive(Clone, Debug, Default, PartialEq)]
pub(in crate::app) struct Scopes(Vec<(Kind, Vec<String>)>);

impl Scopes {
    pub(in crate::app) fn from_reply(reply: &Value) -> Self {
        Self(
            reply["scopes"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|s| {
                    let kind = Kind::from_id(s["id"].as_str()?)?;
                    let words = s["words"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(Value::as_str)
                        .map(|w| w.to_ascii_lowercase())
                        .collect();
                    Some((kind, words))
                })
                .collect(),
        )
    }

    /// The scope `field` names when it holds that word and nothing else.
    pub(in crate::app) fn lone(&self, field: &str) -> Option<Kind> {
        self.0
            .iter()
            .find(|(_, words)| words.iter().any(|w| w.eq_ignore_ascii_case(field)))
            .map(|(kind, _)| *kind)
    }

    /// `<word> <rest>` entered in one go: the pill and what stays in the field. A rest with
    /// options or several words is a command line, which is read as one and makes no pill.
    pub(in crate::app) fn split(&self, field: &str) -> Option<(Kind, String)> {
        let (word, rest) = field.split_once(' ')?;
        let kind = self.lone(word)?;
        let mut words = rest.split(' ').filter(|w| !w.is_empty());
        let first = words.next().unwrap_or("");
        if words.next().is_some() || first.starts_with('-') {
            return None;
        }
        Some((kind, first.to_owned()))
    }
}

/// A pasted ssh command line, which `host.read_address` reads and no pill takes.
pub(in crate::app) fn is_command_line(field: &str) -> bool {
    let mut words = field.split_whitespace();
    words.next() == Some("ssh") && {
        let rest: Vec<&str> = words.collect();
        rest.len() > 1 || rest.first().is_some_and(|w| w.starts_with('-'))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::app) enum Level {
    Hosts,
    HostActions { host_id: String, label: String },
    Contexts,
    Namespaces { context: String },
    ForwardHosts,
    ForwardPort { host_id: String, label: String },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::app) struct Pill {
    pub title: String,
    pub level: Level,
    /// What the field held before this level, which going back restores.
    pub before: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(in crate::app) struct Pills(pub Vec<Pill>);

impl Pills {
    pub(in crate::app) fn level(&self) -> Option<&Level> {
        self.0.last().map(|p| &p.level)
    }

    pub(in crate::app) fn push(&mut self, title: &str, level: Level, before: String) {
        let mut title: String = plain(title, 256);
        if title.chars().count() > MAX_LABEL {
            title = title.chars().take(MAX_LABEL).collect();
            title.push('\u{2026}');
        }
        self.0.push(Pill {
            title,
            level,
            before,
        });
    }

    /// The pills as they are drawn: each `Title ›`.
    pub(in crate::app) fn tokens(&self) -> Vec<String> {
        self.0
            .iter()
            .map(|p| format!("{} \u{203a}", p.title))
            .collect()
    }
}

/// What the field says while `pill` is the last one.
pub(in crate::app) fn placeholder(level: &Level) -> &'static str {
    match level {
        Level::Hosts => HOSTS_PLACEHOLDER,
        Level::HostActions { .. } => ACTIONS_PLACEHOLDER,
        Level::Contexts => CONTEXTS_PLACEHOLDER,
        Level::Namespaces { .. } => NAMESPACES_PLACEHOLDER,
        Level::ForwardHosts => FORWARD_PLACEHOLDER,
        Level::ForwardPort { .. } => PORT_PLACEHOLDER,
    }
}

/// The field's name to a screen reader: the pill, the hint and how many things are listed.
pub(in crate::app) fn spoken(pill: &Pill, count: usize) -> String {
    let (role, one) = match pill.level {
        Level::Hosts | Level::ForwardHosts => ("filter", "host"),
        Level::HostActions { .. } => ("actions", "action"),
        Level::Contexts => ("filter", "context"),
        Level::Namespaces { .. } => ("filter", "namespace"),
        Level::ForwardPort { .. } => ("filter", "forward"),
    };
    let s = if count == 1 { "" } else { "s" };
    format!(
        "{}, {role}. {}. {count} {one}{s}.",
        pill.title,
        placeholder(&pill.level)
    )
}

/// The platform's chord of a key with a modifier, as a row and the footer show it.
pub(in crate::app) fn chord(mac: bool, command: bool, key: &str) -> String {
    let modifier = match (mac, command) {
        (true, true) => "\u{2318}",
        (true, false) => "\u{2325}",
        (false, true) => "Ctrl",
        (false, false) => "Alt",
    };
    kit::join_labels(&[modifier.to_owned(), key.to_owned()], mac)
}

/// The footer's keys: only where the design has a footer, and only keys that do something.
pub(in crate::app) fn hints(
    mac: bool,
    level: Option<&Level>,
    field: &str,
    selected: Option<&Target>,
) -> Vec<(String, &'static str)> {
    let back = |word| vec![("\u{232b}".to_owned(), word), ("esc".to_owned(), "back")];
    match level {
        None if selected == Some(&Target::Offer) => vec![
            ("space".to_owned(), "make the pill"),
            ("\u{2193}".to_owned(), "other matches"),
        ],
        Some(Level::Hosts | Level::Contexts | Level::ForwardHosts) if field.is_empty() => {
            back("remove pill")
        }
        Some(Level::Hosts) if matches!(selected, Some(Target::Host(_))) => vec![
            ("\u{23ce}".to_owned(), "connect"),
            (chord(mac, true, "\u{23ce}"), "new tab"),
            ("\u{21e5}".to_owned(), "actions"),
        ],
        Some(Level::HostActions { .. }) => back("back to hosts"),
        _ => Vec::new(),
    }
}

fn item(row: Row) -> Item {
    Item::Row(Box::new(row))
}

/// Every word of `query` is somewhere in `text`.
fn has_words(text: &str, query: &str) -> bool {
    let text = crate::app::form::fold(text);
    query
        .split(' ')
        .all(|w| text.contains(&crate::app::form::fold(w)))
}

// ---------------------------------------------------------------- one level in: a host

/// The line icon of a menu item, by what it does.
fn mark(action: &str, preset: &Value) -> Mark {
    match action {
        "remote.open_session" if preset["placement"] == "split" => Mark::Split,
        "remote.open_session" => Mark::Plus,
        "connections.show" if preset["tab"] == "forwards" => Mark::Arrows,
        "connections.show" if preset["tab"] == "details" => Mark::Pen,
        "connections.show" if preset["tab"] == "activity" => Mark::Activity,
        "host.copy_to" => Mark::Upload,
        "host.copy_from" => Mark::Download,
        "host.edit" => Mark::Star,
        "host.install_key" => Mark::Key,
        "host.check" => Mark::Activity,
        "host.remove" => Mark::Trash,
        _ => Mark::Dot,
    }
}

/// What a host's action list needs besides Core's menu.
pub(in crate::app) struct HostNow {
    pub panes: usize,
    pub forwards_open: usize,
    /// The host's managed connection is up.
    pub connected: bool,
}

/// Core's action for closing a host's managed connection, listed only while one is up.
pub(in crate::app) const DISCONNECT: &str = "host.disconnect";

/// How many of Core's items show before `N more`: the first ones, and the one `⌘I` opens.
const FIRST_ITEMS: usize = 4;

pub(in crate::app) fn action_items(
    mac: bool,
    menu: &Menu,
    host: &HostNow,
    expanded: bool,
    query: &str,
) -> Vec<Item> {
    let line = |target, mark, title: &str, cap: Option<String>| {
        let mut row = Row::new(target, Tile::Line(mark), title.to_owned(), String::new());
        row.spoken = match &cap {
            Some(cap) => format!("{title}, {cap}"),
            None => title.to_owned(),
        };
        row.cap = cap;
        row
    };
    let mut all: Vec<(bool, Row)> = Vec::new();
    if host.panes > 0 {
        let cap = Some("\u{23ce}".to_owned());
        all.push((true, line(Target::GoPane, Mark::Prompt, "Go to Pane", cap)));
    }
    for (i, entry) in menu.items.iter().enumerate() {
        // There is nothing to disconnect while no managed connection is up.
        if entry.action == DISCONNECT && !host.connected {
            continue;
        }
        let preset = Value::Object(entry.preset.clone());
        let mark = mark(&entry.action, &preset);
        let details = mark == Mark::Pen;
        let cap = match mark {
            _ if entry.unavailable.is_some() => entry.unavailable.clone(),
            Mark::Plus => Some(chord(mac, true, "\u{23ce}")),
            Mark::Split => Some(chord(mac, false, "\u{23ce}")),
            Mark::Pen => Some(chord(mac, true, "I")),
            Mark::Arrows if host.forwards_open > 0 => Some(format!("{} open", host.forwards_open)),
            _ => None,
        };
        let row = line(Target::Action(i), mark, &entry.title, cap);
        all.push((i < FIRST_ITEMS || details, row));
    }
    let query = crate::app::form::trim_spaces(query);
    let mut out: Vec<Item> = Vec::new();
    if query.is_empty() && !expanded {
        let hidden = all.iter().filter(|(shown, _)| !shown).count();
        out.extend(all.into_iter().filter(|a| a.0).map(|a| item(a.1)));
        if hidden > 0 {
            let title = format!("{hidden} more");
            out.push(item(line(Target::More, Mark::More, &title, None)));
        }
    } else {
        out.extend(
            all.into_iter()
                .filter(|(_, row)| has_words(&row.title, query))
                .map(|a| item(a.1)),
        );
    }
    if out.is_empty() {
        out.push(Item::Message("No action matches.".into()));
    }
    out
}

// ---------------------------------------------------------------- Kubernetes

/// A context of `kube.contexts`.
#[derive(Clone, Debug, PartialEq)]
pub(in crate::app) struct Context {
    pub name: String,
    pub namespace: String,
    pub current: bool,
    /// Why it cannot be opened or read, in Core's words.
    pub unusable: Option<String>,
}

/// The most contexts the pill lists.
const CONTEXTS_SHOWN: usize = 256;

/// How many of the kubeconfig's contexts are not listed: those Core left out, and any past the
/// pill's own limit.
pub(in crate::app) fn contexts_left_out(reply: &Value) -> usize {
    let sent = reply["contexts"].as_array().map_or(0, Vec::len);
    let omitted = reply["omitted"].as_u64().unwrap_or(0);
    sent.saturating_sub(CONTEXTS_SHOWN) + usize::try_from(omitted).unwrap_or(0)
}

pub(in crate::app) fn contexts_from(reply: &Value) -> Vec<Context> {
    reply["contexts"]
        .as_array()
        .into_iter()
        .flatten()
        .take(CONTEXTS_SHOWN)
        .filter_map(|c| {
            let changed = !crate::app::panels::intact(c, &["name", "namespace"]);
            let name = plain(c["name"].as_str()?, 255);
            let namespace = plain(c["namespace"].as_str().unwrap_or(""), 255);
            (!name.is_empty()).then(|| Context {
                name,
                namespace: if namespace.is_empty() {
                    "default".to_owned()
                } else {
                    namespace
                },
                current: c["current"] == true,
                unusable: c["unusable"]
                    .as_str()
                    .map(|why| plain(why, 200))
                    .or_else(|| changed.then(|| crate::app::panels::UNSHOWN.to_owned())),
            })
        })
        .collect()
}

pub(in crate::app) fn context_items(
    contexts: Option<&[Context]>,
    labels: &[(String, EnvTag)],
    query: &str,
) -> Vec<Item> {
    let Some(contexts) = contexts else {
        return vec![Item::Message("Reading your kubeconfig\u{2026}".into())];
    };
    let mut out: Vec<Item> = contexts
        .iter()
        .filter(|c| c.unusable.is_none())
        .filter(|c| has_words(&format!("{} {}", c.name, c.namespace), query))
        .map(|c| {
            let mut row = Row::new(
                Target::Context(c.name.clone()),
                Tile::Kube,
                c.name.clone(),
                format!("Namespace {}", c.namespace),
            );
            row.env = labels
                .iter()
                .find(|(name, _)| *name == c.name)
                .map(|(_, tag)| tag.clone());
            if let Some(env) = &row.env {
                row.spoken = format!("{}, {}", row.spoken, env.words());
            }
            if c.current {
                row.cap = Some("Your default".to_owned());
                row.spoken.push_str(", your default");
            }
            row.return_mark = true;
            item(row)
        })
        .collect();
    if out.is_empty() {
        let words = if contexts.is_empty() {
            "No Kubernetes contexts."
        } else {
            "No context matches."
        };
        out.push(Item::Message(words.into()));
    }
    // Listed with why, and nothing to press.
    out.extend(
        contexts
            .iter()
            .filter(|c| has_words(&c.name, query))
            .filter_map(|c| {
                Some(Item::Message(format!(
                    "{}: {}",
                    c.name,
                    c.unusable.as_ref()?
                )))
            }),
    );
    out
}

/// The namespaces of `context` known here: its default and those opened before (`recent`, with
/// the words for when). No cluster is asked; only `Pods…` asks one.
pub(in crate::app) fn namespace_items(
    context: &str,
    default: &str,
    recent: &[(String, String)],
    query: &str,
) -> Vec<Item> {
    let open = |namespace: &str, title: String, subtitle: String| {
        Row::new(
            Target::Kube {
                context: context.to_owned(),
                namespace: Some(namespace.to_owned()),
            },
            Tile::Kube,
            title,
            subtitle,
        )
        .acting("Open Shell")
    };
    let mut known = vec![(default, "Default for this context".to_owned())];
    for (namespace, when) in recent {
        if !known.iter().any(|(k, _)| k == namespace) {
            known.push((namespace, format!("Used {when}")));
        }
    }
    let typed = crate::app::form::trim_spaces(query);
    let mut out: Vec<Item> = known
        .iter()
        .filter(|(name, _)| has_words(name, typed))
        .map(|(name, words)| item(open(name, (*name).to_owned(), words.clone())))
        .collect();
    if crate::app::connections_pods::namespace_ok(typed) && !known.iter().any(|k| k.0 == typed) {
        let title = format!("Open Shell in \u{201c}{typed}\u{201d}");
        out.push(item(open(typed, title, String::new())));
    }
    let mut pods = Row::new(
        Target::Pods(context.to_owned()),
        Tile::Kube,
        "Pods\u{2026}".to_owned(),
        "Asks the cluster".to_owned(),
    );
    pods.return_mark = true;
    out.push(item(pods));
    out
}

// ---------------------------------------------------------------- forwards

/// A saved forward rule of a host (`forward.rule_list`).
#[derive(Clone, Debug, PartialEq)]
pub(in crate::app) struct Rule {
    pub id: String,
    pub forward_id: Option<String>,
    pub title: String,
    pub words: String,
    pub open: bool,
}

pub(in crate::app) fn rules_from(reply: &Value) -> Vec<Rule> {
    reply
        .as_array()
        .into_iter()
        .flatten()
        .take(64)
        .filter_map(|r| {
            let id = r["rule_id"]
                .as_str()
                .filter(|id| id.len() <= 255)?
                .to_owned();
            let listen = r["listen_port"].as_u64().unwrap_or(0);
            let to = plain(r["target_host"].as_str().unwrap_or("127.0.0.1"), 255);
            let port = r["target_port"].as_u64().unwrap_or(0);
            let route = match r["kind"].as_str() {
                Some("dynamic") => format!("{listen} \u{2192} SOCKS proxy"),
                Some("reverse") => format!("there {listen} \u{2192} {to} port {port}"),
                _ => format!("{listen} \u{2192} {to} port {port}"),
            };
            let label = plain(r["label"].as_str().unwrap_or(""), 64);
            let open = r["state"] == "open";
            let state = if open { "Open" } else { "Off" };
            Some(Rule {
                title: if label.is_empty() {
                    format!("Port {listen}")
                } else {
                    label
                },
                words: format!("{route} \u{b7} {state}"),
                forward_id: r["forward_id"]
                    .as_str()
                    .filter(|id| id.len() <= 255)
                    .map(str::to_owned),
                open,
                id,
            })
        })
        .collect()
}

/// The port typed, when the field is a port and nothing else.
fn typed_port(query: &str) -> Option<u16> {
    let query = crate::app::form::trim_spaces(query);
    query
        .bytes()
        .all(|b| b.is_ascii_digit())
        .then(|| query.parse::<u16>().ok())
        .flatten()
        .filter(|p| *p > 0)
}

/// The port to listen on here for port `there`: the same, or above the ones that need rights.
pub(in crate::app) fn local_port(there: u16) -> u16 {
    if there >= 1024 { there } else { there + 8000 }
}

pub(in crate::app) fn forward_items(
    rules: &[Rule],
    problem: Option<&str>,
    query: &str,
) -> Vec<Item> {
    let mut out = Vec::new();
    let port = typed_port(query);
    if let Some(there) = port {
        let mut row = Row::new(
            Target::NewForward(there),
            Tile::Forward,
            format!(
                "New: {} here \u{2192} port {there} there",
                local_port(there)
            ),
            "Opens a sentence to check first".to_owned(),
        );
        row.return_mark = true;
        out.push(item(row));
    }
    // A port finds every rule too: the saved ones stay under the new one.
    let filter = if port.is_some() {
        ""
    } else {
        crate::app::form::trim_spaces(query)
    };
    out.extend(
        rules
            .iter()
            .filter(|r| has_words(&format!("{} {}", r.title, r.words), filter))
            .map(|r| {
                let mut row = Row::new(
                    Target::Forward(r.id.clone()),
                    Tile::Forward,
                    r.title.clone(),
                    r.words.clone(),
                );
                row.return_mark = true;
                item(row)
            }),
    );
    // What could not be read is said, never that there is nothing.
    match problem.filter(|_| rules.is_empty()) {
        Some(why) => out.push(Item::Message(why.to_owned())),
        None if out.is_empty() => out.push(Item::Message(
            "No saved forwards. Type a port to make one.".into(),
        )),
        None => {}
    }
    out
}

// ---------------------------------------------------------------- state

/// The pills in place and what their levels were told. One for the window: the palette and
/// Quick Connect are never up together.
#[derive(Default)]
pub(in crate::app) struct Active {
    /// The words, asked when first needed and again after the config changes.
    pub words: Option<Scopes>,
    pub pills: Pills,
    /// `kube.contexts`, once it answered.
    pub contexts: Option<Vec<Context>>,
    pub menu: Option<Menu>,
    /// `N more` was pressed.
    pub expanded: bool,
    /// The row the palette's list selected by itself; another one is the person's choice.
    pub defaulted: Option<usize>,
    /// A query under which the palette selects no row by itself: Return must not pick one.
    pub unselected: Option<String>,
    /// The same, for a search whose hosts cannot be told apart yet or at all.
    pub untold: Option<String>,
    /// A Return the hosts of this search wait on the SSH config for, with the keys held.
    pub waiting: Option<(String, winit::keyboard::ModifiersState)>,
    /// The query the palette's listed rows answer.
    pub listed: String,
    /// A Return pressed while the search for this query was still out, with the keys held.
    pub held: Option<(String, winit::keyboard::ModifiersState)>,
    /// Wheel travel over the palette not yet a whole row.
    pub wheel: f32,
    /// Why the contexts listed are not what the kubeconfig holds now.
    pub contexts_problem: Option<String>,
    /// How many contexts are not listed.
    pub contexts_left_out: usize,
    pub rules: Vec<Rule>,
    /// Why the forwards of the host shown were not read.
    pub rules_problem: Option<String>,
    /// The palette's lists were read since it opened.
    pub loaded: bool,
    /// The saved hosts, at least, were read since it opened.
    pub hosts_read: bool,
    /// Core's commands for the typed word, their rows to run them by, and the word asked for.
    pub commands: Vec<Command>,
    pub command_rows: Vec<Value>,
    pub asked: Option<String>,
    /// The items the palette's rows stand for, by position.
    pub items: Vec<Item>,
}

impl Active {
    pub(in crate::app) fn pilled(&self) -> bool {
        !self.pills.0.is_empty()
    }

    /// Forgets everything but the words.
    pub(in crate::app) fn clear(&mut self) {
        *self = Self {
            words: self.words.take(),
            ..Self::default()
        };
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn words() -> Scopes {
        Scopes::from_reply(&json!({"scopes": [
            {"id": "ssh", "words": ["ssh", "box"]},
            {"id": "kubernetes", "words": ["k8s"]},
            {"id": "forward", "words": ["fwd"]},
            {"id": "unknown", "words": ["cloud"]},
        ]}))
    }

    #[test]
    fn a_word_alone_names_its_scope_and_nothing_longer_does() {
        let words = words();
        assert_eq!(words.lone("ssh"), Some(Kind::Ssh));
        assert_eq!(words.lone("SSH"), Some(Kind::Ssh));
        assert_eq!(words.lone("box"), Some(Kind::Ssh));
        assert_eq!(words.lone("k8s"), Some(Kind::Kubernetes));
        for other in ["host", "ssh-gw", "sshd", "cloud", "ssh ", ""] {
            assert_eq!(words.lone(other), None, "{other}");
        }
    }

    #[test]
    fn a_word_and_one_more_splits_and_a_command_line_does_not() {
        let words = words();
        assert_eq!(words.split("ssh "), Some((Kind::Ssh, String::new())));
        assert_eq!(
            words.split("ssh deploy@10.0.4.41"),
            Some((Kind::Ssh, "deploy@10.0.4.41".into()))
        );
        for line in [
            "ssh -i k ops@a",
            "ssh a uptime",
            "ssh-gw ",
            "sshd x",
            "a ssh ",
        ] {
            assert_eq!(words.split(line), None, "{line}");
        }
        assert!(is_command_line("ssh -i ~/.ssh/ci -p 2222 ops@10.0.4.41"));
        assert!(is_command_line("ssh a uptime"));
        assert!(!is_command_line("ssh a") && !is_command_line("kubectl get -n x"));
    }

    #[test]
    fn a_long_name_is_cut_in_its_pill() {
        let mut pills = Pills::default();
        pills.push(&"a".repeat(40), Level::Hosts, String::new());
        assert_eq!(
            pills.tokens(),
            [format!("{}\u{2026} \u{203a}", "a".repeat(MAX_LABEL))]
        );
    }

    #[test]
    fn a_low_port_listens_above_8000_and_a_high_one_as_it_is() {
        assert_eq!(local_port(80), 8080);
        assert_eq!(local_port(5432), 5432);
        assert_eq!(typed_port("80"), Some(80));
        for other in ["0", "70000", "80x", "", "-1"] {
            assert_eq!(typed_port(other), None, "{other}");
        }
    }
}
