//! A program that asks for the keyboard protocol while its shell's prompt is still live keeps
//! its Shift+Return: only the shell's own prompt turns it into a plain Return.
use super::*;

/// Starts a program from the shell that asks for the kitty keyboard protocol, waits for it to
/// be ready, sends Shift+Return and returns the eight bytes it read.
fn picker_bytes(
    shell: &str,
    rc: (&str, &str),
    start: impl Fn(&Arc<Runtime>, &str),
) -> Option<Vec<u8>> {
    let _env = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    if !Path::new(shell).exists() {
        common::skipped(&format!("{shell} is not installed"));
        return None;
    }
    let root = tmp("picker-keys");
    let home = root.join("home");
    std::fs::create_dir_all(home.join(".config/fish")).unwrap();
    let out = root.join("out");
    let ready = root.join("ready");
    std::fs::write(
        home.join("prog.sh"),
        format!(
            "s=$(stty -g </dev/tty); stty raw -echo </dev/tty; printf '\\033[>1u' >/dev/tty; sleep 1; : > '{}'; dd bs=1 count=8 </dev/tty > '{}' 2>/dev/null; printf '\\033[<u' >/dev/tty; stty \"$s\" </dev/tty\n",
            ready.display(),
            out.display()
        ),
    )
    .unwrap();
    std::fs::write(home.join(rc.0), rc.1).unwrap();
    use_shell(shell, &home);
    let rt = Runtime::new();
    let ws = s(&ok(&rt, "workspace.create", json!({"name":"picker"}))["workspace"]);
    let sid = s(&ok(&rt, "tab.create", json!({"workspace":ws}))["session"]);
    wait_text(&rt, &sid, "rdy>");
    start(&rt, &sid);
    until("the program to be ready", || ready.is_file());
    ok(
        &rt,
        "session.send_key",
        json!({"session":sid,"key":"Enter","shift":true}),
    );
    ok(
        &rt,
        "session.send_text",
        json!({"session":sid,"text":"qqqqqqqq"}),
    );
    until("the program's bytes", || {
        std::fs::read(&out).is_ok_and(|b| b.len() == 8)
    });
    let got = std::fs::read(&out).unwrap();
    let _ = rt.shutdown(Duration::from_secs(5));
    Some(got)
}

const SHIFT_RETURN_UNDER_THE_PROTOCOL: &str = "\x1b[13;2uq";

#[test]
fn a_program_started_from_a_zsh_key_widget_keeps_shift_return() {
    let got = picker_bytes(
        "/bin/zsh",
        (
            ".zshrc",
            "bindkey -e\nPS1='rdy> '\npick() { local x=$(sh $HOME/prog.sh); zle reset-prompt }\nzle -N pick\nbindkey '^T' pick\n",
        ),
        |rt, sid| {
            ok(
                rt,
                "session.send_key",
                json!({"session":sid,"key":"t","ctrl":true}),
            );
        },
    );
    if let Some(got) = got {
        assert_eq!(
            String::from_utf8_lossy(&got),
            SHIFT_RETURN_UNDER_THE_PROTOCOL
        );
    }
}

#[test]
fn a_program_that_replaced_bash_keeps_shift_return() {
    let got = picker_bytes(
        "/bin/bash",
        (".bash_profile", "PS1='rdy> '\n"),
        |rt, sid| send(rt, sid, "exec sh $HOME/prog.sh"),
    );
    if let Some(got) = got {
        assert_eq!(
            String::from_utf8_lossy(&got),
            SHIFT_RETURN_UNDER_THE_PROTOCOL
        );
    }
}

#[test]
fn a_program_started_from_a_fish_key_binding_keeps_shift_return() {
    let got = picker_bytes(
        "/usr/bin/fish",
        (
            ".config/fish/config.fish",
            "set -g fish_greeting\nfunction fish_prompt; echo -n 'rdy> '; end\nbind ctrl-t 'sh $HOME/prog.sh; commandline -f repaint'\n",
        ),
        |rt, sid| {
            ok(
                rt,
                "session.send_key",
                json!({"session":sid,"key":"t","ctrl":true}),
            );
        },
    );
    if let Some(got) = got {
        assert_eq!(
            String::from_utf8_lossy(&got),
            SHIFT_RETURN_UNDER_THE_PROTOCOL
        );
    }
}

/// A person's own binding for Shift+Return in fish wins over Seyal's preset that submits.
#[test]
fn a_fish_users_own_shift_return_binding_wins_over_the_preset() {
    let _env = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let fish = "/usr/bin/fish";
    if !Path::new(fish).exists() {
        common::skipped("fish is not installed");
        return;
    }
    let root = tmp("fish-own-binding");
    let home = root.join("home");
    std::fs::create_dir_all(home.join(".config/fish")).unwrap();
    std::fs::write(
        home.join(".config/fish/config.fish"),
        "set -g fish_greeting\nfunction fish_prompt; echo -n 'rdy> '; end\nbind shift-enter 'commandline -i X'\n",
    )
    .unwrap();
    use_shell(fish, &home);
    let rt = Runtime::new();
    let ws = s(&ok(&rt, "workspace.create", json!({"name":"own"}))["workspace"]);
    let sid = s(&ok(&rt, "tab.create", json!({"workspace":ws}))["session"]);
    wait_text(&rt, &sid, "rdy>");
    ok(
        &rt,
        "session.send_key",
        json!({"session":sid,"key":"Enter","shift":true}),
    );
    wait_text(&rt, &sid, "rdy> X");
    let _ = rt.shutdown(Duration::from_secs(5));
}
