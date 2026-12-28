//! Agent Access: every grant that reaches a host or a Kubernetes context has a row.

use super::*;
use crate::app::connections_agents as agents;

const HOST_ALL: [&str; 5] = ["exec", "forward", "copy", "connect", "edit"];
const KUBE_ALL: [&str; 5] = ["pods", "logs", "exec", "port_forward", "open_pane"];
const DEST_ALL: [&str; 3] = ["exec", "open_pane", "files"];
/// Every host: what can be done with the saved ones and with any ssh destination.
const RUN: &str = "Can run commands, open ssh sessions, use forwards, copy files, and change or \
                   remove hosts";
/// One saved host, by its id.
const ONE: &str = "Can run commands as ops, use forwards, copy files, and change or remove this \
                   host";
const ON_PODS: &str = "Can list pods and look at logs, run commands in pods, forward pod ports, \
                       and open panes";
const PODS: &str = "Kubernetes: can list pods and look at logs, run commands in pods, forward \
                    pod ports, and open panes";

fn none() -> String {
    format!(
        "No agent grant on {} can reach your hosts or Kubernetes contexts.",
        crate::app::cx::forward_form::this_machine_inside()
    )
}

fn no_agent_here() -> String {
    format!(
        "No agent grant on {} can reach this host.",
        crate::app::cx::forward_form::this_machine_inside()
    )
}

/// A grant as a service says it: what it names, and what `remote` says it reaches.
fn grant(id: &str, hosts: &str, contexts: &str, named: Value) -> Value {
    let word = |words: &[&str], on: bool| if on { json!(words) } else { json!([]) };
    let mut grant = json!({"token_id": id, "label": format!("bot-{id}"), "active": true,
        "expires": now_ms() / 1000 + 48 * 60 + 30,
        "remote": {"hosts": hosts, "kube_contexts": contexts,
            "host_can": word(&HOST_ALL, hosts != "none"),
            "kube_can": word(&KUBE_ALL, contexts != "none"),
            "destination_can": word(&DEST_ALL, hosts == "all"), "destinations": []}});
    for (key, value) in named.as_object().into_iter().flatten() {
        grant[key] = value.clone();
    }
    grant
}

/// The last lines of the page and of a tab.
fn last() -> [String; 2] {
    [PANES.to_owned(), ELSEWHERE.to_owned()]
}

/// One grant of each kind of reach.
fn every_kind() -> Value {
    json!([
        grant("both", "all", "all", json!({})),
        grant("hosts", "all", "none", json!({})),
        grant("kube", "none", "all", json!({"kube_contexts": null})),
        grant("listed", "listed", "none", json!({"hosts": ["h1", "h9"]})),
        grant("ctx", "none", "listed", json!({"kube_contexts": ["prod-eu"]})),
        grant("panes", "none", "none", json!({"panes": ["p1"]})),
        {"token_id": "gone", "label": "bot-gone", "active": false, "revoked": true,
            "remote": {"hosts": "all", "kube_contexts": "all"}},
    ])
}

fn with(tokens: Value) -> App {
    app_with(stub().with("token.list", tokens))
}

/// The lines without how long each grant has left.
fn shown(lines: &[Line]) -> Vec<String> {
    words(lines)
        .into_iter()
        .map(|w| w.replace(" \u{b7} 48 min left", ""))
        .collect()
}

#[test]
fn every_grant_with_remote_reach_has_a_row_in_its_group() {
    let mut app = with(every_kind());
    let all = shown(&page(&mut app, Page::Agents));
    let mut want = vec![
        "Agent Access, heading".to_owned(),
        "Every host and context, heading".to_owned(),
        format!("bot-both, {RUN} \u{b7} {PODS}"),
        "Every host, heading".to_owned(),
        format!("bot-hosts, {RUN}"),
        "Every Kubernetes context, heading".to_owned(),
        format!("bot-kube, {ON_PODS}"),
        "orders-db, heading".to_owned(),
        format!("bot-listed, {ONE}"),
        "Kubernetes: prod-eu, heading".to_owned(),
        format!("bot-ctx, {ON_PODS}"),
        "Hosts no longer saved, heading".to_owned(),
        format!(
            "bot-listed, {} \u{b7} h9",
            ONE.replace(" as ops", "").replace("this host", "hosts")
        ),
    ];
    want.extend(last());
    assert_eq!(all, want);
}

#[test]
fn a_hosts_tab_includes_the_grants_that_reach_every_host() {
    let mut app = with(every_kind());
    let all = shown(&tab(&mut app, "h2", Tab::Agents));
    let here = RUN.replace("remove hosts", "remove this host");
    let [panes, elsewhere] = last();
    assert_eq!(
        all,
        [
            format!("bot-both, {here} \u{b7} every host"),
            format!("bot-hosts, {here} \u{b7} every host"),
            panes,
            elsewhere,
        ]
    );
}

/// What it says it may do is what the service says it reaches, never more or less.
#[test]
fn the_words_come_from_what_the_service_says_it_reaches() {
    let mut only = grant("status", "all", "listed", json!({"kube_contexts": ["dev"]}));
    only["remote"]["host_can"] = json!(["connect"]);
    only["remote"]["destination_can"] = json!([]);
    only["remote"]["kube_can"] = json!(["pods"]);
    only["protected"] = json!(true);
    let mut look = grant("look", "listed", "none", json!({"hosts": ["h1"]}));
    look["remote"]["host_can"] = json!([]);
    let mut logs = grant("logs", "none", "listed", json!({"kube_contexts": ["dev"]}));
    logs["remote"]["kube_can"] = json!(["logs"]);
    // Only sessions on any destination: more than looking at the saved ones.
    let mut session = grant("session", "all", "none", json!({}));
    session["remote"]["host_can"] = json!(["connect"]);
    session["remote"]["destination_can"] = json!(["open_pane"]);
    // Commands and files without the copy action.
    let mut exec = grant("exec", "all", "none", json!({}));
    exec["remote"]["host_can"] = json!(["exec", "connect"]);
    exec["remote"]["destination_can"] = json!(["exec", "files"]);
    let mut app = with(json!([only, look, logs, session, exec]));
    let all = shown(&page(&mut app, Page::Agents));
    for line in [
        "bot-status, Can check, connect and disconnect it only \u{b7} allowed on Protected",
        "bot-status, Can list pods \u{b7} allowed on Protected",
        "bot-look, Can look at its connection only",
        "bot-logs, Can look at logs",
        "bot-session, Can open ssh sessions",
        "bot-exec, Can run commands, and read and write files",
    ] {
        assert!(all.contains(&line.to_owned()), "{line}: {all:?}");
    }
}

/// An ssh destination named by a grant is under the saved host it is, on that host's tab and in
/// its count; one that is no saved host has a group of its own.
#[test]
fn a_grant_for_an_ssh_destination_is_under_the_host_it_is() {
    let mut to = grant(
        "to",
        "listed",
        "none",
        json!({"hosts": ["ops@web.example"]}),
    );
    to["remote"]["host_can"] = json!([]);
    to["remote"]["destination_can"] = json!(["exec", "files"]);
    to["remote"]["destinations"] =
        json!([{"to": "ops@web.example", "host_ids": ["h2"], "own_ids": ["h2"]}]);
    to["protected"] = json!(false);
    let mut other = grant("other", "listed", "none", json!({}));
    let names: Vec<String> = (0..5).map(|i| format!("ops@db{i}.example")).collect();
    other["hosts"] = json!(names);
    other["remote"]["host_can"] = json!([]);
    other["remote"]["destination_can"] = json!(["open_pane"]);
    other["remote"]["destinations"] = json!(
        names
            .iter()
            .map(|n| json!({"to": n, "host_ids": []}))
            .collect::<Vec<_>>()
    );
    let tokens = json!([to, other]);
    let can = "Can run commands, and read and write files";
    let mut app = with(tokens.clone());
    let [panes, elsewhere] = last();
    assert_eq!(
        shown(&page(&mut app, Page::Agents)),
        [
            "Agent Access, heading".to_owned(),
            "staging-web, heading".to_owned(),
            format!("bot-to, {can}"),
            "Other ssh destinations, heading".to_owned(),
            "bot-other, Can open ssh sessions \u{b7} ops@db0.example, ops@db1.example, \
             ops@db2.example and 2 more"
                .to_owned(),
            panes,
            elsewhere,
        ]
    );
    assert_eq!(
        shown(&tab(&mut app, "h2", Tab::Agents))[0],
        format!("bot-to, {can}")
    );
    assert!(says(&tab(&mut app, "h1", Tab::Agents), &no_agent_here()));
    assert_eq!(agents::count_for(&tokens, "h2"), 1);
    assert_eq!(agents::count_for(&tokens, "h1"), 0);
}

/// The words for protected targets follow what the service says of each destination, under a
/// saved host and in the group of the others, on the page and on the tab.
#[test]
fn a_protected_destination_says_what_is_not_allowed_there() {
    let to = |id: &str, to: &str, under: &[&str], protected: bool| {
        let mut grant = grant(id, "listed", "none", json!({"hosts": [to]}));
        grant["protected"] = json!(false);
        grant["remote"]["host_can"] = json!([]);
        grant["remote"]["destination_can"] = json!(["exec", "files"]);
        grant["remote"]["destinations"] =
            json!([{"to": to, "host_ids": under, "protected": protected}]);
        grant
    };
    // h1 is protected, h2 is not: what the destination says counts, not the heading.
    let tokens = json!([
        to("other", "other@db.example", &[], true),
        to("plain", "ops@build.example", &[], false),
        to("under", "ops@web.example", &["h2"], true),
        to("free", "ops@db.example", &["h1"], false),
    ]);
    let mut app = guarded(tokens, true);
    let ends = " \u{b7} commands and uploads not on Protected";
    for lines in [
        shown(&page(&mut app, Page::Agents)),
        shown(&tab(&mut app, "h2", Tab::Agents)),
    ] {
        for line in lines.iter().filter(|w| w.starts_with("bot-")) {
            let protected = line.starts_with("bot-other,") || line.starts_with("bot-under,");
            assert_eq!(line.contains(ends), protected, "{line}");
            assert_eq!(line.contains("Protected"), protected, "{line}");
        }
        assert!(
            lines.iter().any(|w| w.starts_with("bot-under,")),
            "{lines:?}"
        );
    }
}

#[test]
fn hosts_with_one_label_are_told_apart_by_their_address() {
    let tokens = json!([grant("a", "listed", "none", json!({"hosts": ["h1", "h2"]}))]);
    let mut one = host("h1", "web", "connected", 0);
    one["host"] = json!("one.example");
    let mut two = host("h2", "web", "connected", 0);
    two["host"] = json!("two.example");
    let mut app = app_with(
        stub()
            .with("host.list", json!([one, two]))
            .with("token.list", tokens),
    );
    let all = words(&page(&mut app, Page::Agents));
    for head in ["web (one.example), heading", "web (two.example), heading"] {
        assert!(all.contains(&head.to_owned()), "{head}: {all:?}");
    }
}

/// Only a host list that could not be read makes the hosts unread.
#[test]
fn hosts_are_called_unread_only_when_the_host_list_is() {
    let tokens = json!([grant("a", "listed", "none", json!({"hosts": ["h1", "h9"]}))]);
    let mut app = with(tokens.clone());
    failing(&app, "forward.rule_list h1");
    let all = words(&page(&mut app, Page::Agents));
    assert!(
        all.contains(&"Hosts no longer saved, heading".to_owned()),
        "{all:?}"
    );
    let mut app = with(tokens);
    failing(&app, "host.list");
    let all = words(&page(&mut app, Page::Agents));
    assert!(
        all.contains(&"Hosts that could not be read, heading".to_owned()),
        "{all:?}"
    );
}

/// Until the labels are read, the rows that depend on them say so, and they are asked again.
#[test]
fn labels_that_are_not_read_are_said_and_asked_again() {
    let mut a = grant("all", "all", "none", json!({}));
    a["protected"] = json!(false);
    let mut c = grant("ctx", "none", "listed", json!({"kube_contexts": ["dev"]}));
    c["protected"] = json!(false);
    let mut fwd = grant("fwd", "all", "none", json!({}));
    fwd["protected"] = json!(false);
    fwd["remote"]["host_can"] = json!(["forward"]);
    fwd["remote"]["destination_can"] = json!([]);
    let mut app = with(json!([a, c, fwd]));
    failing(&app, "connections.environments");
    let all = shown(&page(&mut app, Page::Agents));
    let said = |who: &str| {
        let line = all.iter().find(|w| w.starts_with(who)).expect("a row");
        line.ends_with(" \u{b7} Protected limits not read")
    };
    assert!(said("bot-all,") && said("bot-ctx,"), "{all:?}");
    assert!(!said("bot-fwd,"), "{all:?}");
    assert!(app.cx.pages.0.borrow().retry.is_some(), "asked again");
}

/// A screen reader's press works on every row, past any count of nodes.
#[test]
fn a_screen_reader_can_press_the_last_of_very_many_rows() {
    let many: Vec<Value> = (0..5000)
        .map(|i| grant(&format!("t{i}"), "listed", "none", json!({"hosts": ["h1"]})))
        .collect();
    let mut app = with(Value::Array(many));
    page(&mut app, Page::Agents);
    let spoken = accessible(&app, Page::Agents);
    let at = spoken
        .iter()
        .rposition(|r| r.1.starts_with("Stop Access"))
        .expect("a button");
    assert!(at > 0x2000, "{at}");
    assert!(accessible_click(
        &mut app,
        Page::Agents,
        PAGE_ID + at as u64
    ));
    let card = app.confirm.as_ref().expect("asked");
    assert_eq!(card.params, json!({"token_id": "t4999"}));
}

#[test]
fn every_one_of_many_grants_has_its_own_stop_and_the_last_is_reached_by_key() {
    let many: Vec<Value> = (0..300)
        .map(|i| grant(&format!("t{i}"), "listed", "none", json!({"hosts": ["h1"]})))
        .collect();
    let mut app = with(Value::Array(many));
    let lines = page(&mut app, Page::Agents);
    let stops = lines.iter().flat_map(|l| &l.controls).count();
    assert_eq!(stops, 300);
    for _ in 0..299 {
        key(&mut app, Page::Agents, NamedKey::ArrowDown);
    }
    key(&mut app, Page::Agents, NamedKey::Enter);
    let card = app.confirm.as_ref().expect("asked");
    assert_eq!(card.params, json!({"token_id": "t299"}));
}

/// Nobody is said to have no access only when the grants were read and none reaches anything.
#[test]
fn no_agent_is_said_only_when_none_reaches_anything() {
    let panes = json!([grant("panes", "none", "none", json!({"panes": ["p1"]}))]);
    let mut app = with(panes);
    assert!(says(&page(&mut app, Page::Agents), &none()));
    assert!(says(&tab(&mut app, "h2", Tab::Agents), &no_agent_here()));
    for reach in [
        grant("a", "all", "none", json!({})),
        grant("b", "none", "listed", json!({"kube_contexts": ["dev"]})),
        grant("c", "listed", "none", json!({"hosts": ["h9"]})),
    ] {
        let every = reach["remote"]["hosts"] == "all";
        let mut app = with(json!([reach]));
        assert!(!says(&page(&mut app, Page::Agents), &none()));
        let tab = tab(&mut app, "h2", Tab::Agents);
        assert_eq!(!says(&tab, &no_agent_here()), every, "{:?}", words(&tab));
    }
    // A later read that fails keeps the rows and claims nothing.
    let mut app = with(json!([]));
    assert!(says(&page(&mut app, Page::Agents), &none()));
    failing(&app, "token.list");
    changed(&mut app);
    let after = page(&mut app, Page::Agents);
    assert!(!says(&after, "No agent grant"), "{:?}", words(&after));
}

/// A service from before `remote`: what its lists say, never less, and worded as what may be.
#[test]
fn an_older_service_is_read_carefully_and_no_grant_is_left_out() {
    let old = |id: &str, lists: Value| {
        let mut grant = json!({"token_id": id, "label": format!("bot-{id}"), "active": true,
            "sessions": null, "panes": null, "hosts": null, "kube_contexts": null});
        for (key, value) in lists.as_object().into_iter().flatten() {
            grant[key] = value.clone();
        }
        grant
    };
    let mut app = with(json!([
        old("free", json!({})),
        old("h", json!({"hosts": ["h1"], "families": ["exec"]})),
        old(
            "k",
            json!({"kube_contexts": ["dev"], "families": ["kube.read"]})
        ),
        old("s", json!({"sessions": ["s1"]})),
    ]));
    let all = words(&page(&mut app, Page::Agents));
    let run = "May run commands, open panes, open ssh sessions, use forwards, copy files, and \
               change or remove hosts";
    let pods = "Kubernetes: may list pods and look at logs, run commands in pods, forward pod \
                ports, and open panes";
    assert_eq!(
        all,
        [
            "Agent Access, heading".to_owned(),
            "Every host and context, heading".to_owned(),
            format!("bot-free, {run} \u{b7} {pods}"),
            "orders-db, heading".to_owned(),
            "bot-h, May run commands as ops".to_owned(),
            "Kubernetes: dev, heading".to_owned(),
            "bot-k, May list pods and look at logs".to_owned(),
            PANES.to_owned(),
            ELSEWHERE.to_owned(),
        ]
    );
}

/// A grant with rows in several places is stopped from any of them, and goes from all of them.
#[test]
fn stopping_a_grant_removes_every_row_it_has() {
    let two = grant(
        "two",
        "listed",
        "listed",
        json!({"hosts": ["h1", "h2"], "kube_contexts": ["dev"]}),
    );
    let mut app = with(json!([two]));
    let lines = page(&mut app, Page::Agents);
    assert_eq!(lines.iter().flat_map(|l| &l.controls).count(), 3);
    // The keyboard stays on the row it was moved to, though the grant's other rows are alike.
    key(&mut app, Page::Agents, NamedKey::ArrowDown);
    key(&mut app, Page::Agents, NamedKey::ArrowDown);
    page(&mut app, Page::Agents);
    let rows: Vec<bool> = accessible(&app, Page::Agents)
        .iter()
        .filter(|r| r.1.starts_with("Stop Access"))
        .map(|r| r.2)
        .collect();
    assert_eq!(rows, [false, false, true]);
    key(&mut app, Page::Agents, NamedKey::Enter);
    let card = app.confirm.clone().expect("asked");
    assert_eq!(card.params, json!({"token_id": "two"}));
    {
        let mut state = app.cx.pages.0.borrow_mut();
        let stub = state.stub.as_mut().unwrap();
        stub.replies.insert("token.list".into(), Ok(json!([])));
    }
    answered(&mut app, "token.revoke", &json!({"revoked": "two"}));
    let after = page(&mut app, Page::Agents);
    assert_eq!(after.iter().flat_map(|l| &l.controls).count(), 0);
    assert!(says(&after, &none()));
}

const PANES: &str = "An agent that can type in a pane can also type in an ssh open there, \
                     unless the pane is protected.";
const ELSEWHERE: &str = "Access given on another computer is not listed here.";

/// One protected and one plain host, and the labels as read.
fn guarded(tokens: Value, protection: bool) -> App {
    let mut prod = host("h1", "orders-db", "connected", 0);
    prod["environment_label"] = json!({"name": "prod", "display": "prod",
        "protected": protection});
    let labels = json!({"protection": protection, "labels": [
        {"name": "prod", "display": "prod", "protected": protection, "contexts": ["prod-eu"]},
        {"name": "dev", "display": "dev", "protected": false, "contexts": ["dev"]}]});
    app_with(
        stub()
            .with(
                "host.list",
                json!([prod, host("h2", "web", "connected", 0)]),
            )
            .with("connections.environments", labels)
            .with("token.list", tokens),
    )
}

/// A grant without protected targets says what Core refuses it there, and no more.
#[test]
fn a_grant_without_protected_says_what_is_not_allowed_there() {
    let plain = |id: &str, hosts: &str, contexts: &str, named: Value| {
        let mut grant = grant(id, hosts, contexts, named);
        grant["protected"] = json!(false);
        grant
    };
    let mut copies = plain("copy", "listed", "none", json!({"hosts": ["h1"]}));
    copies["remote"]["host_can"] = json!(["copy"]);
    let mut forwards = plain("fwd", "listed", "none", json!({"hosts": ["h1"]}));
    forwards["remote"]["host_can"] = json!(["open_pane", "forward"]);
    let tokens = json!([
        plain("all", "all", "all", json!({})),
        plain("hosts", "all", "none", json!({})),
        plain(
            "named",
            "listed",
            "listed",
            json!({"hosts": ["h1", "h2"], "kube_contexts": ["prod-eu", "dev"]})
        ),
        copies,
        forwards,
    ]);
    let mut app = guarded(tokens.clone(), true);
    let all = shown(&page(&mut app, Page::Agents));
    let line = |start: &str| {
        all.iter()
            .filter(|w| w.starts_with(start))
            .collect::<Vec<_>>()
    };
    let ends = |found: &[&String], want: &[&str]| {
        assert_eq!(found.len(), want.len(), "{found:?}");
        for (line, want) in found.iter().zip(want) {
            match *want {
                "" => assert!(!line.contains("Protected"), "{line}"),
                want => assert!(line.ends_with(&format!(" \u{b7} {want}")), "{line}"),
            }
        }
    };
    // Every host and context; h1 (protected), h2; dev, prod-eu (protected).
    ends(
        &line("bot-all,"),
        &["commands, uploads and pods not on Protected"],
    );
    ends(
        &line("bot-hosts,"),
        &["commands and uploads not on Protected"],
    );
    ends(
        &line("bot-named,"),
        &[
            "commands and uploads not on Protected",
            "",
            "",
            "pods not on Protected",
        ],
    );
    ends(&line("bot-copy,"), &["uploads not on Protected"]);
    // Opening panes and using forwards are not refused there.
    ends(&line("bot-fwd,"), &[""]);
    let tab = shown(&tab(&mut app, "h1", Tab::Agents));
    assert!(
        tab.iter()
            .any(|w| w.starts_with("bot-hosts,") && w.ends_with("uploads not on Protected")),
        "{tab:?}"
    );
    // The switch off: nothing is refused, so nothing is said.
    let mut app = guarded(tokens.clone(), false);
    let all = words(&page(&mut app, Page::Agents));
    assert!(!all.iter().any(|w| w.contains("Protected")), "{all:?}");
    // Labels not read: nothing is guessed for contexts or for the groups of everything.
    let mut app = guarded(tokens, true);
    app.cx
        .pages
        .0
        .borrow_mut()
        .stub
        .as_mut()
        .unwrap()
        .replies
        .remove("connections.environments");
    let all = shown(&page(&mut app, Page::Agents));
    let said = all.iter().filter(|w| w.contains("Protected")).count();
    let unread = all
        .iter()
        .filter(|w| w.contains("Protected limits not read"))
        .count();
    assert_eq!(
        (said - unread, unread),
        (2, 4),
        "h1's own rows as host.list says; all, hosts and contexts unread: {all:?}"
    );
    // The switch changed elsewhere: it is read again.
    app.cx.pages.0.borrow_mut().stale = false;
    super::super::core_event(
        &mut app,
        &json!({"kind": "settings.changed", "data": {"key": "connections.protection"}}),
    );
    assert!(app.cx.pages.0.borrow().stale);
}

/// Typing in a pane reaches an ssh open there, whatever the grant's hosts: said on the page and
/// the tab, also when no grant is listed, and only once the grants are read.
#[test]
fn the_page_says_that_typing_in_a_pane_reaches_an_ssh_there() {
    for tokens in [json!([]), every_kind()] {
        let mut app = with(tokens);
        for lines in [
            page(&mut app, Page::Agents),
            tab(&mut app, "h2", Tab::Agents),
        ] {
            let end = &lines[lines.len() - 2..];
            assert_eq!(words(end), last());
            assert!(end.iter().all(|l| l.controls.is_empty()));
        }
        let spoken = accessible(&app, Page::Agents);
        assert_eq!(spoken.last().expect("spoken").1, ELSEWHERE);
    }
    let mut app = with(json!([]));
    failing(&app, "token.list");
    let unread = words(&page(&mut app, Page::Agents));
    assert!(!unread.contains(&PANES.to_owned()), "{unread:?}");
}

/// A destination is under every saved host on its machine, and says it as given where it is not
/// that host's own; one grant is counted once.
#[test]
fn a_destination_is_under_every_host_of_its_machine_and_says_it_as_given() {
    // The destination, its hosts, and those it names as saved.
    let cases: [(&str, &str, &[&str], &[&str]); 6] = [
        ("plain", "ops@plain.example", &["h1"], &[]),
        ("imported", "ops@db.example", &["h2"], &[]),
        ("alias", "ops@prod-db", &["h2"], &[]),
        ("root", "root@one.example", &["h3", "h4"], &["h4"]),
        ("own", "ops@one.example", &["h3"], &["h3"]),
        ("apart", "ops@build.example", &[], &[]),
    ];
    let tokens: Vec<Value> = cases
        .iter()
        .map(|(id, to, on, own)| {
            let mut grant = grant(id, "listed", "none", json!({"hosts": [to]}));
            grant["remote"]["host_can"] = json!([]);
            grant["remote"]["destination_can"] = json!(["exec"]);
            grant["remote"]["destinations"] =
                json!([{"to": to, "host_ids": on, "own_ids": own, "protected": false}]);
            grant
        })
        .collect();
    let tokens = Value::Array(tokens);
    let hosts: Vec<Value> = ["plain", "prod-db", "one", "one root"]
        .iter()
        .enumerate()
        .map(|(i, label)| host(&format!("h{}", i + 1), label, "connected", 0))
        .collect();
    let mut app = app_with(
        stub()
            .with("host.list", Value::Array(hosts))
            .with("token.list", tokens.clone()),
    );
    let run = "Can run commands";
    let [panes, elsewhere] = last();
    assert_eq!(
        shown(&page(&mut app, Page::Agents)),
        [
            "Agent Access, heading".to_owned(),
            "plain, heading".to_owned(),
            format!("bot-plain, {run} \u{b7} as ops@plain.example"),
            "prod-db, heading".to_owned(),
            format!("bot-imported, {run} \u{b7} as ops@db.example"),
            format!("bot-alias, {run} \u{b7} as ops@prod-db"),
            "one, heading".to_owned(),
            format!("bot-root, {run} \u{b7} as root@one.example"),
            format!("bot-own, {run}"),
            "one root, heading".to_owned(),
            format!("bot-root, {run}"),
            "Other ssh destinations, heading".to_owned(),
            format!("bot-apart, {run} \u{b7} ops@build.example"),
            panes,
            elsewhere,
        ]
    );
    assert_eq!(
        shown(&tab(&mut app, "h3", Tab::Agents))[..2],
        [
            format!("bot-root, {run} \u{b7} as root@one.example"),
            format!("bot-own, {run}"),
        ]
    );
    // The counts beside a host's tab and in its pane's menu, and the page's own.
    for (id, count) in [("h1", 1), ("h2", 2), ("h3", 2), ("h4", 1), ("h5", 0)] {
        assert_eq!(agents::count_for(&tokens, id), count, "{id}");
    }
    assert_eq!(agents::count_reaching(&tokens), 6);
}

/// An entry shaped like a saved host's id is also an ssh name where Core says so (`literal`):
/// listed as a destination besides the row of the saved or removed host it names.
#[test]
fn a_literal_destination_shaped_like_an_id_is_listed_besides_the_host_row() {
    let literal = |id: &str, entry: &str, under: &[&str]| {
        let mut grant = grant(id, "listed", "none", json!({"hosts": [entry]}));
        grant["remote"]["host_can"] = json!(["forward"]);
        grant["remote"]["destination_can"] = json!(["exec"]);
        grant["remote"]["destinations"] = json!([{"to": entry, "host_ids": under, "own_ids": [], "protected": false,
                "literal": true}]);
        grant
    };
    // `h42` names no saved host; `h1` is one; `h9` is an ssh name of the machine `h2` is on.
    let tokens = json!([
        literal("gone", "h42", &[]),
        literal("saved", "h1", &[]),
        literal("machine", "h9", &["h2"]),
    ]);
    let mut app = with(tokens.clone());
    let [panes, elsewhere] = last();
    assert_eq!(
        shown(&page(&mut app, Page::Agents)),
        [
            "Agent Access, heading".to_owned(),
            "orders-db, heading".to_owned(),
            "bot-saved, Can use forwards".to_owned(),
            "staging-web, heading".to_owned(),
            "bot-machine, Can run commands \u{b7} as h9".to_owned(),
            "Other ssh destinations, heading".to_owned(),
            "bot-gone, Can run commands \u{b7} h42".to_owned(),
            "bot-saved, Can run commands \u{b7} h1".to_owned(),
            "Hosts no longer saved, heading".to_owned(),
            "bot-gone, Can use forwards \u{b7} h42".to_owned(),
            "bot-machine, Can use forwards \u{b7} h9".to_owned(),
            panes,
            elsewhere,
        ]
    );
    for (id, count) in [("h1", 1), ("h2", 1)] {
        assert_eq!(agents::count_for(&tokens, id), count, "{id}");
    }
}
