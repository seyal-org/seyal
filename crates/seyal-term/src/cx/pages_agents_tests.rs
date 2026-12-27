//! Agent Access: every grant that reaches a host or a Kubernetes context has a row.

use super::*;

const NONE: &str = "No agent can reach your hosts or Kubernetes contexts.";
const HOST_ALL: [&str; 4] = ["exec", "open_pane", "forward", "copy"];
const KUBE_ALL: [&str; 3] = ["open_pane", "kube.read", "kube.exec"];
const RUN: &str = "Can run any command, open panes, use forwards, and copy files";
const ON_PODS: &str = "Can look at pods and logs, run commands in pods and forward their ports, \
                       and open panes";
const PODS: &str = "Kubernetes: can look at pods and logs, run commands in pods and forward \
                    their ports, and open panes";

/// A grant as a service says it: what it names, and what `remote` says it reaches.
fn grant(id: &str, hosts: &str, contexts: &str, named: Value) -> Value {
    let word = |families: &[&str], reach: &str| match reach {
        "none" => json!([]),
        _ => json!(families),
    };
    let mut grant = json!({"token_id": id, "label": format!("bot-{id}"), "active": true,
        "expires": now_ms() / 1000 + 48 * 60 + 30,
        "remote": {"hosts": hosts, "kube_contexts": contexts,
            "host_families": word(&HOST_ALL, hosts), "kube_families": word(&KUBE_ALL, contexts),
            "host_connects": hosts != "none"}});
    for (key, value) in named.as_object().into_iter().flatten() {
        grant[key] = value.clone();
    }
    grant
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
    let ops = "Can run any command as ops, open panes, use forwards, and copy files";
    let want = [
        "Agent Access, heading".to_owned(),
        "Every host and context, heading".to_owned(),
        format!("bot-both, {RUN} \u{b7} {PODS}"),
        "Every host, heading".to_owned(),
        format!("bot-hosts, {RUN}"),
        "Every Kubernetes context, heading".to_owned(),
        format!("bot-kube, {ON_PODS}"),
        "orders-db, heading".to_owned(),
        format!("bot-listed, {ops}"),
        "Kubernetes: prod-eu, heading".to_owned(),
        format!("bot-ctx, {ON_PODS}"),
        "Hosts no longer saved, heading".to_owned(),
        format!("bot-listed, h9 \u{b7} {RUN}"),
        PANES.to_owned(),
    ];
    assert_eq!(all, want);
}

#[test]
fn a_hosts_tab_includes_the_grants_that_reach_every_host() {
    let mut app = with(every_kind());
    let all = shown(&tab(&mut app, "h2", Tab::Agents));
    let ops = "Can run any command as ops, open panes, use forwards, and copy files";
    assert_eq!(
        all,
        [
            format!("bot-both, {ops} \u{b7} every host"),
            format!("bot-hosts, {ops} \u{b7} every host"),
            PANES.to_owned(),
        ]
    );
}

/// What it says it may do is what the service says it reaches, never more or less.
#[test]
fn the_words_come_from_what_the_service_says_it_reaches() {
    let mut only = grant("status", "all", "listed", json!({"kube_contexts": ["dev"]}));
    only["remote"]["host_families"] = json!([]);
    only["remote"]["kube_families"] = json!(["kube.read"]);
    only["protected"] = json!(true);
    let mut look = grant("look", "listed", "none", json!({"hosts": ["h1"]}));
    look["remote"]["host_families"] = json!([]);
    look["remote"]["host_connects"] = json!(false);
    let mut app = with(json!([only, look]));
    let all = shown(&page(&mut app, Page::Agents));
    for line in [
        "bot-status, Can check, connect and disconnect it only \u{b7} allowed on Protected",
        "bot-status, Can look at pods and logs \u{b7} allowed on Protected",
        "bot-look, Can look at its connection only",
    ] {
        assert!(all.contains(&line.to_owned()), "{line}: {all:?}");
    }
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
    assert!(says(&page(&mut app, Page::Agents), NONE));
    assert!(says(&tab(&mut app, "h2", Tab::Agents), NO_AGENT));
    for reach in [
        grant("a", "all", "none", json!({})),
        grant("b", "none", "listed", json!({"kube_contexts": ["dev"]})),
        grant("c", "listed", "none", json!({"hosts": ["h9"]})),
    ] {
        let every = reach["remote"]["hosts"] == "all";
        let mut app = with(json!([reach]));
        assert!(!says(&page(&mut app, Page::Agents), NONE));
        let tab = tab(&mut app, "h2", Tab::Agents);
        assert_eq!(!says(&tab, NO_AGENT), every, "{:?}", words(&tab));
    }
    // A later read that fails keeps the rows and claims nothing.
    let mut app = with(json!([]));
    assert!(says(&page(&mut app, Page::Agents), NONE));
    failing(&app, "token.list");
    changed(&mut app);
    let after = page(&mut app, Page::Agents);
    assert!(!says(&after, "No agent can reach"), "{:?}", words(&after));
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
    let run = "May run any command, open panes, use forwards, and copy files";
    let pods = "Kubernetes: may look at pods and logs, run commands in pods and forward their \
                ports, and open panes";
    assert_eq!(
        all,
        [
            "Agent Access, heading".to_owned(),
            "Every host and context, heading".to_owned(),
            format!("bot-free, {run} \u{b7} {pods}"),
            "orders-db, heading".to_owned(),
            "bot-h, May run any command as ops".to_owned(),
            "Kubernetes: dev, heading".to_owned(),
            "bot-k, May look at pods and logs".to_owned(),
            PANES.to_owned(),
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
    assert!(says(&after, NONE));
}

const PANES: &str = "An agent that can type in a pane can also type in an ssh open there.";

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
    copies["remote"]["host_families"] = json!(["copy"]);
    let mut forwards = plain("fwd", "listed", "none", json!({"hosts": ["h1"]}));
    forwards["remote"]["host_families"] = json!(["open_pane", "forward"]);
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
    assert_eq!(said, 2, "h1's own rows only, as host.list says: {all:?}");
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
            let last = lines.last().expect("a line");
            assert_eq!(last.words(), PANES);
            assert!(last.controls.is_empty());
        }
        let spoken = accessible(&app, Page::Agents);
        assert_eq!(spoken.last().expect("spoken").1, PANES);
    }
    let mut app = with(json!([]));
    failing(&app, "token.list");
    let unread = words(&page(&mut app, Page::Agents));
    assert!(!unread.contains(&PANES.to_owned()), "{unread:?}");
}
