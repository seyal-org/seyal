use super::*;
use crate::app::Overlay;
use crate::app::connections::Target;
use winit::keyboard::{Key, NamedKey};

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

fn temp_dir(name: &str) -> String {
    let dir = crate::test_support::root().join(format!("seyal-keys-{name}-{}", std::process::id()));
    let _ = crate::test_support::remove_own(&dir);
    std::fs::create_dir_all(&dir).expect("temp dir");
    dir.to_string_lossy().into_owned()
}

/// An app with one pane focused and the key folder pointed at an empty private directory.
fn app(name: &str) -> (App, String) {
    let mut app = App::with_runtime(None, super::super::Runtime::new());
    let workspace = app.call("workspace.create", json!({"name":"Keys test"}))["workspace"]
        .as_str()
        .expect("workspace")
        .to_owned();
    let tab = app.call(
        "tab.create",
        json!({"workspace":workspace,"name":"anchor","argv":["/bin/cat"]}),
    );
    app.focused = tab["pane"].as_str().expect("focused pane").to_owned();
    app.reduced_motion = true;
    app.viewport_size = (1180, 740);
    let dir = temp_dir(name);
    app.call(
        "settings.set",
        json!({"key":"remote.ssh_key_dir","value":dir}),
    );
    (app, dir)
}

#[test]
fn the_reply_becomes_two_line_rows() {
    let list = parse_list(&reply());
    assert_eq!(list.dir, "/home/me/.ssh");
    let names: Vec<_> = list.keys.iter().map(|k| k.name.as_str()).collect();
    assert_eq!(names, ["id_ed25519", "work_rsa", "odd"]);
    let kinds: Vec<_> = list.keys.iter().map(|k| k.kind.as_str()).collect();
    assert_eq!(kinds, ["ed25519", "rsa 4096", "unknown type"]);
    assert_eq!(
        list.keys[0].detail(),
        "abcdefgh\u{2026} \u{b7} in agent \u{b7} passphrase \u{b7} used by 2 hosts"
    );
    assert_eq!(
        list.keys[1].detail(),
        "short \u{b7} not loaded \u{b7} no passphrase \u{b7} not used by a saved host"
    );
    assert_eq!(
        list.keys[2].detail(),
        "unreadable \u{b7} not loaded \u{b7} passphrase unknown \u{b7} used by 1 host"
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

#[test]
fn opening_the_popover_does_not_read_keys_but_entering_the_view_does() {
    let (mut app, _dir) = app("enter");
    app.toggle_connections();
    assert_eq!(app.overlay, Overlay::Connections);
    assert!(!app.conn.keys.open);
    assert!(app.conn.keys.list.is_none(), "no sshkey.list yet");
    // The SSH Keys row is the last selectable row, and Enter on it opens the view.
    app.selected = app.connection_row_count() - 1;
    assert_eq!(app.selected_connection_target(), Some(Target::Keys));
    app.connections_key(&Key::Named(NamedKey::Enter), None);
    assert!(app.conn.keys.open);
    let list = app.conn.keys.list.as_ref().expect("read on entering");
    assert!(list.keys.is_empty(), "the private folder holds no key");
    assert_eq!(app.selected, 0);
    // Esc goes back to the host list, then closes it.
    app.connections_key(&Key::Named(NamedKey::Escape), None);
    assert!(!app.conn.keys.open);
    assert_eq!(app.overlay, Overlay::Connections);
    app.connections_key(&Key::Named(NamedKey::Escape), None);
    assert_eq!(app.overlay, Overlay::None);
    // Opening again starts from the host list.
    app.toggle_connections();
    assert!(app.conn.keys.list.is_none());
}

#[test]
fn up_and_down_move_over_the_keys_and_the_two_footer_rows() {
    let (mut app, _dir) = app("move");
    app.toggle_connections();
    app.open_keys();
    app.conn.keys.list = Some(parse_list(&reply()));
    let down = Key::Named(NamedKey::ArrowDown);
    for _ in 0..10 {
        app.connections_key(&down, None);
    }
    assert_eq!(app.selected, 4, "3 keys, Create and Back");
    assert_eq!(app.keys_selected(), Hit::Back);
    app.connections_key(&Key::Named(NamedKey::ArrowUp), None);
    assert_eq!(app.keys_selected(), Hit::Create);
    app.connections_key(&Key::Named(NamedKey::ArrowUp), None);
    assert_eq!(app.keys_selected(), Hit::Key(2));
}

#[test]
fn a_loaded_key_has_no_add_to_agent_and_a_failure_shows_inline() {
    let (mut app, _dir) = app("fail");
    app.toggle_connections();
    app.open_keys();
    app.conn.keys.list = Some(parse_list(&reply()));
    // The first key is in the agent: nothing to run.
    app.keys_run(Hit::Key(0));
    assert!(app.conn.keys.error.is_none());
    assert_eq!(app.overlay, Overlay::Connections);
    // The second is not loaded, but its file is not in the private folder: Core refuses, and
    // the view stays open with the reason.
    app.keys_run(Hit::Key(1));
    assert_eq!(app.overlay, Overlay::Connections);
    assert!(app.conn.keys.error.is_some());
    assert!(app.conn.keys.open);
}

#[test]
fn create_opens_a_pane_and_closes_the_popover() {
    let (mut app, dir) = app("create");
    app.toggle_connections();
    app.open_keys();
    let before = app.last_layout.to_string();
    app.selected = 0;
    assert_eq!(app.keys_selected(), Hit::Create);
    app.connections_key(&Key::Named(NamedKey::Enter), None);
    assert!(app.conn.keys.error.is_none(), "{:?}", app.conn.keys.error);
    assert_eq!(app.overlay, Overlay::None);
    assert_ne!(app.last_layout.to_string(), before, "a pane was added");
    let _ = crate::test_support::remove_own(std::path::Path::new(&dir));
}

#[test]
fn the_keys_view_has_accessible_rows() {
    let (mut app, _dir) = app("a11y");
    app.toggle_connections();
    app.open_keys();
    app.conn.keys.list = Some(parse_list(&reply()));
    let panel = app.accessible_connections();
    assert_eq!(panel.label, "SSH Keys");
    let names: Vec<_> = panel.rows.iter().map(|r| r.1.as_str()).collect();
    let add = |name: &str| format!("{}: {name}", super::ADD_HINT);
    assert!(names.contains(&add("work_rsa").as_str()));
    assert!(!names.contains(&add("id_ed25519").as_str()));
    assert!(names.contains(&"Create SSH Key") && names.contains(&"Back to Hosts"));
    let back = panel
        .rows
        .iter()
        .find(|r| r.1 == "Back to Hosts")
        .unwrap()
        .0;
    assert!(app.accessible_connections_click(accesskit::NodeId(back)));
    assert!(!app.conn.keys.open);
}
