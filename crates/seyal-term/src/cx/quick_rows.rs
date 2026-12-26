//! What Quick Connect lists: its sections, rows and lines, built from what Core said. Pure:
//! nothing here asks Core or draws.

use std::borrow::Cow;

use super::super::hosts::{self, Host, effect_words, matches_fields, spoken, trouble_words};
use crate::app::connections::Link;
use crate::app::environment_tag::EnvTag;

/// The most rows under `Recent`.
const RECENT_COUNT: usize = 5;

pub(in crate::app) const CANCEL: &str = "Cancel";
pub(in crate::app) const RETRY: &str = "Retry";
pub(in crate::app) const SHOW_OUTPUT: &str = "Show Output";
pub(in crate::app) const SAVE_AS: &str = "Save as Host\u{2026}";
pub(in crate::app) const REMOVE: &str = "Remove";
pub(in crate::app) const GO: &str = "Go to Pane";
const FILL: &str = "Put in the field";
pub(in crate::app) const CONNECT: &str = "Connect";
pub(in crate::app) const NOTE: &str =
    "These work now. Save them to add groups, labels and forwards.";
pub(in crate::app) const SAVE_THESE: &str = "Save These Hosts\u{2026}";
pub(in crate::app) const READING: &str = "Reading your SSH config\u{2026}";

#[path = "quick_data.rs"]
mod data;
pub(in crate::app) use data::*;

#[path = "quick_scoped.rs"]
mod scoped;
pub(in crate::app) use scoped::{Command, Only};

// ---------------------------------------------------------------- rows

/// What a row stands for; also its identity while the list changes under it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::app) enum Target {
    Host(String),
    Typed(String),
    Kube {
        context: String,
        namespace: Option<String>,
    },
    Config(String, Option<String>),
    /// A remembered entry that cannot be replayed: Return puts its address in the field.
    Fill {
        id: String,
        text: String,
    },
    Local,
    /// Connect to what is typed.
    Connect(String),
    /// Save what is typed as a host.
    SaveAs(String),
    /// The first row of a lone scope word: make it a pill.
    Offer,
    /// Go to the pane of the host whose actions are listed.
    GoPane,
    /// Item of the host's action menu, by its position there.
    Action(usize),
    /// Show the rest of the actions.
    More,
    /// A Kubernetes context: one level in, to its namespaces.
    Context(String),
    /// The pods of a context, which asks the cluster.
    Pods(String),
    /// A new forward to this port on the host.
    NewForward(u16),
    /// A saved forward rule, by id.
    Forward(String),
    /// A command about hosts or keys, by action name.
    Command(String),
    /// Leave the pill and search everything.
    SearchAll,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::app) enum Tile {
    Host,
    Kube,
    Local,
    Connect,
    Add,
    /// The offer to search one kind of thing.
    Search,
    Forward,
    /// A command about hosts or keys.
    Keys,
    /// One line of an action list, led by a line icon.
    Line(Mark),
}

/// The line icon of an action row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::app) enum Mark {
    Prompt,
    Plus,
    Split,
    Arrows,
    Upload,
    Download,
    Star,
    Pen,
    Key,
    Activity,
    Trash,
    More,
    Dot,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::app) enum Dot {
    Open,
    Ended,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::app) enum Button {
    Cancel,
    Retry,
    ShowOutput,
    Save,
    Remove,
}

impl Button {
    pub(in crate::app) fn label(self) -> &'static str {
        match self {
            Button::Cancel => CANCEL,
            Button::Retry => RETRY,
            Button::ShowOutput => SHOW_OUTPUT,
            Button::Save => SAVE_AS,
            Button::Remove => REMOVE,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(in crate::app) struct Row {
    pub target: Target,
    pub tile: Tile,
    pub dot: Option<Dot>,
    pub spinner: bool,
    pub title: String,
    pub subtitle: String,
    /// The second line while the row is selected, when it says something else then.
    pub selected_subtitle: Option<String>,
    pub env: Option<EnvTag>,
    pub badge: Option<&'static str>,
    /// The word of what Enter does, shown on the selected row.
    pub action: Option<&'static str>,
    /// Enter's mark alone, on the selected row.
    pub return_mark: bool,
    /// Words at the right that always show: a chord, a count, or why it cannot run.
    pub cap: Option<String>,
    pub buttons: Vec<Button>,
    /// The buttons sit on a line under the row, while it is selected.
    pub buttons_below: bool,
    /// What a screen reader says.
    pub spoken: String,
}

impl Row {
    pub(in crate::app) fn new(target: Target, tile: Tile, title: String, subtitle: String) -> Self {
        Row {
            spoken: if subtitle.is_empty() {
                title.clone()
            } else {
                format!("{title}, {subtitle}")
            },
            cap: None,
            target,
            tile,
            dot: None,
            spinner: false,
            title,
            subtitle,
            selected_subtitle: None,
            env: None,
            badge: None,
            action: None,
            return_mark: false,
            buttons: Vec::new(),
            buttons_below: false,
        }
    }

    pub(in crate::app) fn acting(mut self, word: &'static str) -> Self {
        self.action = Some(word);
        self.spoken = format!("{}, {word}", self.spoken);
        self
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(in crate::app) enum Item {
    Caption(Cow<'static, str>),
    /// `From your SSH config`, with the file's path.
    ConfigCaption(String),
    /// A line between sections that have no caption.
    Rule,
    ReadAs(Vec<String>),
    Row(Box<Row>),
    /// A quiet line that says something.
    Message(String),
    Reading,
    /// The note under the config hosts, with its button.
    Note,
    /// No saved hosts, and nothing else to list.
    Empty,
}

pub(in crate::app) const OPEN_NOW: &str = "Open now";
pub(in crate::app) const RECENT: &str = "Recent";
pub(in crate::app) const FAVORITES: &str = "Favorites";
pub(in crate::app) const SAVED_HOSTS: &str = "Saved hosts";

/// What this machine is called in the list.
pub(in crate::app) fn local_name(mac: bool) -> &'static str {
    if mac { "This Mac" } else { "This computer" }
}
pub(in crate::app) const FROM_CONFIG: &str = "From your SSH config";

fn host_row(host: &Host, panes: &[String], now: u64) -> Row {
    let open = !host.panes.is_empty();
    let troubled = host.state == Link::Connecting || !open && host.last_end.is_some();
    let subtitle = if troubled {
        trouble_words(host, now)
    } else {
        effect_words(host)
    }
    .unwrap_or_else(|| host.address.clone());
    let mut row = Row::new(
        Target::Host(host.id.clone()),
        Tile::Host,
        host.label.clone(),
        subtitle,
    );
    row.env = host.env.clone();
    row.spoken = spoken(host);
    if troubled && host.state == Link::Connecting {
        row.spinner = true;
        row.buttons = vec![Button::Cancel];
    } else if troubled {
        row.dot = Some(Dot::Ended);
        row.buttons = vec![Button::Retry];
        if host
            .last_end
            .as_ref()
            .is_some_and(|end| panes.iter().any(|p| p == &end.pane))
        {
            row.buttons.push(Button::ShowOutput);
        }
    } else if open {
        row.dot = Some(Dot::Open);
    }
    row.acting(if open { GO } else { CONNECT })
}

fn typed_row(typed: &Typed, now: u64) -> Row {
    let idle = format!("You typed this, {}", hosts::ago(typed.last_ms, now));
    let target = if typed.replay {
        Target::Typed(typed.id.clone())
    } else {
        Target::Fill {
            id: typed.id.clone(),
            text: typed.display.clone(),
        }
    };
    let mut row = Row::new(target, Tile::Host, typed.display.clone(), idle);
    let mut words = vec!["Typed".to_owned()];
    words.extend(typed.key_name.as_ref().map(|k| format!("key {k}")));
    words.extend(typed.config_file.as_ref().map(|c| format!("config {c}")));
    if !typed.replay {
        words.push(hosts::LOSSY.to_owned());
    } else if typed.other_options {
        words.push("used other options".to_owned());
    }
    row.selected_subtitle = Some(words.join(" \u{b7} "));
    row.badge = Some("Not saved");
    row.buttons = vec![Button::Save, Button::Remove];
    row.buttons_below = true;
    row.spoken = format!("{}, not saved, {}", typed.display, row.subtitle);
    if typed.replay {
        row.acting(CONNECT)
    } else {
        row.spoken = format!("{}, {}", row.spoken, hosts::LOSSY);
        row.acting(FILL)
    }
}

fn kube_row(data: &Data, recent: &KubeRecent) -> Row {
    let subtitle = match &recent.namespace {
        Some(namespace) => format!("Kubernetes \u{b7} {namespace}"),
        None => "Kubernetes".to_owned(),
    };
    let mut row = Row::new(
        Target::Kube {
            context: recent.context.clone(),
            namespace: recent.namespace.clone(),
        },
        Tile::Kube,
        recent.context.clone(),
        subtitle,
    );
    row.env = data
        .contexts
        .iter()
        .find(|(name, _)| *name == recent.context)
        .map(|(_, tag)| tag.clone());
    if let Some(env) = &row.env {
        row.spoken = format!("{}, {}", row.spoken, env.words());
    }
    row.acting(CONNECT)
}

fn caption(out: &mut Vec<Item>, title: impl Into<Cow<'static, str>>, rows: Vec<Row>) {
    if rows.is_empty() {
        return;
    }
    out.push(Item::Caption(title.into()));
    out.extend(rows.into_iter().map(|row| Item::Row(Box::new(row))));
}

/// Everything the list holds for `query`. `data.hosts` carry their panes and state; `panes` are
/// the panes that exist.
pub(in crate::app) fn build(
    data: &Data,
    query: &str,
    read: &Read,
    panes: &[String],
    now: u64,
) -> Vec<Item> {
    if let Some(only) = data.only {
        let mut out = scoped::build(data, only, query.trim(), read, panes, now);
        // Hosts that could not be read are not hosts that do not exist.
        if let Some(why) = &data.unread {
            out.retain(|item| !matches!(item, Item::Message(_)));
            out.insert(0, Item::Message(why.clone()));
        }
        return out;
    }
    let query = query.trim();
    let searching = !query.is_empty();
    let shown = hosts::search(&data.hosts, query);
    let mut listed: Vec<&str> = Vec::new();
    let mut out = Vec::new();

    let open: Vec<Row> = shown
        .iter()
        .filter(|(_, host)| !host.panes.is_empty())
        .map(|(_, host)| {
            listed.push(&host.id);
            host_row(host, panes, now)
        })
        .collect();
    caption(&mut out, OPEN_NOW, open);

    let mut recent: Vec<(u64, Option<&str>, Row)> = shown
        .iter()
        .filter(|(_, host)| host.panes.is_empty())
        .filter_map(|(_, host)| {
            Some((
                host.last_opened_ms?,
                Some(host.id.as_str()),
                host_row(host, panes, now),
            ))
        })
        .collect();
    recent.extend(
        data.typed
            .iter()
            .filter(|t| matches_fields(&[&t.display], query).is_some())
            .map(|t| (t.last_ms, None, typed_row(t, now))),
    );
    recent.extend(
        data.kube
            .iter()
            .filter(|k| {
                let namespace = k.namespace.as_deref().unwrap_or("");
                matches_fields(&[&k.context, namespace, "kubernetes"], query).is_some()
            })
            .map(|k| (k.last_ms, None, kube_row(data, k))),
    );
    recent.sort_by_key(|(when, ..)| std::cmp::Reverse(*when));
    recent.truncate(RECENT_COUNT);
    listed.extend(recent.iter().filter_map(|(_, id, _)| *id));
    caption(
        &mut out,
        RECENT,
        recent.into_iter().map(|(_, _, row)| row).collect(),
    );

    let favorites: Vec<Row> = shown
        .iter()
        .filter(|(_, host)| host.favorite && !listed.contains(&host.id.as_str()))
        .map(|(_, host)| host_row(host, panes, now))
        .collect();
    listed.extend(
        shown
            .iter()
            .filter(|(_, host)| host.favorite)
            .map(|(_, host)| host.id.as_str()),
    );
    caption(&mut out, FAVORITES, favorites);

    // Hosts saved and never opened (just imported, say) would otherwise leave the card empty.
    if !searching && out.is_empty() {
        let mut saved: Vec<&Host> = data.hosts.iter().collect();
        saved.sort_by_key(|host| host.label.to_lowercase());
        let saved = saved.into_iter().map(|host| host_row(host, panes, now));
        caption(&mut out, SAVED_HOSTS, saved.collect());
    }

    let address = match read {
        Read::Is(address) if searching => Some(address),
        _ => None,
    };
    let saved = address.and_then(|a| a.saved_host_id.as_deref());
    if searching {
        let mut rest: Vec<(u8, &Host)> = shown
            .iter()
            .copied()
            .filter(|(_, host)| !listed.contains(&host.id.as_str()))
            .collect();
        // The saved host the typed address names is listed even when its words do not match.
        if let Some(host) = data.hosts.iter().find(|h| Some(h.id.as_str()) == saved)
            && !shown.iter().any(|(_, h)| h.id == host.id)
        {
            rest.push((0, host));
        }
        rest.sort_by_key(|(rank, _)| *rank);
        if !rest.is_empty() {
            if !out.is_empty() {
                out.push(Item::Rule);
            }
            out.extend(
                rest.iter()
                    .map(|(_, host)| Item::Row(Box::new(host_row(host, panes, now)))),
            );
        }
    }

    let first_run = data.hosts.is_empty() && data.unread.is_none();
    // Beside saved hosts the config's others are found only by typing.
    if searching && !first_run {
        config_section(data, query, &mut out);
    }
    if first_run {
        if data.reading_config {
            out.push(Item::Reading);
        }
        if config_section(data, query, &mut out) && !searching {
            out.push(Item::Note);
        }
        if !searching && !out.is_empty() && !data.reading_config {
            let workspaces = match data.workspaces {
                1 => "1 workspace".to_owned(),
                n => format!("{n} workspaces"),
            };
            let name = local_name(cfg!(target_os = "macos"));
            let row = Row::new(Target::Local, Tile::Local, name.to_owned(), workspaces);
            caption(&mut out, name, vec![row.acting(GO)]);
        }
        if !searching && out.is_empty() {
            out.push(Item::Empty);
        }
    }

    if let Some(why) = &data.unread {
        out.insert(0, Item::Message(why.clone()));
    }
    if searching {
        address_rows(data, query, read, &mut out);
    }
    out
}

/// The config entries that may be listed: every one while nothing is saved, then only those no
/// saved host stands for.
fn config_listed(data: &Data) -> impl Iterator<Item = &ConfigHost> {
    data.config
        .iter()
        .filter(|c| c.new || data.hosts.is_empty())
}

fn config_rows(data: &Data, query: &str) -> Vec<Row> {
    config_listed(data)
        .filter(|c| matches_fields(&[&c.alias, &c.address], query).is_some())
        .map(|c| {
            let row = Row::new(
                Target::Config(c.alias.clone(), c.file.clone()),
                Tile::Host,
                c.alias.clone(),
                c.address.clone(),
            );
            row.acting(CONNECT)
        })
        .collect()
}

/// `From your SSH config`, when it has a match; true then.
fn config_section(data: &Data, query: &str, out: &mut Vec<Item>) -> bool {
    let rows = config_rows(data, query);
    if rows.is_empty() {
        return false;
    }
    out.push(Item::ConfigCaption(data.config_path.clone()));
    out.extend(rows.into_iter().map(|row| Item::Row(Box::new(row))));
    true
}

/// What the typed text itself offers: to connect to it, and to save it.
fn address_rows(data: &Data, query: &str, read: &Read, out: &mut Vec<Item>) {
    let named = |name: &str, user: Option<&str>| name == query && !hosts::another_user(query, user);
    let known = data
        .hosts
        .iter()
        .any(|h| named(&h.label, h.user.as_deref()) || hosts::same_address(query, &h.address))
        || config_listed(data).any(|c| named(&c.alias, user_in(config_address(c))));
    // Core reads a word and an option as ssh arguments without `ssh`. A line like that with
    // nothing that says "a machine" is more likely a shell command typed here by mistake, so
    // no row runs it.
    let stray = |a: &Address| {
        a.command
            && !a.dotted
            && !query.contains('@')
            && query.split_whitespace().next() != Some("ssh")
    };
    let listed_already =
        |a: &Address| matches!(named_line(out, data, query, Some(a)), Named::Exact(_));
    match read {
        Read::Is(a) if !known && !stray(a) && !listed_already(a) => {
            if a.command {
                out.push(Item::ReadAs(a.chips.clone()));
            }
            let (title, under, save_under) = if a.command {
                (
                    CONNECT.to_owned(),
                    "Runs what you pasted, in a new tab",
                    "With the port and key filled in",
                )
            } else {
                (
                    format!("Connect to {}", a.display),
                    "Opens in a new tab",
                    "Name it now, connect any time",
                )
            };
            let mut connect = Row::new(
                Target::Connect(query.to_owned()),
                Tile::Connect,
                title,
                under.to_owned(),
            );
            connect.return_mark = true;
            // A command is saved from the whole line, so that its port and key come along.
            let save = if a.command { query } else { &a.display };
            let save = Row::new(
                Target::SaveAs(save.to_owned()),
                Tile::Add,
                SAVE_AS.to_owned(),
                save_under.to_owned(),
            );
            out.push(Item::Row(Box::new(connect)));
            out.push(Item::Row(Box::new(save)));
        }
        Read::Refused(why) if !out.iter().any(|i| matches!(i, Item::Row(_))) => {
            out.push(Item::Message(why.clone()));
        }
        _ => {}
    }
}

/// Whether `target` is exactly what was typed, and how: [`BY_NAME`] when its own name is the
/// text, [`BY_ADDRESS`] when its alias or address is, or, once the text has been read, the same
/// host with the same user and port where the text gives them; [`AS_CORE_READS`] when Core says
/// the text is that saved host (it also knows its ssh alias and configured host name).
fn names_exactly(
    data: &Data,
    target: &Target,
    query: &str,
    address: Option<&Address>,
) -> Option<u8> {
    let address = address.filter(|a| a.plain);
    let signs_in = |user: Option<&String>| {
        address.is_none_or(|a| a.user.as_ref().is_none_or(|u| user == Some(u)))
    };
    // How the text gives `shown`, or the same host, user and port once it has been read.
    let addressed = |shown: &str, host: &str, user: Option<&String>, port: u16| {
        let read = address.filter(|a| a.port.is_none_or(|p| port == p) && signs_in(user));
        if hosts::same_address(query, shown)
            || read.is_some_and(|a| hosts::same_host(&a.host, host))
        {
            return Some(BY_ADDRESS);
        }
        let near = |a: &Address| a.host.to_lowercase() == host.to_lowercase();
        (hosts::near_address(query, shown) || read.is_some_and(near)).then_some(OTHER_CASE)
    };
    // A name is the text itself; one that differs only in case is told apart ([`named_line`]).
    let lower = query.to_lowercase();
    let named = |name: &str, user: Option<&str>| {
        let how = if name == query {
            BY_NAME
        } else if name.to_lowercase() == lower {
            OTHER_CASE
        } else {
            return None;
        };
        (!hosts::another_user(query, user)).then_some(how)
    };
    match target {
        Target::Host(id) => data.hosts.iter().find(|h| h.id == *id).and_then(|h| {
            let name = named(&h.label, h.user.as_deref());
            if name == Some(BY_NAME) {
                return name;
            }
            let by_address = addressed(&h.address, &h.host, h.user.as_ref(), h.port);
            if by_address == Some(BY_ADDRESS) {
                return by_address;
            }
            // Never one that would sign in as another user than the one typed.
            let saved = address.and_then(|a| a.saved_host_id.as_ref());
            if saved == Some(id) && signs_in(h.user.as_ref()) {
                return Some(AS_CORE_READS);
            }
            name.or(by_address)
        }),
        Target::Typed(id) => data
            .typed
            .iter()
            .find(|t| t.id == *id)
            .and_then(|t| addressed(&t.display, &t.host, t.user.as_ref(), t.port)),
        Target::Config(alias, _) => data
            .config
            .iter()
            .find(|c| c.alias == *alias)
            .and_then(|c| {
                let shown = config_address(c);
                if hosts::same_address(query, shown) {
                    return Some(BY_ADDRESS);
                }
                named(alias, user_in(shown)).map(|how| how.max(BY_ADDRESS))
            }),
        Target::Kube { context, .. } => {
            named(context, None).or_else(|| (context.to_lowercase() == lower).then_some(OTHER_CASE))
        }
        _ => None,
    }
}

/// A config host's `user@host[:port]`, without the jump host shown after it.
fn config_address(host: &ConfigHost) -> &str {
    host.address.split(" \u{b7} ").next().unwrap_or_default()
}

fn user_in(address: &str) -> Option<&str> {
    address.rsplit_once('@').map(|(user, _)| user)
}

const BY_NAME: u8 = 0;
const BY_ADDRESS: u8 = 1;
const AS_CORE_READS: u8 = 2;
const OTHER_CASE: u8 = 3;

/// What the text names among the rows listed.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(in crate::app) enum Named {
    /// Exactly, the closest way first.
    Exact(usize),
    /// Only one, and only but for upper and lower case.
    OtherCase(usize),
    /// Several names differ from it only in case: nothing is picked for the person.
    Several,
    No,
}

fn named_line(list: &[Item], data: &Data, query: &str, address: Option<&Address>) -> Named {
    let found: Vec<(u8, usize, &Target)> = rows(list)
        .filter_map(|(line, r)| {
            let how = names_exactly(data, &r.target, query, address)?;
            Some((how, line, &r.target))
        })
        .collect();
    if let Some((_, line, _)) = found
        .iter()
        .filter(|(how, ..)| *how != OTHER_CASE)
        .min_by_key(|(how, ..)| *how)
    {
        return Named::Exact(*line);
    }
    // One context listed with two namespaces is still one name.
    let same = |a: &Target, b: &Target| match (a, b) {
        (Target::Kube { context: a, .. }, Target::Kube { context: b, .. }) => a == b,
        _ => a == b,
    };
    match found.as_slice() {
        [] if two_labels(data, address) => Named::Several,
        [] => Named::No,
        [(_, line, first), rest @ ..] if rest.iter().all(|(.., t)| same(first, t)) => {
            Named::OtherCase(*line)
        }
        _ => Named::Several,
    }
}

/// A bare word Core named no saved host for, since two labels equal it but for upper and lower
/// case (`ssh DB` with `Db` and `db`).
fn two_labels(data: &Data, address: Option<&Address>) -> bool {
    let Some(a) = address
        .filter(|a| a.plain && a.saved_host_id.is_none() && a.user.is_none() && a.port.is_none())
    else {
        return false;
    };
    let lower = a.host.to_lowercase();
    let close = || {
        data.hosts
            .iter()
            .filter(|h| h.label.to_lowercase() == lower)
    };
    close().all(|h| h.label != a.host) && close().count() > 1
}

/// Whether the text names one machine in full, rather than being some letters of a name.
fn full_address(query: &str, address: Option<&Address>) -> bool {
    address.is_some_and(|a| a.command)
        || query.contains(['@', '.', ':'])
        || query.starts_with('[')
        || query.starts_with("ssh ")
}

/// Whether `query` is a full address by its look alone.
pub(in crate::app) fn is_full(query: &str) -> bool {
    full_address(query.trim(), None)
}

/// Moves the row Return should act on to the first row's place: the one the text names, else
/// the best-ranked saved host. Returns what the text names; with [`Named::Several`] no row may
/// be picked for the person.
pub(in crate::app) fn named_first(list: &mut [Item], data: &Data, query: &str) -> Named {
    let query = query.trim();
    let named = named_line(list, data, query, None);
    let best = match named {
        Named::Exact(line) | Named::OtherCase(line) => Some(line),
        Named::Several => None,
        Named::No => rows(list)
            .filter_map(|(line, r)| {
                let Target::Host(id) = &r.target else {
                    return None;
                };
                let host = data.hosts.iter().find(|h| h.id == *id)?;
                Some((hosts::matches(host, query)?, line))
            })
            .min_by_key(|(rank, _)| *rank)
            .map(|(_, line)| line),
    };
    let first = rows(list).next().map(|(line, _)| line);
    if let (Some(first), Some(best)) = (first, best) {
        list[first..=best].rotate_right(1);
    }
    named
}

/// The line Return acts on while the person has not chosen a row. Return must never open
/// another machine than one typed in full: (1) the listed host the text names exactly; (2) for
/// a full address, the row that connects to what was typed, and nothing while the text is not
/// read (`current` is false) or does not read; (3) else the first row.
pub(in crate::app) fn default_row(
    list: &[Item],
    data: &Data,
    query: &str,
    read: &Read,
    current: bool,
) -> Option<usize> {
    let query = query.trim();
    let address = match read {
        Read::Is(address) if current => Some(address),
        _ => None,
    };
    if !query.is_empty() {
        match named_line(list, data, query, address) {
            Named::Exact(line) | Named::OtherCase(line) => return Some(line),
            Named::Several => return None,
            Named::No => {}
        }
        if full_address(query, address) {
            return rows(list)
                .find(|(_, r)| matches!(r.target, Target::Connect(_)))
                .map(|(line, _)| line);
        }
    }
    rows(list)
        .find(|(_, r)| !matches!(&r.target, Target::Fill { text, .. } if text == query))
        .map(|(line, _)| line)
}

/// The rows of `items`, in order, each with its place in the list.
pub(in crate::app) fn rows(items: &[Item]) -> impl Iterator<Item = (usize, &Row)> {
    items
        .iter()
        .enumerate()
        .filter_map(|(at, item)| match item {
            Item::Row(row) => Some((at, row.as_ref())),
            _ => None,
        })
}
