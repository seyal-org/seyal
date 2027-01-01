//! Shell integration and pane environment (real zsh/bash/fish through the runtime).
mod common;

use std::{
    path::{Path, PathBuf},
    process::Command,
    sync::Arc,
    thread,
    time::{Duration, Instant},
};

use serde_json::{Value, json};
use seyal_core::{client::Client, runtime::Runtime, server};

fn ok(r: &Arc<Runtime>, m: &str, p: Value) -> Value {
    r.call(m, p)
        .unwrap_or_else(|e| panic!("{m}: {} {}", e.code, e.message))
}
fn s(v: &Value) -> String {
    v.as_str().unwrap().to_string()
}
fn until(what: &str, mut f: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(20);
    while Instant::now() < end {
        if f() {
            return;
        }
        thread::sleep(Duration::from_millis(50));
    }
    panic!("timed out waiting for {what}");
}
fn text(r: &Arc<Runtime>, sid: &str) -> String {
    ok(r, "session.read", json!({"session": sid}))["text"]
        .as_str()
        .unwrap_or("")
        .to_string()
}
fn send(r: &Arc<Runtime>, sid: &str, line: &str) {
    ok(
        r,
        "session.send_text",
        json!({"session": sid, "text": format!("{line}\n")}),
    );
}
fn wait_text(r: &Arc<Runtime>, sid: &str, needle: &str) {
    let end = Instant::now() + Duration::from_secs(20);
    while Instant::now() < end {
        if text(r, sid).contains(needle) {
            return;
        }
        thread::sleep(Duration::from_millis(50));
    }
    panic!(
        "timed out waiting for {needle:?}; screen:\n{}",
        text(r, sid)
    );
}

/// The login shell is chosen by the process environment (`SHELL`, `HOME`), so tests that change
/// it run one at a time.
static ENV_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn tmp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!(
        "ssi{}-{name}-{:x}",
        std::process::id(),
        common::unique_id()
    ));
    std::fs::create_dir_all(&d).unwrap();
    d.canonicalize().unwrap()
}

/// A runtime with its own state dir, a home directory with dotfiles, and one plain pane to split.
struct Fixture {
    rt: Arc<Runtime>,
    home: PathBuf,
    base: String,
}

const PROMPT_TEXT: &str = "user@host ~/proj ❯ ";

impl Fixture {
    fn new(shell: &str) -> Fixture {
        let root = tmp("fx");
        let home = root.join("home");
        std::fs::create_dir_all(&home).unwrap();
        let kind = Path::new(shell).file_name().unwrap().to_str().unwrap();
        // The user's own dotfiles: a marker and a prompt (a themed one, with colour and symbols).
        let rc = match kind {
            "zsh" => {
                std::fs::write(home.join(".zshenv"), "export SEYAL_TEST_ENV=zshenv-ran\n").unwrap();
                (
                    ".zshrc",
                    format!(
                        "export SEYAL_TEST_RC=zshrc-ran\nbindkey -e\nPROMPT='%F{{green}}{PROMPT_TEXT}%f'\n"
                    ),
                )
            }
            "bash" => (
                ".bash_profile",
                format!(
                    "export SEYAL_TEST_RC=bash-profile-ran\nPS1='\\[\\e[32m\\]{PROMPT_TEXT}\\[\\e[0m\\]'\n"
                ),
            ),
            _ => unreachable!(),
        };
        std::fs::write(home.join(rc.0), rc.1).unwrap();
        use_shell(shell, &home);
        let rt = Runtime::with_state(Some(root.join("state/terminal-runtime.json")));
        let ws = s(&ok(&rt, "workspace.create", json!({"name": "w"}))["workspace"]);
        let t = ok(
            &rt,
            "tab.create",
            json!({"workspace": ws, "argv": ["/bin/sh", "-c", "sleep 120"]}),
        );
        Fixture {
            rt,
            home,
            base: s(&t["pane"]),
        }
    }

    /// Splits `pane` into a login shell; `extra` adds environment variables.
    fn shell_pane(&self, pane: &str, extra: &[(&str, &str)]) -> (String, String) {
        let mut env = json!({});
        for (k, v) in extra {
            env[*k] = json!(v);
        }
        let r = ok(
            &self.rt,
            "pane.split",
            json!({"pane": pane, "dir": "right", "env": env}),
        );
        (s(&r["pane"]), s(&r["session"]))
    }

    fn prompts(&self, sid: &str) -> Value {
        ok(&self.rt, "session.prompts", json!({"session": sid}))
    }
}

/// Points the next panes at `shell` with `home` as the home directory. The caller holds ENV_LOCK.
fn use_shell(shell: &str, home: &Path) {
    // SAFETY: every test that reads or writes these variables holds ENV_LOCK.
    unsafe {
        std::env::set_var("SHELL", shell);
        std::env::set_var("HOME", home);
        std::env::remove_var("ZDOTDIR");
        std::env::remove_var("XDG_CONFIG_HOME");
        // The runner may itself be inside a Seyal pane or another terminal that sets it.
        std::env::remove_var("TERM_PROGRAM");
        std::env::set_var("SEYAL_CLI", env!("CARGO_BIN_EXE_seyalctl"));
    }
}

#[test]
fn restart_reports_a_shell_with_a_missing_interpreter_and_keeps_the_pane() {
    let _env = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let root = tmp("missing-shell-interpreter");
    let home = root.join("home");
    std::fs::create_dir_all(&home).unwrap();
    let broken_shell = root.join("broken-shell");
    std::fs::write(&broken_shell, "#!/seyal-test-missing-interpreter\nexit 0\n").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&broken_shell, std::fs::Permissions::from_mode(0o700)).unwrap();
    }
    use_shell("/bin/sh", &home);
    let state = root.join("state/runtime.json");
    let (pane_id, session_id) = {
        let rt = Runtime::with_state(Some(state.clone()));
        let ws = ok(&rt, "workspace.create", json!({"name": "w"}))["workspace"]
            .as_str()
            .unwrap()
            .to_owned();
        ok(
            &rt,
            "tab.create",
            json!({"workspace": ws, "argv": ["/bin/sh", "-c", "sleep 120"]}),
        );
        let pane = ok(&rt, "layout.get", json!({}))["model"]["panes"][0].clone();
        let _ = rt.shutdown(Duration::from_secs(5));
        (
            pane["id"].as_str().unwrap().to_owned(),
            pane["session"].as_str().unwrap().to_owned(),
        )
    };

    use_shell(broken_shell.to_str().unwrap(), &home);
    assert_eq!(
        seyal_core::pty::login_shell(),
        broken_shell.to_string_lossy()
    );
    let rt = Runtime::with_state(Some(state.clone()));
    let restored = rt.cold_restore();
    assert_eq!(restored["restored"], json!([]), "{restored}");
    assert_eq!(restored["failed"][0]["session"], session_id, "{restored}");
    let layout = ok(&rt, "layout.get", json!({}));
    assert_eq!(layout["model"]["panes"].as_array().unwrap().len(), 1);
    assert_eq!(layout["model"]["panes"][0]["id"], pane_id);
    assert_eq!(layout["model"]["panes"][0]["session"], session_id);
    assert_eq!(ok(&rt, "restore.summary", json!({}))["failed_panes"], 1);
    assert_eq!(ok(&rt, "core.health", json!({}))["restore_failed_panes"], 1);

    // A shell that launches and then exits normally is a successful restore, not a launch error.
    use_shell("/bin/sh", &home);
    std::fs::write(home.join(".profile"), "exit 0\n").unwrap();
    let restored = rt.cold_restore();
    assert_eq!(restored["failed"], json!([]), "{restored}");
    assert_eq!(restored["restored"], json!([session_id]), "{restored}");
    assert_eq!(ok(&rt, "restore.summary", json!({}))["failed_panes"], 0);
    assert_eq!(ok(&rt, "core.health", json!({}))["restore_failed_panes"], 0);
    let _ = rt.shutdown(Duration::from_secs(5));
}

fn shells() -> Vec<&'static str> {
    [
        "/bin/zsh",
        "/opt/homebrew/bin/bash",
        "/bin/bash",
        "/usr/bin/zsh",
        "/usr/bin/bash",
    ]
    .into_iter()
    .filter(|p| Path::new(p).exists())
    .collect()
}

#[test]
fn marks_status_cwd_and_user_dotfiles_work_in_real_shells() {
    let _l = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let list = shells();
    assert!(!list.is_empty(), "no zsh or bash found");
    for shell in list {
        let f = Fixture::new(shell);
        let (pane, sid) = f.shell_pane(&f.base, &[]);
        wait_text(&f.rt, &sid, PROMPT_TEXT.trim());
        // The user's dotfiles ran, and the environment says where the shell is.
        send(
            &f.rt,
            &sid,
            "echo \"rc=$SEYAL_TEST_RC pane=$SEYAL_PANE session=$SEYAL_SESSION cli=${SEYAL_CLI:+set} tok=${SEYAL_PANE_TOKEN:+set} sock=${SEYAL_SOCKET-none} integ=$SEYAL_SHELL_INTEGRATION\"",
        );
        let rc = if shell.ends_with("zsh") {
            "zshrc-ran"
        } else {
            "bash-profile-ran"
        };
        wait_text(
            &f.rt,
            &sid,
            &format!("rc={rc} pane={pane} session={sid} cli=set tok=set sock=none integ=1"),
        );
        // Commands: success, failure with a code, and one that prints.
        for cmd in ["true", "false", "echo hi", "(exit 3)"] {
            send(&f.rt, &sid, cmd);
        }
        until(&format!("{shell}: commands finished"), || {
            f.prompts(&sid)["commands_finished"].as_u64().unwrap_or(0) >= 5
        });
        let p = f.prompts(&sid);
        assert_eq!(p["last_exit"], 3, "{shell}: {p}");
        let exits: Vec<Value> = p["prompts"]
            .as_array()
            .unwrap()
            .iter()
            .map(|m| m["exit"].clone())
            .collect();
        assert!(
            exits.contains(&json!(1)),
            "{shell}: failed command mark in {exits:?}"
        );
        assert!(exits.contains(&json!(3)), "{shell}: {exits:?}");
        assert!(exits.contains(&json!(0)), "{shell}: {exits:?}");
        // The prompt jump actions find those prompts once they have scrolled away.
        send(&f.rt, &sid, "seq 1 80");
        until(&format!("{shell}: output scrolled"), || {
            f.prompts(&sid)["commands_finished"].as_u64().unwrap_or(0) >= 6
        });
        assert_eq!(
            ok(
                &f.rt,
                "session.prompt_jump",
                json!({"session": sid, "direction": "previous"})
            )["moved"],
            true
        );
        // cd, then a split opens where the shell is (a name with a space is escaped on the wire).
        let dir = f.home.join("with space");
        std::fs::create_dir_all(&dir).unwrap();
        send(&f.rt, &sid, "cd \"$HOME/with space\"");
        until(&format!("{shell}: cwd reported"), || {
            f.prompts(&sid)["cwd"] == dir.to_str().unwrap()
        });
        let (_, inherited) = f.shell_pane(&pane, &[]);
        until(&format!("{shell}: split cwd"), || {
            f.prompts(&inherited)["cwd"] == dir.to_str().unwrap()
        });
        // Not an extra echo of the escapes or anything else on screen.
        assert!(
            !text(&f.rt, &sid).contains("133;"),
            "{shell}: marks leaked as text"
        );
    }
}

#[test]
fn the_prompt_text_is_the_same_with_and_without_integration() {
    let _l = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    for shell in shells() {
        let f = Fixture::new(shell);
        let shown = |extra: &[(&str, &str)]| {
            let (_, sid) = f.shell_pane(&f.base, extra);
            wait_text(&f.rt, &sid, PROMPT_TEXT.trim());
            send(&f.rt, &sid, "echo same-output");
            until("output and next prompt", || {
                text(&f.rt, &sid).matches(PROMPT_TEXT.trim()).count() >= 2
                    && text(&f.rt, &sid).contains("same-output\n")
            });
            let t = text(&f.rt, &sid);
            (sid, t)
        };
        let (on_sid, on) = shown(&[]);
        let (off_sid, off) = shown(&[("SEYAL_SHELL_INTEGRATION", "0")]);
        // Rows are compared trimmed: only the visible characters count, no marks in them.
        let norm = |t: &str| {
            t.lines()
                .map(|l| l.trim_end().to_string())
                .filter(|l| !l.is_empty())
                .filter(|l| !l.contains("echo same-output") || l.contains(PROMPT_TEXT.trim()))
                .collect::<Vec<_>>()
        };
        assert_eq!(
            norm(&on),
            norm(&off),
            "{shell}\n--on--\n{on}\n--off--\n{off}"
        );
        // Opt-out really leaves the shell without marks; opt-in has them.
        assert!(
            f.prompts(&on_sid)["available"] == true,
            "{shell}: marks with integration"
        );
        assert!(
            f.prompts(&off_sid)["available"] == false,
            "{shell}: no marks when opted out"
        );
    }
}

#[test]
fn setting_off_and_explicit_programs_get_no_integration_but_keep_the_pane_environment() {
    let _l = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let shell = shells()[0];
    let f = Fixture::new(shell);
    ok(
        &f.rt,
        "settings.set",
        json!({"key": "terminal.shell_integration", "value": false}),
    );
    let (_, sid) = f.shell_pane(&f.base, &[]);
    wait_text(&f.rt, &sid, PROMPT_TEXT.trim());
    send(
        &f.rt,
        &sid,
        "echo \"integ=${SEYAL_SHELL_INTEGRATION-unset}\"",
    );
    wait_text(&f.rt, &sid, "integ=unset");
    assert_eq!(f.prompts(&sid)["available"], false);
    ok(
        &f.rt,
        "settings.set",
        json!({"key": "terminal.shell_integration", "value": true}),
    );
    // An explicit program is never touched; the pane variables are still there.
    let r = ok(
        &f.rt,
        "pane.split",
        json!({"pane": f.base, "dir": "down", "argv": ["/bin/sh", "-c", "echo \"x=${SEYAL_SHELL_INTEGRATION-unset} p=$SEYAL_PANE z=${ZDOTDIR-none}\"; sleep 30"]}),
    );
    wait_text(
        &f.rt,
        &s(&r["session"]),
        &format!("x=unset p={} z=none", s(&r["pane"])),
    );
}

#[test]
fn panes_start_with_the_pane_environment_setting_and_their_own_variables_win() {
    let _l = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let f = Fixture::new(shells()[0]);
    let probe = |extra: Value, tag: &str| {
        let mut p = json!({"pane": f.base, "dir": "down", "argv": ["/bin/sh", "-c",
            format!("echo \"{tag} img=${{CLAUDE_CODE_FORCE_TERMINAL_IMAGES-unset}} tp=${{TERM_PROGRAM-unset}} x=${{X_ONE-unset}} s=${{SEYAL_FORGED-unset}} n=${{NODE_OPTIONS-unset}} z=${{ZDOTDIR-unset}} d=${{DYLD_INSERT_LIBRARIES-unset}}\"; sleep 30")]});
        if !extra.is_null() {
            p["env"] = extra;
        }
        s(&ok(&f.rt, "pane.split", p)["session"])
    };
    // The default gives the setting's variable and the active profile's (`launch.pane_env`).
    let sid = probe(Value::Null, "a");
    wait_text(&f.rt, &sid, "a img=1 tp=ghostty x=unset s=unset");
    // The setting is a list; Seyal's own names and malformed entries are ignored. The profile's
    // variable is still there: a person can type the agent's name in any shell.
    ok(
        &f.rt,
        "settings.set",
        json!({"key": "terminal.pane_env", "value": "X_ONE=two words, TERM_PROGRAM=custom, bad name=1, SEYAL_FORGED=1, 9X=1, noequals, NODE_OPTIONS=--require /x, ZDOTDIR=/x, DYLD_INSERT_LIBRARIES=/x, PATH=/x"}),
    );
    let sid = probe(Value::Null, "b");
    wait_text(&f.rt, &sid, "b img=1 tp=custom x=two words s=unset");
    // Loader and start-up variables are on the safety floor: refused, whatever the setting says
    // (the machine may set its own values, so only the setting's values are looked for).
    let shown = text(&f.rt, &sid);
    assert!(
        !shown.contains("n=--require /x") && !shown.contains("z=/x") && !shown.contains("d=/x"),
        "{shown}"
    );
    // A variable the pane sets itself is never replaced.
    let sid = probe(
        json!({"X_ONE": "mine", "TERM_PROGRAM": "mine", "CLAUDE_CODE_FORCE_TERMINAL_IMAGES": "mine"}),
        "c",
    );
    wait_text(&f.rt, &sid, "c img=mine tp=mine x=mine s=unset");
    // The setting wins a name clash with a profile, so a person can switch its variable off.
    ok(
        &f.rt,
        "settings.set",
        json!({"key": "terminal.pane_env", "value": "CLAUDE_CODE_FORCE_TERMINAL_IMAGES=0"}),
    );
    let sid = probe(Value::Null, "e");
    wait_text(&f.rt, &sid, "e img=0 tp=");
    // Empty adds nothing from the setting; the profile's variable remains.
    ok(
        &f.rt,
        "settings.set",
        json!({"key": "terminal.pane_env", "value": ""}),
    );
    let sid = probe(Value::Null, "d");
    wait_text(&f.rt, &sid, "d img=1 tp=");
    // The fixture clears the inherited name, so an empty setting adds none.
    assert!(text(&f.rt, &sid).contains("d img=1 tp=unset "));
    assert!(text(&f.rt, &sid).contains(" x=unset s=unset"));
}

fn tmp_sock(rt: Arc<Runtime>) -> PathBuf {
    let dir = tmp("sock");
    std::fs::set_permissions(&dir, std::os::unix::fs::PermissionsExt::from_mode(0o700)).unwrap();
    let sock = dir.join("core.sock");
    let (rt2, s2) = (rt, sock.clone());
    thread::spawn(move || server::serve_with(rt2, &s2, &[]).unwrap());
    common::wait_ready(&sock);
    sock
}

#[test]
fn a_pane_token_cannot_reach_an_unrelated_pane_and_dies_with_its_session() {
    let rt = Runtime::new();
    let ws = s(&ok(&rt, "workspace.create", json!({"name": "w"}))["workspace"]);
    let mk = |name: &str| {
        let t = ok(
            &rt,
            "tab.create",
            json!({"workspace": ws, "name": name, "argv": ["/bin/sh", "-c", "printf 'T=%s\\n' \"$SEYAL_PANE_TOKEN\"; exec /bin/sh"]}),
        );
        until("token printed", || {
            text(&rt, &s(&t["session"])).contains("T=syt_")
        });
        let line = text(&rt, &s(&t["session"]));
        let tok = line
            .lines()
            .find_map(|l| l.strip_prefix("T="))
            .unwrap()
            .trim()
            .to_string();
        (s(&t["pane"]), s(&t["session"]), tok)
    };
    let (pa, sa, ta) = mk("a");
    let (pb, sb, _) = mk("b");
    let sock = tmp_sock(rt.clone());
    let mut c = Client::connect(&sock).unwrap();
    let g = c.call("core.auth", json!({"token": ta.clone()})).unwrap();
    assert_eq!(g["panes"], json!([pa]));
    assert_eq!(g["sessions"], json!([sa]));
    let mut scopes: Vec<String> = serde_json::from_value(g["scopes"].clone()).unwrap();
    scopes.sort();
    assert_eq!(scopes, ["input", "read", "spawn"]);
    // Its own pane: read, type, report.
    c.call("session.read", json!({"session": sa})).unwrap();
    c.call(
        "session.send_text",
        json!({"session": sa, "text": "echo own\n"}),
    )
    .unwrap();
    let rep = c
        .call(
            "pane.report",
            json!({"pane": pa, "state": "working", "message": "building"}),
        )
        .unwrap();
    assert_eq!(rep["applied"], true);
    let agent = ok(&rt, "agent.get", json!({"agent": rep["agent"]}));
    assert_eq!(agent["pane"], json!(pa));
    // Other panes, general layout changes, and broader scopes are denied.
    let denied = |c: &mut Client, m: &str, p: Value| {
        let e = c.call(m, p).expect_err(m).to_string();
        assert!(e.starts_with("denied"), "{m}: {e}");
    };
    denied(&mut c, "session.read", json!({"session": sb}));
    denied(
        &mut c,
        "session.send_text",
        json!({"session": sb, "text": "x"}),
    );
    denied(&mut c, "pane.report", json!({"pane": pb, "state": "idle"}));
    denied(&mut c, "pane.split", json!({"pane": pb, "dir": "right"}));
    denied(&mut c, "pane.close", json!({"pane": pa, "confirm": true}));
    denied(
        &mut c,
        "token.issue",
        json!({"label":"x","kind":"agent","subject":"x","scopes":["read"],"ttl_secs":60}),
    );
    // The layout is cut to the pane itself and what it started: no other pane, no full model.
    let own = c.call("layout.get", json!({})).unwrap();
    assert!(own.get("model").is_none(), "{own}");
    let panes: Vec<_> = own["panes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["pane"].clone())
        .collect();
    assert_eq!(panes, vec![json!(pa)], "{own}");
    // The CLI does the same exchange: `agent report` for its own pane.
    let out = Command::new(env!("CARGO_BIN_EXE_seyalctl"))
        .env("SEYAL_SOCKET", &sock)
        .env("SEYAL_PANE", &pa)
        .env("SEYAL_PANE_TOKEN", &ta)
        .args(["agent", "report", "idle", "all", "done"])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(
        ok(&rt, "agent.get", json!({"agent": rep["agent"]}))["reported_message"],
        "all done"
    );
    // Closing the pane ends the session; its token stops working at once, and a new
    // connection cannot use it.
    ok(&rt, "pane.close", json!({"pane": pa, "confirm": true}));
    until("token dead", || {
        c.call("session.read", json!({"session": sa})).is_err()
    });
    let mut c2 = Client::connect(&sock).unwrap();
    assert!(c2.call("core.auth", json!({"token": ta})).is_err());
}

/// A global `/etc/zshrc` (Apple ships one) runs between `.zprofile` and `.zshrc`, while ZDOTDIR
/// still points at Seyal's private directory; its `HISTFILE=${ZDOTDIR:-$HOME}/.zsh_history` aimed
/// shell history at a hidden Seyal file. zshrc.zsh must repair HISTFILE back to the user's dir.
#[test]
fn zsh_history_is_not_captured_by_seyals_private_zdotdir() {
    let Some(zsh) = ["/bin/zsh", "/usr/bin/zsh"]
        .into_iter()
        .find(|p| Path::new(p).exists())
    else {
        common::skipped("zsh is not installed");
        return;
    };
    let base = tmp("zhist");
    let (privd, user, home) = (base.join("priv"), base.join("user"), base.join("home"));
    for d in [&privd, &user, &home] {
        std::fs::create_dir_all(d).unwrap();
    }
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/shell");
    for (from, to) in [
        ("zshenv.zsh", ".zshenv"),
        ("zprofile.zsh", ".zprofile"),
        ("zshrc.zsh", ".zshrc"),
    ] {
        std::fs::copy(src.join(from), privd.join(to)).unwrap();
    }
    // zsh's order, with an Apple-style global /etc/zshrc injected between .zprofile and .zshrc.
    let script = format!(
        "_P={p}; ZDOTDIR=$_P; export SEYAL_USER_ZDOTDIR={u}; export HOME={h}; \
         builtin source $_P/.zshenv; builtin source $_P/.zprofile; \
         HISTFILE=${{ZDOTDIR:-$HOME}}/.zsh_history; \
         builtin source $_P/.zshrc; print -r -- \"$HISTFILE\"",
        p = privd.display(),
        u = user.display(),
        h = home.display()
    );
    let out = Command::new(zsh)
        .args(["-f", "-c", &script])
        .output()
        .unwrap();
    let hist = String::from_utf8_lossy(&out.stdout);
    let hist = hist.trim();
    assert_eq!(
        hist,
        user.join(".zsh_history").to_str().unwrap(),
        "history must land in the user's dir, not Seyal's private ZDOTDIR"
    );
    assert!(
        !hist.starts_with(privd.to_str().unwrap()),
        "history still captured by the private directory: {hist}"
    );
}

/// Sources `zshrc.zsh` with history pointing into the private directory, as after a global
/// `/etc/zshrc`. `tools` are stand-ins found first on `PATH`; `$DEST` is the user's history file.
fn migrate_history(zsh: &str, base: &Path, tools: &[(&str, &str)]) {
    use std::os::unix::fs::PermissionsExt;
    let (privd, user, bin) = (base.join("priv"), base.join("user"), base.join("bin"));
    let _ = common::remove_own(&bin);
    for d in [&privd, &user, &bin] {
        std::fs::create_dir_all(d).unwrap();
    }
    for (name, body) in tools {
        let tool = bin.join(name);
        std::fs::write(&tool, format!("#!/bin/sh\n{body}\n")).unwrap();
        std::fs::set_permissions(&tool, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let script = "_seyal_priv=$1; _seyal_uzd=; HISTFILE=$1/.zsh_history; builtin source $2";
    let out = Command::new(zsh)
        .args(["-f", "-c", script, "zsh"])
        .arg(&privd)
        .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("src/shell/zshrc.zsh"))
        .env("HOME", &user)
        .env_remove("ZDOTDIR")
        .env("DEST", user.join(".zsh_history"))
        .env(
            "PATH",
            format!("{}:{}", bin.display(), std::env::var("PATH").unwrap()),
        )
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
}

#[test]
fn zsh_history_migration_never_replaces_a_file_and_never_loses_lines() {
    let Some(zsh) = ["/bin/zsh", "/usr/bin/zsh"]
        .into_iter()
        .find(|p| Path::new(p).exists())
    else {
        common::skipped("zsh is not installed");
        return;
    };
    let read = |p: PathBuf| std::fs::read_to_string(p).ok();
    let start = |name: &str| {
        let base = tmp(name);
        std::fs::create_dir_all(base.join("priv")).unwrap();
        std::fs::create_dir_all(base.join("user")).unwrap();
        std::fs::write(base.join("priv/.zsh_history"), "old\n").unwrap();
        base
    };
    let old = |b: &Path| read(b.join("priv/.zsh_history"));
    let new = |b: &Path| read(b.join("user/.zsh_history"));

    // Moved when there is nothing at the destination.
    let b = start("zmv");
    migrate_history(zsh, &b, &[]);
    assert_eq!((old(&b), new(&b).as_deref()), (None, Some("old\n")));

    // A history file another shell creates just before the move is kept, and so is the old one.
    let b = start("zrace");
    let tools = ["ln", "mv", "cat"].map(|t| {
        let body = format!("[ -e \"$DEST\" ] || echo newer >\"$DEST\"\nexec /bin/{t} \"$@\"");
        (t, body)
    });
    let tools: Vec<(&str, &str)> = tools.iter().map(|(t, b)| (*t, b.as_str())).collect();
    migrate_history(zsh, &b, &tools);
    assert_eq!(new(&b).as_deref(), Some("newer\n"));
    assert_eq!(old(&b).as_deref(), Some("old\n"));

    // A link to somewhere not there at the moment stays a link.
    let b = start("zlink");
    let dest = b.join("user/.zsh_history");
    std::os::unix::fs::symlink(b.join("unmounted/history"), &dest).unwrap();
    migrate_history(zsh, &b, &[]);
    assert!(dest.is_symlink());
    assert_eq!(old(&b).as_deref(), Some("old\n"));

    // Where the old file cannot be linked into place (another file system), the lines are
    // copied, private to the person, while both the source and any earlier backup are kept.
    let across = "case $2 in */priv/*) exit 1;; esac\nexec /bin/ln \"$@\"";
    let b = start("zxdev");
    let backup = b.join("priv/.zsh_history.moved");
    std::fs::write(&backup, "earlier\n").unwrap();
    migrate_history(zsh, &b, &[("ln", across)]);
    assert_eq!(new(&b).as_deref(), Some("old\n"));
    assert_eq!(old(&b).as_deref(), Some("old\n"));
    assert_eq!(read(backup).as_deref(), Some("earlier\n"));
    use std::os::unix::fs::PermissionsExt;
    let mode = std::fs::metadata(b.join("user/.zsh_history"))
        .unwrap()
        .permissions();
    assert_eq!(mode.mode() & 0o777, 0o600);
    let names = |b: &Path| std::fs::read_dir(b.join("user")).unwrap().count();
    assert_eq!(names(&b), 1, "no working file is left");

    // A copy that stops part way leaves the old file, no partial destination and no working
    // file, so a later shell can still move it.
    let b = start("zfail");
    migrate_history(zsh, &b, &[("ln", across), ("cat", "printf ol; exit 1")]);
    assert_eq!(old(&b).as_deref(), Some("old\n"));
    assert_eq!((new(&b), names(&b)), (None, 0));
    migrate_history(zsh, &b, &[]);
    assert_eq!(new(&b).as_deref(), Some("old\n"));
}

#[test]
fn zsh_runs_the_dotfiles_of_a_zdotdir_the_user_set_and_gives_it_back() {
    let _l = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let Some(zsh) = ["/bin/zsh", "/usr/bin/zsh"]
        .into_iter()
        .find(|p| Path::new(p).exists())
    else {
        common::skipped("zsh is not installed");
        return;
    };
    let f = Fixture::new(zsh);
    // The user keeps their dotfiles elsewhere; their .zshenv even moves ZDOTDIR again.
    let first = tmp("zd1");
    let second = tmp("zd2");
    std::fs::write(
        first.join(".zshenv"),
        format!(
            "export SEYAL_T_ENV=one\nexport ZDOTDIR={}\n",
            second.display()
        ),
    )
    .unwrap();
    std::fs::write(
        second.join(".zshrc"),
        "export SEYAL_T_RC=two\nPROMPT='zd> '\n",
    )
    .unwrap();
    std::fs::write(second.join(".zlogin"), "export SEYAL_T_LOGIN=three\n").unwrap();
    // SAFETY: ENV_LOCK is held.
    unsafe { std::env::set_var("ZDOTDIR", &first) };
    let (_, sid) = f.shell_pane(&f.base, &[]);
    wait_text(&f.rt, &sid, "zd>");
    send(
        &f.rt,
        &sid,
        "echo \"$SEYAL_T_ENV $SEYAL_T_RC $SEYAL_T_LOGIN zd=${ZDOTDIR:t}\"",
    );
    wait_text(
        &f.rt,
        &sid,
        &format!(
            "one two three zd={}",
            second.file_name().unwrap().to_str().unwrap()
        ),
    );
    until("marks", || f.prompts(&sid)["available"] == true);
    // SAFETY: ENV_LOCK is held.
    unsafe { std::env::remove_var("ZDOTDIR") };
}

#[test]
fn zsh_keeps_the_fpath_path_and_hooks_a_user_sets_in_their_zshrc() {
    let _l = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let Some(zsh) = ["/bin/zsh", "/usr/bin/zsh"]
        .into_iter()
        .find(|p| Path::new(p).exists())
    else {
        common::skipped("zsh is not installed");
        return;
    };
    let f = Fixture::new(zsh);
    // `typeset` and these changes run at the top level of the user's file: they must still be
    // in effect once the shell is at its prompt, or plugins that depend on them break.
    std::fs::write(
        f.home.join(".zshrc"),
        "typeset -U path fpath\n\
         fpath=(/seyal-test-fpath $fpath)\n\
         path=(/seyal-test-path $path)\n\
         seyal_test_hook() { :; }\n\
         precmd_functions+=(seyal_test_hook)\n\
         PROMPT='zs> '\n",
    )
    .unwrap();
    let (_, sid) = f.shell_pane(&f.base, &[]);
    wait_text(&f.rt, &sid, "zs>");
    send(
        &f.rt,
        &sid,
        "echo \"fp=${fpath[(r)/seyal-test-fpath]} path=${path[(r)/seyal-test-path]} hook=${precmd_functions[(r)seyal_test_hook]}\"",
    );
    wait_text(
        &f.rt,
        &sid,
        "fp=/seyal-test-fpath path=/seyal-test-path hook=seyal_test_hook",
    );
    until("marks", || f.prompts(&sid)["available"] == true);
}

fn cursor(r: &Arc<Runtime>, sid: &str) -> (u64, u64) {
    let v = ok(r, "session.screen", json!({"session": sid}));
    (
        v["cursor"]["x"].as_u64().unwrap(),
        v["cursor"]["y"].as_u64().unwrap(),
    )
}
fn type_text(r: &Arc<Runtime>, sid: &str, t: &str) {
    ok(r, "session.type_text", json!({"session": sid, "text": t}));
}
fn click(r: &Arc<Runtime>, sid: &str, x: u64, y: u64) -> i64 {
    ok(
        r,
        "session.click_cursor",
        json!({"session": sid, "x": x, "y": y}),
    )["moved"]
        .as_i64()
        .unwrap()
}
fn flat(r: &Arc<Runtime>, sid: &str) -> String {
    text(r, sid).replace('\n', "")
}
fn clear_line(r: &Arc<Runtime>, sid: &str) {
    // End of line, then everything before the cursor: works whatever ^U is bound to.
    ok(
        r,
        "session.send_key",
        json!({"session": sid, "key": "e", "ctrl": true}),
    );
    ok(
        r,
        "session.send_key",
        json!({"session": sid, "key": "u", "ctrl": true}),
    );
}

#[test]
fn a_click_on_the_command_line_moves_the_shells_cursor() {
    let _l = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let list = shells();
    assert!(!list.is_empty(), "no zsh or bash found");
    for shell in list {
        let f = Fixture::new(shell);
        let (_, sid) = f.shell_pane(&f.base, &[]);
        let r = &f.rt;
        wait_text(r, &sid, PROMPT_TEXT.trim());
        // The mark where the prompt ends arrives with the first prompt.
        until(&format!("{shell}: prompt end marked"), || {
            !ok(r, "session.screen", json!({"session": sid}))["input_start"].is_null()
        });
        let (px, py) = cursor(r, &sid);
        let cols = ok(r, "session.read", json!({"session": sid}))["cols"]
            .as_u64()
            .unwrap();

        // Click inside the typed text, then type: it lands there.
        type_text(r, &sid, "echo abcdefghij");
        wait_text(r, &sid, "echo abcdefghij");
        assert_eq!(click(r, &sid, px + 8, py), -7, "{shell}");
        type_text(r, &sid, "X");
        wait_text(r, &sid, "echo abcXdefghij");

        // After the edit the cursor is in the middle; click to the left and to the right of it.
        assert_eq!(click(r, &sid, px + 5, py), -4, "{shell}");
        type_text(r, &sid, "Y");
        wait_text(r, &sid, "echo YabcXdefghij");
        assert_eq!(click(r, &sid, px + 10, py), 4, "{shell}");
        type_text(r, &sid, "Z");
        wait_text(r, &sid, "echo YabcXZdefghij");

        // The prompt's own text and the region past the line: nothing moves / the end.
        assert_eq!(click(r, &sid, 2, py), 0, "{shell}: prompt text");
        assert_ne!(click(r, &sid, cols - 1, py), 0, "{shell}: past the end");
        type_text(r, &sid, "E");
        wait_text(r, &sid, "echo YabcXZdefghijE");

        // Wide characters are one step each.
        clear_line(r, &sid);
        type_text(r, &sid, "echo 漢字漢字ab");
        wait_text(r, &sid, "echo 漢字漢字ab");
        click(r, &sid, px + 5 + 8, py);
        type_text(r, &sid, "Q");
        wait_text(r, &sid, "echo 漢字漢字Qab");

        // A command wrapped over several rows.
        clear_line(r, &sid);
        let digits: String = "0123456789".repeat(12);
        type_text(r, &sid, &format!("echo {digits}"));
        wait_text(r, &sid, &digits[digits.len() - 5..]);
        let (_, end_y) = cursor(r, &sid);
        assert!(end_y > py, "{shell}: the line wrapped");
        // Row py + 1, column 3: the text offset is what is left of the first row plus 3.
        click(r, &sid, 3, py + 1);
        type_text(r, &sid, "@");
        let offset = (cols - px - 5) + 3;
        let mut want = digits.clone();
        want.insert(offset as usize, '@');
        wait_text_flat(r, &sid, &format!("echo {want}"));

        // Output rows are never a target, and the setting turns it off.
        clear_line(r, &sid);
        send(r, &sid, "echo marker-output");
        let end = Instant::now() + Duration::from_secs(20);
        while !(text(r, &sid).lines().any(|l| l.trim() == "marker-output")
            && f.prompts(&sid)["commands_finished"].as_u64().unwrap_or(0) >= 1)
        {
            assert!(
                Instant::now() < end,
                "{shell}: no output row and new prompt:\n{}",
                text(r, &sid)
            );
            thread::sleep(Duration::from_millis(50));
        }
        thread::sleep(Duration::from_millis(300));
        let rows = text(r, &sid);
        let out_row = rows
            .lines()
            .position(|l| l.trim() == "marker-output")
            .unwrap() as u64;
        assert_eq!(click(r, &sid, 3, out_row), 0, "{shell}: output row");
        ok(
            r,
            "settings.set",
            json!({"key": "terminal.click_to_move_cursor", "value": false}),
        );
        let (px, py) = cursor(r, &sid);
        type_text(r, &sid, "echo off");
        wait_text(r, &sid, "echo off");
        assert_eq!(click(r, &sid, px + 6, py), 0, "{shell}: setting off");
    }
}

fn wait_text_flat(r: &Arc<Runtime>, sid: &str, needle: &str) {
    let end = Instant::now() + Duration::from_secs(20);
    while Instant::now() < end {
        if flat(r, sid).contains(needle) {
            return;
        }
        thread::sleep(Duration::from_millis(50));
    }
    panic!(
        "timed out waiting for {needle:?}; screen:\n{}",
        text(r, sid)
    );
}

fn press(r: &Arc<Runtime>, sid: &str, key: &str, mods: Value) {
    let mut p = json!({"session": sid, "key": key});
    for (k, v) in mods.as_object().unwrap() {
        p[k] = v.clone();
    }
    ok(r, "session.send_key", p);
}

#[test]
fn command_and_option_keys_edit_the_line_in_real_shells() {
    let _l = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    for shell in shells() {
        let f = Fixture::new(shell);
        let (_, sid) = f.shell_pane(&f.base, &[]);
        let r = &f.rt;
        wait_text(r, &sid, PROMPT_TEXT.trim());
        type_text(r, &sid, "echo one two three");
        wait_text(r, &sid, "echo one two three");
        // Option+Left twice: before "two"; typing lands there.
        press(r, &sid, "Left", json!({"alt": true}));
        press(r, &sid, "Left", json!({"alt": true}));
        type_text(r, &sid, "A");
        wait_text(r, &sid, "echo one Atwo three");
        // Command+Left / Right: start and end of the line.
        press(r, &sid, "Left", json!({"logo": true}));
        type_text(r, &sid, "S");
        wait_text(r, &sid, "Secho one Atwo three");
        press(r, &sid, "Right", json!({"logo": true}));
        type_text(r, &sid, "E");
        wait_text(r, &sid, "Secho one Atwo threeE");
        // Option+Backspace deletes the word before the cursor (the word with the E).
        press(r, &sid, "Backspace", json!({"alt": true}));
        until(&format!("{shell}: word deleted"), || {
            let t = text(r, &sid);
            t.contains("Secho one Atwo") && !t.contains("three")
        });
        // Command+Backspace deletes to the line start.
        press(r, &sid, "Backspace", json!({"logo": true}));
        type_text(r, &sid, "echo done");
        until(&format!("{shell}: line replaced"), || {
            let t = text(r, &sid);
            t.contains("❯ echo done") && !t.contains("Atwo")
        });
    }
}

/// The prompt report a Kubernetes pane's badge rests on, in each installed shell: the pane's own
/// KUBECONFIG, one the person exports (here also from a hook that runs at each prompt, as a
/// directory environment tool does), and back.
#[test]
fn a_kube_pane_reports_a_changed_kubeconfig_in_real_shells() {
    let _l = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut list = shells();
    list.extend(
        ["/usr/bin/fish", "/bin/fish", "/opt/homebrew/bin/fish"]
            .into_iter()
            .find(|p| Path::new(p).exists()),
    );
    for shell in list {
        let root = tmp("kube");
        let home = root.join("home");
        std::fs::create_dir_all(home.join(".config/fish")).unwrap();
        let hook = root.join("hook-on");
        let flag = hook.display();
        std::fs::write(
            home.join(".zshrc"),
            format!("setopt sh_glob\nPROMPT='$ '\n_h() {{ [[ -e '{flag}' ]] && export KUBECONFIG=/from/hook }}\nprecmd_functions+=(_h)\n"),
        )
        .unwrap();
        std::fs::write(
            home.join(".bash_profile"),
            format!("PS1='$ '\n_h() {{ [ -e '{flag}' ] && export KUBECONFIG=/from/hook; }}\nPROMPT_COMMAND=_h\n"),
        )
        .unwrap();
        std::fs::write(
            home.join(".config/fish/config.fish"),
            format!("function _h --on-event fish_prompt\n  test -e '{flag}'; and set -gx KUBECONFIG /from/hook\nend\n"),
        )
        .unwrap();
        use_shell(shell, &home);
        let kubectl = root.join("kubectl");
        std::fs::write(
            &kubectl,
            "#!/bin/sh\necho '{\"clusters\":[{\"name\":\"c\",\"cluster\":{}}],\"users\":[{\"name\":\"u\",\"user\":{}}],\"contexts\":[{\"name\":\"dev\",\"context\":{\"cluster\":\"c\",\"user\":\"u\"}}]}'\n",
        )
        .unwrap();
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&kubectl, std::fs::Permissions::from_mode(0o755)).unwrap();
        let config = root.join("config.yaml");
        std::fs::write(&config, "").unwrap();
        let rt = Runtime::with_state(Some(root.join("state/terminal-runtime.json")));
        for (key, value) in [
            ("kube.kubectl_path", &kubectl),
            ("kube.kubeconfig", &config),
        ] {
            ok(
                &rt,
                "settings.set",
                json!({"key": key, "value": value.to_str().unwrap()}),
            );
        }
        ok(
            &rt,
            "pane.new",
            json!({"argv": ["/bin/sh", "-c", "sleep 120"]}),
        );
        let opened = ok(&rt, "kube.open_pane", json!({"context": "dev"}));
        let (pane, sid) = (s(&opened["pane"]), s(&opened["session"]));
        let source = || s(&ok(&rt, "kube.pane_context", json!({"pane": pane}))["source"]);
        let expect = |want: &str, what: &str| {
            until(&format!("{shell}: {what}"), || source() == want);
        };
        expect("open_pane", "the pane's context");
        let (export, keep, restore) = if shell.ends_with("fish") {
            (
                "set -gx KUBECONFIG /elsewhere",
                "set -g KEEP $KUBECONFIG",
                "set -gx KUBECONFIG $KEEP",
            )
        } else {
            (
                "export KUBECONFIG=/elsewhere",
                "KEEP=$KUBECONFIG",
                "export KUBECONFIG=$KEEP",
            )
        };
        send(&rt, &sid, keep);
        let finished = || {
            ok(&rt, "session.screen", json!({"session": sid}))["commands_finished"]
                .as_u64()
                .unwrap_or(0)
        };
        // The context is unknown while any command runs: look only once the prompt is back.
        let settled_unknown = |line: &str, what: &str| {
            let before = finished();
            send(&rt, &sid, line);
            until(&format!("{shell}: {what}"), || finished() > before);
            std::thread::sleep(std::time::Duration::from_millis(500));
            assert_eq!(source(), "unknown", "{shell}: {what}");
        };
        settled_unknown(export, "after an export");
        send(&rt, &sid, restore);
        expect("open_pane", "after restoring it");
        std::fs::write(&hook, "").unwrap();
        settled_unknown("true", "after a prompt hook changed it");
        // A shell that takes this one's place and marks its own prompts reports nothing. The
        // system bash on macOS marks no command start, which the docs list as a limit.
        if !(cfg!(target_os = "macos") && shell == "/bin/bash") {
            std::fs::remove_file(&hook).unwrap();
            send(&rt, &sid, restore);
            expect("open_pane", "restored once more");
            send(
                &rt,
                &sid,
                "exec sh -c 'printf \"\\033]133;A\\007\"; sleep 30'",
            );
            std::thread::sleep(std::time::Duration::from_secs(1));
            assert_eq!(source(), "unknown", "{shell}: after exec");
        }
    }
}

fn modified_returns_in_shell(name: &str) {
    let _env = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let path = std::env::var_os("PATH").unwrap_or_default();
    let Some(shell) = std::env::split_paths(&path)
        .map(|dir| dir.join(name))
        .find(|path| path.is_absolute() && path.is_file())
    else {
        common::skipped(&format!("{name} is not installed on PATH"));
        return;
    };
    let root = tmp("modified-return");
    let home = root.join("home");
    std::fs::create_dir_all(home.join(".config/fish")).unwrap();
    std::fs::write(home.join(".zshrc"), "bindkey -e\nPS1='return-ready> '\n").unwrap();
    std::fs::write(home.join(".bash_profile"), "PS1='return-ready> '\n").unwrap();
    std::fs::write(
        home.join(".config/fish/config.fish"),
        "set -g fish_greeting\nfunction fish_prompt; echo -n 'return-ready> '; end\n",
    )
    .unwrap();
    use_shell(shell.to_str().unwrap(), &home);
    let rt = Runtime::new();
    let ws = s(&ok(&rt, "workspace.create", json!({"name": "return"}))["workspace"]);
    let sid = s(&ok(&rt, "tab.create", json!({"workspace": ws}))["session"]);
    let prompt_count = || {
        ok(&rt, "session.prompts", json!({"session": sid}))["prompts"]
            .as_array()
            .map_or(0, Vec::len)
    };
    let typed = |text: &str| {
        ok(
            &rt,
            "session.type_text",
            json!({"session": sid, "text": text}),
        );
    };
    let enter = |modifier: &str| {
        ok(
            &rt,
            "session.send_key",
            json!({"session": sid, "key": "Enter", (modifier): true}),
        );
    };
    wait_text(&rt, &sid, "return-ready>");
    assert!(prompt_count() > 0, "{name} did not report its prompt");
    for modifier in ["shift", "ctrl"] {
        let output = root.join(modifier);
        let old = prompt_count();
        typed(&format!("printf '%s' ready > '{}'", output.display()));
        enter(modifier);
        until(modifier, || {
            std::fs::read(&output).is_ok_and(|b| b == b"ready")
        });
        until("fresh prompt", || prompt_count() > old);

        let output = root.join(format!("{modifier}-continuation"));
        let old = prompt_count();
        typed("printf '%s' 'first");
        enter(modifier);
        typed(&format!("second' > '{}'", output.display()));
        enter(modifier);
        until("continuation", || {
            std::fs::read(&output).is_ok_and(|b| b == b"first\nsecond")
        });
        until("fresh prompt", || prompt_count() > old);
    }
    let _ = rt.shutdown(Duration::from_secs(5));
}

#[test]
fn modified_return_submits_zsh_prompt_and_continuation() {
    modified_returns_in_shell("zsh");
}

#[test]
fn modified_return_submits_bash_prompt_and_continuation() {
    modified_returns_in_shell("bash");
}

#[test]
fn modified_return_submits_fish_prompt_and_continuation() {
    modified_returns_in_shell("fish");
}

#[test]
fn zsh_prompt_widget_and_inline_picker_receive_their_keys() {
    let _env = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let path = std::env::var_os("PATH").unwrap_or_default();
    let Some(shell) = std::env::split_paths(&path)
        .map(|dir| dir.join("zsh"))
        .find(|path| path.is_absolute() && path.is_file())
    else {
        common::skipped("zsh is not installed on PATH");
        return;
    };
    let root = tmp("prompt-keys");
    let home = root.join("home");
    std::fs::create_dir_all(&home).unwrap();
    let widget = root.join("widget");
    let picker = root.join("picker");
    let ready = root.join("ready");
    std::fs::write(
        home.join(".zshrc"),
        format!(
            "bindkey -e\nPS1='prompt-keys> '\nrecord_return() {{ printf '%s' widget > '{}'; }}\n\
             zle -N record_return\nbindkey $'\\e\\r' record_return\n\
             inline_picker() {{ local saved=$(stty -g); stty raw -echo; : > '{}'; \
             dd bs=1 count=23 > '{}' 2>/dev/null; stty \"$saved\"; }}\n",
            widget.display(),
            ready.display(),
            picker.display(),
        ),
    )
    .unwrap();
    use_shell(shell.to_str().unwrap(), &home);
    let rt = Runtime::new();
    let ws = s(&ok(&rt, "workspace.create", json!({"name":"prompt keys"}))["workspace"]);
    let sid = s(&ok(&rt, "tab.create", json!({"workspace":ws}))["session"]);
    wait_text(&rt, &sid, "prompt-keys>");
    assert!(
        !ok(&rt, "session.prompts", json!({"session":sid}))["prompts"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    let option_return = || {
        ok(
            &rt,
            "session.send_key",
            json!({"session":sid,"key":"Enter","alt":true}),
        );
    };
    option_return();
    until("zsh widget received Option-Return", || {
        std::fs::read(&widget).is_ok_and(|bytes| bytes == b"widget")
    });

    send(&rt, &sid, "inline_picker");
    until("inline picker reading", || ready.is_file());
    // This picker runs inline from the shell prompt and receives the literal terminal bytes.
    option_return();
    for modifier in ["shift", "ctrl"] {
        ok(
            &rt,
            "session.send_key",
            json!({"session":sid,"key":"Enter",(modifier):true}),
        );
    }
    ok(&rt, "session.send_key", json!({"session":sid,"key":"q"}));
    until("inline picker received Option-Return and q", || {
        std::fs::read(&picker).is_ok_and(|bytes| bytes == b"\x1b\r\x1b[27;2;13~\x1b[27;5;13~q")
    });
    let _ = rt.shutdown(Duration::from_secs(5));
}

#[test]
fn command_results_zsh_use_shell_text_and_retained_output() {
    let _env = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let fx = Fixture::new("/bin/zsh");
    let mut rc = std::fs::OpenOptions::new()
        .append(true)
        .open(fx.home.join(".zshrc"))
        .unwrap();
    use std::io::Write as _;
    writeln!(
        rc,
        "RPROMPT='RIGHT PROMPT'; PROMPT=$'top line\\n%F{{green}}{PROMPT_TEXT}%f'"
    )
    .unwrap();
    let (_, sid) = fx.shell_pane(&fx.base, &[]);
    wait_text(&fx.rt, &sid, PROMPT_TEXT);
    let empty = ok(&fx.rt, "session.command_results", json!({"session": sid}));
    assert_eq!(empty["items"], json!([]));

    let line = "x".repeat(400);
    let command = format!(
        "{{\n\tprintf '\\033[31m%s\\033[0m\\n' 'été';\n\tprintf '%s\\n' '{line}';\n\tfalse;\n}}"
    );
    send(&fx.rt, &sid, &command);
    until("finished command", || {
        ok(&fx.rt, "session.command_results", json!({"session": sid}))["items"]
            .as_array()
            .is_some_and(|rows| !rows.is_empty())
    });
    let result = ok(
        &fx.rt,
        "session.copy_command",
        json!({"session": sid, "part":"both"}),
    );
    assert_eq!(result["text"], format!("{command}\nété\n{line}"));
    assert_eq!(result["lines"], 7);
    assert_eq!(result["result"]["exit"], 1);
    assert_eq!(result["result"]["output_lines"], 2);

    send(
        &fx.rt,
        &sid,
        "awk 'BEGIN {for (i=1; i<=10000; i++) print i}'",
    );
    until("10,000 lines", || {
        fx.rt
            .call("session.copy_command", json!({"session": sid}))
            .is_ok_and(|result| result["lines"] == 10000)
    });
    let result = ok(&fx.rt, "session.copy_command", json!({"session": sid}));
    let text = result["text"].as_str().unwrap();
    assert_eq!(text.lines().next(), Some("1"));
    assert_eq!(text.lines().last(), Some("10000"));
    assert_eq!(text.lines().count(), 10000);
    assert_eq!(result["beginning_gone"], false);
}

#[test]
fn command_results_unintegrated_pane_has_no_results() {
    let rt = Runtime::new();
    let s = ok(
        &rt,
        "session.create",
        json!({"argv":["/bin/sh", "-c", "printf 'plain program\\n'; sleep 10"]}),
    );
    let sid = s["session"].as_str().unwrap();
    wait_text(&rt, sid, "plain program");
    let list = ok(&rt, "session.command_results", json!({"session": sid}));
    assert_eq!(list, json!({"items":[]}));
    assert_eq!(
        rt.call("session.copy_command", json!({"session": sid}))
            .unwrap_err()
            .code,
        "command_unavailable"
    );
}

#[test]
fn command_results_report_pruned_beginning_and_enforce_the_session_grant() {
    let _env = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let fx = Fixture::new("/bin/zsh");
    ok(
        &fx.rt,
        "settings.set",
        json!({"key":"term.scrollback_bytes", "value":100_000}),
    );
    ok(
        &fx.rt,
        "privacy.config",
        json!({"redact":["copy-private-fixture"]}),
    );
    let (_, sid) = fx.shell_pane(&fx.base, &[]);
    wait_text(&fx.rt, &sid, PROMPT_TEXT.trim_end());
    send(
        &fx.rt,
        &sid,
        "awk 'BEGIN {for (i=1; i<=20000; i++) print i, \"copy-private-fixture\"}'",
    );
    until("trimmed command result", || {
        !ok(&fx.rt, "session.command_results", json!({"session": sid}))["items"]
            .as_array()
            .unwrap()
            .is_empty()
    });
    let result = ok(
        &fx.rt,
        "session.copy_command",
        json!({"session":sid,"part":"both"}),
    );
    assert_eq!(result["beginning_gone"], true);
    assert!(result["result"]["output_start"].is_null());
    let copied = result["text"].as_str().unwrap();
    assert!(!copied.contains("copy-private-fixture"));
    assert!(copied.ends_with("20000 ***"));
    assert_eq!(
        copied.lines().count(),
        result["lines"].as_u64().unwrap() as usize
    );
    assert!(result["lines"].as_u64().unwrap() < 20_001);
    let chosen = result["result"]["id"].as_u64().unwrap();

    use seyal_core::access::{Caller, with_caller};
    let other = ok(&fx.rt, "session.create", json!({"argv": ["/bin/sh"]}))["session"]
        .as_str()
        .unwrap()
        .to_owned();
    let grant: Caller =
        serde_json::from_value(json!({"scopes":["read"],"sessions":[sid]})).unwrap();
    with_caller(Some(grant), || {
        let result = ok(
            &fx.rt,
            "session.copy_command",
            json!({"session":sid,"id":chosen}),
        );
        assert_eq!(result["beginning_gone"], true);
        for method in ["session.command_results", "session.copy_command"] {
            let error = fx.rt.call(method, json!({"session": other})).unwrap_err();
            assert_eq!(error.code, "denied");
        }
    });
}
