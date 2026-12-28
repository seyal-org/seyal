//! Scope pills through the window, in the palette and in Quick Connect. Hosts and words come
//! from the stand-in, menus and command searches from the real catalogue; nothing opens ssh.

use super::*;
use crate::app::keyboard::KeyInput;
use std::time::{Duration, Instant};

fn words(app: &App) -> Value {
    app.rt.call("palette.scopes", json!({})).expect("words")
}

fn saved() -> Vec<Value> {
    vec![
        host("h1", "orders-db", json!({"environment_label": prod()})),
        host("h2", "orders-api-1", json!({"last_opened_ms": 9})),
        host("h3", "orders-api-2", json!({})),
        host("h4", "ssh-gw", json!({"last_opened_ms": 4})),
    ]
}

/// The palette, its host reads answered by the stand-in.
fn palette_with(stub: Stub) -> App {
    let (mut app, _) = app_with_real_tabs(1);
    app.snapshot_mode = true;
    app.animations = false;
    app.viewport_size = (1280, 720);
    app.cell = (8.0, 16.0);
    let words = words(&app);
    app.cx.quick.stub = Some(if stub.replies.contains_key("palette.scopes") {
        stub
    } else {
        stub.with("palette.scopes", words)
    });
    app.set_overlay(Overlay::Palette);
    app.reset_palette_items();
    app.settle_palette();
    app
}

fn palette() -> App {
    palette_with(hosts(&saved()))
}

fn key_of(app: &mut App, key: WinitKey, text: Option<&str>, mods: ModifiersState) {
    app.modifiers = mods;
    app.handle_key(&KeyInput {
        logical: key.clone(),
        bare: key,
        text: text.map(str::to_owned),
        repeat: false,
    });
    app.modifiers = ModifiersState::empty();
    app.settle_palette();
}

fn key(app: &mut App, k: NamedKey) {
    let text = (k == NamedKey::Space).then_some(" ");
    key_of(app, WinitKey::Named(k), text, ModifiersState::empty());
}

fn typing(app: &mut App, words: &str) {
    for c in words.chars() {
        if c == ' ' {
            key(app, NamedKey::Space);
            continue;
        }
        let text = c.to_string();
        let k = WinitKey::Character(text.as_str().into());
        key_of(app, k, Some(&text), ModifiersState::empty());
    }
}

fn pills(app: &App) -> Vec<String> {
    app.scopes.pills.tokens()
}

fn titles(app: &App) -> Vec<String> {
    app.filtered
        .iter()
        .filter_map(|r| r["title"].as_str().map(str::to_owned))
        .collect()
}

fn captions(app: &App) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for row in &app.filtered {
        let section = row["section"].as_str().unwrap_or("").to_owned();
        if !section.is_empty() && out.last() != Some(&section) {
            out.push(section);
        }
    }
    out
}

fn select(app: &mut App, title: &str) {
    app.selected = titles(app)
        .iter()
        .position(|t| t == title)
        .unwrap_or_else(|| panic!("no {title}: {:?}", titles(app)));
}

fn palette_drawn(app: &App) -> Vec<String> {
    let mut scene = UiScene::default();
    crate::app::popover::draw_overlay(app, &mut scene, 1280.0, 720.0);
    scene.texts().iter().map(|t| t.text.clone()).collect()
}

fn actions_key(app: &mut App) {
    app.palette_actions_key = "cmd+k".into();
    let k = WinitKey::Character("k".into());
    key_of(app, k, None, ModifiersState::SUPER);
}

/// Core's own menu of a host row, for the stand-in to answer with.
fn host_menu() -> Value {
    let (app, _) = app_with_real_tabs(1);
    let asked = json!({"row": "host", "context": {"host_id": "h1"}, "limit": 20});
    app.rt.call("actions.search", asked).expect("menu")
}

#[test]
fn a_lone_scope_word_and_space_makes_a_pill() {
    let mut app = palette();
    typing(&mut app, "ssh");
    assert!(pills(&app).is_empty());
    assert_eq!(titles(&app)[0], "Search SSH hosts");
    assert_eq!(app.selected, 0);
    let drawn = palette_drawn(&app);
    for words in ["4 saved", "space", "make the pill", "other matches"] {
        assert!(drawn.iter().any(|t| t == words), "{words}: {drawn:?}");
    }
    key(&mut app, NamedKey::Space);
    assert_eq!(pills(&app), ["SSH \u{203a}"]);
    assert!(app.query.is_empty(), "the word is gone");
    assert_eq!(captions(&app), ["Recent", "Saved hosts"]);
    assert_eq!(titles(&app)[0], "orders-api-1");
    let drawn = palette_drawn(&app);
    for words in [
        "SSH \u{203a}",
        "Find a host, or type an address",
        "remove pill",
        "back",
    ] {
        assert!(drawn.iter().any(|t| t == words), "{words}: {drawn:?}");
    }
    // Return on the offer row is Space.
    let mut app = palette();
    typing(&mut app, "ssh");
    key(&mut app, NamedKey::Enter);
    assert_eq!(pills(&app), ["SSH \u{203a}"]);
    // Quick Connect, the same.
    let mut app = opened_with(hosts(&saved()).with("palette.scopes", words(&palette())));
    type_in(&mut app, "ssh");
    assert_eq!(listed(&app)[..2], ["Search SSH hosts", "# Hosts"]);
    assert_eq!(
        row(&app, "Search SSH hosts").subtitle,
        "Or keep typing an address"
    );
    assert_eq!(chosen(&app), Target::Offer);
    press(
        &mut app,
        ModifiersState::empty(),
        WinitKey::Named(NamedKey::Space),
        Some(" "),
    );
    assert_eq!(pills(&app), ["SSH \u{203a}"]);
    assert!(app.cx.quick.field.is_empty());
    assert!(acts(&app).is_empty() && app.overlay == Overlay::QuickConnect);
}

#[test]
fn tab_makes_the_pill_too_and_tab_elsewhere_still_opens_choices() {
    let mut app = palette();
    typing(&mut app, "fwd");
    key(&mut app, NamedKey::Tab);
    assert_eq!(pills(&app), ["Forward \u{203a}"]);
    // Any other query: Tab opens a command's choices, as before.
    let mut app = palette();
    let tab = app.tab.clone();
    app.call("layout.template.save", json!({"name": "dev", "tab": tab}));
    typing(&mut app, "open saved layout");
    let at = app
        .filtered
        .iter()
        .position(|r| r["name"] == "layout.template.load")
        .expect("Open Saved Layout");
    app.selected = at;
    key(&mut app, NamedKey::Tab);
    assert!(app.pick.is_some() && pills(&app).is_empty());
}

#[test]
fn ssh_gw_stays_a_host_and_the_offer_is_only_the_first_row() {
    let mut app = palette();
    typing(&mut app, "ssh");
    assert_eq!(titles(&app)[..2], ["Search SSH hosts", "ssh-gw"]);
    assert_eq!(captions(&app)[0], "Hosts");
    assert!(app.filtered.len() > 2, "the commands follow");
    assert!(
        app.filtered[2].get("pill_row").is_none(),
        "{:?}",
        titles(&app)
    );
    typing(&mut app, "-gw");
    assert!(pills(&app).is_empty());
    assert!(!titles(&app).iter().any(|t| t == "Search SSH hosts"));
    key(&mut app, NamedKey::Space);
    assert!(pills(&app).is_empty(), "a longer word never becomes a pill");
    let mut app = palette();
    typing(&mut app, "sshd ");
    assert!(pills(&app).is_empty());
}

#[test]
fn typing_a_hosts_name_lists_it_and_return_follows_the_quick_connect_rule() {
    let mut app = palette_with(hosts(&[
        host("h1", "orders-db", json!({"environment_label": prod()})),
        host("h2", "backup-vault", json!({"tags": ["offsite"]})),
    ]));
    typing(&mut app, "back");
    assert_eq!(captions(&app)[0], "Hosts");
    assert_eq!(titles(&app)[0], "backup-vault");
    assert_eq!(app.selected, 0);
    // Found by a tag too; a word that names no host adds nothing.
    let mut app = palette_with(
        hosts(&[host("h2", "backup-vault", json!({"tags": ["offsite"]}))])
            .with("actions.search", host_menu()),
    );
    typing(&mut app, "offsite");
    assert!(titles(&app).iter().any(|t| t == "backup-vault"));
    key(&mut app, NamedKey::Tab);
    assert_eq!(pills(&app), ["SSH \u{203a}", "backup-vault \u{203a}"]);
    let mut app = palette();
    typing(&mut app, "split");
    assert!(
        !captions(&app).iter().any(|c| c == "Hosts"),
        "{:?}",
        titles(&app)
    );
    let mut app = palette();
    typing(&mut app, "ssh-gw");
    key(&mut app, NamedKey::Enter);
    let opened = sent(&app).iter().find(|(n, _)| n == "remote.open_session");
    assert_eq!(opened.expect("a new tab").1["placement"], "new_tab");
}

#[test]
fn disconnect_is_in_a_hosts_actions_only_while_it_is_connected() {
    for (state, listed) in [("disconnected", false), ("connected", true)] {
        let mut app = palette_with(
            hosts(&[host("h1", "orders-db", json!({"state": state}))])
                .with("actions.search", host_menu()),
        );
        typing(&mut app, "ssh ");
        select(&mut app, "orders-db");
        actions_key(&mut app);
        typing(&mut app, "disc");
        let found = titles(&app).iter().any(|t| t == "Disconnect Host");
        assert_eq!(found, listed, "{state}: {:?}", titles(&app));
    }
}

#[test]
fn typing_ssh_space_address_goes_straight_through() {
    let mut app = palette();
    typing(&mut app, "ssh deploy@10.0.4.41");
    assert_eq!(pills(&app), ["SSH \u{203a}"]);
    assert_eq!(app.query, "deploy@10.0.4.41");
    answer(&mut app, "host.read_address", address("deploy@10.0.4.41"));
    assert_eq!(
        titles(&app),
        ["Connect to deploy@10.0.4.41", "Save as Host\u{2026}"]
    );
    assert_eq!(app.selected, 0);
    // Pasted in one go.
    let mut app = palette();
    app.push_palette_query("ssh deploy@10.0.4.41");
    app.refilter_now();
    assert!(pills(&app).is_empty(), "a paste is what it says");
    assert_eq!(app.query, "ssh deploy@10.0.4.41");
}

#[test]
fn a_pasted_whole_command_is_read_not_pilled() {
    let line = "ssh -i ~/.ssh/ci -p 2222 ops@10.0.4.41";
    let mut app = palette();
    app.push_palette_query(line);
    app.refilter_now();
    assert!(pills(&app).is_empty());
    answer(
        &mut app,
        "host.read_address",
        json!({"kind": "command", "display": "ops@10.0.4.41:2222", "user": "ops",
            "host": "10.0.4.41", "port": 2222, "key_name": "ci"}),
    );
    app.settle_palette();
    assert_eq!(
        titles(&app),
        [
            "Read as user ops, host 10.0.4.41, port 2222, key ci",
            "Connect",
            "Save as Host\u{2026}"
        ]
    );
    assert_eq!(app.selected, 1);
    assert!(palette_drawn(&app).iter().any(|t| t == "port 2222"));
    key(&mut app, NamedKey::Enter);
    let open = sent(&app)
        .iter()
        .find(|(n, _)| n == "remote.open_typed")
        .expect("ran what was pasted");
    assert_eq!(open.1["text"], line);
    assert_eq!(open.1["placement"], "new_tab");
}

#[test]
fn custom_words_from_the_config_work_and_a_removed_word_does_not() {
    let custom = json!({"scopes": [{"id": "ssh", "title": "SSH", "words": ["box"]}]});
    let mut app = palette_with(hosts(&saved()).with("palette.scopes", custom));
    typing(&mut app, "ssh ");
    assert!(pills(&app).is_empty(), "the word was removed");
    for _ in 0..4 {
        key(&mut app, NamedKey::Backspace);
    }
    app.query.clear();
    typing(&mut app, "box ");
    assert_eq!(pills(&app), ["SSH \u{203a}"]);
    // A config reload asks for the words again.
    app.scopes.pills.0.clear();
    app.apply_events(json!([{"seq": 9_100, "kind": "config.reloaded", "data": {}}]));
    assert!(app.scopes.words.is_none());
}

#[test]
fn backspace_in_an_empty_field_removes_the_last_pill_and_esc_goes_back_one_step() {
    let mut app = palette_with(hosts(&saved()).with("actions.search", host_menu()));
    typing(&mut app, "ssh api");
    select(&mut app, "orders-api-1");
    key(&mut app, NamedKey::Tab);
    assert_eq!(pills(&app), ["SSH \u{203a}", "orders-api-1 \u{203a}"]);
    typing(&mut app, "s");
    key(&mut app, NamedKey::Backspace);
    assert_eq!(pills(&app).len(), 2, "Backspace first erases the filter");
    key(&mut app, NamedKey::Backspace);
    assert_eq!(pills(&app), ["SSH \u{203a}"]);
    assert_eq!(app.query, "api", "the hosts are as they were");
    select(&mut app, "orders-api-1");
    key(&mut app, NamedKey::Tab);
    key(&mut app, NamedKey::Escape);
    assert_eq!(pills(&app), ["SSH \u{203a}"]);
    key(&mut app, NamedKey::Escape);
    assert!(pills(&app).is_empty() && app.overlay == Overlay::Palette);
    key(&mut app, NamedKey::Escape);
    assert_eq!(app.overlay, Overlay::None);
    // Quick Connect: the same steps.
    let mut app = opened_with(hosts(&saved()).with("palette.scopes", words(&palette())));
    pill_in(&mut app, "ssh");
    named(&mut app, NamedKey::Backspace);
    assert!(pills(&app).is_empty() && app.overlay == Overlay::QuickConnect);
    pill_in(&mut app, "ssh");
    named(&mut app, NamedKey::Escape);
    assert!(pills(&app).is_empty() && app.overlay == Overlay::QuickConnect);
    named(&mut app, NamedKey::Escape);
    assert_eq!(app.overlay, Overlay::None);
}

#[test]
fn the_filter_counts_n_of_m_hosts() {
    let mut app = palette();
    typing(&mut app, "ssh api");
    assert_eq!(captions(&app), ["2 of 4 hosts"]);
    assert_eq!(titles(&app), ["orders-api-1", "orders-api-2"]);
    let drawn = palette_drawn(&app);
    for words in ["connect", "new tab", "actions", "Connect \u{23ce}"] {
        assert!(drawn.iter().any(|t| t == words), "{words}: {drawn:?}");
    }
    typing(&mut app, "-1");
    assert_eq!(captions(&app), ["1 of 4 hosts"]);
    // By address too.
    for _ in 0..5 {
        key(&mut app, NamedKey::Backspace);
    }
    typing(&mut app, "orders-db.example");
    assert_eq!(titles(&app), ["orders-db"]);
}

#[test]
fn nothing_matches_offers_connect_and_search_everything() {
    let mut app = palette();
    typing(&mut app, "ssh gpu9");
    assert_eq!(
        titles(&app),
        [
            "No saved host matches.",
            "Connect to gpu9",
            "Search everything for \u{201c}gpu9\u{201d}"
        ]
    );
    assert_eq!(app.selected, 1, "the line is not a row to rest on");
    select(&mut app, "Search everything for \u{201c}gpu9\u{201d}");
    key(&mut app, NamedKey::Enter);
    assert!(pills(&app).is_empty() && app.overlay == Overlay::Palette);
    assert_eq!(app.query, "gpu9");
    let mut app = palette();
    typing(&mut app, "ssh gpu9");
    key(&mut app, NamedKey::Enter);
    let open = sent(&app)
        .iter()
        .find(|(n, _)| n == "remote.open_typed")
        .expect("connect");
    assert_eq!(open.1["text"], "gpu9");
    // Quick Connect with matches also offers the word itself.
    let mut app = opened_with(hosts(&saved()).with("palette.scopes", words(&palette())));
    pill_in(&mut app, "ssh");
    type_in(&mut app, "api");
    assert_eq!(
        listed(&app),
        [
            "# SSH hosts",
            "orders-api-1",
            "orders-api-2",
            "Connect to \u{201c}api\u{201d}"
        ]
    );
    assert_eq!(
        row(&app, "Connect to \u{201c}api\u{201d}").subtitle,
        "If ssh knows that name"
    );
}

#[test]
fn commands_about_ssh_are_found_inside_the_pill() {
    let (plain, _) = app_with_real_tabs(1);
    let search = |word: &str| {
        let asked = json!({"query": word, "visibility": ["primary", "advanced", "automation"],
            "catalogued": true, "limit": 30});
        plain.rt.call("actions.search", asked).expect("search")
    };
    let mut app = palette_with(hosts(&saved()).with("actions.search", search("keys")));
    typing(&mut app, "ssh keys");
    assert_eq!(
        titles(&app),
        [
            "No host called \u{201c}keys\u{201d}.",
            "SSH Keys\u{2026}",
            "Create SSH Key\u{2026}"
        ]
    );
    assert_eq!(captions(&app), ["SSH commands"]);
    let drawn = palette_drawn(&app);
    for words in ["Your keys, and who uses them", "Opens ssh-keygen in a pane"] {
        assert!(drawn.iter().any(|t| t == words), "{words}: {drawn:?}");
    }
    key(&mut app, NamedKey::Enter);
    let shown = sent(&app).iter().find(|(n, _)| n == "connections.show");
    assert_eq!(shown.unwrap().1, json!({"view": "manage", "page": "keys"}));
    let mut app = palette_with(hosts(&saved()).with("actions.search", search("gpu9")));
    typing(&mut app, "ssh gpu9");
    assert!(!captions(&app).iter().any(|c| c == "SSH commands"));
}

#[test]
fn tab_on_a_host_lists_its_actions_and_n_more() {
    let mut app = palette_with(hosts(&saved()).with("actions.search", host_menu()));
    panes_on(&mut app, "h1", "orders-db", &["p1"]);
    typing(&mut app, "ssh ");
    assert_eq!(captions(&app)[0], "Open now");
    select(&mut app, "orders-db");
    actions_key(&mut app);
    assert_eq!(pills(&app), ["SSH \u{203a}", "orders-db \u{203a}"]);
    assert_eq!(
        titles(&app),
        [
            "Go to Pane",
            "New Tab",
            "Split Right",
            "Forwards\u{2026}",
            "Upload File\u{2026}",
            "Host Details",
            "7 more"
        ]
    );
    assert!(palette_drawn(&app).iter().any(|t| t == "back to hosts"));
    select(&mut app, "7 more");
    key(&mut app, NamedKey::Enter);
    assert_eq!(app.filtered.len(), 13);
    assert!(titles(&app).iter().any(|t| t == "Remove Host"));
    typing(&mut app, "split");
    assert_eq!(titles(&app), ["Split Right"]);
}

#[test]
fn cmd_return_and_alt_return_work_in_the_palette_for_hosts_only() {
    for (mods, placement) in [(primary_mod(), "new_tab"), (ModifiersState::ALT, "split")] {
        let mut app = palette();
        panes_on(&mut app, "h1", "orders-db", &["p1"]);
        typing(&mut app, "ssh ");
        select(&mut app, "orders-db");
        key_of(&mut app, WinitKey::Named(NamedKey::Enter), None, mods);
        let open = sent(&app)
            .iter()
            .find(|(n, _)| n == "remote.open_session")
            .expect("opened a new pane though one is open");
        assert_eq!(open.1["placement"], placement);
        assert_eq!(app.overlay, Overlay::None);
    }
    // Return goes to the pane that is there.
    let mut app = palette();
    panes_on(&mut app, "h1", "orders-db", &["p1"]);
    typing(&mut app, "ssh ");
    select(&mut app, "orders-db");
    key(&mut app, NamedKey::Enter);
    assert!(sent(&app).contains(&("pane.focus".into(), json!({"pane": "p1"}))));
    // On a command the chord does nothing, as before.
    let mut app = palette();
    typing(&mut app, "split pane");
    let chord = WinitKey::Named(NamedKey::Enter);
    key_of(&mut app, chord, None, primary_mod());
    assert_eq!(app.overlay, Overlay::Palette);
    assert!(app.form.is_none() && app.pick.is_none());
}

#[test]
fn remove_host_is_disabled_while_panes_are_open() {
    let mut app = palette_with(hosts(&saved()).with("actions.search", host_menu()));
    panes_on(&mut app, "h1", "orders-db", &["p1"]);
    typing(&mut app, "ssh ");
    select(&mut app, "orders-db");
    key(&mut app, NamedKey::Tab);
    typing(&mut app, "remove");
    assert_eq!(titles(&app), ["Remove Host"]);
    assert!(palette_drawn(&app).iter().any(|t| t == "Close panes first"));
    key(&mut app, NamedKey::Enter);
    assert!(app.overlay == Overlay::Palette && app.form.is_none());
    assert_eq!(pills(&app).len(), 2, "nothing ran");
    // With no pane it asks before it removes.
    let mut app = palette_with(hosts(&saved()).with("actions.search", host_menu()));
    typing(&mut app, "ssh ");
    select(&mut app, "orders-db");
    key(&mut app, NamedKey::Tab);
    typing(&mut app, "remove");
    key(&mut app, NamedKey::Enter);
    assert_eq!(app.overlay, Overlay::Confirm);
}

fn contexts() -> Value {
    json!({"contexts": [
            {"name": "staging-eu", "namespace": "payments", "current": true},
            {"name": "dev", "namespace": null, "current": false}],
        "recent": [{"context": "staging-eu", "namespace": "web",
            "last_ms": super::super::now() - 2 * 24 * 60 * MINUTE}]})
}

#[test]
fn kubernetes_pill_lists_contexts_then_namespaces_without_asking_a_cluster() {
    let mut app = palette();
    typing(&mut app, "k8s");
    app.cx_answered("kube.contexts", &contexts());
    app.settle_palette();
    assert_eq!(titles(&app)[0], "Search Kubernetes contexts");
    assert!(palette_drawn(&app).iter().any(|t| t == "2 contexts"));
    key(&mut app, NamedKey::Space);
    assert_eq!(pills(&app), ["Kubernetes \u{203a}"]);
    assert_eq!(titles(&app), ["staging-eu", "dev"]);
    assert!(palette_drawn(&app).iter().any(|t| t == "Your default"));
    key(&mut app, NamedKey::Enter);
    assert_eq!(pills(&app), ["Kubernetes \u{203a}", "staging-eu \u{203a}"]);
    assert_eq!(titles(&app), ["payments", "web", "Pods\u{2026}"]);
    let drawn = palette_drawn(&app);
    for words in [
        "Filter",
        "Default for this context",
        "Used 2 days ago",
        "Asks the cluster",
        "Open Shell \u{23ce}",
    ] {
        assert!(drawn.iter().any(|t| t == words), "{words}: {drawn:?}");
    }
    typing(&mut app, "team-a");
    assert_eq!(titles(&app)[0], "Open Shell in \u{201c}team-a\u{201d}");
    for _ in 0..6 {
        key(&mut app, NamedKey::Backspace);
    }
    let asked: Vec<&str> = sent(&app)
        .iter()
        .chain(launched(&app))
        .map(|(n, _)| n.as_str())
        .collect();
    assert!(!asked.contains(&"kube.pods"), "{asked:?}");
    key(&mut app, NamedKey::Enter);
    let open = launched(&app)
        .iter()
        .find(|(n, _)| n == "kube.open_pane")
        .expect("open");
    // The context's own namespace is left to it.
    assert_eq!(open.1, json!({"context": "staging-eu", "tab": true}));
}

#[test]
fn forward_pill_offers_a_new_forward_and_saved_rules() {
    let rules = json!([{"rule_id": "r1", "kind": "local", "listen_port": 8080,
        "target_host": "10.0.4.50", "target_port": 80, "label": "Admin page", "state": "closed"}]);
    let stub = hosts(&saved()).with("forward.rule_list", rules);
    let mut app = palette_with(stub);
    typing(&mut app, "forward ");
    assert_eq!(pills(&app), ["Forward \u{203a}"]);
    select(&mut app, "orders-db");
    key(&mut app, NamedKey::Enter);
    assert_eq!(pills(&app), ["Forward \u{203a}", "orders-db \u{203a}"]);
    typing(&mut app, "80");
    assert_eq!(
        titles(&app),
        ["New: 8080 here \u{2192} port 80 there", "Admin page"]
    );
    let drawn = palette_drawn(&app);
    for words in [
        "Opens a sentence to check first",
        "8080 \u{2192} 10.0.4.50 port 80 \u{b7} Off",
    ] {
        assert!(drawn.iter().any(|t| t == words), "{words}: {drawn:?}");
    }
    select(&mut app, "Admin page");
    key(&mut app, NamedKey::Enter);
    assert!(launched(&app).contains(&(
        "forward.open".into(),
        json!({"host_id": "h1", "rule_id": "r1"})
    )));
    assert_eq!(app.overlay, Overlay::Palette);
    app.selected = 0;
    key(&mut app, NamedKey::Enter);
    let form = app.form.as_ref().expect("the new forward's form");
    let values = form.values();
    assert_eq!(values["host_id"], "h1");
    assert_eq!(values["listen_port"], 8080);
    assert_eq!(values["target_port"], 80);
}

#[test]
fn the_pill_is_read_aloud() {
    let mut app = palette_with(hosts(&saved()).with("actions.search", host_menu()));
    typing(&mut app, "ssh ");
    let spoken = "SSH, filter. Find a host, or type an address. 4 hosts.";
    assert_eq!(app.filtered[0]["field_label"], spoken);
    assert_eq!(app.last_announcement, spoken);
    select(&mut app, "orders-db");
    key(&mut app, NamedKey::Tab);
    assert_eq!(
        app.last_announcement,
        "orders-db, actions. Choose an action. 12 actions."
    );
    let mut app = opened_with(hosts(&saved()).with("palette.scopes", words(&palette())));
    pill_in(&mut app, "ssh");
    let node = &accessible(&app).rows[0];
    assert_eq!(node.1, spoken);
}

#[test]
fn a_terminal_pane_is_never_affected() {
    let (mut app, _) = app_with_real_tabs(1);
    let session = app.active_session().expect("a pane's session").to_owned();
    typing(&mut app, "ssh x");
    let end = std::time::Instant::now() + std::time::Duration::from_secs(10);
    // The terminal echoes what reached it.
    loop {
        let read = app.call("session.read", json!({"session": session}));
        if read.to_string().contains("ssh x") {
            break;
        }
        assert!(
            std::time::Instant::now() < end,
            "the pane got the text: {read}"
        );
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert!(!app.scopes.pilled() && app.overlay == Overlay::None);
}

#[test]
fn pills_never_run_anything_before_return() {
    let mut app = palette_with(hosts(&saved()).with("actions.search", host_menu()));
    typing(&mut app, "ssh api");
    select(&mut app, "orders-api-2");
    key(&mut app, NamedKey::Tab);
    typing(&mut app, "new");
    key(&mut app, NamedKey::Escape);
    key(&mut app, NamedKey::Escape);
    typing(&mut app, "k8s ");
    key(&mut app, NamedKey::Escape);
    typing(&mut app, "forward ");
    key(&mut app, NamedKey::Enter);
    typing(&mut app, "80");
    let ran: Vec<&str> = sent(&app)
        .iter()
        .chain(launched(&app))
        .map(|(n, _)| n.as_str())
        .filter(|n| {
            ACTS.contains(n)
                || [
                    "forward.open",
                    "forward.close",
                    "kube.pods",
                    "connections.show",
                ]
                .contains(n)
                || n.starts_with("remote.")
        })
        .collect();
    assert!(ran.is_empty(), "{ran:?}");
}

#[test]
fn a_press_on_a_palette_row_does_what_return_does() {
    let mut app = palette();
    typing(&mut app, "ssh ");
    let geometry = app.geometry();
    let [_, _, width, height] = geometry.viewport;
    let at = (0..700u16)
        .map(|y| [640.0, f32::from(y)])
        .find(|p| {
            matches!(
                crate::app::popover::palette_hit(&app, width, height, *p),
                Some(crate::app::popover::PaletteHit::Row(1))
            )
        })
        .expect("a second row");
    assert!(app.palette_click(width, height, at));
    assert!(sent(&app).iter().any(|(n, _)| n == "remote.open_session"));
}

#[test]
fn a_pasted_command_and_return_in_one_batch_run_that_command() {
    let line = "ssh -i ~/.ssh/ci -p 2222 ops@10.0.4.41";
    let mut app = palette();
    let stub = app.cx.quick.stub.as_mut().expect("stub");
    stub.replies.insert(
        "host.read_address".into(),
        Ok(
            json!({"kind": "command", "display": "ops@10.0.4.41:2222", "user": "ops",
            "host": "10.0.4.41", "port": 2222, "key_name": "ci"}),
        ),
    );
    // Not settled: the palette's own search has not answered yet.
    app.push_palette_query(line);
    app.refilter();
    key(&mut app, NamedKey::Enter);
    let ran = sent(&app)
        .iter()
        .find(|(n, _)| n == "remote.open_typed")
        .expect("ran what was pasted");
    assert_eq!(ran.1["text"], line);
}

/// Return as the key arrives: no settling, so the search for what was just typed is pending.
fn press_unsettled(app: &mut App, key: NamedKey) {
    let key = WinitKey::Named(key);
    app.handle_key(&KeyInput {
        logical: key.clone(),
        bare: key,
        text: None,
        repeat: false,
    });
}

fn api_hosts() -> Stub {
    hosts(&[
        host("h1", "api-1", json!({})),
        host("h10", "api-10", json!({})),
    ])
}

fn opened_hosts(app: &App) -> Vec<Value> {
    sent(app)
        .iter()
        .filter(|(n, _)| n == "remote.open_session")
        .map(|(_, p)| p["host_id"].clone())
        .collect()
}

#[test]
fn a_return_while_the_search_is_pending_runs_the_answered_list_not_the_one_before() {
    let mut app = palette_with(api_hosts());
    typing(&mut app, "api-1");
    assert_eq!(titles(&app)[0], "api-1");
    app.push_palette_query("0");
    app.refilter();
    press_unsettled(&mut app, NamedKey::Enter);
    assert!(opened_hosts(&app).is_empty(), "nothing from the stale list");
    app.settle_palette();
    assert_eq!(opened_hosts(&app), [json!("h10")]);
}

#[test]
fn an_ordinary_command_does_not_run_from_a_stale_list() {
    let mut app = palette_with(api_hosts());
    typing(&mut app, "new tab");
    app.query = "settings".to_owned();
    app.refilter();
    press_unsettled(&mut app, NamedKey::Enter);
    assert_eq!(app.overlay, Overlay::Palette, "it waits for its own list");
    app.settle_palette();
    assert!(app.settings_open(), "{:?}", titles(&app));
}

#[test]
fn a_held_return_is_dropped_by_an_edit_an_arrow_esc_or_close() {
    let held = || {
        let mut app = palette_with(api_hosts());
        typing(&mut app, "api-1");
        app.push_palette_query("0");
        app.refilter();
        press_unsettled(&mut app, NamedKey::Enter);
        app
    };
    let mut app = held();
    app.push_palette_query("x");
    app.refilter();
    app.settle_palette();
    assert!(opened_hosts(&app).is_empty(), "edit");
    for k in [NamedKey::ArrowDown, NamedKey::Escape] {
        let mut app = held();
        press_unsettled(&mut app, k);
        app.settle_palette();
        assert!(opened_hosts(&app).is_empty(), "{k:?}");
    }
    let mut app = held();
    app.set_overlay(Overlay::None);
    app.set_overlay(Overlay::Palette);
    app.settle_palette();
    assert!(opened_hosts(&app).is_empty(), "close");
}

#[test]
fn hosts_that_cannot_be_read_are_not_an_empty_ssh_pill() {
    let gone = seyal_protocol::ErrorBody::new("unavailable", "gone");
    let mut stub = hosts(&[]);
    stub.replies.insert("host.list".into(), Err(gone));
    let said = |app: &App| {
        app.filtered
            .iter()
            .map(|r| format!("{} {}", r["title"], r["description"]))
            .collect::<Vec<_>>()
            .join("\n")
    };
    let mut app = palette_with(stub);
    typing(&mut app, "ssh");
    assert!(!said(&app).contains("0 saved"), "{}", said(&app));
    for text in [" ", "db"] {
        typing(&mut app, text);
        let shown = said(&app);
        assert!(
            shown.contains("Could not read your saved hosts: gone"),
            "{shown}"
        );
        assert!(!shown.contains("No saved host matches"), "{shown}");
    }
    // Nor is a screen reader told of no hosts.
    let spoken = super::super::flow::spoken(&app).expect("pill");
    assert!(spoken.contains("Could not read"), "{spoken}");
    // It is read again, and then listed.
    let stub = app.cx.quick.stub.as_mut().expect("stub");
    let found = json!([host("h1", "db", json!({}))]);
    stub.replies.insert("host.list".into(), Ok(found));
    app.cx_tick(Instant::now() + Duration::from_secs(3));
    assert!(titles(&app).iter().any(|t| t == "db"), "{}", said(&app));
    assert!(!said(&app).contains("Could not read"));
}

/// Anything whose first word is `ssh` can be run, however long its one other word is.
#[test]
fn a_long_ssh_address_is_never_cut_and_the_pill_takes_all_of_it() {
    let address = format!("ops@{}.example", "h".repeat(215));
    let mut app = palette();
    typing(&mut app, "ssh ");
    app.push_palette_query(&address);
    app.refilter();
    app.settle_palette();
    assert_eq!(pills(&app), ["SSH \u{203a}"]);
    assert_eq!(app.query, address);
}

/// A search cut to its limit ranks rows the person did not ask for: none is picked.
#[test]
fn a_cut_search_selects_no_row() {
    let mut app = palette_with(api_hosts());
    let overlay = |app: &App| app.overlay;
    for text in [
        format!("new tab{}zzz", " ".repeat(200)),
        format!("api-1{}zzz", " ".repeat(200)),
    ] {
        app.query.clear();
        app.push_palette_query(&text);
        app.refilter();
        app.settle_palette();
        assert!(!app.filtered.is_empty(), "rows are still listed");
        assert_eq!(app.selected, app.filtered.len(), "{:?}", titles(&app));
        press_unsettled(&mut app, NamedKey::Enter);
        app.settle_palette();
        assert_eq!(overlay(&app), Overlay::Palette);
        assert!(opened_hosts(&app).is_empty());
    }
    // An arrow is the person choosing.
    press_unsettled(&mut app, NamedKey::ArrowDown);
    assert!(app.selected < app.filtered.len());
}

/// The pill's own list is not the answer of the search it came from: popping the pill again,
/// Return waits for the new search.
#[test]
fn return_after_a_quickly_made_pill_is_popped_runs_no_row_of_the_pill() {
    let mut app = palette_with(api_hosts());
    app.push_palette_query("ssh");
    app.refilter();
    key(&mut app, NamedKey::Space);
    app.push_palette_query("api");
    app.refilter();
    assert!(!pills(&app).is_empty());
    press_unsettled(&mut app, NamedKey::Escape);
    assert!(pills(&app).is_empty());
    press_unsettled(&mut app, NamedKey::Enter);
    assert!(opened_hosts(&app).is_empty(), "{:?}", opened_hosts(&app));
}

#[test]
fn an_unusable_context_is_a_reason_in_the_pill_not_a_row() {
    let why = "its name is over 253 bytes";
    let contexts = json!({"contexts": [
        {"name": "broken", "current": true, "unusable": why},
        {"name": "fine", "namespace": "web"}], "unusable": 1});
    let mut app = palette();
    typing(&mut app, "k8s ");
    app.cx_answered("kube.contexts", &contexts);
    assert_eq!(titles(&app)[0], "fine", "{:?}", titles(&app));
    let said = format!("broken: {why}");
    assert!(titles(&app).contains(&said), "{:?}", titles(&app));
    assert_eq!(app.filtered[app.selected]["title"], "fine");
}

#[test]
fn a_context_whose_name_cannot_be_shown_is_no_row_of_the_pill() {
    let contexts = json!({"contexts": [
        {"name": "pr\u{200b}od", "current": true}, {"name": "fine"}]});
    let mut app = palette();
    typing(&mut app, "k8s ");
    app.cx_answered("kube.contexts", &contexts);
    assert_eq!(titles(&app)[0], "fine", "{:?}", titles(&app));
    assert!(
        titles(&app)
            .iter()
            .any(|t| t.contains("characters that cannot be shown")),
        "{:?}",
        titles(&app)
    );
}

#[test]
fn an_edit_takes_back_a_return_that_waited_for_the_config() {
    let mut app = palette_with(hosts(&[host("h1", "Web", json!({}))]));
    typing(&mut app, "web");
    key(&mut app, NamedKey::Enter);
    assert!(app.scopes.waiting.is_some());
    typing(&mut app, "x");
    key(&mut app, NamedKey::Backspace);
    assert!(app.scopes.waiting.is_none());
}

/// A forward turned on from the pill saves what was typed for the host first, or does not run.
#[test]
fn a_forward_is_not_turned_on_over_an_unsaved_field() {
    let rules = json!([{"rule_id": "r1", "kind": "local", "listen_port": 8080,
        "target_host": "10.0.4.50", "target_port": 80, "label": "Admin page", "state": "closed"}]);
    let mut app = palette_with(hosts(&saved()).with("forward.rule_list", rules));
    typing(&mut app, "forward ");
    select(&mut app, "orders-db");
    key(&mut app, NamedKey::Enter);
    app.cx.panel.drafts.set(
        "h1",
        crate::app::cx::panel::fields::Field::Port,
        "70000".into(),
    );
    select(&mut app, "Admin page");
    key(&mut app, NamedKey::Enter);
    assert!(
        !launched(&app)
            .iter()
            .any(|(name, _)| name == "forward.open"),
        "{:?}",
        launched(&app)
    );
}

/// A read of one host's forwards that fails never leaves another's rules on show or in reach.
#[test]
fn a_failed_read_of_forwards_shows_and_runs_no_other_hosts_rules() {
    let rules = json!([{"rule_id": "r1", "kind": "local", "listen_port": 8080,
        "target_host": "10.0.4.50", "target_port": 80, "label": "Admin page", "state": "closed"}]);
    let mut app = palette_with(hosts(&saved()).with("forward.rule_list", rules));
    typing(&mut app, "forward ");
    select(&mut app, "orders-db");
    key(&mut app, NamedKey::Enter);
    assert!(titles(&app).contains(&"Admin page".to_owned()));
    key(&mut app, NamedKey::Backspace);
    let busy = seyal_protocol::ErrorBody::new("busy", "the service is busy");
    let stub = app.cx.quick.stub.as_mut().expect("stub");
    stub.replies.insert("forward.rule_list".into(), Err(busy));
    select(&mut app, "orders-api-1");
    key(&mut app, NamedKey::Enter);
    assert_eq!(pills(&app), ["Forward \u{203a}", "orders-api-1 \u{203a}"]);
    let drawn = palette_drawn(&app);
    let shown = titles(&app);
    assert!(!shown.contains(&"Admin page".to_owned()), "{shown:?}");
    assert!(
        !drawn.iter().any(|t| t.contains("No saved forwards")),
        "{drawn:?}"
    );
    assert!(
        drawn.iter().any(|t| t.contains("the service is busy")),
        "{drawn:?}"
    );
    key(&mut app, NamedKey::Enter);
    assert!(
        !launched(&app)
            .iter()
            .any(|(name, _)| name == "forward.open")
    );
}

/// The keys an action list shows for New Tab and Split Right work there.
#[test]
fn command_and_option_return_at_a_hosts_actions_open_a_new_tab_or_a_split() {
    for (mods, placement) in [(primary_mod(), "new_tab"), (ModifiersState::ALT, "split")] {
        let mut app = palette_with(hosts(&saved()).with("actions.search", host_menu()));
        app.panels
            .rows
            .append(&mut crate::app::panels::pane_rows(&json!({"rows": [
                {"pane": "p9", "session": "s9", "title": "t", "tab": "t9",
                 "host": "ops@orders-db.example",
                 "saved_host": {"id": "h1", "label": "orders-db",
                     "endpoint": "ops@orders-db.example"}}]})));
        typing(&mut app, "ssh ");
        select(&mut app, "orders-db");
        key(&mut app, NamedKey::Tab);
        assert_eq!(titles(&app)[0], "Go to Pane", "{:?}", titles(&app));
        key_of(&mut app, WinitKey::Named(NamedKey::Enter), None, mods);
        let opened: Vec<&Value> = launched(&app)
            .iter()
            .chain(sent(&app))
            .filter(|(name, _)| name == "remote.open_session")
            .map(|(_, params)| params)
            .collect();
        assert_eq!(opened.len(), 1, "{placement}: {:?}", sent(&app));
        assert_eq!(opened[0]["placement"], placement);
    }
}

/// Contexts that are not listed are said to be, and a failed search for a host's actions says why.
#[test]
fn what_the_contexts_pill_and_a_hosts_actions_leave_out_is_said() {
    let contexts = json!({"contexts": [{"name": "dev", "namespace": "default"}], "omitted": 44});
    let mut app = palette_with(hosts(&saved()));
    typing(&mut app, "kube ");
    app.cx_answered("kube.contexts", &contexts);
    app.settle_palette();
    let drawn = palette_drawn(&app);
    assert!(
        drawn.iter().any(|t| t.contains("44 more")),
        "{:?} {drawn:?}",
        titles(&app)
    );

    let busy = seyal_protocol::ErrorBody::new("busy", "the service is busy");
    let mut stub = hosts(&saved());
    stub.replies.insert("actions.search".into(), Err(busy));
    let mut app = palette_with(stub);
    typing(&mut app, "ssh ");
    select(&mut app, "orders-db");
    key(&mut app, NamedKey::Tab);
    let said = app.notices.latest().map(|n| n.text.clone());
    assert!(
        said.as_deref().is_some_and(|t| t.contains("busy")),
        "{said:?}"
    );
}

#[path = "r20_tests.rs"]
mod r20;

#[path = "rules_scopes_tests.rs"]
mod rules_scopes;
