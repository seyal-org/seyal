//! Every way a name can be held against every way it can be typed, each assertion written from
//! what Return must do rather than from how it is decided.

use serde_json::{Value, json};

use super::super::super::hosts::hosts_from;
use super::*;

const NAMES: [&str; 5] = ["web", "Web", "WEB", "web.corp", "Web.corp"];
const TEXTS: [&str; 7] = [
    "web",
    "Web",
    "deploy@web",
    "web:22",
    "web:2222",
    "web.corp",
    "ssh web",
];

/// One thing held, somewhere.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Thing {
    Label(&'static str),
    Host(&'static str),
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
    let saved: Vec<(usize, bool, bool)> = world
        .iter()
        .enumerate()
        .filter_map(|(at, thing)| {
            let (name, label) = match *thing {
                Thing::Label(name) => (name, true),
                Thing::Host(name) | Thing::Alias(name) => (name, false),
                _ => return None,
            };
            if port.is_some_and(|p| p != 22) || label && command {
                return None;
            }
            let dns = matches!(thing, Thing::Host(_)) && name.contains('.');
            let exact = name == host || dns && name.eq_ignore_ascii_case(host);
            Some((at, exact, name.eq_ignore_ascii_case(host)))
        })
        .collect();
    let exact: Vec<_> = saved.iter().filter(|s| s.1).collect();
    let near: Vec<_> = saved.iter().filter(|s| s.2).collect();
    let picked = if exact.is_empty() { near } else { exact };
    let id = match picked.as_slice() {
        [(at, exact, _)] => Some((format!("{at}"), *exact)),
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
        Thing::Host(name) => (name == text).then_some(Exact::Address),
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
        if everything && picked.is_empty() && !((only_lines || aliased) && a.as_typed) {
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
        let dns_host = host.contains('.')
            && picked_things
                .iter()
                .all(|t| matches!(t, Thing::Host(_) | Thing::Typed { .. }));
        if alias_is_host && pick_recased && !dns_host {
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
    picked.iter().any(|at| match world[*at] {
        Thing::Alias(n) => n == host,
        // DNS names have no case.
        Thing::Host(n) => n == host || n.contains('.') && n.eq_ignore_ascii_case(host),
        _ => false,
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
