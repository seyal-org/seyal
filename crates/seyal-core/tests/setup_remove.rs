//! Unregistering Seyal's MCP server (issue #629): a fictional kind and a stand-in program only, so
//! no real agent CLI is ever run.
mod common;

use std::{os::unix::fs::PermissionsExt, path::PathBuf, process::Command, thread, time::Duration};

use serde_json::{Value, json};
use seyal_core::agents::manifest::{Manifest, Store};
use seyal_core::integrations::{Removal, unregister_in};
use seyal_core::{runtime::Runtime, server};

const NAME: &str = seyal_client::channel::DIR;

/// A stand-in agent CLI. `servers` prints the registration file, `detach <name>` empties it and
/// records that it ran; the files `list-fails`, `detach-fails` and `detach-keeps` change that.
struct Stand {
    dir: PathBuf,
}

impl Stand {
    fn new(tag: &str) -> Stand {
        let dir = common::root().join(tag);
        std::fs::create_dir_all(&dir).unwrap();
        let prog = dir.join("zeta");
        std::fs::write(
            &prog,
            format!(
                "#!/bin/sh\nd='{d}'\ncase \"$1\" in\n  servers) [ -f $d/list-fails ] && exit 1; cat $d/registered 2>/dev/null; exit 0;;\n  detach) echo \"$*\" >> $d/ran; [ -f $d/detach-fails ] && {{ echo 'no luck' >&2; exit 1; }}; [ -f $d/detach-keeps ] || rm -f $d/registered; exit 0;;\nesac\nexit 2\n",
                d = dir.display()
            ),
        )
        .unwrap();
        std::fs::set_permissions(&prog, std::fs::Permissions::from_mode(0o755)).unwrap();
        Stand { dir }
    }
    fn kind(&self) -> Value {
        json!({"command": [self.dir.join("zeta")], "mcp_list": ["servers"],
               "mcp_remove": ["detach", "{name}"]})
    }
    fn manifest(&self) -> Manifest {
        let extra: Manifest =
            serde_json::from_value(json!({"version": 1, "kinds": {"zeta": self.kind()}})).unwrap();
        extra.validate().unwrap();
        let mut m = Manifest::builtin();
        m.kinds.extend(extra.kinds);
        m
    }
    fn set(&self, listing: &str) {
        std::fs::write(self.dir.join("registered"), listing).unwrap();
    }
    fn flag(&self, name: &str) {
        std::fs::write(self.dir.join(name), "").unwrap();
    }
    fn unflag(&self, name: &str) {
        std::fs::remove_file(self.dir.join(name)).unwrap();
    }
    fn ran(&self) -> String {
        std::fs::read_to_string(self.dir.join("ran")).unwrap_or_default()
    }
    fn listing(&self) -> Option<String> {
        std::fs::read_to_string(self.dir.join("registered")).ok()
    }
}

#[test]
fn removal_runs_the_declared_form_and_keeps_what_is_not_this_installs() {
    let z = Stand::new("remove-forms");
    let m = z.manifest();
    let remove = |any: bool| unregister_in(&m, "zeta", any, false).0;

    // A preview names the command and runs nothing.
    z.set(&format!("{NAME}: /nonexistent-seyal/seyal-mcp\n"));
    let (preview, cmd) = unregister_in(&m, "zeta", false, true);
    assert_eq!(preview, Removal::Preview);
    assert_eq!(cmd[1..], ["detach", NAME]);
    assert_eq!(z.ran(), "");

    // A registration whose program is gone is removed.
    assert_eq!(remove(false), Removal::Removed);
    assert_eq!(z.ran(), format!("detach {NAME}\n"));
    assert_eq!(remove(false), Removal::NotRegistered);
    assert_eq!(
        z.ran(),
        format!("detach {NAME}\n"),
        "nothing to remove runs nothing"
    );

    // Another server whose name only starts with ours is never touched.
    z.set(&format!("{NAME}-other: /nonexistent-seyal/x\n"));
    assert_eq!(remove(true), Removal::NotRegistered);
    assert!(z.listing().is_some());

    // Another existing program, or one that cannot be told, needs `any_install`.
    for listing in [
        format!("{NAME}: /bin/echo - connected\n"),
        format!("{NAME}: npx @elsewhere/seyal\n"),
    ] {
        z.set(&listing);
        assert_eq!(remove(false), Removal::OtherInstall, "{listing}");
        assert_eq!(z.listing().as_deref(), Some(listing.as_str()));
        assert_eq!(remove(true), Removal::Removed, "{listing}");
        assert_eq!(z.listing(), None);
    }

    // A list that fails removes nothing; a failed or ineffective removal is reported.
    z.set(&format!("{NAME}: /nonexistent-seyal/seyal-mcp\n"));
    let before = z.ran();
    z.flag("list-fails");
    assert!(matches!(remove(true), Removal::Failed(_)));
    assert_eq!(z.ran(), before);
    z.unflag("list-fails");
    z.flag("detach-fails");
    assert!(matches!(remove(false), Removal::Failed(ref why) if why == "no luck"));
    z.unflag("detach-fails");
    z.flag("detach-keeps");
    assert!(matches!(remove(false), Removal::Failed(ref why) if why.contains("still listed")));

    // No remove form: reported, never guessed.
    assert_eq!(
        unregister_in(&m, "no-removal-recipe", true, false),
        (Removal::NotRemovable, vec![])
    );
}

#[test]
fn a_config_remove_recipe_is_not_inherited_after_the_registration_destination_changes() {
    let stock = Manifest::builtin();
    let (kind, builtin) = stock
        .kinds
        .iter()
        .find(|(_, k)| k.mcp_remove_config.is_some())
        .unwrap();
    let mut entry = serde_json::to_value(builtin).unwrap();
    entry.as_object_mut().unwrap().remove("mcp_remove");
    entry.as_object_mut().unwrap().remove("mcp_remove_config");
    let load = |entry| {
        let mut store = Store::default();
        let json = json!({"version": 1, "kinds": {kind: entry}}).to_string();
        store.load(&json, "inline", None).unwrap();
        store.active.manifest.kinds[kind].mcp_remove_config.clone()
    };
    assert_eq!(load(entry.clone()), builtin.mcp_remove_config);
    entry["mcp_add"]
        .as_array_mut()
        .unwrap()
        .insert(0, json!("changed-scope"));
    assert!(load(entry).is_none());
}

#[test]
fn a_remove_form_names_the_server_exactly_once() {
    for bad in [
        json!(["detach"]),
        json!(["detach", "{name}", "{name}"]),
        json!(["detach", "--name={name}"]),
    ] {
        let m: Manifest = serde_json::from_value(json!({"version": 1, "kinds": {"zeta": {
            "command": ["zeta"], "mcp_list": ["servers"], "mcp_remove": bad}}}))
        .unwrap();
        assert!(m.validate().is_err(), "{m:?}");
    }
    let m: Manifest = serde_json::from_value(json!({"version": 1, "kinds": {"zeta": {
        "command": ["zeta"], "mcp_remove": ["detach", "{name}"]}}}))
    .unwrap();
    assert!(m.validate().is_err(), "needs mcp_list");
}

#[test]
fn an_override_written_before_remove_keeps_the_stock_form() {
    let stock = Manifest::builtin();
    for kind in ["claude", "codex"] {
        let mut entry = serde_json::to_value(&stock.kinds[kind]).unwrap();
        entry.as_object_mut().unwrap().remove("mcp_remove");
        let text = json!({"version": 1, "kinds": {kind: entry}}).to_string();
        let mut store = Store::default();
        store.load(&text, "inline", None).unwrap();
        let want = &stock.kinds[kind].mcp_remove;
        assert!(!want.is_empty());
        assert_eq!(&store.active.manifest.kinds[kind].mcp_remove, want);
    }
}

#[test]
fn an_override_that_emptied_registration_before_remove_existed_still_loads() {
    let mut entry = serde_json::to_value(&Manifest::builtin().kinds["claude"]).unwrap();
    let o = entry.as_object_mut().unwrap();
    o.remove("mcp_remove");
    o.insert("mcp_list".into(), json!([]));
    o.insert("mcp_add".into(), json!([]));
    let json_text = json!({"version": 1, "kinds": {"claude": entry}}).to_string();
    let toml_text =
        "id = \"claude\"\nversion = \"1\"\nengine = 1\n[launch]\ncommand = [\"claude\"]\n[mcp]\n";
    for text in [json_text.as_str(), toml_text] {
        let mut store = Store::default();
        store.load(text, "inline", None).unwrap();
        let kind = &store.active.manifest.kinds["claude"];
        assert!(
            kind.mcp_list.is_empty() && kind.mcp_remove.is_empty(),
            "{text}"
        );
    }
}

#[test]
fn the_action_and_setup_remove_need_consent_and_authority() {
    let z = Stand::new("remove-action");
    let rt = Runtime::new();
    rt.call("settings.set", json!({"key": "mcp.grant", "value": false}))
        .unwrap();
    rt.call(
        "agent.manifest_load",
        json!({"json": json!({"version": 1, "kinds": {"zeta": z.kind()}}).to_string()}),
    )
    .unwrap();
    z.set(&format!("{NAME}: /nonexistent-seyal/seyal-mcp\n"));

    let preview = rt
        .call("integration.unregister", json!({"kind": "zeta"}))
        .unwrap();
    assert_eq!(preview["outcome"], "preview");
    assert_eq!(preview["removable"], true);
    let denied = rt
        .call(
            "integration.unregister",
            json!({"kind": "zeta", "confirm": true}),
        )
        .unwrap_err();
    assert_eq!(denied.code, "denied");
    assert_eq!(z.ran(), "");

    let socket = common::unique_socket("remove-action");
    thread::spawn({
        let (rt, socket) = (rt.clone(), socket.clone());
        move || server::serve(rt, &socket).unwrap()
    });
    common::wait_ready(&socket);
    let setup = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_seyalctl"))
            .env("SEYAL_SOCKET", &socket)
            .env_remove("SEYAL_TOKEN")
            .env_remove("SEYAL_PANE_TOKEN")
            .arg("setup")
            .args(args)
            .output()
            .unwrap()
    };
    let out = |o: &std::process::Output| String::from_utf8_lossy(&o.stdout).into_owned();
    let dry = setup(&["zeta", "--remove", "--dry-run"]);
    assert!(dry.status.success(), "{dry:?}");
    assert!(out(&dry).contains(&format!("detach {NAME}")), "{dry:?}");
    let refused = setup(&["zeta", "--remove"]);
    assert!(!refused.status.success(), "{refused:?}");
    assert_eq!(z.ran(), "");

    rt.call("settings.set", json!({"key": "mcp.grant", "value": true}))
        .unwrap();
    let done = setup(&["zeta", "--remove"]);
    assert!(done.status.success(), "{done:?}");
    assert!(out(&done).contains("zeta: removed"), "{done:?}");
    assert!(
        out(&done).contains("integrations.auto_register"),
        "{done:?}"
    );
    assert_eq!(z.ran(), format!("detach {NAME}\n"));
    let again = setup(&["zeta", "--remove"]);
    assert!(out(&again).contains("zeta: not_registered"), "{again:?}");
    let stock = Manifest::builtin();
    let config_kind = stock
        .kinds
        .iter()
        .find(|(_, k)| k.mcp_remove_config.is_some())
        .unwrap()
        .0;
    let config_dry = setup(&[config_kind, "--remove", "--dry-run"]);
    assert!(config_dry.status.success(), "{config_dry:?}");
    assert!(out(&config_dry).contains("preview"), "{config_dry:?}");
    let result = rt
        .call("integration.unregister", json!({"kind":config_kind}))
        .unwrap();
    assert_eq!(result["outcome"], "preview");
    assert_eq!(result["removable"], true);
    assert_eq!(result["command"], json!([]));
    let why = result["why"].as_str().unwrap();
    assert!(
        why.contains(&format!("owned {NAME} entry under")),
        "{result}"
    );
    rt.shutdown(Duration::from_secs(5));
}
