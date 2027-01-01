mod common;

use std::sync::Arc;

use serde_json::{Value, json};
use seyal_core::runtime::Runtime;

fn ok(r: &Arc<Runtime>, m: &str, p: Value) -> Value {
    r.call(m, p)
        .unwrap_or_else(|e| panic!("{m}: {} {}", e.code, e.message))
}

#[test]
fn rows_carry_customer_presentation_beside_the_unchanged_fields() {
    let r = Runtime::new();
    // Presentation is opt-in on the full listing, which stays inside its size class.
    let plain = ok(&r, "actions.list", json!({}));
    assert!(plain[0]["presentation"].is_null());
    let all = ok(&r, "actions.list", json!({"presentation": true}));
    let split = all
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["id"] == "pane.split")
        .unwrap();
    assert_eq!(split["title"], "Pane: split", "existing field unchanged");
    let p = &split["presentation"];
    assert_eq!(p["title"], "Split Pane");
    assert_eq!(p["group"], "Panes");
    assert_eq!(p["visibility"], "primary");
    // An unlisted action still gets a title, group and a visibility.
    let any = all
        .as_array()
        .unwrap()
        .iter()
        .filter(|a| a["presentation"]["visibility"] == "advanced")
        .count();
    assert!(any > 0);
    for a in all.as_array().unwrap() {
        assert!(
            a["presentation"]["title"]
                .as_str()
                .is_some_and(|t| !t.is_empty())
        );
    }
}

#[test]
fn platform_specific_power_action_is_not_primary_off_macos() {
    let r = Runtime::new();
    let all = ok(&r, "actions.list", json!({"presentation":true}));
    let row = all
        .as_array()
        .unwrap()
        .iter()
        .find(|action| action["id"] == "power.keep_awake")
        .expect("catalogued platform power action");
    if cfg!(target_os = "macos") {
        assert_ne!(row["presentation"]["visibility"], "automation");
    } else {
        assert_eq!(row["presentation"]["visibility"], "automation");
        let primary = ok(
            &r,
            "actions.search",
            json!({"query":"keep awake","visibility":["primary"],"limit":100}),
        );
        assert!(
            !primary["results"]
                .as_array()
                .unwrap()
                .iter()
                .any(|item| item["id"] == "power.keep_awake")
        );
    }
}

#[test]
fn search_ranks_word_starts_first_and_filters_by_visibility() {
    let r = Runtime::new();
    let s = ok(&r, "actions.search", json!({"query": "tab cre"}));
    assert_eq!(s["results"][0]["id"], "tab.create", "{s}");
    let s = ok(&r, "actions.search", json!({"query": "close pane"}));
    assert_eq!(s["results"][0]["presentation"]["title"], "Close Pane");
    // A prefix of the shown title beats scattered letters elsewhere.
    let s = ok(&r, "actions.search", json!({"query": "split"}));
    assert_eq!(s["results"][0]["presentation"]["title"], "Split Pane");
    // Empty query lists the palette's primary actions, in catalogue order, first.
    let primary = ok(
        &r,
        "actions.search",
        json!({"visibility": ["primary"], "limit": 100}),
    );
    assert!(
        primary["results"]
            .as_array()
            .unwrap()
            .iter()
            .all(|x| x["presentation"]["visibility"] == "primary")
    );
    assert!(primary["matches"].as_u64().unwrap() >= 40);
    let both = ok(
        &r,
        "actions.search",
        json!({"visibility": ["primary", "advanced"], "limit": 100}),
    );
    assert!(both["matches"].as_u64() > primary["matches"].as_u64());
    assert!(
        both["results"]
            .as_array()
            .unwrap()
            .iter()
            .all(|x| x["presentation"]["visibility"] != "automation")
    );
}

#[test]
fn catalogue_search_promotes_title_words_before_paging() {
    let r = Runtime::new();
    let search = |offset| {
        ok(
            &r,
            "actions.search",
            json!({"query":"e", "visibility":["primary","advanced"], "catalogued":true,
                "limit":2, "offset":offset, "brief":true}),
        )
    };
    let page = search(0);
    let next = search(2);
    assert_eq!(page["results"][0]["id"], "pane.terminate");
    assert_eq!(page["results"][1]["id"], "privacy.export");
    assert_eq!(
        next["results"][0]["id"], "core.stop",
        "the title word End puts Quit Seyal and End All Shells above substring and alias matches"
    );
    assert_eq!(next["results"][1]["id"], "edit.redo");
}

#[test]
fn unavailable_rows_carry_a_machine_readable_code() {
    let r = Runtime::new();
    let z = ok(&r, "actions.search", json!({"query": "zoom pane"}));
    let zoom = z["results"]
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["id"] == "pane.zoom")
        .unwrap();
    assert_eq!(zoom["available"], false);
    assert_eq!(zoom["unavailable_code"], "needs_context");
    assert_eq!(zoom["unavailable_detail"], "pane");
    let reopen = ok(&r, "actions.search", json!({"query": "reopen closed pane"}));
    let row = &reopen["results"][0];
    assert_eq!(row["id"], "pane.reopen");
    assert_eq!(row["available"], false);
    assert_eq!(row["unavailable_code"], "nothing_to_reopen");
    let one_tab = ok(
        &r,
        "actions.search",
        json!({"query": "close other tabs", "context": {"tab": "t1"}}),
    );
    assert_eq!(one_tab["results"][0]["id"], "tab.close_others");
    assert_eq!(one_tab["results"][0]["unavailable_code"], "only_one_tab");
    let scoped = ok(
        &r,
        "actions.search",
        json!({"query": "split pane", "scopes": ["read"], "context": {"pane": "p1"}}),
    );
    assert_eq!(scoped["results"][0]["unavailable_code"], "needs_scope");
    // Available rows say nothing.
    let ready = ok(
        &r,
        "actions.search",
        json!({"query": "new tab", "scopes": ["control"], "context": {"workspace": "w1"}}),
    );
    assert_eq!(
        ready["results"][0]["available"], true,
        "{}",
        ready["results"][0]
    );
    assert!(ready["results"][0]["unavailable_code"].is_null());
}

#[test]
fn shortcuts_follow_the_live_key_table() {
    let r = Runtime::new();
    ok(
        &r,
        "keys.bind",
        json!({"chord": "ctrl+alt+j", "action": "tab.create"}),
    );
    let s = ok(&r, "actions.search", json!({"query": "new tab"}));
    let row = &s["results"][0];
    assert_eq!(row["id"], "tab.create");
    let chords: Vec<_> = row["shortcuts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["chord"].as_str().unwrap().to_owned())
        .collect();
    assert!(chords.contains(&"ctrl+alt+j".to_owned()), "{chords:?}");
}

#[test]
fn the_listing_pages_and_the_presentation_adds_little() {
    let r = Runtime::new();
    let plain = ok(&r, "actions.list", json!({}));
    let total = plain.as_array().unwrap().len();
    let first = ok(&r, "actions.list", json!({"offset": 0, "limit": 100}));
    let last = ok(
        &r,
        "actions.list",
        json!({"offset": total - 5, "limit": 100}),
    );
    assert_eq!(first.as_array().unwrap().len(), 100);
    assert_eq!(
        last.as_array().unwrap().len(),
        5,
        "a short page is the last"
    );
    assert_eq!(first[0]["id"], plain[0]["id"]);
    // With presentation a row never repeats a description that equals its own.
    let with = ok(&r, "actions.list", json!({"presentation": true}));
    for row in with.as_array().unwrap() {
        if let Some(d) = row["presentation"]["description"].as_str() {
            assert_ne!(d, row["description"], "{}", row["id"]);
        }
    }
}

#[test]
fn availability_follows_the_context_not_the_active_workspace() {
    let r = Runtime::new();
    // The active workspace has one tab; a second workspace has two.
    let one = ok(&r, "workspace.create", json!({"name": "One"}));
    let ws1 = one["workspace"].as_str().unwrap().to_owned();
    ok(
        &r,
        "tab.create",
        json!({"workspace": ws1, "name": "only", "argv": ["/bin/sh", "-c", "sleep 30"]}),
    );
    let second = ok(&r, "workspace.create", json!({"name": "Two"}));
    let ws2 = second["workspace"].as_str().unwrap().to_owned();
    ok(&r, "workspace.activate", json!({"workspace": ws2}));
    for name in ["a", "b"] {
        ok(
            &r,
            "tab.create",
            json!({"workspace": ws2, "name": name, "argv": ["/bin/sh", "-c", "sleep 30"]}),
        );
    }
    let layout = ok(&r, "layout.get", json!({}));
    let model = &layout["model"];
    let two = model["workspaces"]
        .as_array()
        .unwrap()
        .iter()
        .find(|w| w["id"] == ws2.as_str())
        .unwrap();
    let tabs: Vec<_> = two["tabs"].as_array().unwrap().iter().collect();
    assert!(tabs.len() >= 2, "{two}");
    let tab = tabs[1]["id"].as_str().unwrap().to_owned();
    // Make another workspace the active one.
    let active_id = model["workspaces"][model["active_workspace"].as_u64().unwrap() as usize]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    if active_id == ws2 {
        ok(&r, "workspace.activate", json!({"workspace": ws1}));
    }
    // The active workspace really is the one with a single tab.
    let now = ok(&r, "layout.get", json!({}));
    let model = &now["model"];
    let active = &model["workspaces"][model["active_workspace"].as_u64().unwrap() as usize];
    assert_eq!(active["tabs"].as_array().unwrap().len(), 1, "{active}");
    let found = ok(
        &r,
        "actions.search",
        json!({"query": "close other tabs", "context": {"tab": tab}}),
    );
    let row = &found["results"][0];
    assert_eq!(row["id"], "tab.close_others");
    assert_eq!(
        row["available"], true,
        "the tab's own workspace has two tabs: {row}"
    );
    // And the same action really runs for that tab.
    ok(&r, "tab.close_others", json!({"tab": tab, "confirm": true}));
}

#[test]
fn a_bad_visibility_is_an_error_not_an_empty_list() {
    let r = Runtime::new();
    let e = r
        .call(
            "actions.search",
            json!({"query": "x", "visibility": ["bogus"]}),
        )
        .unwrap_err();
    assert_eq!(e.code, "invalid_params");
}

#[test]
fn arguments_name_what_they_refer_to_per_action() {
    let r = Runtime::new();
    let all = ok(&r, "actions.list", json!({}));
    let kind = |action: &str, arg: &str| -> Value {
        all.as_array()
            .unwrap()
            .iter()
            .find(|a| a["id"] == action)
            .and_then(|a| a["args"].as_array())
            .and_then(|args| args.iter().find(|x| x["name"] == arg))
            .unwrap_or_else(|| panic!("{action} has no {arg}"))["kind"]
            .clone()
    };
    // The new name of an agent is text, the agent being renamed is a picker.
    assert!(kind("agent.rename", "to").is_null());
    assert_eq!(kind("agent.rename", "agent"), "agent");
    assert_eq!(kind("agent.handover", "to"), "agent");
    assert_eq!(kind("agent.handover", "from"), "agent");
    assert_eq!(kind("pane.split", "cwd"), "folder");
}

/// A person starts `claude` or `codex` in a shell pane and Seyal recognises it, so the agent to
/// agent orchestration actions are for the CLI, MCP and protocol, not the default palette list.
/// Presentation only: the registry still lists and runs them. Starting an agent by hand is an
/// everyday task (#145), so Start Agent is in the default list.
#[test]
fn agent_orchestration_is_out_of_the_default_palette_but_still_in_the_registry() {
    const ORCHESTRATION: [&str; 9] = [
        "agent.start_preset",
        "agent.handover",
        "agent.delegate",
        "agent.mail_send",
        "agent.mail_grant",
        "agent.wait",
        "agent.presets",
        "agent.handovers",
        "agent.result",
    ];
    let r = Runtime::new();
    let plain = ok(&r, "actions.list", json!({}));
    let all = ok(&r, "actions.list", json!({"presentation": true}));
    let primary = ok(
        &r,
        "actions.search",
        json!({"query": "", "visibility": ["primary"], "limit": 100}),
    );
    for id in ORCHESTRATION {
        assert!(
            plain.as_array().unwrap().iter().any(|a| a["id"] == id),
            "{id} stays in the registry"
        );
        let row = all
            .as_array()
            .unwrap()
            .iter()
            .find(|a| a["id"] == id)
            .unwrap_or_else(|| panic!("{id} listed with presentation"));
        assert_ne!(row["presentation"]["visibility"], "primary", "{id}");
        assert!(
            !primary["results"]
                .as_array()
                .unwrap()
                .iter()
                .any(|a| a["id"] == id),
            "{id} is not in the default palette list"
        );
    }
    // Handing over is advanced, not hidden from the palette.
    let handover = all
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["id"] == "agent.handover")
        .unwrap();
    assert_eq!(handover["presentation"]["visibility"], "advanced");
    // What a person does by hand with an agent stays in the default list.
    for id in [
        "agent.start",
        "agent.close",
        "agent.interrupt",
        "attention.jump",
    ] {
        let row = all
            .as_array()
            .unwrap()
            .iter()
            .find(|a| a["id"] == id)
            .unwrap();
        assert_eq!(row["presentation"]["visibility"], "primary", "{id}");
    }
    // Callers can still run them.
    ok(&r, "agent.presets", json!({}));
}

#[test]
fn a_word_search_does_not_return_actions_whose_only_hit_is_in_loose_text() {
    let r = Runtime::new();
    let s = ok(
        &r,
        "actions.search",
        json!({"query": "settings", "limit": 50}),
    );
    let titles: Vec<String> = s["results"]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| a["presentation"]["title"].as_str().unwrap_or("").to_owned())
        .collect();
    assert!(!titles.iter().any(|t| t == "Close Tab"), "{titles:?}");
    assert!(
        titles.iter().any(|t| t.starts_with("Reset Settings")),
        "{titles:?}"
    );
}

/// The everyday tasks, asked in plain words rather than action names, with the palette's default
/// filter (primary commands only): each must put an action that does it among the first few
/// results (#145). Starting an agent is advanced by policy, so it has its own test below.
#[test]
fn plain_words_find_the_everyday_tasks() {
    let r = Runtime::new();
    let cases: &[(&str, &[&str])] = &[
        ("split", &["pane.split"]),
        ("divide pane", &["pane.split"]),
        ("rename", &["tab.rename", "pane.title", "workspace.rename"]),
        ("find", &["session.find", "session.search"]),
        ("search", &["session.search", "session.find"]),
        ("ssh", &["connections.show"]),
        ("connection", &["connections.show"]),
        ("remote", &["connections.show"]),
        ("settings", &["settings.set", "settings.reset"]),
        ("preferences", &["settings.set", "settings.reset"]),
    ];
    let mut misses = Vec::new();
    for (query, wanted) in cases {
        let s = ok(
            &r,
            "actions.search",
            json!({"query": query, "limit": 8, "visibility": ["primary"]}),
        );
        let ids: Vec<&str> = s["results"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|x| x["id"].as_str())
            .take(5)
            .collect();
        if !wanted.iter().any(|w| ids.contains(w)) {
            misses.push(format!(
                "{query:?} should reach one of {wanted:?}; got {ids:?}"
            ));
        }
    }
    assert!(misses.is_empty(), "{}", misses.join("\n"));
}

#[test]
fn p08c_recovery_words_put_the_matching_command_first() {
    let r = Runtime::new();
    for catalogued in [false, true] {
        let reply = ok(
            &r,
            "actions.search",
            json!({"query":"undo", "limit":3, "catalogued":catalogued, "visibility":["primary"]}),
        );
        let ids: Vec<_> = reply["results"]
            .as_array()
            .unwrap()
            .iter()
            .map(|row| row["id"].as_str().unwrap())
            .collect();
        assert_eq!(ids, ["edit.undo", "closed.reopen_last", "closed.list"]);
    }
    // "Undo close" ran a direct reopen in 1.0.0. A general recovery search offers the list.
    for (query, expected) in [
        ("recover", "closed.list"),
        ("undo close", "closed.reopen_last"),
    ] {
        let reply = ok(
            &r,
            "actions.search",
            json!({"query": query, "limit": 8, "visibility": ["primary"]}),
        );
        assert_eq!(reply["results"][0]["id"], expected, "{query}");
    }
}

/// Start Agent is a primary command, so its plain words find it with the palette's default
/// filter, without Tab first (#145).
#[test]
fn plain_words_find_start_agent_without_advanced_commands() {
    let r = Runtime::new();
    for query in ["launch agent", "ai", "coding agent"] {
        let s = ok(
            &r,
            "actions.search",
            json!({"query": query, "limit": 8, "visibility": ["primary"]}),
        );
        let ids: Vec<&str> = s["results"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|x| x["id"].as_str())
            .take(5)
            .collect();
        assert!(ids.contains(&"agent.start"), "{query:?} got {ids:?}");
        if query == "launch agent" {
            assert_eq!(ids.first(), Some(&"agent.start"), "{query:?} got {ids:?}");
        }
    }
}

const INVENTORY: &str = include_str!("../../../docs/design/palette-and-decisions.md");

/// `| Title | Group | Aliases | Shortcut | \`id\` |` rows of the inventory's palette table.
fn inventory_palette_rows() -> Vec<(String, String)> {
    let table = INVENTORY
        .split("## Palette entries")
        .nth(1)
        .and_then(|rest| rest.split("\n## ").next())
        .expect("the inventory has a Palette entries section");
    table
        .lines()
        .filter_map(|line| {
            let cells: Vec<&str> = line.trim().trim_matches('|').split(" | ").collect();
            let id = cells.last()?.trim().strip_prefix('`')?.strip_suffix('`')?;
            Some((cells[0].trim().to_owned(), id.to_owned()))
        })
        .collect()
}

/// The written palette inventory (#145) cannot drift from the catalogue: every primary command
/// (and each of its variants) is listed with its title, and every listed row is a primary command
/// with that title.
#[test]
fn the_palette_inventory_lists_exactly_the_primary_commands_by_title() {
    let r = Runtime::new();
    let all = ok(&r, "actions.list", json!({"presentation": true}));
    let mut want: Vec<(String, String)> = Vec::new();
    for a in all.as_array().unwrap() {
        let p = &a["presentation"];
        if p["visibility"] != "primary" || a["plugin"].is_string() {
            continue;
        }
        let id = a["id"].as_str().unwrap();
        want.push((p["title"].as_str().unwrap().to_owned(), id.to_owned()));
        for v in p["variants"].as_array().into_iter().flatten() {
            let title = v["title"].as_str().unwrap();
            want.push((title.to_owned(), format!("{id}#{title}")));
        }
    }
    let mut got = inventory_palette_rows();
    if !cfg!(target_os = "macos") {
        let supported = |(_, id): &(String, String)| !id.starts_with("power.keep_awake");
        want.retain(supported);
        got.retain(supported);
    }
    want.sort();
    got.sort();
    let missing: Vec<_> = want.iter().filter(|w| !got.contains(w)).collect();
    let extra: Vec<_> = got.iter().filter(|g| !want.contains(g)).collect();
    assert!(
        missing.is_empty() && extra.is_empty(),
        "docs/design/palette-and-decisions.md is out of date.\nmissing: {missing:?}\nnot primary or renamed: {extra:?}"
    );
}

#[test]
fn commands_that_moved_into_settings_name_their_home() {
    let r = Runtime::new();
    let all = ok(&r, "actions.list", json!({"presentation": true}));
    let home = |id: &str| {
        all.as_array()
            .unwrap()
            .iter()
            .find(|a| a["id"] == id)
            .and_then(|a| {
                a["presentation"]["settings_home"]
                    .as_str()
                    .map(str::to_owned)
            })
    };
    for (id, want) in [
        ("keys.preset", "shortcuts:Shortcut style"),
        ("keys.reset", "shortcuts:Shortcut style"),
        ("keys.unbind", "shortcuts:Bindings"),
        ("history.clear", "privacy:Your data"),
        ("privacy.export", "privacy:Your data"),
        ("privacy.delete", "privacy:Your data"),
        ("hooks.install", "agents:Agent status"),
        ("hooks.uninstall", "agents:Agent status"),
        ("layout.scheme.set", "workspaces:Splits"),
    ] {
        assert_eq!(home(id).as_deref(), Some(want), "{id}");
    }
    // Every home names a page the settings registry has.
    let sections: Vec<String> = ok(
        &r,
        "settings.list",
        json!({"presentation": true, "limit": 400}),
    )
    .as_array()
    .unwrap()
    .iter()
    .filter_map(|s| s["presentation"]["section"].as_str().map(str::to_owned))
    .collect();
    for a in all.as_array().unwrap() {
        if let Some(h) = a["presentation"]["settings_home"].as_str() {
            let (section, _) = h.split_once(':').unwrap();
            assert!(sections.iter().any(|s| s == section), "{h}");
        }
    }
    // An ordinary command has none.
    assert_eq!(home("pane.split"), None);
}

/// The menu of a host row, as the current caller sees it.
fn host_menu(r: &Arc<Runtime>) -> Vec<Value> {
    ok(r, "actions.search", json!({"row": "host"}))["results"]
        .as_array()
        .unwrap()
        .clone()
}

#[test]
fn a_host_row_menu_lists_the_host_actions_in_order() {
    let r = Runtime::new();
    let rows = host_menu(&r);
    let got: Vec<(&str, &str)> = rows
        .iter()
        .map(|x| {
            assert_eq!(x["row"]["param"], "host_id", "{x}");
            (
                x["row"]["title"].as_str().unwrap(),
                x["id"].as_str().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        got,
        [
            ("New Tab", "remote.open_session"),
            ("Split Right", "remote.open_session"),
            ("Forwards…", "connections.show"),
            ("Upload File…", "host.copy_to"),
            ("Download File…", "host.copy_from"),
            ("Add to Favorites", "host.edit"),
            ("Host Details", "connections.show"),
            ("Install Key…", "host.install_key"),
            ("Activity", "connections.show"),
            ("Agent Access", "connections.show"),
            ("Test Connection", "host.check"),
            ("Disconnect Host", "host.disconnect"),
            ("Remove Host", "host.remove"),
        ]
    );
    assert_eq!(
        rows[1]["row"]["preset"],
        json!({"placement": "split", "dir": "right"})
    );
    assert_eq!(rows[5]["row"]["preset"], json!({"favorite": true}));
    assert_eq!(rows[12]["row"]["destructive"], true);
    // Without a host in the context, an action that needs one is not offered as runnable.
    let s = ok(&r, "actions.search", json!({"query": "remove host"}));
    let row = s["results"]
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["id"] == "host.remove")
        .unwrap();
    assert_eq!(row["available"], false);
    assert_eq!(row["unavailable_reason"], "choose a host");
}

#[test]
fn a_host_limited_grant_sees_only_what_it_may_run() {
    let r = Runtime::new();
    let mut caller = seyal_core::access::Caller::full();
    caller.hosts = Some(vec!["h1".into()]);
    let rows = seyal_core::access::with_caller(Some(caller.clone()), || host_menu(&r));
    assert_eq!(rows.len(), 13);
    let mut denied = vec![];
    for row in rows {
        let id = row["id"].as_str().unwrap();
        // The panes `remote.open_session` and `host.install_key` also open are ones this
        // grant does not hold, and `connections.show` names no target at all.
        let mut p = json!({"host_id": "h1"});
        if id == "remote.open_session" {
            p["pane"] = json!("p1");
        }
        let allowed = r.gate(&caller, id, &p).is_ok();
        let refused = row["unavailable_code"] == "outside_targets";
        assert_eq!(refused, !allowed, "{id}: {row}");
        if refused {
            denied.push(row["row"]["title"].as_str().unwrap().to_owned());
        }
    }
    assert_eq!(
        denied,
        [
            "New Tab",
            "Split Right",
            "Forwards…",
            "Host Details",
            "Install Key…",
            "Activity",
            "Agent Access"
        ]
    );
}

#[test]
fn former_palette_commands_answer_under_their_old_names_with_destinations() {
    let r = Runtime::new();
    for (id, title, destination) in [
        (
            "layout.scheme.set",
            "Choose Split Style",
            "Settings › Workspaces",
        ),
        (
            "keys.preset",
            "Keyboard Shortcut Style",
            "Settings › Shortcuts",
        ),
        (
            "keys.reset",
            "Reset Keyboard Shortcuts",
            "Settings › Shortcuts",
        ),
        ("privacy.delete", "Delete Stored Data", "Settings › Privacy"),
    ] {
        let response = ok(
            &r,
            "actions.search",
            json!({"query": title, "visibility": ["primary", "advanced"], "catalogued": true}),
        );
        let found = response["results"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["id"] == id)
            .unwrap_or_else(|| panic!("{id} no longer answers {title:?}"));
        assert_eq!(found["presentation"]["visibility"], "advanced", "{id}");
        assert!(
            found["presentation"]["palette_destination"]
                .as_str()
                .unwrap_or_default()
                .contains(destination),
            "{id}: {found}"
        );
        assert!(
            found["args"].is_array(),
            "the original action schema survives"
        );
    }
}

#[test]
fn every_shipped_catalogue_command_and_variant_has_one_checked_palette_verdict() {
    const CATALOGUE: &str = include_str!("../src/action_catalogue.toml");
    let parsed: toml::Table = toml::from_str(CATALOGUE).unwrap();
    let table = INVENTORY
        .split_once("## Palette verdicts")
        .unwrap()
        .1
        .split_once("## Decision surfaces")
        .unwrap()
        .0;
    let mut inventory = std::collections::BTreeMap::new();
    for line in table.lines().filter(|line| line.ends_with("` |")) {
        let cells: Vec<_> = line
            .trim()
            .trim_matches('|')
            .split(" | ")
            .map(str::trim)
            .collect();
        let [title, verdict, placement, destination, key] = cells.as_slice() else {
            panic!("bad inventory row: {line}");
        };
        assert!(
            inventory
                .insert(
                    key.trim_matches('`'),
                    (*title, *verdict, *placement, *destination)
                )
                .is_none(),
            "duplicate verdict for {key}"
        );
    }
    assert_eq!(
        inventory.len(),
        219,
        "review the palette when the shipping count changes"
    );
    let r = Runtime::new();
    let all = ok(&r, "actions.list", json!({"presentation": true}));
    for (id, data) in parsed {
        let action = all
            .as_array()
            .unwrap()
            .iter()
            .find(|a| a["id"] == id)
            .unwrap();
        let presentation = &action["presentation"];
        let destination = data
            .get("palette_destination")
            .and_then(toml::Value::as_str);
        assert_eq!(
            presentation["palette_destination"].as_str(),
            destination,
            "{id}"
        );
        let placement = match (
            destination,
            data.get("visibility").and_then(toml::Value::as_str),
        ) {
            (Some(_), Some("advanced")) => "Search notice",
            (None, Some("primary")) => "Default",
            (None, Some("advanced")) => "Search",
            (None, Some("automation")) => "Hidden",
            _ => panic!("invalid palette placement for {id}"),
        };
        let mut rows = vec![(id.clone(), presentation["title"].as_str().unwrap())];
        for variant in presentation["variants"].as_array().into_iter().flatten() {
            let title = variant["title"].as_str().unwrap();
            rows.push((format!("{id}#{title}"), title));
        }
        for (key, title) in rows {
            let expected = inventory
                .remove(key.as_str())
                .unwrap_or_else(|| panic!("missing verdict for {key}"));
            assert_eq!(
                (expected.0, expected.2, expected.3),
                (title, placement, destination.unwrap_or("—")),
                "{key}"
            );
            match placement {
                "Default" | "Search" => {
                    assert!(
                        matches!(expected.1, "Keep" | "Make easy")
                            || expected.1.starts_with("Stays until P"),
                        "{key}"
                    )
                }
                "Hidden" => assert_eq!(expected.1, "Agent-only", "{key}"),
                _ => assert!(
                    matches!(
                        expected.1,
                        "Settings or menu" | "Agent-only" | "Merge or cut"
                    ),
                    "{key}"
                ),
            }
        }
    }
    assert!(inventory.is_empty(), "stale verdicts: {inventory:?}");
}

#[test]
fn theme_preview_undo_keeps_its_cli_mcp_and_scoped_agent_contract() {
    use seyal_core::access::{Caller, with_caller};
    let r = Runtime::new();
    let cli = std::process::Command::new(env!("CARGO_BIN_EXE_seyalctl"))
        .args(["--standalone", "--json", "theme.revert", "{}"])
        .output()
        .unwrap();
    assert!(cli.status.success(), "{cli:?}");
    let reply: Value = serde_json::from_slice(&cli.stdout).unwrap();
    assert_eq!(reply["reverted"], false);
    ok(
        &r,
        "settings.set",
        json!({"key": "mcp.profile", "value": "full"}),
    );
    let mut call = |method: &str, params| r.call(method, params).map_err(|err| err.message);
    let listed = seyal_core::mcp::handle(
        &json!({"jsonrpc":"2.0","id":1,"method":"tools/list"}),
        &mut call,
    )
    .unwrap();
    assert!(
        listed["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .any(|tool| tool["name"] == "seyal_theme_revert")
    );
    let response = seyal_core::mcp::handle(
        &json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"seyal_theme_revert","arguments":{}}}),
        &mut call,
    ).unwrap();
    assert_eq!(response["result"]["isError"], false, "{response}");

    let mut agent = Caller::full();
    agent.scopes = vec!["control".into()];
    agent.actions = Some(vec!["theme.revert".into()]);
    let reply = with_caller(Some(agent), || ok(&r, "theme.revert", json!({})));
    assert_eq!(reply["reverted"], false);
}
