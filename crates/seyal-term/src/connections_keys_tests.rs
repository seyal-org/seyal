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
fn the_reply_becomes_rows_with_names_kinds_and_states() {
    let list = parse_list(&reply());
    assert_eq!(list.dir, "/home/me/.ssh");
    let names: Vec<_> = list.keys.iter().map(|k| k.name.as_str()).collect();
    assert_eq!(names, ["id_ed25519", "work_rsa", "odd"]);
    let kinds: Vec<_> = list.keys.iter().map(|k| k.kind.as_str()).collect();
    assert_eq!(kinds, ["ed25519", "rsa 4096", "unknown type"]);
    let states: Vec<_> = list.keys.iter().map(state_word).collect();
    assert_eq!(states, ["Loaded", "No passphrase", "Not loaded"]);
    assert_eq!(
        used_by(&list.keys[0]),
        "Used by 2 hosts \u{b7} has a passphrase"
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
