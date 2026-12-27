//! What a typed text names. Quick Connect, the pills, the palette's host rows and the
//! Connections search all ask here, over everything held rather than over the rows listed, so
//! that a row cut by a section's cap or a list that shows one kind cannot hand Return to
//! another machine.

use super::super::super::hosts::{self, Host};
use super::{Address, ConfigHost, Data, KubeRecent, Only, Target, Typed, config_address};

/// What the text names.
#[derive(Clone, Debug, PartialEq)]
pub(in crate::app) enum Named {
    No,
    One {
        target: Target,
        /// The text gives it only but for upper and lower case.
        cased: bool,
        /// Weaker than an exact name or address: a source still unread may hold one.
        beatable: bool,
    },
    /// Different targets differ from the text only in case: nothing is picked for the person.
    Several,
}

pub(in crate::app) struct Held<'a> {
    pub hosts: &'a [Host],
    pub typed: &'a [Typed],
    pub config: &'a [ConfigHost],
    pub kube: &'a [KubeRecent],
    /// Names that exist and cannot be used.
    pub barred: Vec<&'a str>,
}

impl<'a> Held<'a> {
    /// What the list `data` builds may name: a pill holds hosts, not contexts.
    pub(in crate::app) fn of(data: &'a Data) -> Self {
        let forward = data.only == Some(Only::Forward);
        let mut barred: Vec<&str> = Vec::new();
        if !forward {
            barred.extend(data.barred_config.iter().map(String::as_str));
            barred.extend(data.barred_typed.iter().map(String::as_str));
            if data.names_contexts() {
                barred.extend(data.barred_contexts.iter().map(String::as_str));
            }
        }
        Held {
            hosts: &data.hosts,
            typed: if forward { &[] } else { &data.typed },
            config: if forward { &[] } else { &data.config },
            kube: if data.names_contexts() {
                &data.kube
            } else {
                &[]
            },
            barred,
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
    /// The same, typed with `-p 22` where the text gives no port.
    Ported,
    /// The same, the text leaving out the user or the port.
    Parts,
    /// The saved host Core reads the address as.
    Core,
    /// The same DNS name in another case.
    Dns,
    /// A name or a bare word in another case.
    Case,
}

/// `[user@]host[:port]` as a text gives it; more than one colon is an IPv6 address.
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
    let (host, port) = match rest.split_once(':') {
        Some((host, port)) if !port.contains(':') => match port.parse() {
            Ok(port) => (host, Some(port)),
            Err(_) => (rest, None),
        },
        _ => (rest, None),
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
    let bare = |h: &str| h.trim_end_matches('.').to_lowercase();
    (bare(want.host) == bare(host)).then(|| {
        if host.contains(['.', ':']) {
            Rank::Dns
        } else {
            Rank::Case
        }
    })
}

/// The one thing `query` names. `address` is what Core read in it, when it has. A pasted command
/// names nothing: it runs as written.
pub(in crate::app) fn resolve(held: &Held, query: &str, address: Option<&Address>) -> Named {
    let query = query.trim();
    // Core says which text is a command; until it has, the first word does.
    let command = address.map_or_else(|| query.starts_with("ssh "), |a| a.command);
    if query.is_empty() || command {
        return Named::No;
    }
    let read = address.filter(|a| a.plain);
    let mut want = parts(query);
    if let Some(a) = read {
        want = Parts {
            user: a.user.as_deref(),
            host: &a.host,
            port: a.port,
        };
    }
    let lower = query.to_lowercase();
    let named = |name: &str, user: Option<&str>| {
        let rank = if name == query {
            Rank::Name
        } else if name.to_lowercase() == lower {
            Rank::Case
        } else {
            return None;
        };
        (!hosts::another_user(query, user)).then_some(rank)
    };
    // Each with its place among equals: saved first, then the newest.
    let mut found: Vec<(Rank, u8, u64, Target)> = Vec::new();
    for h in held.hosts {
        let core = read
            .and_then(|a| a.saved_host_id.as_ref())
            .filter(|id| **id == h.id && want.user.is_none_or(|u| h.user.as_deref() == Some(u)));
        let rank = [
            named(&h.label, h.user.as_deref()).filter(|_| !h.renamed),
            address_rank(&want, &h.host, h.user.as_deref(), h.port).filter(|_| !h.readdressed),
            core.map(|_| Rank::Core),
        ]
        .into_iter()
        .flatten()
        .min();
        if let Some(rank) = rank {
            let open = u64::from(!h.panes.is_empty()) << 63;
            let age = open | h.last_opened_ms.unwrap_or(0);
            found.push((rank, 0, u64::MAX - age, Target::Host(h.id.clone())));
        }
    }
    for t in held.typed {
        // What the entry was typed as is the text itself, whatever else it says.
        let by_address = if t.display == query {
            Some(Rank::Address)
        } else {
            address_rank(&want, &t.host, t.user.as_deref(), t.port_or_default())
        };
        let ported = |rank| match rank {
            Rank::Address if want.port.is_none() && t.port == Some(22) => Rank::Ported,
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
            found.push((rank, 1, u64::MAX - t.last_ms, target));
        }
    }
    for k in held.kube {
        if let Some(rank) = named(&k.context, None) {
            let target = Target::Kube {
                context: k.context.clone(),
                namespace: k.namespace.clone(),
            };
            found.push((rank, 1, u64::MAX - k.last_ms, target));
        }
    }
    // An alias a saved host stands for is that host, which is listed above by what it says.
    let mut stood_for = false;
    for c in held.config {
        let shown = config_address(c);
        if !c.new && !held.hosts.is_empty() {
            stood_for |= c.alias == query;
            continue;
        }
        let at = parts(shown);
        let rank = [
            named(&c.alias, at.user),
            address_rank(&want, at.host, at.user, at.port.unwrap_or(22))
                .filter(|_| query.contains(['@', ':'])),
        ]
        .into_iter()
        .flatten()
        .min();
        if let Some(rank) = rank {
            let target = Target::Config(c.alias.clone(), c.file.clone());
            found.push((rank, 2, 0, target));
        }
    }
    found.sort_by_key(|(rank, kind, age, _)| (*rank, *kind, *age));
    let Some((best, _, _, target)) = found.first() else {
        return Named::No;
    };
    let cased = *best >= Rank::Dns;
    // One context listed with two namespaces is still one name.
    let same = |a: &Target, b: &Target| match (a, b) {
        (Target::Kube { context: a, .. }, Target::Kube { context: b, .. }) => a == b,
        _ => a == b,
    };
    let others = found
        .iter()
        .any(|(rank, _, _, other)| rank == best && !same(target, other));
    // The text is exactly a name that is not listed: only Core's own reading beats that.
    let barred = *best > Rank::Address && *best != Rank::Core && held.barred.contains(&query);
    // An alias a saved host stands for is exactly the text: no near match is it.
    if barred || cased && (others || stood_for) {
        return Named::Several;
    }
    Named::One {
        target: target.clone(),
        cased,
        beatable: *best > Rank::Address,
    }
}
