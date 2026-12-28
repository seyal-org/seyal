//! What Return does with a typed text. Quick Connect, the pills, the palette's host rows and
//! the Connections search all ask [`decide`] and nothing else, over everything held rather than
//! over the rows listed, so that no surface can hand Return to another machine.

use super::super::super::hosts::{self, Host};
use super::{Address, ConfigHost, Data, KubeRecent, Only, Read, Target, Typed, config_address};
use crate::app::cx::scopes::is_command_line;

/// What Return does.
#[derive(Clone, Debug, PartialEq)]
pub(in crate::app) enum Decision {
    /// The row of this target. `cased`: the text gives it only but for upper and lower case.
    Pick { target: Target, cased: bool },
    /// What is typed connects as typed, where a row offers that; else the remembered line that
    /// is this very text, when there is one, is put in the field.
    AsTyped(Option<Target>),
    /// A source not read yet could name something else: nothing, and Return is held. The
    /// target is what would be picked now, so that its row is listed.
    Wait(Option<Target>),
    /// Several things, or a name that cannot be used: nothing is picked for the person.
    Nothing,
    /// The text names nothing: the list ranks it by its letters.
    Search,
}

/// The sources that have not answered. A read that failed for good has.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(in crate::app) struct Unread {
    pub config: bool,
    pub typed: bool,
    pub hosts: bool,
    pub contexts: bool,
    /// The config's answer was too large to be sent.
    pub cut: bool,
}

pub(in crate::app) struct Held<'a> {
    pub hosts: &'a [Host],
    pub typed: &'a [Typed],
    pub config: &'a [ConfigHost],
    /// Whether a config host can be what the text means. Where it cannot (a forward is added to
    /// a saved host), its alias still keeps another case of it away.
    pub picks_config: bool,
    pub kube: &'a [KubeRecent],
    /// Every context there is, where contexts are listed.
    pub context_names: &'a [KubeRecent],
    /// The text whose Return waited long enough for the contexts: it goes on without them.
    pub late: Option<&'a str>,
    /// Names that exist and cannot be used.
    pub barred: Vec<&'a str>,
    pub unread: Unread,
}

impl<'a> Held<'a> {
    /// What the list `data` builds may name: a pill holds hosts, not contexts.
    pub(in crate::app) fn of(data: &'a Data) -> Self {
        let forward = data.only == Some(Only::Forward);
        let mut barred: Vec<&str> = Vec::new();
        barred.extend(data.barred_config.iter().map(String::as_str));
        barred.extend(data.barred_typed.iter().map(String::as_str));
        if data.names_contexts() {
            barred.extend(data.barred_contexts.iter().map(String::as_str));
        }
        Held {
            hosts: &data.hosts,
            typed: if forward { &[] } else { &data.typed },
            config: &data.config,
            picks_config: !forward,
            kube: if data.names_contexts() {
                &data.kube
            } else {
                &[]
            },
            context_names: if data.names_contexts() {
                &data.context_names
            } else {
                &[]
            },
            late: data.contexts_late.as_deref(),
            barred,
            unread: Unread {
                // A config being read again stands as last answered.
                config: !data.config_read,
                typed: !forward && data.typed_unread,
                hosts: data.hosts_unread,
                contexts: data.names_contexts() && !data.contexts_read,
                cut: data.config_cut,
            },
        }
    }
}

/// How the text gives a target, best first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Rank {
    /// A name exactly as written.
    Name,
    /// An address exactly as written; a bare remembered word is one.
    Address,
    /// The same, but one of the two says `-p 22` and the other says no port.
    Ported,
    /// The same, the text leaving out the user or the port.
    Parts,
    /// The saved host Core reads the address as, by a name, address or alias as written. One
    /// it only guesses by case ranks as [`Rank::Case`].
    Core,
    /// The same DNS name in another case.
    Dns,
    /// A name or a bare word in another case.
    Case,
}

/// `[user@]host[:port]` as a text gives it; more than one colon is an IPv6 address, which
/// takes a port only inside brackets.
struct Parts<'a> {
    user: Option<&'a str>,
    host: &'a str,
    port: Option<u16>,
}

fn parts(text: &str) -> Parts<'_> {
    let (user, rest) = match text.rsplit_once('@') {
        Some((user, rest)) => (Some(user), rest),
        None => (None, text),
    };
    let bracketed = rest.strip_prefix('[').and_then(|r| r.split_once(']'));
    let (host, port) = match bracketed {
        Some((host, "")) => (host, None),
        Some((host, after)) => match after.strip_prefix(':').map(str::parse) {
            Some(Ok(port)) => (host, Some(port)),
            _ => (rest, None),
        },
        None => match rest.split_once(':') {
            Some((host, port)) if !port.contains(':') => match port.parse() {
                Ok(port) => (host, Some(port)),
                Err(_) => (rest, None),
            },
            _ => (rest, None),
        },
    };
    Parts { user, host, port }
}

fn address_rank(want: &Parts, host: &str, user: Option<&str>, port: u16) -> Option<Rank> {
    if want.user.is_some_and(|u| user != Some(u)) || want.port.is_some_and(|p| p != port) {
        return None;
    }
    if want.host == host {
        let whole = want.user == user && want.port.unwrap_or(22) == port;
        return Some(if whole { Rank::Address } else { Rank::Parts });
    }
    let bare = |h: &str| h.trim_end_matches('.').to_ascii_lowercase();
    (bare(want.host) == bare(host)).then(|| {
        if host.contains(['.', ':']) {
            Rank::Dns
        } else {
            Rank::Case
        }
    })
}

/// A literal IP or a text with a user or port names a machine itself.
fn names_machine(query: &str, want: &Parts) -> bool {
    !query.contains(char::is_whitespace)
        && (want.user.is_some() || want.port.is_some() || literal_ip(want.host))
}

/// An IPv6 scope can name the interface of a link-local address.
fn literal_ip(host: &str) -> bool {
    host.parse::<std::net::IpAddr>().is_ok()
        || host.split_once('%').is_some_and(|(ip, scope)| {
            !scope.is_empty() && ip.parse::<std::net::Ipv6Addr>().is_ok()
        })
}

/// Whether a text that reads as an address is also, exactly, the name of something listed that
/// does not go there: a context, an alias, or a saved host's label. Return then takes neither:
/// the person says which.
pub(in crate::app) fn also_a_name(held: &Held, query: &str) -> bool {
    let want = parts(query);
    if !names_machine(query, &want) {
        return false;
    }
    held.context_names.iter().any(|k| k.context == query)
        || held.kube.iter().any(|k| k.context == query)
        || held.config.iter().any(|c| c.alias == query)
        || held.hosts.iter().any(|h| {
            let port = h.port.unwrap_or(22);
            let there = !h.readdressed && goes_there(&want, &h.host, h.user.as_deref(), port);
            h.label == query && !h.renamed && !there
        })
}

/// Whether `text` is a literal IP or reads as `user@host` or `host:port`.
pub(in crate::app) fn is_address(text: &str) -> bool {
    names_machine(text, &parts(text))
}

/// Whether a route is that machine: the host, the user where one is typed, and the port, which
/// is 22 when none is typed.
fn goes_there(want: &Parts, host: &str, user: Option<&str>, port: u16) -> bool {
    port == want.port.unwrap_or(22) && address_rank(want, host, user, port).is_some()
}

/// Whether `text` may stand for the saved `host` by its name alone.
pub(in crate::app) fn nickname_stands_for(text: &str, host: &Host) -> bool {
    let want = parts(text);
    let port = host.port.unwrap_or(22);
    !names_machine(text, &want)
        || !host.readdressed && goes_there(&want, &host.host, host.user.as_deref(), port)
}

/// Whether the text names one machine in full, rather than being some letters of a name.
pub(in crate::app) fn full_address(query: &str, address: Option<&Address>) -> bool {
    address.is_some_and(|a| a.command)
        || query.contains(['@', '.', ':'])
        || query.starts_with('[')
        || query.starts_with("ssh ")
}

/// Something held that the text could mean.
struct Candidate<'a> {
    rank: Rank,
    /// Saved, then remembered and contexts, then config: the order among equals.
    kind: u8,
    age: u64,
    target: Target,
    /// Its host and its name or alias, as written.
    own: [&'a str; 2],
    /// Only Core gives it, and by case alone.
    guessed: bool,
    /// The text says a port and this saved host has none: `ssh` may give it another.
    portless: bool,
}

/// What Return does with `query`. `read` is what Core made of it, `None` while it has not.
pub(in crate::app) fn decide(held: &Held, query: &str, read: Option<&Read>) -> Decision {
    // Hidden characters, which no field takes, pick nothing.
    if crate::app::text_safe::needs_clean(query) {
        return Decision::Nothing;
    }
    let query = crate::app::form::trim_spaces(query);
    if query.is_empty() {
        return Decision::Search;
    }
    let address = match read {
        Some(Read::Is(address)) => Some(address),
        _ => None,
    };
    // Core says which text is a command; until it has, the first word does. It runs as written.
    if address.map_or_else(|| is_command_line(query), |a| a.command) {
        return Decision::AsTyped(None);
    }
    let plain = address.filter(|a| a.plain);
    let mut want = parts(query);
    if let Some(a) = plain {
        want = Parts {
            user: a.user.as_deref(),
            host: &a.host,
            port: a.port,
        };
    }
    let core = plain.and_then(|a| Some((a.saved_host_id.as_deref()?, a.saved_exact)));
    let found = candidates(held, query, &want, core);
    // An alias, or a name that cannot be used, that is the host part as written: nothing whose
    // own names differ from that only in case is it.
    let aliased =
        held.config.iter().any(|c| c.alias == want.host) || held.barred.contains(&want.host);
    let core_exact =
        |t: &Target| matches!((t, core), (Target::Host(id), Some((c, true))) if id == c);
    let recased = |c: &Candidate| {
        aliased
            && !core_exact(&c.target)
            && !c.own.contains(&want.host)
            && (c.guessed || c.own.iter().any(|n| n.eq_ignore_ascii_case(want.host)))
    };
    let mut kept: Vec<&Candidate> = found.iter().filter(|c| !recased(c)).collect();
    kept.sort_by_key(|c| (c.rank, c.kind, c.age));
    let best = kept.first().copied();
    let full = full_address(query, address);
    let target = best.map(|c| c.target.clone());
    let worst = best.or_else(|| found.iter().min_by_key(|c| (c.rank, c.kind, c.age)));
    // Core names a saved host that could not be read yet: the text is that host.
    let unseen =
        held.unread.hosts && core.is_some_and(|(id, _)| held.hosts.iter().all(|h| h.id != id));
    if unseen || waits(held, query, read, worst) {
        return Decision::Wait(target);
    }
    if also_a_name(held, query) {
        return Decision::Nothing;
    }
    // An alias of that very host may set another port: what is typed is what runs.
    if best.is_some_and(|c| c.portless) && aliased {
        return Decision::AsTyped(None);
    }
    // A name exactly as written that no row stands for: it cannot be used, or it is the alias
    // of a saved host Core did not single out.
    let barred = held.barred.contains(&query);
    let stood_for = |lower: bool| {
        held.config.iter().any(|c| {
            !c.new
                && !held.hosts.is_empty()
                && (c.alias == want.host || lower && c.alias.eq_ignore_ascii_case(want.host))
        })
    };
    let otherwise = || {
        if full {
            Decision::AsTyped(None)
        } else if barred {
            Decision::Nothing
        } else if stood_for(false) {
            // `ssh` resolves the alias itself: what is typed is what was meant.
            Decision::AsTyped(None)
        } else if found.is_empty() {
            Decision::Search
        } else {
            Decision::Nothing
        }
    };
    let Some(best) = best else {
        return otherwise();
    };
    let cased = best.rank >= Rank::Dns;
    // One context listed with two namespaces is still one name.
    let same = |a: &Target, b: &Target| match (a, b) {
        (Target::Kube { context: a, .. }, Target::Kube { context: b, .. }) => a == b,
        _ => a == b,
    };
    let others = kept
        .iter()
        .any(|c| c.rank == best.rank && !same(&c.target, &best.target));
    let exact = core_exact(&best.target);
    if best.rank > Rank::Ported && barred && !exact
        || best.rank > Rank::Name && query == want.host && stood_for(false) && !exact
    {
        return otherwise();
    }
    // An alias of the very text may be among what was not listed: nothing weaker than a name as
    // written is taken for it. What is typed runs, and ssh reads the file itself.
    let may_be_alias = held.unread.cut && held.picks_config && !query.contains(['@', ':']);
    if may_be_alias && best.rank > Rank::Name && !exact {
        return Decision::AsTyped(None);
    }
    // Saved hosts the text matches equally but which go different ways: the person says which.
    // Only hosts that go exactly the same way are told apart by when they were used.
    let way = |t: &Target| match t {
        Target::Host(id) => held.hosts.iter().find(|h| h.id == *id).map(Host::way),
        _ => None,
    };
    let forked = way(&best.target).is_some_and(|mine| {
        kept.iter()
            .any(|c| c.rank == best.rank && way(&c.target).is_some_and(|other| other != mine))
    });
    if forked {
        return Decision::Nothing;
    }
    // Core singles out a saved host only when no other has the word in any case.
    let singled = matches!((&best.target, core), (Target::Host(id), Some((c, _))) if id == c);
    if cased && (others || stood_for(true) && !singled) {
        return Decision::Nothing;
    }
    match &best.target {
        fill @ Target::Fill { text, .. } if text == query => Decision::AsTyped(Some(fill.clone())),
        target => Decision::Pick {
            target: target.clone(),
            cased,
        },
    }
}

/// Whether a source not read yet could hold something that beats `best`.
fn waits(held: &Held, query: &str, read: Option<&Read>, best: Option<&Candidate>) -> bool {
    // An address can be the name of a context or of a saved host: until those are read,
    // running it is not the only thing it can mean.
    let mut unread = held.unread;
    unread.contexts &= held.late != Some(query);
    let want = parts(query);
    if names_machine(query, &want) && (unread.contexts || unread.hosts) {
        return true;
    }
    // While Core has not read the text, only a name as written is sure.
    let Some(best) = best else {
        // Nothing held names the text: its letters are a search, which waits for no source.
        return read.is_none();
    };
    let below = |rank, kind| (rank, kind) < (best.rank, best.kind);
    // A text with a user or a port is no alias, so the config can only settle a case; as it
    // can where a config host is never what is meant.
    let settles = if want.user.is_some() || want.port.is_some() || !held.picks_config {
        best.rank >= Rank::Dns
    } else {
        below(Rank::Name, 2)
    };
    read.is_none() && best.rank > Rank::Name
        || unread.config && (settles || best.portless)
        || unread.hosts && below(Rank::Name, 0)
        || unread.typed && below(Rank::Address, 1)
        || unread.contexts && below(Rank::Name, 1)
}

/// Everything held that the text could mean, however weakly.
fn candidates<'a>(
    held: &Held<'a>,
    query: &str,
    want: &Parts,
    core: Option<(&str, bool)>,
) -> Vec<Candidate<'a>> {
    let lower = query.to_ascii_lowercase();
    let named = |name: &str, user: Option<&str>| {
        let rank = if name == query {
            Rank::Name
        } else if name.to_ascii_lowercase() == lower {
            Rank::Case
        } else {
            return None;
        };
        (!hosts::another_user(query, user)).then_some(rank)
    };
    let address = names_machine(query, want);
    let mut found = Vec::new();
    for h in held.hosts {
        let port = h.port.unwrap_or(22);
        let user = h.user.as_deref();
        // For an address, a label counts only where the host goes there, and Core's reading
        // only where its address or alias is the one typed.
        let called = !address || !h.readdressed && goes_there(want, &h.host, user, port);
        let there = !address
            || [Some(h.host.as_str()), h.alias()]
                .into_iter()
                .flatten()
                .any(|at| address_rank(want, at, user, port).is_some());
        let read_as = core
            .filter(|(id, _)| there && *id == h.id)
            .filter(|_| want.user.is_none_or(|u| user == Some(u)))
            .map(|(_, exact)| match exact {
                true => Rank::Core,
                false if want.host.contains(['.', ':']) => Rank::Dns,
                false => Rank::Case,
            });
        let own = [
            named(&h.label, user).filter(|_| !h.renamed && called),
            address_rank(want, &h.host, h.user.as_deref(), h.port.unwrap_or(22))
                .filter(|_| !h.readdressed),
        ]
        .into_iter()
        .flatten()
        .min();
        let guessed = own.is_none() && read_as.is_some_and(|rank| rank >= Rank::Dns);
        let rank = own.into_iter().chain(read_as).min();
        if let Some(mut rank) = rank {
            // Below a host that has the port saved.
            let portless = want.port.is_some() && h.port.is_none() && rank != Rank::Name;
            if portless {
                rank = rank.max(Rank::Ported);
            }
            let open = u64::from(!h.panes.is_empty()) << 63;
            found.push(Candidate {
                rank,
                kind: 0,
                age: u64::MAX - (open | h.last_opened_ms.unwrap_or(0)),
                target: Target::Host(h.id.clone()),
                own: [&h.host, &h.label],
                guessed,
                portless,
            });
        }
    }
    for t in held.typed {
        // A port the text says would be lost on a line typed without one.
        if want.port.is_some() && t.port.is_none() && t.display != query {
            continue;
        }
        // What the entry was typed as is the text itself, whatever else it says.
        let by_address = if t.display == query {
            Some(Rank::Address)
        } else {
            address_rank(want, &t.host, t.user.as_deref(), t.port_or_default())
        };
        // The text and the entry agree on whether a port was said, or the other is preferred.
        let ported = |rank| match rank {
            Rank::Address if want.port.or(t.port) == Some(22) && want.port != t.port => {
                Rank::Ported
            }
            rank => rank,
        };
        if let Some(rank) = by_address.map(ported) {
            let target = if t.replay {
                Target::Typed(t.id.clone())
            } else {
                Target::Fill {
                    id: t.id.clone(),
                    text: t.display.clone(),
                }
            };
            found.push(Candidate {
                rank,
                kind: 1,
                age: u64::MAX - t.last_ms,
                target,
                own: [&t.host, &t.host],
                guessed: false,
                portless: false,
            });
        }
    }
    // A context goes to no host.
    for k in held.kube.iter().filter(|_| !address) {
        if let Some(rank) = named(&k.context, None) {
            found.push(Candidate {
                rank,
                kind: 1,
                age: u64::MAX - k.last_ms,
                target: Target::Kube {
                    context: k.context.clone(),
                    namespace: k.namespace.clone(),
                },
                own: [&k.context, &k.context],
                guessed: false,
                portless: false,
            });
        }
    }
    // An alias a saved host stands for is that host, which is listed above by what it says.
    for c in held.config {
        if !held.picks_config || !c.new && !held.hosts.is_empty() {
            continue;
        }
        // By its name alone: what the file shows for it decides nothing, and a text with a
        // user or a port is an address, which `ssh` reads with the file itself.
        let user = parts(config_address(c)).user;
        let rank = named(&c.alias, user).filter(|_| !address);
        if let Some(rank) = rank {
            found.push(Candidate {
                rank,
                kind: 2,
                age: 0,
                target: Target::Config(c.alias.clone(), c.file.clone()),
                own: [&c.alias, &c.alias],
                guessed: false,
                portless: false,
            });
        }
    }
    found
}
