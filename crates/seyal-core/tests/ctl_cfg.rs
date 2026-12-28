//! `seyalctl config ...` and `seyalctl hook ...` end to end, against temp files only (HOME and
//! SEYAL_CONFIG point into a temp directory; no daemon is reachable, so the verbs run in-process).
mod common;

use std::{path::Path, process::Command};

fn ctl(dir: &Path, args: &[&str]) -> (i32, String, String) {
    let o = ctl_command(dir, Path::new(env!("CARGO_BIN_EXE_seyalctl")))
        .args(args)
        .output()
        .unwrap();
    (
        o.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&o.stdout).to_string(),
        String::from_utf8_lossy(&o.stderr).to_string(),
    )
}

fn ctl_command(dir: &Path, exe: &Path) -> Command {
    let mut command = Command::new(exe);
    command
        .env("HOME", dir)
        .env("SEYAL_CONFIG", dir.join("seyal/config.toml"))
        .env("SEYAL_SOCKET", dir.join("none.sock"))
        .env_remove("XDG_CONFIG_HOME");
    command
}

fn tmp(name: &str) -> std::path::PathBuf {
    let d = std::env::temp_dir().join(format!("syctl-{}-{name}", std::process::id()));
    let _ = common::remove_own(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

#[test]
fn config_init_check_print_path_work_without_a_daemon_and_check_exits_1_on_problems() {
    let d = tmp("cfg");
    let file = d.join("seyal/config.toml");
    let (c, out, _) = ctl(&d, &["config", "path"]);
    assert_eq!((c, out.trim()), (0, file.to_str().unwrap()));
    assert_eq!(ctl(&d, &["config", "check"]).1.trim(), "no config file");
    assert_eq!(ctl(&d, &["config", "init"]).0, 0);
    assert!(
        std::fs::read_to_string(&file)
            .unwrap()
            .contains("version = 1")
    );
    std::fs::write(&file, "version = 1\n[term]\nfont_size = 99999\nnope = 1\n").unwrap();
    assert!(
        ctl(&d, &["config", "init"])
            .1
            .contains("\"created\": false")
    );
    assert!(
        std::fs::read_to_string(&file).unwrap().contains("99999"),
        "never overwritten"
    );
    let (c, out, _) = ctl(&d, &["config", "check"]);
    assert_eq!(c, 1);
    assert!(
        out.contains(":3: term.font_size:") && out.contains(":4: term.nope:"),
        "{out}"
    );
    std::fs::write(&file, "version = 1\n[term]\nfont_size = 18\n").unwrap();
    assert_eq!(ctl(&d, &["config", "check"]).0, 0);
    assert_eq!(ctl(&d, &["config", "bogus"]).0, 2);
}

#[test]
fn hook_install_is_a_dry_run_until_confirmed_and_uninstall_restores() {
    let d = tmp("hook");
    let f = d.join(".claude/settings.json");
    std::fs::create_dir_all(f.parent().unwrap()).unwrap();
    let original = "{\n  \"theme\": \"dark\"\n}\n";
    std::fs::write(&f, original).unwrap();
    let (c, out, _) = ctl(&d, &["hook", "install", "claude"]);
    assert_eq!(c, 0);
    assert!(
        out.contains("added ")
            && out.contains("agent hook claude UserPromptSubmit")
            && out.contains("repeat with --yes"),
        "{out}"
    );
    assert_eq!(
        std::fs::read_to_string(&f).unwrap(),
        original,
        "dry run writes nothing"
    );
    let (c, out, _) = ctl(&d, &["hook", "install", "claude", "--yes"]);
    assert_eq!(c, 0);
    assert!(out.contains("written"), "{out}");
    let text = std::fs::read_to_string(&f).unwrap();
    assert!(
        text.contains("agent hook claude UserPromptSubmit") && text.contains("# seyal-hook"),
        "{text}"
    );
    assert_eq!(
        std::fs::read_to_string(d.join(".claude/settings.json.before-seyal")).unwrap(),
        original
    );
    assert!(
        ctl(&d, &["hook", "install", "claude", "--yes"])
            .1
            .contains("already up to date")
    );
    ctl(&d, &["hook", "uninstall", "claude", "--yes"]);
    let back: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&f).unwrap()).unwrap();
    assert_eq!(back, serde_json::json!({"theme": "dark"}));
    // Codex has its own file; an unknown agent is refused.
    assert_eq!(ctl(&d, &["hook", "install", "codex", "--yes"]).0, 0);
    assert!(d.join(".codex/hooks.json").exists());
    assert_ne!(ctl(&d, &["hook", "install", "vim", "--yes"]).0, 0);
}

#[test]
fn hook_install_prints_the_missing_cli_warning_after_written() {
    let d = tmp("hook-no-cli");
    let bin = d.join("bin");
    std::fs::create_dir(&bin).unwrap();
    // The running executable can render the reply but has no sibling named seyalctl to install.
    let exe = bin.join("hook-installer");
    std::fs::copy(env!("CARGO_BIN_EXE_seyalctl"), &exe).unwrap();
    let output = ctl_command(&d, &exe)
        .env_remove("SEYAL_CLI")
        .args(["hook", "install", "codex", "--yes"])
        .output()
        .unwrap();
    assert!(output.status.success(), "{:?}", output);
    let out = String::from_utf8(output.stdout).unwrap();
    assert!(
        out.contains(": written\nwarning: no seyalctl was found"),
        "{out}"
    );
    assert!(out.contains("the installed hooks cannot report"), "{out}");
    assert!(d.join(".codex/hooks.json").is_file());
}
