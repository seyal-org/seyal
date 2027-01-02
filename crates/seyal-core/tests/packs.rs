//! Packs: ownership of every action, switching, the refusal and the Browser reference pack.

#[test]
fn every_action_has_exactly_one_owner_and_no_rule_is_stale() {
    let names: Vec<&str> = seyal_core::runtime::ACTIONS
        .iter()
        .map(|a| a.name)
        .collect();
    let problems = seyal_core::packs::problems(names.iter().copied());
    assert!(
        problems.is_empty(),
        "unowned or stale:\n{}",
        problems.join("\n")
    );
}

#[test]
fn the_split_follows_the_design() {
    use seyal_core::packs::{Owner, owner_of};
    assert_eq!(owner_of("session.create"), Some(Owner::Core));
    assert_eq!(owner_of("agent.start"), Some(Owner::Core));
    assert_eq!(owner_of("agent.mail_send"), Some(Owner::Pack("teamwork")));
    assert_eq!(owner_of("secret.set"), Some(Owner::Core));
    assert_eq!(owner_of("secret.job"), Some(Owner::Pack("automation")));
    assert_eq!(owner_of("browser.open"), Some(Owner::Pack("browser")));
    assert_eq!(owner_of("plugin.demo.hello"), Some(Owner::Pack("plugins")));
    assert_eq!(owner_of("inbox.list"), Some(Owner::Core));
    assert_eq!(owner_of("embedder.thing"), None);
}

mod common;

use std::{path::PathBuf, sync::Arc};

use serde_json::{Value, json};
use seyal_core::{
    access::{self, Caller},
    packs,
    runtime::Runtime,
};

fn ok(r: &Arc<Runtime>, m: &str, p: Value) -> Value {
    r.call(m, p)
        .unwrap_or_else(|e| panic!("{m}: {} {}", e.code, e.message))
}

fn state_dir(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("sypacks-{}-{name}", std::process::id()));
    let _ = common::remove_own(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn runtime(name: &str) -> (Arc<Runtime>, PathBuf) {
    let d = state_dir(name);
    (Runtime::with_state(Some(d.join("layout.json"))), d)
}

fn set(r: &Arc<Runtime>, id: &str, v: &str) -> Result<Value, seyal_core::proto::ErrorBody> {
    r.call(
        "settings.set",
        json!({"key": format!("packs.{id}"), "value": v}),
    )
}

fn pack_row(r: &Arc<Runtime>, id: &str) -> Value {
    ok(r, "packs.list", json!({}))["packs"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["id"] == id)
        .cloned()
        .unwrap_or_else(|| panic!("no pack {id}"))
}

fn agent() -> Caller {
    let mut c = Caller::full();
    c.scopes = ["read", "input", "task", "control"]
        .map(String::from)
        .to_vec();
    c
}

const IDS: [&str; 6] = [
    "review",
    "remote",
    "plugins",
    "teamwork",
    "automation",
    "browser",
];

#[test]
fn every_pack_is_on_by_default_and_a_fresh_packs_list_says_so() {
    let (r, _d) = runtime("fresh");
    let list = ok(&r, "packs.list", json!({}));
    let rows = list["packs"].as_array().unwrap();
    assert_eq!(rows.len(), IDS.len());
    for id in IDS {
        let row = pack_row(&r, id);
        assert_eq!(row["state"], "idle", "{row}");
        assert_eq!(row["default_state"], "on");
        assert_eq!(row["setting"], format!("packs.{id}"));
        assert_eq!(row["live_objects"], 0);
        assert_eq!(row["locked"], false);
        assert_eq!(
            ok(&r, "settings.get", json!({"key": format!("packs.{id}")}))["value"],
            "on"
        );
    }
}

#[test]
fn an_off_pack_refuses_with_disabled_and_detail_before_parameters_are_read() {
    let (r, _d) = runtime("off");
    ok(&r, "browser.list", json!({}));
    set(&r, "browser", "off").unwrap();
    assert_eq!(pack_row(&r, "browser")["state"], "off");
    // `browser.navigate` needs `browser`: the pack refusal still comes first.
    for (m, p) in [
        ("browser.list", json!({})),
        ("browser.navigate", json!({})),
        ("browser.open", json!({"bogus": 1})),
    ] {
        let e = r.call(m, p).unwrap_err();
        assert_eq!(e.code, "disabled", "{m}: {}", e.message);
        assert_eq!(
            packs::refusal_detail(&e),
            Some(json!({"pack": "browser", "reason": "pack_off", "can_enable_by": "person"})),
            "{m}"
        );
    }
    // Other packs and core are untouched.
    ok(&r, "session.list", json!({}));
    ok(&r, "job.list", json!({}));
    // The event told clients to refresh.
    let ev = ok(&r, "events.poll", json!({"after": 0, "timeout_ms": 0}));
    assert!(ev.to_string().contains("pack.changed"), "{ev}");
    // Stored data is kept and the pack comes back on.
    set(&r, "browser", "on").unwrap();
    assert_eq!(ok(&r, "browser.list", json!({}))["browsers"], json!([]));
}

#[test]
fn actions_search_reports_pack_off_and_the_default_is_unchanged_when_on() {
    let (r, _d) = runtime("search");
    let find = |r: &Arc<Runtime>| {
        ok(
            r,
            "actions.search",
            json!({"query": "browser.open", "limit": 5}),
        )["results"]
            .as_array()
            .unwrap()
            .iter()
            .find(|x| x["name"] == "browser.open")
            .cloned()
            .expect("browser.open is listed")
    };
    assert_eq!(find(&r)["available"], true);
    set(&r, "browser", "off").unwrap();
    let row = find(&r);
    assert_eq!(row["available"], false, "{row}");
    assert_eq!(row["unavailable_code"], "pack_off");
    assert!(
        row["unavailable_reason"]
            .as_str()
            .unwrap()
            .contains("Browser"),
        "{row}"
    );
    assert_eq!(row["unavailable_detail"], "browser");
}

#[test]
fn a_caller_without_approve_cannot_switch_a_pack() {
    let (r, _d) = runtime("denied");
    for id in IDS {
        let e = access::with_caller(Some(agent()), || set(&r, id, "off")).unwrap_err();
        assert_eq!(e.code, "denied", "{id}: {}", e.message);
        let e = access::with_caller(Some(agent()), || {
            r.call("settings.reset", json!({"key": format!("packs.{id}")}))
        })
        .unwrap_err();
        assert_eq!(e.code, "denied", "{id}: {}", e.message);
        assert_eq!(pack_row(&r, id)["state"], "idle");
    }
}

#[test]
fn a_config_file_edit_is_held_until_a_person_approves() {
    let (r, d) = runtime("file");
    let file = d.join("config.toml");
    let edit = |text: &str| {
        std::fs::write(&file, text).unwrap();
        ok(&r, "config.reload", json!({"path": file}))
    };
    edit("version = 1\n[term]\nfont_size = 14\n");
    edit("version = 1\n[packs]\nbrowser = \"off\"\n");
    assert_eq!(
        pack_row(&r, "browser")["state"],
        "idle",
        "held, not applied"
    );
    let asks = ok(&r, "request.list", json!({"status": "pending"}));
    let asks = asks.as_array().unwrap();
    assert_eq!(asks.len(), 1, "{asks:?}");
    ok(
        &r,
        "request.answer",
        json!({"id": asks[0]["id"], "approve": true}),
    );
    assert_eq!(pack_row(&r, "browser")["state"], "off");
    assert_eq!(
        r.call("browser.list", json!({})).unwrap_err().code,
        "disabled"
    );
}

#[test]
fn an_approval_granted_while_the_pack_was_on_is_refused_when_redeemed_after_it_is_off() {
    let (r, _d) = runtime("approval");
    let a = ok(
        &r,
        "approval.request",
        json!({"action": "browser.list", "params": {}}),
    );
    ok(
        &r,
        "request.answer",
        json!({"id": a["request"], "approve": true}),
    );
    set(&r, "browser", "off").unwrap();
    let e = r
        .call(
            "approval.run",
            json!({"approval": a["approval"], "nonce": a["nonce"], "action": "browser.list", "params": {}}),
        )
        .unwrap_err();
    assert_eq!(e.code, "disabled", "{}", e.message);
    // The approval is spent.
    let again = r
        .call(
            "approval.run",
            json!({"approval": a["approval"], "nonce": a["nonce"], "action": "browser.list", "params": {}}),
        )
        .unwrap_err();
    assert_eq!(again.code, "replay");
}

#[test]
fn mcp_lists_no_tool_of_an_off_pack_and_a_direct_call_is_refused() {
    let (r, _d) = runtime("mcp");
    let tools = |r: &Arc<Runtime>| -> Vec<String> {
        let reply = seyal_core::mcp::handle(
            &json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"}),
            &mut |m, p| r.call(m, p).map_err(|e| e.to_string()),
        )
        .unwrap();
        reply["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["name"].as_str().unwrap().to_owned())
            .collect()
    };
    assert!(tools(&r).iter().any(|t| t == "seyal_browser_open"));
    set(&r, "browser", "off").unwrap();
    let after = tools(&r);
    assert!(
        !after.iter().any(|t| t.starts_with("seyal_browser_")),
        "{after:?}"
    );
    assert!(!after.is_empty());
    assert_eq!(
        r.call("browser.open", json!({})).unwrap_err().code,
        "disabled"
    );
}

/// `(action, text in the recorded parameters, what it reads now)`: parameters made optional,
/// typed or added after `fixtures/packs-baseline.json` was recorded. The recorded text is never
/// edited; a change that is not additive fails here.
const ADDED_SINCE: &[(&str, &str, &str)] = &[
    (
        "pane.report",
        "needs?:bool, revision?}}",
        "needs?:bool, revision?, edit_path?}}",
    ),
    (
        "layout.template.save",
        "{name, tab}",
        "{name, tab, create_if_absent?:bool}",
    ),
    ("layout.template.delete", "{name}", "{name, lease?:string}"),
    (
        "keys.list",
        "{context?, unavailable?}",
        "{context?, unavailable?, include_disabled?:boolean}",
    ),
    ("keys.bind", "repeat?}", "repeat?, move?:object}"),
    (
        "keys.unbind",
        "{chord, context?}",
        "{chord?, context?, disable_default?:string}",
    ),
    (
        "theme.import",
        "{text, format?, name?, save?}",
        "{text, format?, name?, save?, create_if_absent?:bool}",
    ),
    (
        "agent.snooze",
        "{agent, for_ms}",
        "{agent, for_ms, until_ms?:integer}",
    ),
    (
        "workspace.create",
        "unique_name?:bool}",
        "unique_name?:bool, suppress_initial_notice?:string}",
    ),
    (
        "session.send_key",
        "logo?, text?}",
        "logo?, text?, option_as_alt?:bool}",
    ),
    ("market.install", "version?", "version?:string"),
    ("pane.focus", "{pane}", "{pane, expected_session?:string}"),
    ("pane.reveal", "{pane}", "{pane, expected_session?:string}"),
    (
        "session.running",
        "{pane?}",
        "{pane?, include_ignored?:boolean}",
    ),
    (
        "checkpoint.create",
        "agent?, force?",
        "agent?, run_id?, force?",
    ),
    ("ship.preview", "remote?}", "remote?, run_id?}"),
    // Review comments: on a diff tree, over line ranges, listed and sent repository-wide.
    ("review.comment", "checkpoint,", "checkpoint?,"),
    (
        "review.comment",
        "agent?}",
        "agent?, tree?:string, base?:string, end_line?:int, side?:new|old}",
    ),
    (
        "review.list",
        "checkpoint}",
        "checkpoint?, offset?:int, limit?:int}",
    ),
    (
        "review.send",
        "checkpoint, agent, ids?}",
        "checkpoint?, agent, ids?, run_id?:string, holder?:string, message?:string, unsent_only?:bool, automatic?:string}",
    ),
    (
        "privacy.delete",
        "attachments], confirm:'delete'}",
        "attachments], confirm:'delete', run_digest?:string, agent_tasks?:boolean}",
    ),
    (
        "agent.report",
        "state, message?",
        "state, run_id?, message?",
    ),
    (
        "agent.delegate",
        "role?, lifetime?}",
        "role?, lifetime?, cwd?, access?:read|write, worktree?:boolean, share?:boolean}",
    ),
    (
        "agent.task",
        "task, context?",
        "task, request_id?, access?:read|write, worktree?:boolean, share?:boolean, driver?:pty|acp|auto, context?",
    ),
    (
        "agent.handover",
        // The schema now reports typed preview fields and normalizes scoped context to object.
        "task, context?:{notes?, files?:[path], git?:path|true, recap?}, delivery_timeout_secs?",
        "task, preview_id?:string, holder?:string, access?:read|write, worktree?:boolean, share?:boolean, context?:object, delivery_timeout_secs?:integer",
    ),
    // Jump can match pane objectives without sampling the terminal buffer.
    (
        "session.search",
        "{query, limit?}",
        "{query, limit?, metadata_only?}",
    ),
    // A host action needs a host to be available (#555).
    ("actions.search", "task?}", "task?, host_id?}"),
    // An explicit test asks afresh, and the rules of every host are read at once (#555).
    ("host.check", "timeout_ms?}", "timeout_ms?, force?:bool}"),
    ("forward.rule_list", "{host_id}", "{host_id?}"),
    ("tab.create", "cwd?}", "cwd?, env?:object}"),
    (
        "core.restrict",
        "grant?:bool}",
        "grant?:{id:string, ttl_secs?:u64, approved?:bool}}",
    ),
    (
        "actions.search",
        "visibility?:[string], limit?, offset?, brief?}",
        "visibility?:[string], catalogued?, limit?, offset?, brief?, row?}",
    ),
    // A cold restore names the session it found missing (#684).
    (
        "pane.restore",
        "aspect_sensitive}",
        "aspect_sensitive, expected_missing_session?:string}",
    ),
    ("notice.claim", "notice}", "notice, expected_boot?:string}"),
    ("pane.multifocus", "selected}", "selected, confirm?:bool}"),
    (
        "tab.broadcast",
        "on?}",
        "on?, confirm?:bool, review?:object}",
    ),
    (
        "layout.scheme.set",
        "scheme}",
        "scheme:alternating|spiral|longest_side|aspect_sensitive}",
    ),
    (
        "agent.start",
        "argv?, placement?:tab|split|auto",
        "argv?, driver?:pty|acp|auto, placement?:tab|split|auto",
    ),
    (
        "agent.start",
        "worktree?:name|{repo?,name?}",
        "worktree?:string|object",
    ),
    (
        "changes.get",
        "{path, baseline?",
        "{path?, agent?, baseline?",
    ),
    (
        "changes.get",
        "agent?, baseline?",
        "agent?, run_id?, baseline?",
    ),
    (
        "agent.focus",
        "client?}",
        "client?, panel?:changes|files|activity, session?, pane?}",
    ),
    ("agent.start_preset", "{name, kind", "{name?, kind"),
    (
        "agent.start_preset",
        "cwd?, prompt?",
        "cwd?, worktree?:string|object, prompt?",
    ),
    (
        "keys.preset",
        "{name, dry_run?}",
        // `refresh?`: a person who has the prefix style can ask for the current table (I10.7).
        "{name:standard|prefix|modal, dry_run?, refresh?}",
    ),
    (
        "host.add",
        "managed_control?=true}",
        "managed_control?=true, group?, tags?:[string], favorite?=false, environment?, identities_only?=false, upload_dir?}",
    ),
    (
        "host.edit",
        "managed_control?}",
        "managed_control?, group?|null, tags?:[string], favorite?, environment?|null, identities_only?, upload_dir?|null}",
    ),
    ("host.list", "{}", "{group?, tag?, favorite?:bool, text?}"),
    (
        "forward.open",
        "direction:'local'|'reverse', listen_port, target_port,",
        "direction?:'local'|'reverse'|'dynamic', listen_port?, target_port?,",
    ),
    ("forward.open", "expose?=false}", "expose?=false, rule_id?}"),
    (
        "forward.list",
        "{host_id?}",
        "{host_id?, include_ended?=false}",
    ),
    (
        "host.copy_to",
        "timeout_ms?}",
        "timeout_ms?, transfer_id?, local_confirmed?}",
    ),
    (
        "host.copy_from",
        "local_path, overwrite?, max_bytes?, timeout_ms?}",
        "local_path?, folder?, overwrite?, max_bytes?, timeout_ms?, transfer_id?, local_confirmed?}",
    ),
    (
        "token.issue",
        "clipboard?:[read|write]}",
        "clipboard?:[read|write], protected?:bool, kube_contexts?:[name], families?:[exec|open_pane|forward|copy|kube.read|kube.exec|protected]}",
    ),
];

#[test]
fn the_defaults_change_nothing_but_packs_list_and_the_pack_settings() {
    let base: Value = serde_json::from_str(include_str!("fixtures/packs-baseline.json")).unwrap();
    let (r, _d) = runtime("baseline");
    let now = ok(&r, "actions.list", json!({}));
    for want in base["actions"].as_array().unwrap() {
        let got = now
            .as_array()
            .unwrap()
            .iter()
            .find(|a| a["name"] == want["name"])
            .unwrap_or_else(|| panic!("{} was removed or renamed", want["name"]));
        // EXT-01 / EXT-06: an arbitrary argv, and a login to a host with the user's keys, moved
        // to control; the baseline keeps the old value.
        let name = want["name"].as_str().unwrap();
        let scope = if seyal_core::profiles::ARBITRARY_PROGRAM.contains(&name)
            || ["host.check", "host.ports"].contains(&name)
        {
            json!("control")
        } else if name == "gate.require" {
            // HNB-02: it decides what counts as passing, so it needs approve.
            json!("approve")
        } else {
            want["scope"].clone()
        };
        assert_eq!(got["scope"], scope, "{}", want["name"]);
        let params = got["params"].as_str().unwrap_or_default().to_owned();
        let expected = want["params"].as_str().unwrap();
        // settings.set gained the optional `confirm` for turning a pack off with live objects.
        let expected = if want["name"] == "settings.set" {
            expected.replace("config?:bool}", "config?:bool, confirm?:bool}")
        } else if want["name"] == "skill.install" {
            // The orchestration stack made `dir` optional and added kind, mcp and digest.
            "{dir?, kind?, mcp?, digest?, confirm?}".to_owned()
        } else if want["name"] == "agent.answer" {
            // Approval routing added the optional `digest`.
            expected.replace("fingerprint, choice", "fingerprint, digest?, choice")
        } else if want["name"] == "agent.report" {
            // Added the optional `agent_token` (the agent's own token vouches for its state).
            expected.replace(
                "provider_session?, wait?",
                "provider_session?, agent_token?, wait?",
            )
        } else if want["name"] == "gate.require" {
            // HNB-02: the argv of each check is stored with the gate (optional in the schema so
            // an older caller gets an explicit error, not a parse failure).
            "{dir, checks:[string], commands?:{check:[string]}, allow_claimed?}".to_owned()
        } else if want["name"] == "gate.run" {
            // HNB-02: only the stored argv runs; a caller's argv is refused.
            "{dir, check, argv?:[string], timeout_ms?}".to_owned()
        } else if want["name"] == "forward.close" {
            // Targeted by the forward's host: the optional `host_id` was added.
            "{forward_id, host_id?}".to_owned()
        } else {
            expected.to_owned()
        };
        // Optional parameters and typed values added since the baseline was recorded.
        let expected = ADDED_SINCE
            .iter()
            .filter(|(name, ..)| *name == want["name"].as_str().unwrap())
            .fold(expected, |e, (name, from, to)| {
                assert!(e.contains(from), "{name}: {from} is not in {e}");
                e.replacen(from, to, 1)
            });
        assert_eq!(params, expected, "{}", want["name"]);
    }
    assert!(
        now.as_array()
            .unwrap()
            .iter()
            .any(|a| a["name"] == "packs.list")
    );
    let settings = ok(&r, "settings.list", json!({}));
    for want in base["settings"].as_array().unwrap() {
        // A retired setting is still read from an old file and ignored (`settings::RETIRED`).
        if seyal_core::settings::RETIRED.contains(&want["key"].as_str().unwrap()) {
            continue;
        }
        let got = settings
            .as_array()
            .unwrap()
            .iter()
            .find(|s| s["key"] == want["key"])
            .unwrap_or_else(|| panic!("setting {} was removed", want["key"]));
        // Keep the historical defaults in the snapshot and assert the intentional changes:
        // Activity ships a default ignore list, and agent-specific pane variables live in profiles.
        let default = match want["key"].as_str() {
            Some("activity.ignore") => json!("rust-analyzer,gopls,clangd,lua-language-server"),
            Some("terminal.pane_env") => json!("TERM_PROGRAM=ghostty"),
            // A started key sequence now waits for the next key or Escape (I10.6).
            Some("keys.sequence_timeout_ms") => json!(0),
            _ => want["default"].clone(),
        };
        assert_eq!(got["default"], default, "{}", want["key"]);
    }
    let added: Vec<&str> = settings
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|s| s["key"].as_str())
        .filter(|k| k.starts_with("packs."))
        .collect();
    assert_eq!(added.len(), IDS.len(), "{added:?}");
}

#[test]
fn turning_browser_off_with_a_live_browser_needs_confirm_and_stops_it() {
    if seyal_browser::discover::find("").is_err() {
        common::skipped("no Chromium-family browser installed");
        return;
    }
    let (r, _d) = runtime("live");
    ok(&r, "browser.open", json!({}));
    assert_eq!(pack_row(&r, "browser")["state"], "running");
    let e = set(&r, "browser", "off").unwrap_err();
    assert_eq!(e.code, "confirm_required", "{}", e.message);
    assert_eq!(
        pack_row(&r, "browser")["state"],
        "running",
        "refused, nothing changed"
    );
    ok(
        &r,
        "settings.set",
        json!({"key": "packs.browser", "value": "off", "confirm": true}),
    );
    assert_eq!(pack_row(&r, "browser")["state"], "off");
    set(&r, "browser", "on").unwrap();
    assert_eq!(
        ok(&r, "browser.list", json!({}))["browsers"],
        json!([]),
        "turning it off closed the browser"
    );
}
