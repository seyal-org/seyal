use super::*;

/// A synthetic `sshkey.list` reply: a loaded key used by two hosts, a key nothing holds, and
/// a key the tools could not read.
fn reply() -> Value {
    json!({
        "dir": "/home/me/.ssh",
        "keys": [
            {"file":"/home/me/.ssh/id_ed25519","public_file":"/home/me/.ssh/id_ed25519.pub",
             "type":"ed25519","bits":256,
             "fingerprint":"SHA256:abcdefghijklmnopqrstuvwxyz0123456789ABCDEFG","comment":"me",
             "passphrase":"set","in_agent":true,"agents":["/run/agent"],
             "hosts":[{"host_id":"h1","label":"a","via":"profile"},
                      {"host_id":"h2","label":"b","via":"ssh_config"}]},
            {"file":"/home/me/.ssh/work_rsa","public_file":"/home/me/.ssh/work_rsa.pub",
             "type":"rsa","bits":4096,"fingerprint":"SHA256:short","comment":"",
             "passphrase":"none","in_agent":false,"agents":[],"hosts":[]},
            {"file":"/home/me/.ssh/odd","public_file":"/home/me/.ssh/odd.pub",
             "type":null,"bits":null,"fingerprint":null,"comment":null,
             "passphrase":"unknown","in_agent":false,"agents":[],
             "hosts":[{"host_id":"h1","label":"a","via":"profile"}]}
        ],
        "omitted": 0,
        "agents": [
            {"socket":"/run/agent","source":"environment","state":"running",
             "keys":[{"type":"ed25519"}],"hosts":[]},
            {"socket":"/run/other/agent.sock","source":"ssh_config","state":"unreachable",
             "keys":[],"hosts":["h2"]}
        ],
        "hosts": []
    })
}

#[test]
fn the_reply_becomes_rows_with_names_and_states() {
    let list = parse_list(&reply());
    assert_eq!(list.dir, "/home/me/.ssh");
    let names: Vec<_> = list.keys.iter().map(|k| k.name.as_str()).collect();
    assert_eq!(names, ["id_ed25519", "work_rsa", "odd"]);
    let states: Vec<_> = list.keys.iter().map(state_word).collect();
    assert_eq!(states, ["Loaded", "No passphrase", "Not known"]);
    assert_eq!(
        used_by(&list.keys[0]),
        "May be offered to 2 servers \u{b7} has a passphrase"
    );
}

#[test]
fn the_agents_are_summarised_in_words() {
    let list = parse_list(&reply());
    assert_eq!(
        list.agents,
        [
            AgentLine {
                text: "Agent: 1 key loaded".into(),
                up: true
            },
            AgentLine {
                text: "Agent agent.sock (ssh config): not running".into(),
                up: false
            },
        ]
    );
    let none = parse_list(
        &json!({"dir":"/d","keys":[],"omitted":0,"hosts":[],"agents":[
        {"socket":null,"source":"environment","state":"not_configured","keys":[],"hosts":[]}]}),
    );
    assert_eq!(none.agents[0].text, "No agent configured");
    let empty = parse_list(&json!({"dir":"/d","keys":[],"agents":[
        {"socket":"/s","source":"environment","state":"empty","keys":[],"hosts":[]}]}));
    assert_eq!(empty.agents[0].text, "Agent: no keys loaded");
}

#[test]
fn an_empty_folder_parses_to_no_rows() {
    let list =
        parse_list(&json!({"dir":"/home/me/.ssh","keys":[],"omitted":0,"agents":[],"hosts":[]}));
    assert!(list.keys.is_empty());
    assert_eq!(list.dir, "/home/me/.ssh");
}

#[test]
fn each_action_makes_one_call_with_exact_params() {
    assert_eq!(
        add_to_agent_call("/home/me/.ssh/id_ed25519", "p1", false),
        (
            "sshkey.add_to_agent",
            json!({"file":"/home/me/.ssh/id_ed25519","pane":"p1","placement":"split","dir":"right"})
        )
    );
    assert_eq!(
        add_to_agent_call("/k", "p1", true).1,
        json!({"file":"/k","pane":"p1","placement":"split","dir":"right","keychain":true})
    );
    assert_eq!(
        generate_call("p1"),
        (
            "sshkey.generate",
            json!({"pane":"p1","placement":"split","dir":"right"})
        )
    );
}

/// An incomplete listing: only what was read is claimed, per key.
#[test]
fn an_incomplete_listing_claims_only_what_was_read() {
    let key = |print: Value, in_agent: bool, hosts: Value| {
        json!({"file":"/k/a","type":"ed25519","fingerprint":print,"in_agent":in_agent,
            "passphrase":"set","hosts":hosts})
    };
    let said = |incomplete: bool, key: Value, agent: &str, checked: bool| {
        let list = parse_list(&json!({"dir":"/k","incomplete":incomplete,"keys":[key],
            "agents":[{"socket":"/s","source":"environment","state":agent,"keys":[],"hosts":[]}],
            "hosts":[{"host_id":"h1","checked":checked}]}));
        (state_word(&list.keys[0]), used_by(&list.keys[0]))
    };
    let print = || json!("SHA256:x");
    let user = json!([{"host_id":"h1"}]);
    let passphrase = " \u{b7} has a passphrase";
    let unused = format!("No matching server settings{passphrase}");
    let unread = format!("Hosts not checked{passphrase}");
    // Everything this key needs was read before the listing ran out of time.
    assert_eq!(
        said(true, key(print(), false, json!([])), "running", true),
        ("Not loaded", unused.clone())
    );
    // Its own line was not read, so no agent could be matched.
    assert_eq!(
        said(true, key(Value::Null, false, json!([])), "running", true).0,
        "Not known"
    );
    assert_eq!(
        said(true, key(print(), false, json!([])), "not_checked", true).0,
        "Not known"
    );
    // A host that was not read may name another agent, or this key.
    assert_eq!(
        said(true, key(print(), false, json!([])), "running", false),
        ("Not known", unread)
    );
    // What was found stands.
    assert_eq!(
        said(true, key(print(), true, user), "not_checked", false),
        ("Loaded", format!("May be offered to 1 server{passphrase}"))
    );
    // A host `ssh -G` cannot read is unread host evidence in a complete listing too.
    assert_eq!(
        said(false, key(print(), false, json!([])), "running", false).1,
        format!("Hosts not checked{passphrase}")
    );
}

fn key_with(hosts: &[&str]) -> KeyRow {
    let hosts: Vec<Value> = hosts
        .iter()
        .map(|label| json!({"host_id": label, "label": label, "via": "profile"}))
        .collect();
    let reply = json!({"dir":"/d","hosts":[],"agents":[],"keys":[
        {"file":"/d/k","passphrase":"set","in_agent":true,"hosts": hosts}]});
    parse_list(&reply).keys.remove(0)
}

#[test]
fn a_key_names_the_servers_that_use_it() {
    let four = key_with(&["staging-web", "orders-db", "orders-api", "files-eu"]);
    assert_eq!(four.hosts, 4);
    assert_eq!(
        servers_words(&four),
        "staging-web, orders-db, orders-api, +1 more"
    );
    assert_eq!(
        used_by(&four),
        "May be offered to 4 servers \u{b7} has a passphrase"
    );
    let one = key_with(&["orders-db"]);
    assert_eq!(servers_words(&one), "orders-db");
    let none = key_with(&[]);
    assert_eq!(servers_words(&none), "");
    assert_eq!(
        used_by(&none),
        "No matching server settings \u{b7} has a passphrase"
    );
    // A label that is only control characters or very long is cleaned and cut, not passed on.
    let odd = key_with(&["a\u{1b}[31mb", &"x".repeat(300)]);
    assert!(
        odd.servers
            .iter()
            .all(|s| !s.contains('\u{1b}') && s.chars().count() <= 41)
    );
}

#[test]
fn the_agent_holding_a_key_is_a_live_fact_of_the_agent_not_of_the_passphrase() {
    let held = key_with(&["a"]);
    assert_eq!(state_word(&held), "Loaded");
    let mut unheld = held.clone();
    unheld.in_agent = false;
    unheld.agents_unread = false;
    assert_eq!(state_word(&unheld), "Not loaded");
}

/// F5.2: the modules that list and show keys never open a file: everything they show is what
/// `sshkey.list` answers, and Core runs only `ssh-keygen`/`ssh-add` on the public parts.
#[test]
fn the_key_modules_open_no_file() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    for file in [
        "connections_keys.rs",
        "cx/pages_lines.rs",
        "cx/install_key.rs",
    ] {
        let text = std::fs::read_to_string(dir.join(file)).expect(file);
        let production = text.split("#[cfg(test)]").next().unwrap_or("");
        for call in [
            "std::fs",
            "File::open",
            "fs::read",
            "OpenOptions",
            "read_to_string",
        ] {
            assert!(
                !production.contains(call),
                "{file} reaches the file system with {call}"
            );
        }
    }
}
