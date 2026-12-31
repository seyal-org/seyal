use super::{common, dir};
use serde_json::json;
use seyal_core::{
    agents::manifest::Manifest,
    integrations::{Outcome, register_in},
};

pub(super) const LISTINGS: &[(&str, &str, &str)] = &[
    ("amp", "mcp-local.txt", "fixture-probe"),
    ("bob", "mcp-local.txt", "fixture-probe"),
    ("antigravity", "1.6.6-mcp.txt", "antigravity-evidence"),
    ("claude", "2.1.352-mcp.txt", "cc2-seyal"),
    ("codex", "0.180.0-mcp.txt", "cc2-seyal"),
    ("copilot", "1.0.129-mcp-list.txt", "seyal-dev"),
    ("droid", "mcp-local.txt", "fixture-probe"),
    ("gemini", "mcp.txt", "fixture"),
    ("opencode", "2.5.1-mcp-list.txt", "seyal-dev"),
    ("pi", "mcp.txt", "fixture"),
];

#[test]
fn recorded_mcp_listings_drive_registration_and_removal() {
    const NAME: &str = seyal_client::channel::DIR;
    const CHILD: &str = "SEYAL_TEST_REPLAY_MCP";
    if std::env::var_os(CHILD).is_none() {
        // The config-backed remover recognizes the adapter next to the running executable.
        // Give it that layout privately without touching the checkout or any installed binary.
        let dir = common::unique_dir("mcp-replay-install");
        let test = dir.join("test");
        std::fs::copy(std::env::current_exe().unwrap(), &test).unwrap();
        common::write_program(&dir.join("seyal-mcp"), "#!/bin/sh\nexit 0\n");
        let result = std::process::Command::new(test)
            .args([
                "--exact",
                "replay_mcp::recorded_mcp_listings_drive_registration_and_removal",
            ])
            .env(CHILD, "1")
            .env("XDG_CONFIG_HOME", dir.join("config"))
            .env("SEYAL_CONFIG", dir.join("settings.toml"))
            .env("SEYAL_STATE_DIR", dir.join("state"))
            .output()
            .unwrap();
        common::remove_own(&dir).unwrap();
        assert!(
            result.status.success() && String::from_utf8_lossy(&result.stdout).contains("1 passed"),
            "{}\n{}",
            String::from_utf8_lossy(&result.stdout),
            String::from_utf8_lossy(&result.stderr),
        );
        return;
    }

    let launch = std::env::current_exe().unwrap().with_file_name("seyal-mcp");
    let launch = launch.to_str().unwrap();
    let manifest = Manifest::builtin();
    for &(kind, file, probe) in LISTINGS {
        let recorded = std::fs::read_to_string(dir(kind).join(file)).unwrap();
        let listing = if let Some((_, rest)) = recorded.split_once(&format!("% {kind} mcp list\n"))
        {
            rest.split_once("exit=0").unwrap().0
        } else if let Some((_, rest)) = recorded.split_once("add exit 0\n") {
            rest.split_once("list exit 0").unwrap().0
        } else if let Some((_, rest)) = recorded.split_once("Checking MCP server health…\n") {
            rest.split_once("Removed MCP server").unwrap().0
        } else if let Some((_, rest)) =
            recorded.split_once("Added global MCP server 'cc2-seyal'.\n")
        {
            rest.split_once("Removed global MCP server").unwrap().0
        } else if let Some((_, rest)) = recorded.split_once(" (stdio)\n") {
            rest.split_once("Removed MCP server").unwrap().0
        } else {
            &recorded
        };
        assert!(listing.contains(probe), "{kind} MCP listing lacked {probe}");

        let dir = common::unique_dir("mcp-listing");
        let program = dir.join("cli");
        let builtin = &manifest.kinds[kind];
        let recipe = seyal_core::agents::manifest::KindManifest {
            command: vec![program.to_str().unwrap().to_owned()],
            mcp_list: builtin.mcp_list.clone(),
            mcp_add: builtin.mcp_add.clone(),
            mcp_remove: builtin.mcp_remove.clone(),
            mcp_remove_config: builtin.mcp_remove_config.clone(),
            ..Default::default()
        };
        let render = |name: &str| {
            listing
                .replace("<program> --mcp", launch)
                .replace("/fixture/bin/mcp-stub", launch)
                .replace("python3 mcp-probe.py", launch)
                .replace("/usr/bin/true", launch)
                .replace(probe, name)
        };
        let neighboring_servers = format!(
            "{}\nStatus {NAME} connected\n",
            render(&format!("{NAME}-other"))
        );
        std::fs::write(dir.join("other"), &neighboring_servers).unwrap();
        std::fs::write(
            dir.join("listed"),
            format!("{neighboring_servers}{}", render(NAME)),
        )
        .unwrap();

        let config = recipe.mcp_remove_config.as_ref().map(|config| {
            let root = std::path::PathBuf::from(std::env::var_os("XDG_CONFIG_HOME").unwrap());
            let parent = config.directory.iter().fold(root, |dir, part| dir.join(part));
            std::fs::create_dir_all(&parent).unwrap();
            let path = parent.join(config.files.last().unwrap());
            let owned = json!({"type":"local", "command":[launch]});
            let document = format!(
                "{{\"mcp\":{{\"servers\":{{\n  \"{NAME}\": {owned},\n  // Keep neighboring server\n  \"other\": {{\"type\":\"remote\"}}\n}}}}}}\n"
            );
            std::fs::write(dir.join("config-template"), &document).unwrap();
            (path, document)
        });

        let escape = |word: &str| format!("'{}'", word.replace('\'', "'\"'\"'"));
        let args = |form: &[String]| {
            form.iter()
                .map(|arg| arg.replace("{name}", NAME))
                .collect::<Vec<_>>()
                .join(" ")
        };
        let list = escape(&args(&recipe.mcp_list));
        let add = escape(&format!("{} {launch}", args(&recipe.mcp_add)));
        let remove = escape(&args(&recipe.mcp_remove));
        let (registered, apply_add, apply_remove) = if let Some((path, _)) = &config {
            let path = escape(path.to_str().unwrap());
            (
                format!(
                    "grep -Fq {} {path} 2>/dev/null",
                    escape(&format!("\"{NAME}\":"))
                ),
                format!("cp config-template {path}"),
                "exit 3",
            )
        } else {
            (
                "test -f registered".into(),
                "touch registered".into(),
                "rm registered",
            )
        };
        let cwd = escape(dir.to_str().unwrap());
        common::write_program(
            &program,
            format!(
                "#!/bin/sh\ncd {cwd} || exit 9\ncase \"$*\" in\n                 {list}) if {registered}; then cat listed; else cat other; fi;;\n                 {add}) {apply_add} && echo add >> operations;;\n                 {remove}) {apply_remove} && echo remove >> operations;;\n                 *) exit 2;;\nesac\n"
            ),
        );

        let rt = seyal_core::runtime::Runtime::new();
        let call = |name, params| {
            rt.call(name, params)
                .unwrap_or_else(|err| panic!("{kind} {name}: {}", err.message))
        };
        call("settings.set", json!({"key": "mcp.grant", "value": true}));
        call(
            "agent.manifest_load",
            json!({"json": json!({
            "version": 1, "kinds": {kind: recipe}
        }).to_string()}),
        );
        let projection = call("agent.manifest", json!({"registration": true}));
        let active: Manifest = serde_json::from_value(projection["registration"].clone()).unwrap();
        let register = || register_in(&active, kind, false, Some(vec![launch.to_owned()])).0;
        assert_eq!(register(), Outcome::Registered, "{kind}");
        assert_eq!(register(), Outcome::AlreadyRegistered, "{kind}");
        let operations = || std::fs::read_to_string(dir.join("operations")).unwrap();
        assert_eq!(operations(), "add\n", "{kind}");
        let preview = call("integration.unregister", json!({"kind": kind}));
        assert_eq!(preview["outcome"], "preview", "{kind}: {preview}");
        assert_eq!(operations(), "add\n", "{kind}");
        if let Some((path, original)) = &config {
            assert_eq!(&std::fs::read_to_string(path).unwrap(), original);
        }
        // Several CLIs' list rows omit the executable. Explicitly authorize removing the
        // test entry in that case. The config remover still verifies the exact launch arguments.
        let remove = || {
            call(
                "integration.unregister",
                json!({"kind": kind, "confirm": true, "any_install": true}),
            )
        };
        let result = remove();
        assert_eq!(result["outcome"], "removed", "{kind}: {result}");
        assert_eq!(remove()["outcome"], "not_registered", "{kind}");
        if let Some((path, original)) = config {
            let after = std::fs::read_to_string(&path).unwrap();
            assert!(!after.contains(&format!("\"{NAME}\":")));
            assert!(
                after.contains("// Keep neighboring server\n  \"other\": {\"type\":\"remote\"}")
            );
            assert_eq!(
                std::fs::read_to_string(path.with_extension("jsonc.before-seyal")).unwrap(),
                original
            );
            assert_eq!(operations(), "add\n", "{kind}");
        } else {
            assert_eq!(operations(), "add\nremove\n", "{kind}");
        }
        common::remove_own(&dir).unwrap();
    }
}
