//! CONN-004 (#449): environment labels and protected targets. The panes are saved-host panes
//! opened through the fake `ssh`, which runs `cat`, so what reaches a pane can be read back.

use super::*;

fn screen(r: &Arc<Runtime>, session: &str) -> String {
    ok(r, "session.read", json!({"session": session}))["text"]
        .as_str()
        .unwrap_or("")
        .to_owned()
}

fn wait_screen(r: &Arc<Runtime>, session: &str, needle: &str) {
    let end = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while !screen(r, session).contains(needle) {
        assert!(
            std::time::Instant::now() < end,
            "{needle:?} never reached {session}: {}",
            screen(r, session)
        );
        thread::sleep(std::time::Duration::from_millis(25));
    }
}

/// A local anchor pane and a saved-host pane on `host` (fake ssh running `cat`).
fn open(r: &Arc<Runtime>, host: &str) -> (String, String, String) {
    let anchor = ok(
        r,
        "pane.new",
        json!({"argv": ["/bin/sh", "-c", "sleep 60"]}),
    );
    let anchor = anchor["pane"].as_str().unwrap().to_owned();
    let opened = ok(
        r,
        "remote.open_session",
        json!({"host_id": host, "pane": anchor, "placement": "split"}),
    );
    (
        anchor,
        opened["pane"].as_str().unwrap().to_owned(),
        opened["session"].as_str().unwrap().to_owned(),
    )
}

fn row(r: &Arc<Runtime>, pane: &str) -> Value {
    ok(r, "panel.state", json!({"processes": false}))["rows"]
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["pane"] == pane)
        .cloned()
        .unwrap()
}

/// An agent grant (`read`, `input`, `control`), with or without protected targets.
fn agent(r: &Arc<Runtime>, protected: bool) -> seyal_core::access::Caller {
    let issued = ok(
        r,
        "token.issue",
        json!({"label": "agent", "kind": "agent", "subject": format!("env-agent-{protected}"),
            "scopes": ["read", "input", "control"], "ttl_secs": 600, "protected": protected}),
    );
    let mut caller = seyal_core::access::Caller::full();
    caller.scopes = vec!["read".into(), "input".into(), "control".into()];
    caller.token = Some(issued["token_id"].as_str().unwrap().to_owned());
    caller
}

fn as_agent(
    caller: &seyal_core::access::Caller,
    r: &Arc<Runtime>,
    m: &str,
    p: Value,
) -> seyal_core::runtime::CallResult {
    seyal_core::access::with_caller(Some(caller.clone()), || r.call(m, p))
}

#[test]
fn labels_come_from_config_tables_over_the_shipped_set() {
    let (r, d) = rt_in("env-labels");
    let v = ok(&r, "connections.environments", json!({}));
    assert_eq!(v["protection"], true);
    let names: Vec<_> = v["labels"]
        .as_array()
        .unwrap()
        .iter()
        .map(|l| {
            (
                l["name"].as_str().unwrap().to_owned(),
                l["protected"] == true,
            )
        })
        .collect();
    assert_eq!(
        names,
        [
            ("dev".to_owned(), false),
            ("staging".to_owned(), false),
            ("prod".to_owned(), true)
        ]
    );
    let f = d.join("config.toml");
    std::fs::write(
        &f,
        "version = 1\n[environments.prod]\ngroups = [\"Production\"]\ncontexts = [\"prod-eu\"]\n\
         [environments.dr]\ndisplay = \"Disaster recovery\"\ncolor = \"#225588\"\nprotected = true\n\
         [environments.Bad]\nprotected = true\n[environments.qa]\ncolor = \"blue\"\n",
    )
    .unwrap();
    let loaded = ok(&r, "config.reload", json!({"path": f}));
    let fields: Vec<_> = loaded["errors"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["field"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(
        fields,
        ["environments.Bad", "environments.qa.color"],
        "{loaded}"
    );
    let v = ok(&r, "connections.environments", json!({}));
    let labels = v["labels"].as_array().unwrap();
    let prod = labels.iter().find(|l| l["name"] == "prod").unwrap();
    assert_eq!(prod["groups"], json!(["Production"]));
    assert_eq!(prod["contexts"], json!(["prod-eu"]));
    let dr = labels.iter().find(|l| l["name"] == "dr").unwrap();
    assert_eq!(dr["display"], "Disaster recovery");
    assert_eq!(dr["protected"], true);
    assert!(
        labels.iter().all(|l| l["name"] != "qa"),
        "a table with a bad field is left out whole"
    );
    // The one human switch turns every protection off; the labels stay.
    ok(
        &r,
        "settings.set",
        json!({"key": "connections.protection", "value": false}),
    );
    let v = ok(&r, "connections.environments", json!({}));
    assert_eq!(v["protection"], false);
    let prod = &v["labels"].as_array().unwrap()[2];
    assert_eq!(
        (prod["protected"].clone(), prod["label_protected"].clone()),
        (json!(false), json!(true))
    );
}

#[test]
fn a_host_label_overrides_its_group_and_the_pane_keeps_it_across_restart() {
    let (r, d) = rt_in("env-identity");
    let f = d.join("config.toml");
    std::fs::write(
        &f,
        "version = 1\n[environments.staging]\ngroups = [\"Edge\"]\n",
    )
    .unwrap();
    ok(&r, "config.reload", json!({"path": f}));
    let by_group = add(&r, "edge one", "edge-one.example", json!({"group": "edge"}));
    let own = add(
        &r,
        "edge db",
        "edge-db.example",
        json!({"group": "Edge", "environment": "prod"}),
    );
    assert_eq!(
        code(
            &r,
            "host.edit",
            json!({"host_id": own, "environment": "Prod!"})
        ),
        "invalid_params"
    );
    let listed = ok(&r, "host.list", json!({}));
    let view = |id: &str| {
        listed
            .as_array()
            .unwrap()
            .iter()
            .find(|h| h["host_id"] == id)
            .cloned()
            .unwrap()
    };
    assert_eq!(view(&by_group)["environment"], Value::Null);
    assert_eq!(view(&by_group)["environment_label"]["name"], "staging");
    assert_eq!(view(&own)["environment_label"]["name"], "prod");
    assert_eq!(view(&own)["environment_label"]["protected"], true);

    let (_, pane, _) = open(&r, &own);
    let env = &row(&r, &pane)["environment"];
    assert_eq!(env["name"], "prod");
    assert_eq!(env["protected"], true);
    let (_, staging_pane, _) = open(&r, &by_group);
    assert_eq!(row(&r, &staging_pane)["environment"]["name"], "staging");
    assert_eq!(row(&r, &staging_pane)["environment"]["protected"], false);
    drop(r);

    // A cold restart brings the pane back from the layout with its label (shipped prod).
    let restored = Runtime::with_state(Some(d.join("layout.json")));
    let back = row(&restored, &pane);
    assert_eq!(back["environment"]["name"], "prod", "{back}");
    assert_eq!(back["environment"]["protected"], true);
}

#[test]
fn several_lines_into_a_protected_pane_ask_and_one_line_or_typing_does_not() {
    let (r, _d) = rt_in("env-paste");
    let host = add(
        &r,
        "prod db",
        "prod-db.example",
        json!({"environment": "prod"}),
    );
    let (_, _, session) = open(&r, &host);
    wait_screen(&r, &session, "");
    // Even with the paste warning off, several lines ask, and name the label.
    ok(
        &r,
        "settings.set",
        json!({"key": "term.paste_warning", "value": "never"}),
    );
    let asked = ok(
        &r,
        "session.paste",
        json!({"session": session, "text": "echo one\necho two\n"}),
    );
    assert_eq!(asked["needs_confirm"], true, "{asked}");
    assert_eq!(asked["sent"], false);
    assert!(asked["reasons"].to_string().contains("protected"));
    assert_eq!(asked["protected"]["name"], "prod");
    thread::sleep(std::time::Duration::from_millis(200));
    assert!(
        !screen(&r, &session).contains("echo one"),
        "nothing is delivered until confirmed (cancel delivers nothing)"
    );
    let sent = ok(
        &r,
        "session.paste",
        json!({"session": session, "text": "echo one\necho two\n", "confirm": true}),
    );
    assert_eq!(sent["sent"], true);
    wait_screen(&r, &session, "echo two");
    // One line without a break, and typing, go in at once.
    let one = ok(
        &r,
        "session.paste",
        json!({"session": session, "text": "single-line-paste"}),
    );
    assert_eq!(one["sent"], true, "{one}");
    wait_screen(&r, &session, "single-line-paste");
    ok(
        &r,
        "session.type_text",
        json!({"session": session, "text": "typed\nmore typed\n"}),
    );
    wait_screen(&r, &session, "more typed");
    // With protection off the paste follows the paste warning alone (off here).
    ok(
        &r,
        "settings.set",
        json!({"key": "connections.protection", "value": false}),
    );
    let off = ok(
        &r,
        "session.paste",
        json!({"session": session, "text": "after\noff\n"}),
    );
    assert_eq!(off["sent"], true, "{off}");
}

#[test]
fn an_agent_needs_a_protected_grant_for_a_protected_target() {
    let (r, _d) = rt_in("env-policy");
    let prod = add(
        &r,
        "prod web",
        "prod-web.example",
        json!({"environment": "prod"}),
    );
    let dev = add(
        &r,
        "dev web",
        "dev-web.example",
        json!({"environment": "dev"}),
    );
    let (_, _, prod_session) = open(&r, &prod);
    let (_, _, dev_session) = open(&r, &dev);
    let plain = agent(&r, false);
    let refused = as_agent(
        &plain,
        &r,
        "session.send_text",
        json!({"session": prod_session, "text": "uptime\n"}),
    )
    .unwrap_err();
    assert_eq!(refused.code, "protected_target", "{}", refused.message);
    assert!(refused.message.contains("prod"));
    for (m, p) in [
        (
            "session.paste",
            json!({"session": prod_session, "text": "x"}),
        ),
        (
            "session.type_text",
            json!({"session": prod_session, "text": "x"}),
        ),
        (
            "session.send_key",
            json!({"session": prod_session, "key": "Enter"}),
        ),
        ("host.exec", json!({"host_id": prod, "command": "uptime"})),
        (
            "host.install_key",
            json!({"host_id": prod, "public_key_file": "/nonexistent/id.pub"}),
        ),
        (
            "remote.exec",
            json!({"host": "me@prod-web.example", "command": "uptime"}),
        ),
    ] {
        assert_eq!(
            as_agent(&plain, &r, m, p).unwrap_err().code,
            "protected_target",
            "{m}"
        );
    }
    // An ad-hoc ssh pane on the same destination carries the saved host's label.
    let adhoc = ok(&r, "remote.session", json!({"host": "me@prod-web.example"}));
    let adhoc = adhoc["session"].as_str().unwrap();
    assert_eq!(
        as_agent(
            &plain,
            &r,
            "session.send_text",
            json!({"session": adhoc, "text": "x"})
        )
        .unwrap_err()
        .code,
        "protected_target"
    );
    // A target that is not protected is not affected.
    as_agent(
        &plain,
        &r,
        "session.send_text",
        json!({"session": dev_session, "text": "dev-ok\n"}),
    )
    .unwrap();
    wait_screen(&r, &dev_session, "dev-ok");
    // A grant that includes protected targets succeeds, and says so.
    let trusted = agent(&r, true);
    let listed = ok(&r, "token.list", json!({}));
    assert!(
        listed
            .as_array()
            .unwrap()
            .iter()
            .any(
                |g| Some(g["token_id"].as_str().unwrap()) == trusted.token.as_deref()
                    && g["protected"] == true
            )
    );
    as_agent(
        &trusted,
        &r,
        "session.send_text",
        json!({"session": prod_session, "text": "prod-ok\n"}),
    )
    .unwrap();
    wait_screen(&r, &prod_session, "prod-ok");
    // A person (no grant) is never refused; the switch off lets the plain grant through.
    ok(
        &r,
        "session.send_text",
        json!({"session": prod_session, "text": "person\n"}),
    );
    ok(
        &r,
        "settings.set",
        json!({"key": "connections.protection", "value": false}),
    );
    as_agent(
        &plain,
        &r,
        "session.send_text",
        json!({"session": prod_session, "text": "switch-off\n"}),
    )
    .unwrap();
}

#[test]
fn broadcast_that_reaches_a_protected_pane_asks_and_names_it() {
    let (r, _d) = rt_in("env-broadcast");
    let prod = add(
        &r,
        "prod api",
        "prod-api.example",
        json!({"environment": "prod"}),
    );
    let (anchor, pane, session) = open(&r, &prod);
    // Turning typing broadcast on in the tab asks first; nothing changes until confirmed.
    let asked = ok(&r, "tab.broadcast", json!({"on": true}));
    assert_eq!(asked["needs_confirm"], true, "{asked}");
    assert_eq!(asked["protected_panes"][0]["pane"], pane.as_str());
    assert_eq!(asked["protected_panes"][0]["environment"]["name"], "prod");
    let layout = ok(&r, "layout.get", json!({}));
    assert!(
        layout["model"]["panes"]
            .as_array()
            .unwrap()
            .iter()
            .all(|p| p["selected"] != true),
        "cancelled: nothing selected"
    );
    // Adding the protected pane to a selection one by one asks too.
    ok(
        &r,
        "pane.multifocus",
        json!({"pane": anchor, "selected": true}),
    );
    let one = ok(
        &r,
        "pane.multifocus",
        json!({"pane": pane, "selected": true}),
    );
    assert_eq!(one["needs_confirm"], true, "{one}");
    let on = ok(&r, "tab.broadcast", json!({"on": true, "confirm": true}));
    assert_eq!(on["broadcast"], true);
    // The broadcast input action asks and names the protected pane; an agent is refused.
    let text = ok(&r, "pane.broadcast_text", json!({"text": "status"}));
    assert_eq!(text["needs_confirm"], true, "{text}");
    assert!(text["reasons"].to_string().contains("protected"));
    assert_eq!(text["protected_panes"][0]["session"], session.as_str());
    let plain = agent(&r, false);
    assert_eq!(
        as_agent(
            &plain,
            &r,
            "pane.broadcast_text",
            json!({"text": "status", "confirm": true})
        )
        .unwrap_err()
        .code,
        "protected_target"
    );
    let sent = ok(
        &r,
        "pane.broadcast_text",
        json!({"text": "broadcast-confirmed", "confirm": true}),
    );
    assert_eq!(sent["sent"].as_array().unwrap().len(), 2, "{sent}");
    wait_screen(&r, &session, "broadcast-confirmed");
}

/// `ssh` typed at a shell prompt: the real client against a listener that accepts and says
/// nothing, so it stays in front without a server, a key or the network.
#[test]
fn a_typed_ssh_to_a_protected_host_protects_the_pane_until_it_exits() {
    let (r, _) = rt_in("env-typed");
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    add(
        &r,
        "build box",
        "mac-mini",
        json!({"port": port, "environment": "prod"}),
    );
    let pane = ok(&r, "pane.new", json!({"argv": ["/bin/sh", "-i"]}));
    let (pane, session) = (
        pane["pane"].as_str().unwrap().to_owned(),
        pane["session"].as_str().unwrap().to_owned(),
    );
    let typed = |wanted: bool| {
        let end = std::time::Instant::now() + std::time::Duration::from_secs(20);
        loop {
            let state = ok(&r, "panel.state", json!({}));
            let row = state["rows"]
                .as_array()
                .unwrap()
                .iter()
                .find(|x| x["pane"] == pane.as_str())
                .cloned()
                .unwrap();
            // Just after `ssh` exits Core may not have read the shell yet, so wait for
            // "local" rather than only for the destination to go.
            let settled = match wanted {
                true => row["identity"]["typed"].is_object(),
                false => row["identity"]["connection"] == "local",
            };
            if settled {
                return row;
            }
            assert!(std::time::Instant::now() < end, "{row}");
            thread::sleep(std::time::Duration::from_millis(50));
        }
    };
    let line = format!("ssh -F /dev/null -o HostName=127.0.0.1 -p {port} mac-mini\n");
    ok(
        &r,
        "session.send_text",
        json!({"session": session, "text": line}),
    );
    let (connection, _) = listener.accept().unwrap();
    let row = typed(true);
    let to = &row["identity"]["typed"];
    assert_eq!(to["destination"], "mac-mini", "{row}");
    assert_eq!(to["saved_label"], "build box");
    assert_eq!(to["environment"]["name"], "prod");
    // A command line never becomes the pane's own label or host: it only adds caution.
    assert_eq!(row["environment"], Value::Null);
    assert_eq!(row["host"], Value::Null);
    let paste = json!({"session": session, "text": "one\ntwo\n"});
    let asked = ok(&r, "session.paste", paste.clone());
    assert_eq!(asked["needs_confirm"], true, "{asked}");
    assert_eq!(asked["protected"]["name"], "prod", "{asked}");
    // An agent's grant without protected targets is refused.
    let refused = as_agent(
        &agent(&r, false),
        &r,
        "session.send_text",
        json!({"session": session, "text": "x"}),
    )
    .unwrap_err();
    assert_eq!(refused.code, "protected_target", "{refused:?}");

    drop((connection, listener));
    let row = typed(false);
    assert_eq!(row["identity"]["typed"], Value::Null, "{row}");
    let after = ok(&r, "session.paste", paste);
    assert_ne!(after["protected"]["name"], "prod", "{after}");
}

/// Another user or port is still that machine; a label can come from the group; broadcast asks;
/// the switch turns it off; and an unsaved host protects nothing.
#[test]
fn a_typed_ssh_protects_by_machine_and_only_saved_protected_ones() {
    let (r, d) = rt_in("env-typed-machine");
    let f = d.join("config.toml");
    std::fs::write(
        &f,
        "version = 1\n[environments.prod]\ngroups = [\"Live\"]\n",
    )
    .unwrap();
    ok(&r, "config.reload", json!({"path": f}));
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    add(
        &r,
        "db",
        "db-host",
        json!({"user": "deploy", "group": "Live"}),
    );
    let shell = || {
        let pane = ok(&r, "pane.new", json!({"argv": ["/bin/sh", "-i"]}));
        (
            pane["pane"].as_str().unwrap().to_owned(),
            pane["session"].as_str().unwrap().to_owned(),
        )
    };
    let run = |session: &str, name: &str| {
        let line = format!("ssh -F /dev/null -o HostName=127.0.0.1 -p {port} root@{name}\n");
        ok(
            &r,
            "session.send_text",
            json!({"session": session, "text": line}),
        );
        listener.accept().unwrap().0
    };
    let paste = |session: &str| {
        ok(
            &r,
            "session.paste",
            json!({"session": session, "text": "one\ntwo\n"}),
        )
    };

    let (pane, session) = shell();
    let (_, other) = shell();
    let _unsaved = run(&other, "elsewhere");
    assert_ne!(paste(&other)["protected"]["name"], "prod");

    let _saved = run(&session, "db-host.");
    let asked = paste(&session);
    assert_eq!(asked["protected"]["name"], "prod", "{asked}");

    let tab = ok(&r, "panel.state", json!({}))["rows"]
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["pane"] == pane.as_str())
        .unwrap()["tab"]
        .clone();
    let asked = ok(&r, "tab.broadcast", json!({"tab": tab, "on": true}));
    assert_eq!(asked["needs_confirm"], true, "{asked}");

    ok(
        &r,
        "settings.set",
        json!({"key": "connections.protection", "value": false}),
    );
    assert_eq!(paste(&session)["protected"], Value::Null);
}

/// A protected machine stays protected from a grant by saved-host id too: another saved host for
/// it does not open it, and the protected one cannot be removed. A person is not limited.
#[test]
fn a_protected_machine_is_protected_under_every_saved_host_for_it() {
    let (r, _d) = rt_in("protid");
    let db = add(&r, "db", "protid.example", json!({"environment": "prod"}));
    let grant = agent(&r, false);
    let as_grant = |m: &str, p: Value| {
        access::with_caller(Some(grant.clone()), || r.call(m, p)).map_err(|e| e.code)
    };
    let refused = Err("protected_target".to_string());
    let second = as_grant(
        "host.add",
        json!({"label": "db2", "host": "protid.example", "user": "other"}),
    )
    .expect("adding is allowed")["host_id"]
        .clone();
    let run = |id: &Value| json!({"host_id": id, "command": "echo hi"});
    assert_eq!(as_grant("host.exec", run(&second)), refused);
    assert_eq!(as_grant("host.remove", json!({"host_id": db})), refused);
    // Its own unprotected entry is the grant's to remove.
    as_grant("host.remove", json!({"host_id": second})).expect("removed");
    ok(&r, "host.exec", run(&json!(db)));
    ok(&r, "host.remove", json!({"host_id": db}));
}
