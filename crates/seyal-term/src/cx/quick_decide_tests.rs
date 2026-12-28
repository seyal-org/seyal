//! Every way a name can be held against every way it can be typed, each assertion written from
//! what Return must do rather than from how it is decided.

use serde_json::{Value, json};

use super::super::super::hosts::hosts_from;
use super::*;

const NAMES: [&str; 5] = ["web", "Web", "WEB", "web.corp", "Web.corp"];
const TEXTS: [&str; 9] = [
    "web",
    "Web",
    "deploy@web",
    "web:22",
    "web:2222",
    "web.corp",
    "ssh web",
    "ssh Web",
    "ssh web.corp",
];

/// One thing held, somewhere.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Thing {
    Label(&'static str),
    Host(&'static str),
    /// The same label or host as another, gone by a jump host or with a key file.
    Through(&'static str),
    Keyed(&'static str),
    /// A saved host under another label, with this ssh alias.
    Alias(&'static str),
    Typed {
        name: &'static str,
        replay: bool,
        port: Option<u16>,
        user: Option<&'static str>,
    },
    Config {
        name: &'static str,
        usable: bool,
    },
    Context(&'static str),
}

fn things(names: &[&'static str]) -> Vec<Thing> {
    let mut out = Vec::new();
    for &name in names {
        out.extend([Thing::Label(name), Thing::Host(name), Thing::Alias(name)]);
        out.extend([Thing::Through(name), Thing::Keyed(name)]);
        for replay in [true, false] {
            for port in [None, Some(22)] {
                for user in [None, Some("deploy")] {
                    out.push(Thing::Typed {
                        name,
                        replay,
                        port,
                        user,
                    });
                }
            }
        }
        out.extend([true, false].map(|usable| Thing::Config { name, usable }));
        out.push(Thing::Context(name));
    }
    out
}

/// Which of the slow or fallible reads have answered. A failed one has, with nothing.
#[derive(Clone, Copy, Debug)]
struct Answered {
    config: bool,
    typed: bool,
    contexts: bool,
}

fn typed_display(name: &str, user: Option<&str>) -> String {
    match user {
        Some(user) => format!("{user}@{name}"),
        None => name.to_owned(),
    }
}

/// What the card holds of `world` once `answered` have answered.
fn data(world: &[Thing], answered: Answered, only: Option<Only>) -> Data {
    let (mut hosts, mut typed, mut config, mut recent) =
        (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    for (at, thing) in world.iter().enumerate() {
        let id = format!("{at}");
        match *thing {
            Thing::Label(name) => {
                hosts.push(json!({"host_id": id, "label": name, "host": format!("h{at}.x")}));
            }
            Thing::Host(name) => {
                hosts.push(json!({"host_id": id, "label": format!("lab{at}"), "host": name}));
            }
            Thing::Through(name) => {
                hosts.push(json!({"host_id": id, "label": format!("lab{at}"),
                    "host": name, "proxy_jump": "bastion"}));
            }
            Thing::Keyed(name) => {
                hosts.push(json!({"host_id": id, "label": format!("lab{at}"),
                    "host": name, "identity_file": "/keys/other"}));
            }
            Thing::Alias(name) => {
                hosts.push(json!({"host_id": id, "label": format!("lab{at}"),
                    "host": format!("h{at}.x"), "ssh_alias": name}));
                config.push(json!({"alias": name, "status": "saved", "effective": {}}));
            }
            Thing::Typed {
                name,
                replay,
                port,
                user,
            } => typed.push(json!({"id": id, "display": typed_display(name, user),
                "host": name, "user": user, "port": port, "replay": replay,
                "last_ms": 100 - at})),
            Thing::Config { name, usable } => {
                let status = if usable { "new" } else { "skipped" };
                config.push(json!({"alias": name, "status": status,
                    "effective": {"hostname": format!("c{at}.x")}}));
            }
            Thing::Context(name) => recent.push(json!({"context": name, "last_ms": 100 - at})),
        }
    }
    let mut data = Data {
        hosts: hosts_from(&Value::Array(hosts)),
        only,
        config_read: answered.config,
        reading_config: !answered.config,
        contexts_read: answered.contexts,
        typed_unread: !answered.typed,
        ..Data::default()
    };
    if answered.typed {
        let reply = json!({"hosts": typed});
        data.typed = typed_from(&reply);
    }
    if answered.config {
        let reply = json!({"candidates": config});
        data.config = config_from(&reply);
        let kept: Vec<&str> = data.config.iter().map(|c| c.alias.as_str()).collect();
        data.barred_config = left_out(&reply, "candidates", "alias", &kept);
    }
    if answered.contexts {
        data.kube = recent_contexts(&json!({"recent": recent}));
    }
    data
}

/// `[user@]host[:port]`.
fn split(text: &str) -> (Option<&str>, &str, Option<u16>) {
    let (user, rest) = match text.rsplit_once('@') {
        Some((user, rest)) => (Some(user), rest),
        None => (None, text),
    };
    match rest.split_once(':') {
        Some((host, port)) => (user, host, port.parse().ok()),
        None => (user, rest, None),
    }
}

/// What `host.read_address` answers, as Core finds a saved host: by label, alias or host as
/// written, else by case alone; one only.
fn core_reads(world: &[Thing], text: &str) -> Read {
    let command = text.starts_with("ssh ");
    let (user, host, port) = split(text.strip_prefix("ssh ").unwrap_or(text));
    let saved: Vec<(usize, bool, bool, bool)> = world
        .iter()
        .enumerate()
        .filter_map(|(at, thing)| {
            let (name, label) = match *thing {
                Thing::Label(name) => (name, true),
                Thing::Host(name) | Thing::Alias(name) => (name, false),
                Thing::Through(name) | Thing::Keyed(name) => (name, false),
                _ => return None,
            };
            if port.is_some_and(|p| p != 22) || label && command {
                return None;
            }
            // Picked as DNS would, exact only as written.
            let host_name = matches!(thing, Thing::Host(_) | Thing::Through(_) | Thing::Keyed(_));
            let dns = host_name && name.contains('.');
            let exact = name == host || dns && name.eq_ignore_ascii_case(host);
            Some((at, exact, name.eq_ignore_ascii_case(host), name == host))
        })
        .collect();
    let exact: Vec<_> = saved.iter().filter(|s| s.1).collect();
    let near: Vec<_> = saved.iter().filter(|s| s.2).collect();
    let picked = if exact.is_empty() { near } else { exact };
    let id = match picked.as_slice() {
        [(at, _, _, written)] => Some((format!("{at}"), *written)),
        _ => None,
    };
    address_from(&json!({"kind": if command { "command" } else { "address" },
        "display": text, "host": host, "user": user, "port": port,
        "saved_host_id": id.as_ref().map(|i| i.0.clone()),
        "saved_exact": id.map(|i| i.1)}))
}

/// What the card does with Return: the target of its default row, and whether it waits.
struct Answer {
    picked: Option<Target>,
    waits: bool,
    listed: bool,
    /// The default row connects what is typed.
    as_typed: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Exact {
    Name,
    Address,
}

/// How `thing` is the text exactly, if it is. `card`: contexts are listed.
fn exact(thing: Thing, text: &str, contexts: bool) -> Option<Exact> {
    match thing {
        Thing::Label(name) | Thing::Alias(name) => (name == text).then_some(Exact::Name),
        Thing::Config { name, usable } => (usable && name == text).then_some(Exact::Name),
        Thing::Context(name) => (contexts && name == text).then_some(Exact::Name),
        Thing::Host(name) | Thing::Through(name) | Thing::Keyed(name) => {
            (name == text).then_some(Exact::Address)
        }
        Thing::Typed { name, user, .. } => {
            (typed_display(name, user) == text).then_some(Exact::Address)
        }
    }
}

/// The position in the world of what a picked target stands for.
fn places(world: &[Thing], target: &Target) -> Vec<usize> {
    let all = world.iter().enumerate();
    match target {
        Target::Host(id) | Target::Typed(id) | Target::Fill { id, .. } => {
            id.parse().into_iter().collect()
        }
        Target::Config(alias, _) => all
            .filter(|(_, t)| matches!(t, Thing::Config { name, .. } if name == alias))
            .map(|(at, _)| at)
            .collect(),
        Target::Kube { context, .. } => all
            .filter(|(_, t)| matches!(t, Thing::Context(name) if name == context))
            .map(|(at, _)| at)
            .collect(),
        _ => Vec::new(),
    }
}

fn name_of(thing: Thing) -> &'static str {
    match thing {
        Thing::Label(n) | Thing::Host(n) | Thing::Alias(n) | Thing::Context(n) => n,
        Thing::Through(n) | Thing::Keyed(n) => n,
        Thing::Typed { name, .. } | Thing::Config { name, .. } => name,
    }
}

/// The assertions; the rule broken, if one is.
fn check(
    world: &[Thing],
    text: &str,
    answered: Answered,
    read: bool,
    a: &Answer,
) -> Option<&'static str> {
    let contexts = true;
    let command = text.starts_with("ssh ");
    let (user, host, port) = split(text);
    let seen = |thing: Thing| match thing {
        Thing::Typed { .. } => answered.typed,
        Thing::Config { .. } => answered.config,
        Thing::Context(_) => answered.contexts,
        _ => true,
    };
    let picked = a
        .picked
        .as_ref()
        .map(|t| places(world, t))
        .unwrap_or_default();
    let picked_things: Vec<Thing> = picked.iter().map(|at| world[*at]).collect();
    if command {
        return (!picked.is_empty()).then_some("5: a command picks nothing");
    }
    let held = |want: Exact, seen_as: bool| {
        world
            .iter()
            .any(|t| seen(*t) == seen_as && exact(*t, text, contexts) == Some(want))
    };
    let pick_tier = picked_things
        .iter()
        .filter_map(|t| exact(*t, text, contexts))
        .min();
    let best_held = [Exact::Name, Exact::Address]
        .into_iter()
        .find(|tier| held(*tier, true));
    let everything = answered.config && answered.typed && answered.contexts && read;
    // 1: something exact in an answered source: nothing else is picked.
    if let Some(best) = best_held {
        if !picked.is_empty() && pick_tier != Some(best) {
            return Some("1: an exact thing is held and something else is picked");
        }
        // A remembered line that is the text and cannot be run again connects as typed.
        // Of remembered entries, one that agrees with the text on `:22` comes first.
        let agrees = |t: &Thing| match t {
            Thing::Typed { port, .. } => (*port == Some(22)) == text.ends_with(":22"),
            _ => true,
        };
        let exact_things: Vec<&Thing> = world
            .iter()
            .filter(|t| exact(**t, text, contexts) == Some(best))
            .collect();
        let preferred = exact_things.iter().any(|t| agrees(t));
        let only_lines = exact_things
            .iter()
            .filter(|t| !preferred || agrees(t))
            .all(|t| matches!(t, Thing::Typed { replay: false, .. }));
        // So does an ssh alias of a saved host: `ssh` resolves it itself.
        let aliased = world
            .iter()
            .any(|t| matches!(t, Thing::Alias(n) if *n == text));
        // 7: saved hosts equally exact that go different ways: neither is picked.
        let ways: Vec<Thing> = exact_things
            .iter()
            .map(|t| **t)
            .filter(|t| {
                matches!(
                    t,
                    Thing::Label(_) | Thing::Host(_) | Thing::Through(_) | Thing::Keyed(_)
                )
            })
            .collect();
        // Two labels of one name are two hosts with addresses of their own.
        let forked = ways.len() > 1
            && ways
                .iter()
                .any(|t| *t != ways[0] || matches!(t, Thing::Label(_)));
        if forked && picked_things.iter().any(|t| ways.contains(t)) {
            return Some("7: saved hosts that go different ways, and one is picked");
        }
        if everything && picked.is_empty() && !((only_lines || aliased) && a.as_typed) && !forked {
            return Some("1: an exact thing is held, all is read, and nothing is picked");
        }
    }
    if !picked.is_empty() {
        // Letters of a name are a search, which does not wait (F8).
        let letters = picked_things.iter().all(|t| {
            !matches!(t, Thing::Alias(_))
                && !name_of(*t).eq_ignore_ascii_case(text)
                && !name_of(*t).eq_ignore_ascii_case(host)
        });
        // 2: an unread source holds an exact thing that would beat the pick.
        if !letters
            && (held(Exact::Name, false) && pick_tier != Some(Exact::Name)
                || held(Exact::Address, false) && pick_tier.is_none())
        {
            return Some("2: an unread source would beat the pick");
        }
        // An alias, or a name that cannot be used, that is the host part as written.
        let alias_is_host = world.iter().any(|t| match t {
            Thing::Config { name, .. } => *name == host,
            Thing::Alias(name) => *name == host,
            _ => false,
        });
        let pick_recased = picked_things
            .iter()
            .all(|t| name_of(*t) != host && name_of(*t).eq_ignore_ascii_case(host));
        if alias_is_host && pick_recased {
            return Some("G1: the host part is an alias and another case is picked");
        }
        let unusable = answered.config
            && world
                .iter()
                .any(|t| matches!(t, Thing::Config { name, usable: false } if *name == text));
        if unusable && pick_tier.is_none() && !core_exact(world, text, &picked) {
            return Some("G2: the text names something unusable and a weaker match is picked");
        }
        // 6: several things differ from the text only in case, none exactly.
        let cased = world
            .iter()
            .filter(|t| seen(**t) && !matches!(t, Thing::Config { usable: false, .. }))
            .filter(|t| {
                let n = name_of(**t);
                user.is_none() && port.is_none() && n != text && n.eq_ignore_ascii_case(text)
            })
            .map(|t| name_of(*t))
            .collect::<std::collections::BTreeSet<_>>();
        if best_held.is_none() && cased.len() > 1 && pick_recased {
            return Some("6: two names differ only in case and one is picked");
        }
        // 4: what is picked has its row.
    }
    if !a.listed {
        return Some("4: the pick has no row");
    }
    // 3: nothing left to wait for.
    (everything && a.waits).then_some("3: waiting with every source answered")
}

/// Core found the picked saved host by the host part as written.
fn core_exact(world: &[Thing], text: &str, picked: &[usize]) -> bool {
    let (_, host, _) = split(text);
    picked.iter().any(|at| {
        matches!(world[*at], Thing::Alias(n) | Thing::Host(n) | Thing::Through(n)
                | Thing::Keyed(n) if n == host)
    })
}

fn run(
    world: &[Thing],
    failures: &mut std::collections::BTreeMap<&'static str, (usize, String)>,
) -> usize {
    let mut ran = 0;
    for text in TEXTS {
        // Under the pill the field may hold the whole command or a word; contexts are not
        // listed there, so only its rows are checked.
        for read in [true, false] {
            let all = Answered {
                config: true,
                typed: true,
                contexts: true,
            };
            let data = data(world, all, Some(Only::Card));
            let reading = if read {
                core_reads(world, text)
            } else {
                Read::Nothing
            };
            ran += 1;
            if !card(&data, text, &reading, read).listed {
                let entry = failures
                    .entry("4: the pill's pick has no row")
                    .or_insert_with(|| (0, format!("{text:?} {world:?} read={read}")));
                entry.0 += 1;
            }
        }
        for bits in 0..8 {
            let answered = Answered {
                config: bits & 1 == 0,
                typed: bits & 2 == 0,
                contexts: bits & 4 == 0,
            };
            for read in [true, false] {
                let data = data(world, answered, None);
                let reading = if read {
                    core_reads(world, text)
                } else {
                    Read::Nothing
                };
                let answer = card(&data, text, &reading, read);
                ran += 1;
                if let Some(rule) = check(world, text, answered, read, &answer) {
                    let entry = failures.entry(rule).or_insert_with(|| {
                        (
                            0,
                            format!(
                                "{text:?} {world:?} {answered:?} read={read} picked={:?} waits={}",
                                answer.picked, answer.waits
                            ),
                        )
                    });
                    entry.0 += 1;
                }
            }
        }
    }
    ran
}

#[test]
fn return_is_right_for_every_way_a_name_can_be_held_and_typed() {
    let started = std::time::Instant::now();
    let mut failures = std::collections::BTreeMap::new();
    let mut ran = 0;
    let all = things(&NAMES);
    for (i, first) in all.iter().enumerate() {
        ran += run(&[*first], &mut failures);
        for second in &all[i + 1..] {
            ran += run(&[*first, *second], &mut failures);
        }
    }
    // Three at once, for the two names that differ only in case, without the port and user.
    let few: Vec<Thing> = things(&["web", "Web"])
        .into_iter()
        .filter(|t| {
            !matches!(
                t,
                Thing::Typed { port: Some(_), .. } | Thing::Typed { user: Some(_), .. }
            )
        })
        .collect();
    for (i, first) in few.iter().enumerate() {
        for (j, second) in few.iter().enumerate().skip(i + 1) {
            for third in &few[j + 1..] {
                ran += run(&[*first, *second, *third], &mut failures);
            }
        }
    }
    println!("{ran} combinations in {:?}", started.elapsed());
    assert!(
        failures.is_empty(),
        "{ran} combinations; {}",
        failures
            .iter()
            .map(|(rule, (n, first))| format!("\n{rule}: {n} times, first {first}"))
            .collect::<String>()
    );
}

/// The adapter to the code: what the card does.
fn card(data: &Data, text: &str, read: &Read, current: bool) -> Answer {
    let list = build(data, text, read, &[], 0);
    let read = current.then_some(read);
    let waits = matches!(decide(&Held::of(data), text, read), Decision::Wait(_));
    let line = default_row(&list, data, text, read);
    let picked = line.and_then(|line| rows(&list).find(|(at, _)| *at == line));
    let as_typed = picked
        .as_ref()
        .is_some_and(|(_, row)| matches!(&row.target, Target::Connect(t) if t == text));
    let picked = picked
        .map(|(_, row)| row.target.clone())
        .filter(|t| !matches!(t, Target::Connect(_) | Target::SaveAs(_) | Target::Local));
    // What the decision picks has its own row.
    let listed = match decide(&Held::of(data), text, read) {
        Decision::Pick { target, .. } | Decision::AsTyped(Some(target)) => {
            line_of(&list, &target).is_some()
        }
        _ => true,
    };
    Answer {
        listed,
        waits: line.is_none() && waits,
        picked,
        as_typed,
    }
}

/// Reviewer's own model: which machine a text means, and which one a pick reaches.
mod ext {
    use super::*;
    #[derive(Clone, Copy, Debug, PartialEq)]
    enum T2 {
        Saved {
            label: Option<&'static str>,
            host: Option<&'static str>,
            alias: Option<&'static str>,
            user: Option<&'static str>,
            port: Option<u16>,
        },
        Mem {
            host: &'static str,
            user: Option<&'static str>,
            port: Option<u16>,
            replay: bool,
        },
        Conf {
            alias: &'static str,
            status: &'static str,
        },
        Ctx(&'static str),
    }
    use T2::*;
    fn split6(t: &str) -> (Option<String>, String, Option<u16>) {
        let (u, r) = match t.rsplit_once('@') {
            Some((u, r)) => (Some(u.to_owned()), r),
            None => (None, t),
        };
        if let Some(i) = r.strip_prefix('[') {
            let (h, p) = i.split_once(']').unwrap();
            return (
                u,
                h.to_owned(),
                p.strip_prefix(':').and_then(|p| p.parse().ok()),
            );
        }
        match r.split_once(':') {
            Some((h, p)) if !p.contains(':') => (u, h.to_owned(), p.parse().ok()),
            _ => (u, r.trim_end_matches('.').to_owned(), None),
        }
    }
    /// Core's own tiers: `saved_matches`, `names`, `names_exactly`, `same_login`.
    fn core(world: &[T2], text: &str) -> Read {
        let command = text.starts_with("ssh ");
        let (user, host, port) = split6(text.strip_prefix("ssh ").unwrap_or(text));
        let dns = host.contains(['.', ':']);
        let saved: Vec<(usize, String, String, Option<String>)> = world
            .iter()
            .enumerate()
            .filter_map(|(at, t)| match t {
                Saved {
                    label,
                    host: h,
                    alias,
                    user: u,
                    port: p,
                } => {
                    let login = (user.is_none() || u.is_none() || user.as_deref() == *u)
                        && port.is_none_or(|q| q == p.unwrap_or(22));
                    login.then(|| {
                        (
                            at,
                            label.map_or(format!("lab{at}"), str::to_owned),
                            h.map_or(format!("h{at}.x"), str::to_owned),
                            alias.map(str::to_owned),
                        )
                    })
                }
                _ => None,
            })
            .collect();
        let ci = |a: &str| a.eq_ignore_ascii_case(&host);
        let near: Vec<_> = saved
            .iter()
            .filter(|(_, l, h, a)| a.as_deref().is_some_and(ci) || ci(h) || !command && ci(l))
            .collect();
        let named: Vec<_> = near
            .iter()
            .copied()
            .filter(|(_, l, _, a)| !command && (*l == host || a.as_deref() == Some(&host)))
            .collect();
        let exactly = |(_, l, h, a): &(usize, String, String, Option<String>)| {
            a.as_deref() == Some(&host) || *h == host || dns && ci(h) || {
                let _ = l;
                false
            }
        };
        let mut picked = named;
        if picked.is_empty() {
            picked = near.iter().copied().filter(|x| exactly(x)).collect();
        }
        if picked.is_empty() {
            picked = near;
        }
        // Exact only byte for byte, a trailing dot included.
        let raw = text.strip_prefix("ssh ").unwrap_or(text);
        let raw = raw.rsplit_once('@').map_or(raw, |(_, r)| r);
        let written = |(_, l, h, a): &(usize, String, String, Option<String>)| {
            !command && l == raw.split(':').next().unwrap_or(raw)
                || a.as_deref() == Some(&host) && raw.trim_end_matches('.') == raw
                || *h == raw.split(':').next().unwrap_or(raw)
        };
        let id = match picked.as_slice() {
            [x] => Some((x.0, written(x))),
            _ => None,
        };
        address_from(
            &json!({"kind": if command { "command" } else { "address" }, "display": text, "host": host,
            "user": user, "port": port, "saved_host_id": id.map(|i| i.0.to_string()), "saved_exact": id.map(|i| i.1)}),
        )
    }
    fn data2(world: &[T2], a: Answered, only: Option<Only>) -> Data {
        let (mut hs, mut ty, mut co, mut re) = (vec![], vec![], vec![], vec![]);
        for (at, t) in world.iter().enumerate() {
            let id = at.to_string();
            match t {
                Saved { label, host, alias, user, port } => {
                    hs.push(json!({"host_id": id, "label": label.map_or(format!("lab{at}"), str::to_owned),
                        "host": host.map_or(format!("h{at}.x"), str::to_owned), "ssh_alias": alias, "user": user, "port": port}));
                    if let Some(alias) = alias { co.push(json!({"alias": alias, "status": "saved", "effective": {}})); }
                }
                Mem { host, user, port, replay } => {
                    let mut d = user.map_or(String::new(), |u| format!("{u}@"));
                    let p = port.filter(|p| *p != 22);
                    d += &match p { Some(p) if host.contains(':') => format!("[{host}]:{p}"), Some(p) => format!("{host}:{p}"), None => host.to_string() };
                    ty.push(json!({"id": id, "display": d, "host": host, "user": user, "port": port, "replay": replay, "last_ms": 100 - at}));
                }
                Conf { alias, status } => co.push(json!({"alias": alias, "status": status, "effective": {"hostname": format!("c{at}.x")}})),
                Ctx(n) => re.push(json!({"context": n, "last_ms": 100 - at})),
            }
        }
        let mut d = Data {
            hosts: hosts_from(&Value::Array(hs)),
            only,
            config_read: a.config,
            reading_config: !a.config,
            contexts_read: a.contexts,
            typed_unread: !a.typed,
            ..Data::default()
        };
        if a.typed {
            d.typed = typed_from(&json!({"hosts": ty}));
        }
        if a.config {
            let r = json!({"candidates": co});
            d.config = config_from(&r);
            let kept: Vec<&str> = d.config.iter().map(|c| c.alias.as_str()).collect();
            d.barred_config = left_out(&r, "candidates", "alias", &kept);
        }
        if a.contexts {
            d.kube = recent_contexts(&json!({"recent": re}));
        }
        d
    }
    /// Where `ssh name` goes, given the config.
    fn machine(world: &[T2], name: &str) -> String {
        let is_alias = world.iter().any(|t| {
            matches!(t, Conf { alias, .. } if *alias == name)
                || matches!(t, Saved { alias: Some(a), .. } if *a == name)
        });
        if is_alias {
            format!("alias {name}")
        } else {
            format!("dns {}", name.trim_end_matches('.').to_lowercase())
        }
    }
    fn verdict(
        world: &[T2],
        text: &str,
        a: Answered,
        read: bool,
        only: Option<Only>,
        ans: &Answer,
    ) -> Option<&'static str> {
        let command = text.starts_with("ssh ");
        let all = read && a.config && a.typed && a.contexts;
        let _ = only;
        if !ans.listed {
            return Some("R0 pick without a row");
        }
        if all && ans.waits {
            return Some("R1 waits with all read");
        }
        let (user, host, port) = split6(text);
        let Some(t) = &ans.picked else {
            // A full address with everything read must do something on the card.
            if all
                && only.is_none()
                && !ans.as_typed
                && !command
                && (user.is_some() || port.is_some() || host.contains(['.', ':']))
                && !twins(world, &host, text.ends_with('.'))
                && !forked(world, &host)
            {
                return Some("R2 dead Return on a full address");
            }
            return None;
        };
        if command {
            return Some("R3 command picks");
        }
        if let Target::Kube { context, .. } = t {
            // Letters of a name are a search, which does not wait for the config (F8).
            if !a.config && !context.eq_ignore_ascii_case(text) {
                return None;
            }
            return (context != text
                && (machine(world, &host).starts_with("alias")
                    || user.is_some()
                    || port.is_some()))
            .then_some("R4 context for an alias");
        }
        let (reach, pu, pp, exact_name) = match t {
            Target::Host(id) | Target::Typed(id) | Target::Fill { id, .. } => {
                match world[id.parse::<usize>().unwrap()] {
                    Saved {
                        label,
                        host: h,
                        alias,
                        user,
                        port,
                    } => (
                        alias.or(h).map_or("other".into(), |n| machine(world, n)),
                        user,
                        port,
                        label.is_some_and(|l| l == text || l == host)
                            || alias.is_some_and(|x| x == host),
                    ),
                    Mem {
                        host: h,
                        user,
                        port,
                        ..
                    } => (machine(world, h), user, port, false),
                    _ => unreachable!(),
                }
            }
            Target::Config(al, _) => (format!("alias {al}"), None, None, al == text),
            _ => return None,
        };
        let letters = !reach.to_lowercase().ends_with(&host.to_lowercase())
            && !exact_name
            && !matches!(t, Target::Host(id) if matches!(world[id.parse::<usize>().unwrap()], Saved { label: Some(l), .. } if l.eq_ignore_ascii_case(&host)));
        if letters && user.is_none() && port.is_none() {
            return None;
        }
        if user.is_some() && pu.map(str::to_owned) != user && !matches!(t, Target::Config(..)) {
            return Some("R5 another user");
        }
        if let Some(p) = port
            && !matches!(t, Target::Config(..))
        {
            if pp.unwrap_or(22) != p {
                return Some("R6 another port");
            }
            if pp.is_none() && matches!(t, Target::Typed(_)) {
                return Some("R6b a typed port is lost");
            }
        }
        if exact_name {
            return None;
        }
        let want = machine(world, &host);
        // An alias is that very machine; a DNS name in another case is the same machine.
        if want.starts_with("alias") && reach != want {
            return Some("R7 text is an alias, another machine opens");
        }
        // A DNS name may open a saved host whose alias differs in case when nothing held is
        // the text exactly: that is what DNS would name.
        None
    }
    /// Whether two or more things differ from `host` only in case, none being it: then nothing
    /// is to be picked for the person, on a full address too.
    fn twins(world: &[T2], host: &str, rooted: bool) -> bool {
        let names = world.iter().filter_map(|t| match t {
            Saved {
                label, host, alias, ..
            } => label.or(*host).or(*alias),
            Mem { host, .. } => Some(*host),
            Conf { alias, .. } => Some(*alias),
            Ctx(n) => Some(*n),
        });
        let bare = host.trim_end_matches('.');
        let cased: Vec<&str> = names.filter(|n| n.eq_ignore_ascii_case(bare)).collect();
        // With its root dot the text is no name byte for byte.
        cased.len() > 1 && (rooted || !cased.contains(&host))
    }
    /// Two saved hosts named or addressed `host` that go different ways: the person says which.
    fn forked(world: &[T2], host: &str) -> bool {
        let named = world.iter().filter(|t| {
            matches!(t, Saved { label, host: at, .. }
                if *label == Some(host) || *at == Some(host))
        });
        let ways: Vec<String> = named
            .map(|t| match t {
                // A label alone has an address of its own.
                Saved {
                    label,
                    host: None,
                    alias: None,
                    user,
                    port,
                } => {
                    format!("{label:?}{user:?}{port:?}")
                }
                Saved {
                    host,
                    alias,
                    user,
                    port,
                    ..
                } => format!("{host:?}{alias:?}{user:?}{port:?}"),
                _ => String::new(),
            })
            .collect();
        ways.iter().any(|w| *w != ways[0])
    }
    fn things2() -> Vec<T2> {
        let mut v = vec![];
        for n in ["web", "Web", "web.corp", "Web.corp"] {
            for user in [None, Some("deploy"), Some("root")] {
                v.push(Saved {
                    label: Some(n),
                    host: None,
                    alias: None,
                    user,
                    port: None,
                });
                v.push(Saved {
                    label: None,
                    host: None,
                    alias: Some(n),
                    user,
                    port: None,
                });
                for port in [None, Some(22), Some(2222)] {
                    v.push(Saved {
                        label: None,
                        host: Some(n),
                        alias: None,
                        user,
                        port,
                    });
                }
            }
            for user in [None, Some("deploy")] {
                for port in [None, Some(22), Some(2222)] {
                    for replay in [true, false] {
                        v.push(Mem {
                            host: n,
                            user,
                            port,
                            replay,
                        });
                    }
                }
            }
            for status in ["new", "skipped", "saved"] {
                v.push(Conf { alias: n, status });
            }
            v.push(Ctx(n));
        }
        for h in ["::1", "2001:DB8::5"] {
            for port in [None, Some(22), Some(2222)] {
                v.push(Saved {
                    label: None,
                    host: Some(h),
                    alias: None,
                    user: None,
                    port,
                });
                v.push(Mem {
                    host: h,
                    user: None,
                    port,
                    replay: true,
                });
            }
        }
        v
    }
    fn run_model(all: &[T2], texts: &[&str]) {
        let mut fail = std::collections::BTreeMap::<String, (usize, String)>::new();
        let mut ran = 0usize;
        let started = std::time::Instant::now();
        let mut one = |w: &[T2]| {
            for &text in texts {
                for only in [
                    None,
                    Some(Only::Card),
                    Some(Only::Palette),
                    Some(Only::Forward),
                ] {
                    for bits in 0..16 {
                        if only.is_some() && bits != 0 && bits != 8 {
                            continue;
                        }
                        let a = Answered {
                            config: bits & 1 == 0,
                            typed: bits & 2 == 0,
                            contexts: bits & 4 == 0,
                        };
                        let read = bits & 8 == 0;
                        let d = data2(w, a, only);
                        let r = if read { core(w, text) } else { Read::Nothing };
                        let ans = card(&d, text, &r, read);
                        ran += 1;
                        if let Some(rule) = verdict(w, text, a, read, only, &ans) {
                            let e = fail.entry(format!("{rule} [{only:?}]")).or_insert_with(|| {
                                (
                                    0,
                                    format!(
                                        "{text:?} {w:?} {a:?} read={read} picked={:?}",
                                        ans.picked
                                    ),
                                )
                            });
                            e.0 += 1;
                        }
                    }
                }
            }
        };
        for (i, x) in all.iter().enumerate() {
            one(&[*x]);
            for y in &all[i + 1..] {
                one(&[*x, *y]);
            }
        }
        println!("{ran} combinations in {:?}", started.elapsed());
        let broken: String = fail
            .iter()
            .map(|(r, (n, f))| format!("\n{r}: {n} times, first {f}"))
            .collect();
        assert!(broken.is_empty(), "{ran} combinations; {broken}");
    }

    const TEXTS6: [&str; 19] = [
        "web",
        "WEB",
        "deploy@web",
        "deploy@Web",
        "web:22",
        "web:2222",
        "deploy@web:2222",
        "web.corp",
        "WEB.corp",
        "deploy@web.corp",
        "web.corp:22",
        "web.corp:2222",
        "web.corp.",
        "::1",
        "[::1]:22",
        "[::1]:2222",
        "2001:db8::5",
        "ssh web",
        "ssh deploy@web.corp",
    ];

    /// The part that runs every time: the two dotted names and IPv6, a saved host signing in as
    /// nobody or `deploy`, against the texts that have told them apart.
    #[test]
    fn reviewer_model() {
        let small: Vec<T2> = things2()
            .into_iter()
            .filter(|t| match t {
                Saved {
                    user,
                    port,
                    label,
                    host,
                    alias,
                } => {
                    *user != Some("root")
                        && *port != Some(22)
                        && [label, host, alias]
                            .iter()
                            .all(|n| !matches!(n, Some("web") | Some("Web")) || user.is_none())
                }
                Mem { user, port, .. } => user.is_none() && *port != Some(2222),
                _ => true,
            })
            .collect();
        run_model(
            &small,
            &[
                "web",
                "WEB",
                "deploy@web.corp",
                "web:22",
                "web.corp",
                "web.corp.",
                "[::1]:22",
            ],
        );
    }

    /// Every pair of the whole world against every text, about four million combinations:
    /// `sh scripts/test.sh --release -p seyal-term --bin seyal-term -- reviewer_model_in_full --ignored --nocapture`
    #[test]
    #[ignore = "millions of combinations; the command is in the comment"]
    fn reviewer_model_in_full() {
        run_model(&things2(), &TEXTS6);
    }
}

/// A nickname that reads like an address, against what the text itself names.
#[path = "r20_resolve_tests.rs"]
mod nicknames;
