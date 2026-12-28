//! A text with a user or a port names a machine. The oracle here is that machine, read from the
//! text alone, never from how the decision is made: a saved host, an alias or a context is taken
//! for such a text only if it goes there, whatever it is called.

use serde_json::{Value, json};

use super::super::super::super::hosts::hosts_from;
use super::super::*;

/// `(text, user, host, port)`: what a person means by each, written out by hand.
const TEXTS: [(&str, Option<&str>, &str, Option<u16>); 8] = [
    ("u@h", Some("u"), "h", None),
    ("h:2222", None, "h", Some(2222)),
    ("h:22", None, "h", Some(22)),
    ("u@h:2222", Some("u"), "h", Some(2222)),
    ("[fd00::1]:2222", None, "fd00::1", Some(2222)),
    ("u@[fd00::1]:2222", Some("u"), "fd00::1", Some(2222)),
    ("db.example:2222", None, "db.example", Some(2222)),
    ("u@H", Some("u"), "H", None),
];

#[derive(Clone, Debug)]
struct Route {
    host: String,
    user: Option<&'static str>,
    port: Option<u16>,
}

fn routes(host: &str, port: Option<u16>) -> Vec<Route> {
    let mut out = Vec::new();
    let other_port = if port == Some(2222) { None } else { Some(2222) };
    for h in [host, "elsewhere.example"] {
        for p in [port, other_port, Some(22), None] {
            for user in [None, Some("u"), Some("v")] {
                let host = h.to_owned();
                out.push(Route {
                    host,
                    user,
                    port: p,
                });
            }
        }
    }
    out
}

/// Whether `route` is the machine the text names: the host, the user where one is typed, and the
/// port, which is 22 when none is typed.
fn goes(route: &Route, user: Option<&str>, host: &str, port: Option<u16>) -> bool {
    route.host.eq_ignore_ascii_case(host)
        && user.is_none_or(|u| route.user == Some(u))
        && route.port.unwrap_or(22) == port.unwrap_or(22)
}

fn saved(id: usize, label: &str, route: &Route) -> Value {
    json!({"host_id": id.to_string(), "label": label, "host": route.host, "user": route.user,
        "port": route.port, "state": "disconnected"})
}

fn data(hosts: Vec<Value>) -> Data {
    Data {
        hosts: hosts_from(&Value::Array(hosts)),
        config_read: true,
        contexts_read: true,
        ..Data::default()
    }
}

/// What Core reads `text` as, finding a saved host by its label as it does.
fn read_of(
    user: Option<&str>,
    host: &str,
    port: Option<u16>,
    text: &str,
    id: Option<&str>,
) -> Read {
    address_from(
        &json!({"kind": "address", "display": text, "host": host, "user": user,
        "port": port, "saved_host_id": id, "saved_exact": id.map(|_| true)}),
    )
}

fn picked(data: &Data, text: &str, read: Option<&Read>) -> Option<Target> {
    match decide(&Held::of(data), text, read) {
        Decision::Pick { target, .. } | Decision::AsTyped(Some(target)) => Some(target),
        _ => None,
    }
}

#[test]
fn a_nickname_never_takes_return_to_another_machine() {
    let mut wrong = Vec::new();
    let mut ran = 0;
    for (text, user, host, port) in TEXTS {
        // The label is the whole text, or the host part Core would match it by.
        for label in [text, host] {
            for route in routes(host, port) {
                let data = data(vec![saved(0, label, &route)]);
                for read in [
                    None,
                    Some(read_of(user, host, port, text, None)),
                    Some(read_of(user, host, port, text, Some("0"))),
                ] {
                    ran += 1;
                    let got = picked(&data, text, read.as_ref());
                    let there = goes(&route, user, host, port);
                    // A partial address (no port typed) may still find the host saved at that
                    // address: by its address, never by its name.
                    let by_address = port.is_none()
                        && route.host.eq_ignore_ascii_case(host)
                        && user.is_none_or(|u| route.user == Some(u));
                    if got.is_some() && !there && !by_address {
                        wrong.push(format!("{text:?} label {label:?} {route:?} {got:?}"));
                    }
                    // And the nickname that goes where the text says is still found.
                    let exact = there && label == text && route.host == host;
                    if exact && read.is_some() && got.is_none() {
                        wrong.push(format!("missed {text:?} {route:?}"));
                    }
                }
            }
        }
    }
    assert!(
        wrong.is_empty(),
        "{ran} cases, {}: {:#?}",
        wrong.len(),
        &wrong[..wrong.len().min(8)]
    );
}

/// A context goes to no host, and an alias only where its block says: neither is taken for a
/// text that names a user or a port.
#[test]
fn a_context_or_an_alias_named_like_an_address_is_not_taken_for_it() {
    for (text, _, host, port) in TEXTS {
        let read = Some(read_of(None, host, port, text, None));
        let mut held = data(Vec::new());
        held.kube = recent_contexts(&json!({"recent": [{"context": text, "last_ms": 1}]}));
        assert_eq!(picked(&held, text, read.as_ref()), None, "context {text}");
        let mut held = data(Vec::new());
        held.config = vec![ConfigHost {
            alias: text.to_owned(),
            address: "elsewhere.example".into(),
            new: true,
            file: None,
        }];
        assert_eq!(picked(&held, text, read.as_ref()), None, "alias {text}");
    }
}
