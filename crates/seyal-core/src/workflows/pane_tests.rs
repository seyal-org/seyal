//! Runs in a pane of their own, with real shells and real panes in a throwaway state folder.
use super::{fill::Shell, pane_run};
use crate::sync::LockExt;
use crate::{
    runtime::Runtime,
    test_support::{remove_own, unique_dir},
};
use serde_json::{Value, json};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};

/// Alive and not a zombie (a zombie waits for a parent that never looks, as in a container).
fn running(pid: i32) -> bool {
    if let Ok(stat) = std::fs::read_to_string(format!("/proc/{pid}/stat")) {
        return !stat
            .rsplit(')')
            .next()
            .unwrap_or("")
            .trim_start()
            .starts_with('Z');
    }
    crate::childenv::pid_alive(pid)
}

fn wait_until(what: &str, mut done: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(20);
    while !done() {
        assert!(Instant::now() < end, "timed out: {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}
fn row(rt: &Arc<Runtime>, id: &Value) -> Value {
    rt.call("workflow.runs", json!({}))
        .unwrap()
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["run_id"] == *id)
        .unwrap()
        .clone()
}
fn wait_for(rt: &Arc<Runtime>, id: &Value, done: impl Fn(&Value) -> bool) -> Value {
    let mut last = json!(null);
    wait_until("run state", || {
        last = row(rt, id);
        done(&last)
    });
    last
}
fn screen(rt: &Arc<Runtime>, _pane: &Value) -> String {
    let ids: Vec<String> = rt.sessions.locked().keys().cloned().collect();
    ids.iter()
        .filter_map(|id| rt.call("session.read", json!({"session": id})).ok())
        .map(|text| text.to_string())
        .collect()
}

struct Fixture {
    dir: PathBuf,
    rt: Arc<Runtime>,
    state: PathBuf,
}
impl Fixture {
    fn new() -> Self {
        let dir = unique_dir("pane-run");
        let state = unique_dir("pane-run-state");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::create_dir_all(&state).unwrap();
        let rt = Runtime::try_with_state(Some(state.join("layout.json"))).unwrap();
        Self { dir, rt, state }
    }
    /// A `zsh` that starts the real one with a private home and start files.
    fn zsh(&self, zshrc: &str) -> PathBuf {
        let home = self.dir.join("home");
        std::fs::create_dir_all(&home).unwrap();
        std::fs::write(home.join(".zshrc"), zshrc).unwrap();
        let bin = self.dir.join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        let path = bin.join("zsh");
        std::fs::write(
            &path,
            format!(
                "#!/bin/sh\nexport ZDOTDIR='{h}' HOME='{h}'\nexec /bin/zsh \"$@\"\n",
                h = home.display()
            ),
        )
        .unwrap();
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        path
    }
    fn save(&self, id: &str, source: &str) -> Value {
        self.rt
            .call("workflow.save", json!({"id": id, "source": source}))
            .unwrap()["revision"]
            .clone()
    }
    fn run(&self, id: &str, shell: &Path, extra: Value) -> Value {
        let revision = self.rt.call("workflow.get", json!({"id": id})).unwrap()["revision"].clone();
        let mut args = json!({"id": id, "cwd": self.dir, "shell": shell, "own_pane": true,
            "revision": revision});
        for (k, v) in extra.as_object().cloned().unwrap_or_default() {
            args[k] = v;
        }
        self.rt.call("workflow.run", args).unwrap()
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        self.rt.shutdown(Duration::from_secs(2));
        let _ = remove_own(self.state.clone());
        let _ = remove_own(self.dir.clone());
    }
}

const TWO: &str = "name = 'Two'\nplace = 'mac'\n[[steps]]\ncommand = 'echo first-step-output'\n[[steps]]\ncommand = 'echo second-step-output'\n";

#[test]
fn a_run_in_a_pane_shows_its_output_and_passes_each_step() {
    let f = Fixture::new();
    f.save("two", TWO);
    // A private home: a zsh without a start file would ask its first-run questions.
    let Some((_, zsh)) = installed()
        .into_iter()
        .find(|(k, _)| matches!(k, Shell::Zsh))
    else {
        crate::test_support::skipped("zsh is not installed");
        return;
    };
    let shell = f.shell_with(Shell::Zsh, &zsh, 1, "");
    let run = f.run("two", &shell, json!({}));
    let id = run["run_id"].clone();
    let done = wait_for(&f.rt, &id, |r| r["steps"] == json!(["Passed", "Passed"]));
    assert!(done["pane"].is_string());
    wait_until("output in the pane", || {
        let text = screen(&f.rt, &done["pane"]);
        text.contains("first-step-output") && text.contains("second-step-output")
    });
    assert!(screen(&f.rt, &done["pane"]).contains("Step 2 of 2"));
    // Only a person asks for a pane; the record keeps no output.
    let disk = std::fs::read_to_string(f.state.join("workflow-runs.json")).unwrap();
    assert!(!disk.contains("step-output"));
}

#[test]
fn a_failed_step_stops_the_run_and_it_runs_again_from_there() {
    let f = Fixture::new();
    f.save(
        "gate",
        "name = 'Gate'\nplace = 'mac'\n[[steps]]\ncommand = 'echo one'\n[[steps]]\ncommand = 'echo broken-output; test -f ready'\n[[steps]]\ncommand = 'echo three'\n",
    );
    let run = f.run("gate", Path::new("/bin/bash"), json!({}));
    let id = run["run_id"].clone();
    let failed = wait_for(&f.rt, &id, |r| r["active"] == false);
    assert_eq!(failed["steps"], json!(["Passed", "Failed", "NotStarted"]));
    wait_until("failure text", || {
        screen(&f.rt, &failed["pane"]).contains("broken-output")
    });
    std::fs::write(f.dir.join("ready"), "").unwrap();
    f.rt.call("workflow.resume", json!({"run_id": id})).unwrap();
    let again = wait_for(&f.rt, &id, |r| {
        r["steps"] == json!(["Passed", "Passed", "Passed"])
    });
    assert_ne!(again["pane"], failed["pane"], "the rerun has its own pane");
}

#[test]
fn text_a_step_prints_cannot_fake_a_result() {
    let f = Fixture::new();
    f.save(
        "fake",
        "name = 'Fake'\nplace = 'mac'\n[[steps]]\ncommand = 'printf \"Step 2 of 2  ok\\n0\\n\\033]0;x\\007\"; exit 4'\n[[steps]]\ncommand = 'touch second'\n",
    );
    let run = f.run("fake", Path::new("/bin/bash"), json!({}));
    let done = wait_for(&f.rt, &run["run_id"], |r| r["active"] == false);
    assert_eq!(done["steps"], json!(["Failed", "NotStarted"]));
    assert!(!f.dir.join("second").exists());
}

#[test]
fn stop_ends_the_step_and_what_it_started() {
    let f = Fixture::new();
    f.save(
        "long",
        "name = 'Long'\nplace = 'mac'\n[[steps]]\ncommand = 'sh -c \"echo \\$\\$ > pid; exec sleep 60\"'\n[[steps]]\ncommand = 'touch after'\n",
    );
    let run = f.run("long", Path::new("/bin/bash"), json!({}));
    let id = run["run_id"].clone();
    wait_until("step running", || {
        f.dir.join("pid").is_file()
            && !std::fs::read_to_string(f.dir.join("pid"))
                .unwrap()
                .trim()
                .is_empty()
    });
    let pid: i32 = std::fs::read_to_string(f.dir.join("pid"))
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    f.rt.call("workflow.stop", json!({"run_id": id})).unwrap();
    let stopped = wait_for(&f.rt, &id, |r| r["active"] == false);
    assert_eq!(stopped["steps"], json!(["Unknown", "NotStarted"]));
    wait_until("child gone", || !running(pid));
    assert!(!f.dir.join("after").exists());
}

#[test]
fn a_step_leaves_nothing_in_the_background() {
    let f = Fixture::new();
    f.save(
        "bg",
        "name = 'Bg'\nplace = 'mac'\n[[steps]]\ncommand = '(sleep 1; touch escaped) &'\n[[steps]]\ncommand = 'sleep 2; touch completed'\n",
    );
    let run = f.run("bg", Path::new("/bin/bash"), json!({}));
    wait_for(&f.rt, &run["run_id"], |r| {
        r["steps"] == json!(["Passed", "Passed"])
    });
    assert!(f.dir.join("completed").exists());
    assert!(!f.dir.join("escaped").exists());
}

#[test]
fn start_files_apply_and_cannot_end_the_run_unnoticed() {
    // A tool a start file puts on the path, a start file that prints and changes directory.
    let f = Fixture::new();
    std::fs::create_dir_all(f.dir.join("tools")).unwrap();
    let tool = f.dir.join("tools/only-from-zshrc");
    std::fs::write(&tool, "#!/bin/sh\necho tool-ran\n").unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&tool, std::fs::Permissions::from_mode(0o755)).unwrap();
    let zsh = f.zsh(&format!(
        "echo start-file-text\ncd /\nexport PATH='{}/tools':$PATH\nfalse\n",
        f.dir.display()
    ));
    f.save(
        "start",
        "name = 'Start'\nplace = 'mac'\n[[steps]]\ncommand = 'only-from-zshrc; pwd > where'\n",
    );
    let run = f.run("start", &zsh, json!({}));
    let done = wait_for(&f.rt, &run["run_id"], |r| r["steps"] == json!(["Passed"]));
    let canonical = std::fs::canonicalize(&f.dir).unwrap();
    assert_eq!(
        std::fs::read_to_string(f.dir.join("where")).unwrap().trim(),
        canonical.to_string_lossy()
    );
    wait_until("texts", || {
        let t = screen(&f.rt, &done["pane"]);
        t.contains("start-file-text") && t.contains("tool-ran")
    });
    // A start file that exits or hands the shell to another program never reaches the steps.
    for (name, rc) in [("exit", "exit 1\n"), ("exec", "exec /usr/bin/true\n")] {
        let zsh = f.zsh(rc);
        f.save(
            name,
            "name = 'Never'\nplace = 'mac'\n[[steps]]\ncommand = 'touch ran'\n",
        );
        let run = f.run(name, &zsh, json!({}));
        let done = wait_for(&f.rt, &run["run_id"], |r| r["active"] == false);
        assert_eq!(done["steps"], json!(["Failed"]), "{name}");
        assert!(!f.dir.join("ran").exists());
    }
}

#[test]
fn secrets_stay_out_of_arguments_the_screen_and_files() {
    let f = Fixture::new();
    f.save(
        "sec",
        "name = 'Sec'\nplace = 'mac'\n[[prompts]]\nname = 'token'\nkind = 'secret'\n[[steps]]\ncommand = 'sleep 2; printf %s {{token}} | wc -c | tee ok'\n",
    );
    let run = f.run(
        "sec",
        Path::new("/bin/bash"),
        json!({"secrets": {"token": "s3cr3t-Zq9x"}}),
    );
    let id = run["run_id"].clone();
    std::thread::sleep(Duration::from_millis(800));
    if let Some(all) = crate::childenv::run_bounded(
        &["/bin/ps", "-A", "-o", "args="],
        None,
        Duration::from_secs(3),
        1 << 22,
    ) {
        assert!(
            !all.out.contains("s3cr3t-Zq9x"),
            "secret in the process list"
        );
    } else {
        crate::test_support::skipped("ps is not available");
    }
    let done = wait_for(&f.rt, &id, |r| r["steps"] == json!(["Passed"]));
    assert!(f.dir.join("ok").exists());
    assert!(!screen(&f.rt, &done["pane"]).contains("s3cr3t-Zq9x"));
    assert!(!row(&f.rt, &id).to_string().contains("s3cr3t-Zq9x"));
    let disk = std::fs::read_to_string(f.state.join("workflow-runs.json")).unwrap();
    assert!(!disk.contains("s3cr3t-Zq9x"));
    // A prompt named like a shell variable cannot change how the shell starts: the value
    // travels under a name Core makes up.
    f.save(
        "path",
        "name = 'P'\nplace = 'mac'\n[[prompts]]\nname = 'PATH'\nkind = 'secret'\n[[steps]]\ncommand = 'printf %s {{PATH}} | wc -c'\n",
    );
    let revision = f.rt.call("workflow.get", json!({"id":"path"})).unwrap()["revision"].clone();
    let run =
        f.rt.call(
            "workflow.run",
            json!({"id":"path","cwd":f.dir,"shell":"bash","own_pane":true,
        "revision":revision,"secrets":{"PATH":"x"}}),
        )
        .unwrap();
    wait_for(&f.rt, &run["run_id"], |r| r["steps"] == json!(["Passed"]));
}

#[test]
fn only_the_person_gets_a_pane_and_other_callers_keep_the_run_without_one() {
    use crate::access::{Caller, with_caller};
    let f = Fixture::new();
    f.save("two", TWO);
    let agent = Caller {
        scopes: vec!["read".into(), "control".into()],
        ..Caller::full()
    };
    with_caller(Some(agent), || {
        let denied =
            f.rt.call(
                "workflow.run",
                json!({"id":"two","cwd":f.dir,"shell":"bash","own_pane":true}),
            )
            .unwrap_err();
        assert_eq!(denied.code, "denied");
    });
    let before = f.rt.call("layout.get", json!({})).unwrap();
    let run =
        f.rt.call(
            "workflow.run",
            json!({"id":"two","cwd":f.dir,"shell":"bash"}),
        )
        .unwrap();
    assert!(run.get("pane").is_none());
    wait_for(&f.rt, &run["run_id"], |r| {
        r["steps"] == json!(["Passed", "Passed"])
    });
    assert_eq!(f.rt.call("layout.get", json!({})).unwrap(), before);
}

/// Every value is one piece of text for the shell, in each shell that is installed here.
#[test]
fn values_reach_each_shell_as_one_piece_of_text() {
    let values = [
        "plain",
        "two words",
        "it's",
        "say \"hi\"",
        "$(touch injected) `touch injected` ${HOME}",
        "-rf",
        "--flag=1",
        "line\nbreak",
        "back\\slash \\n",
        "*?[a-z]",
        "~",
        "; touch injected",
        "unicode \u{1f41f}",
        "",
    ];
    for (kind, path) in installed() {
        let program = path.display().to_string();
        for value in values {
            let dir = unique_dir("pane-values");
            let results = dir.join("r");
            std::fs::create_dir_all(&results).unwrap();
            std::fs::write(results.join("1.ack"), "").unwrap();
            let source = "name = 'V'\nplace = 'mac'\n[[prompts]]\nname = 'v'\nkind = 'text'\n[[steps]]\ncommand = 'printf %s {{v}} | tee out'\n";
            let workflow = super::model::parse(source).unwrap();
            let answers = std::collections::BTreeMap::from([(
                "v".to_owned(),
                super::fill::Answer::Plain(value.to_owned()),
            )]);
            let prepared = super::fill::prepare(&workflow, 0, &answers, kind).unwrap();
            let text = pane_run::script(
                kind,
                &dir,
                &results,
                &[pane_run::ScriptStep {
                    number: 1,
                    total: 1,
                    command: &prepared.command,
                    hide: &[],
                }],
            );
            let out = std::process::Command::new(&path)
                .args(["-c", &text])
                .output()
                .unwrap();
            assert!(out.status.success(), "{program} {value:?}: {out:?}");
            assert_eq!(
                std::fs::read(dir.join("out")).unwrap(),
                value.as_bytes(),
                "{program} {value:?}"
            );
            assert!(!dir.join("injected").exists());
            assert_eq!(
                std::fs::read_to_string(results.join("1.end")).unwrap(),
                "0\n"
            );
            remove_own(dir).unwrap();
        }
    }
}

#[test]
fn a_restart_during_a_pane_run_leaves_the_step_unknown_and_its_record_without_output() {
    let mut f = Fixture::new();
    f.save(
        "long",
        "name = 'Long'\nplace = 'mac'\n[[steps]]\ncommand = 'echo pane-only-text; touch started; sleep 30'\n[[steps]]\ncommand = 'touch after'\n",
    );
    let run = f.run("long", Path::new("/bin/bash"), json!({}));
    let id = run["run_id"].clone();
    wait_until("step running", || f.dir.join("started").exists());
    let file = f.state.join("layout.json");
    f.rt.shutdown(Duration::from_secs(3));
    drop(std::mem::replace(&mut f.rt, Runtime::new()));
    f.rt = Runtime::try_with_state(Some(file)).unwrap();
    let after = row(&f.rt, &id);
    assert_eq!(after["steps"], json!(["Unknown", "NotStarted"]));
    assert_eq!(after["active"], false);
    let disk = std::fs::read_to_string(f.state.join("workflow-runs.json")).unwrap();
    assert!(!disk.contains("pane-only-text"));
    assert!(!f.dir.join("after").exists());
}

/// The shells installed here, each once: (kind, path). Dedupes by the version line.
fn installed() -> Vec<(Shell, PathBuf)> {
    let mut seen = Vec::new();
    let mut out = Vec::new();
    for (kind, name, paths) in [
        (
            Shell::Bash,
            "bash",
            [
                "/bin/bash",
                "/usr/bin/bash",
                "/opt/homebrew/bin/bash",
                "/usr/local/bin/bash",
            ],
        ),
        (
            Shell::Zsh,
            "zsh",
            [
                "/bin/zsh",
                "/usr/bin/zsh",
                "/opt/homebrew/bin/zsh",
                "/usr/local/bin/zsh",
            ],
        ),
        (
            Shell::Fish,
            "fish",
            [
                "/bin/fish",
                "/usr/bin/fish",
                "/opt/homebrew/bin/fish",
                "/usr/local/bin/fish",
            ],
        ),
    ] {
        for path in paths {
            let Ok(done) = std::process::Command::new(path).arg("--version").output() else {
                continue;
            };
            let key = (name, String::from_utf8_lossy(&done.stdout).into_owned());
            if !seen.contains(&key) {
                seen.push(key);
                out.push((kind, PathBuf::from(path)));
            }
        }
    }
    out
}

impl Fixture {
    /// The shell at `real`, started with a private home whose start file is `rc`.
    fn shell_with(&self, kind: Shell, real: &Path, n: usize, rc: &str) -> PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let home = self.dir.join(format!("home{n}"));
        let bin = self.dir.join(format!("bin{n}"));
        std::fs::create_dir_all(&bin).unwrap();
        let (name, setup) = match kind {
            Shell::Bash => {
                std::fs::create_dir_all(&home).unwrap();
                std::fs::write(
                    home.join(".bash_profile"),
                    "[ -f ~/.bashrc ] && . ~/.bashrc\n",
                )
                .unwrap();
                std::fs::write(home.join(".bashrc"), rc).unwrap();
                ("bash", String::new())
            }
            Shell::Zsh => {
                std::fs::create_dir_all(&home).unwrap();
                std::fs::write(home.join(".zshrc"), rc).unwrap();
                ("zsh", format!("export ZDOTDIR='{}'", home.display()))
            }
            Shell::Fish => {
                std::fs::create_dir_all(home.join(".config/fish")).unwrap();
                std::fs::write(home.join(".config/fish/config.fish"), rc).unwrap();
                (
                    "fish",
                    format!("export XDG_CONFIG_HOME='{}/.config'", home.display()),
                )
            }
        };
        let path = bin.join(name);
        std::fs::write(
            &path,
            format!(
                "#!/bin/sh\nexport HOME='{h}'\n{setup}\nexec '{real}' \"$@\"\n",
                h = home.display(),
                real = real.display()
            ),
        )
        .unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        path
    }
}

const TRICKY: &str = "a !! b $(touch injected) `touch injected` 'q' \"d\" -x\nline";

/// What a start file can do to the shell under the script: each case is one start file (for the
/// bash and zsh family, and for fish) and the run must still pass with the value intact.
fn rc_cases(kind: Shell) -> Vec<(&'static str, &'static str)> {
    if matches!(kind, Shell::Fish) {
        return vec![
            (
                "functions",
                "function printf; echo hijacked; return 9; end\nfunction eval; return 9; end\nfunction exit; return 9; end\nfunction builtin; return 9; end\nfunction command; return 9; end\nfunction cd; return 9; end\nfunction test; return 9; end\nfunction sleep; return 9; end\nfunction set; return 9; end\nfunction math; return 9; end\n",
            ),
            (
                "alias",
                "alias printf 'echo hijacked'\nalias eval false\nalias exit false\nalias builtin false\nalias command false\nalias test false\nalias sleep false\n",
            ),
            ("prints", "echo start-file-text\necho more 1>&2\n"),
            ("cd", "cd /\n"),
            ("fails", "false\nnot-a-command-at-all\n"),
        ];
    }
    let words = "printf eval exit builtin command cd test sleep unset";
    let _ = words;
    vec![
        (
            "aliases",
            "alias printf='echo hijacked'\nalias eval=false\nalias exit=false\nalias builtin=false\nalias command=false\nalias cd=false\nalias test=false\nalias sleep=false\nalias unset=false\nalias read=false\n",
        ),
        (
            "functions",
            "printf() { echo hijacked; return 9; }\neval() { return 9; }\nexit() { return 9; }\ncd() { return 9; }\ntest() { return 9; }\nsleep() { return 9; }\ncommand() { return 9; }\n",
        ),
        ("set -e", "set -e\nfalse || true\n"),
        ("set -u", "set -u\n"),
        (
            "noclobber",
            "set -o noclobber 2>/dev/null || setopt NO_CLOBBER\n",
        ),
        ("IFS", "IFS='x'\n"),
        (
            "history expansion",
            "set -H 2>/dev/null || setopt BANG_HIST\n",
        ),
        (
            "prints and asks",
            "printf 'Continue? '\nread -t 1 answer\necho start-file-text\n",
        ),
        ("cd", "cd /\n"),
        ("fails", "false\nnot-a-command-at-all\n"),
    ]
}

#[test]
fn start_files_that_change_the_shell_cannot_break_the_run() {
    let f = Fixture::new();
    f.save(
        "tricky",
        "name = 'Tricky'\nplace = 'mac'\n[[prompts]]\nname = 'v'\nkind = 'text'\n[[steps]]\ncommand = '/usr/bin/printf %s {{v}} | tee out'\n[[steps]]\ncommand = 'touch second'\n",
    );
    let mut n = 0;
    for (kind, real) in installed() {
        for (case, rc) in rc_cases(kind) {
            n += 1;
            let _ = std::fs::remove_file(f.dir.join("out"));
            let _ = std::fs::remove_file(f.dir.join("second"));
            let shell = f.shell_with(kind, &real, n, rc);
            let revision =
                f.rt.call("workflow.get", json!({"id":"tricky"})).unwrap()["revision"].clone();
            let run =
                f.rt.call(
                    "workflow.run",
                    json!({"id":"tricky","cwd":f.dir,"shell":shell,"own_pane":true,
                        "revision":revision,"answers":{"v":TRICKY}}),
                )
                .unwrap();
            let done = wait_for(&f.rt, &run["run_id"], |r| r["active"] == false);
            let label = format!("{} {case}: {done}", real.display());
            assert_eq!(done["steps"], json!(["Passed", "Passed"]), "{label}");
            assert_eq!(
                std::fs::read_to_string(f.dir.join("out")).unwrap(),
                TRICKY,
                "{label}"
            );
            assert!(!f.dir.join("injected").exists(), "{label}");
            assert!(f.dir.join("second").exists(), "{label}");
        }
    }
}

#[test]
fn in_fish_a_step_that_calls_exit_has_a_result() {
    let Some((_, fish)) = installed()
        .into_iter()
        .find(|(k, _)| matches!(k, Shell::Fish))
    else {
        crate::test_support::skipped("fish is not installed");
        return;
    };
    let f = Fixture::new();
    f.save(
        "quit",
        "name = 'Quit'\nplace = 'mac'\n[[steps]]\ncommand = 'exit 3'\n[[steps]]\ncommand = 'touch second'\n",
    );
    let shell = f.shell_with(Shell::Fish, &fish, 1, "");
    let run = f.run("quit", &shell, json!({}));
    let done = wait_for(&f.rt, &run["run_id"], |r| r["active"] == false);
    assert_eq!(done["steps"], json!(["Failed", "NotStarted"]));
    assert!(!f.dir.join("second").exists());
}

fn plain_row(f: &Fixture, id: &str, shell: &Path, answers: Value) -> Value {
    let revision = f.rt.call("workflow.get", json!({"id": id})).unwrap()["revision"].clone();
    f.rt.call(
        "workflow.run",
        json!({"id": id, "cwd": f.dir, "shell": shell, "own_pane": true,
                "revision": revision, "answers": answers}),
    )
    .unwrap()
}
/// The session of a run's pane, once the run has recorded it.
fn live_session(rt: &Arc<Runtime>, run: &Value) -> String {
    wait_until("the run's pane", || {
        row(rt, &run["run_id"])["pane"].is_string()
    });
    pane_session(rt, &row(rt, &run["run_id"])["pane"])
}
fn pane_session(rt: &Arc<Runtime>, pane: &Value) -> String {
    rt.model
        .locked()
        .panes
        .iter()
        .find(|p| Some(p.id.as_str()) == pane.as_str())
        .map(|p| p.session.clone())
        .unwrap_or_default()
}
fn session_ended(rt: &Arc<Runtime>, session: &str, within: Duration) -> bool {
    let end = Instant::now() + within;
    while Instant::now() < end {
        if rt.session(session).is_none_or(|s| s.snapshot().exited) {
            return true;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    false
}

#[test]
fn the_pane_ends_soon_after_a_run_that_passed_or_failed() {
    let f = Fixture::new();
    f.save("two", TWO);
    f.save(
        "bad",
        "name = 'Bad'\nplace = 'mac'\n[[steps]]\ncommand = 'false'\n[[steps]]\ncommand = 'touch never'\n",
    );
    for (kind, real) in installed() {
        for (n, id) in ["two", "bad"].into_iter().enumerate() {
            let shell = f.shell_with(kind, &real, 100 + n, "");
            let run = plain_row(&f, id, &shell, json!({}));
            let done = wait_for(&f.rt, &run["run_id"], |r| r["active"] == false);
            let session = pane_session(&f.rt, &done["pane"]);
            assert!(
                session_ended(&f.rt, &session, Duration::from_secs(4)),
                "{} {id}: the pane stayed busy",
                real.display()
            );
        }
    }
    assert!(!f.dir.join("never").exists());
}

#[test]
fn stop_between_two_steps_starts_nothing_more() {
    let f = Fixture::new();
    f.save(
        "pair",
        "name = 'Pair'\nplace = 'mac'\n[[steps]]\ncommand = 'touch one'\n[[steps]]\ncommand = 'touch second'\n[[steps]]\ncommand = 'touch third'\n",
    );
    for (kind, real) in installed() {
        let shell = f.shell_with(kind, &real, 200, "");
        let mut stopped_in_time = 0;
        for _ in 0..12 {
            let _ = std::fs::remove_file(f.dir.join("one"));
            let _ = std::fs::remove_file(f.dir.join("second"));
            let _ = std::fs::remove_file(f.dir.join("third"));
            let run = plain_row(&f, "pair", &shell, json!({}));
            wait_until("first step", || f.dir.join("one").exists());
            let stopped = f.rt.call("workflow.stop", json!({"run_id": run["run_id"]}));
            wait_for(&f.rt, &run["run_id"], |r| r["active"] == false);
            if stopped.is_ok() {
                stopped_in_time += 1;
                std::thread::sleep(Duration::from_millis(600));
                let row = row(&f.rt, &run["run_id"]);
                let ran_second = f.dir.join("second").exists();
                // A step that began in the moment before Stop is recorded as Unknown, and
                // nothing after it starts.
                assert!(
                    !ran_second || row["steps"][1] != "NotStarted",
                    "{}: step 2 ran unrecorded: {row}",
                    real.display()
                );
                assert!(!f.dir.join("third").exists(), "{}: {row}", real.display());
            }
        }
        let _ = stopped_in_time;
    }
}

#[test]
fn a_results_folder_that_disappears_ends_the_script() {
    let f = Fixture::new();
    f.save(
        "gone",
        "name = 'Gone'\nplace = 'mac'\n[[steps]]\ncommand = 'sleep 1; touch one'\n[[steps]]\ncommand = 'touch second'\n",
    );
    for (kind, real) in installed() {
        let _ = std::fs::remove_file(f.dir.join("one"));
        let shell = f.shell_with(kind, &real, 300, "");
        let run = plain_row(&f, "gone", &shell, json!({}));
        let id = run["run_id"].as_str().unwrap().to_owned();
        wait_until("results folder", || {
            f.rt.workflows.test_results.locked().contains_key(&id)
        });
        let path =
            f.rt.workflows
                .test_results
                .locked()
                .get(&id)
                .cloned()
                .unwrap();
        let _ = std::fs::remove_dir_all(&path);
        let done = wait_for(&f.rt, &run["run_id"], |r| r["active"] == false);
        assert!(
            session_ended(
                &f.rt,
                &pane_session(&f.rt, &done["pane"]),
                Duration::from_secs(5)
            ),
            "{}",
            real.display()
        );
        assert!(!f.dir.join("second").exists(), "{}: {done}", real.display());
        f.rt.workflows.test_results.locked().remove(&id);
    }
}

/// `exit` replaced by an alias or a function must not let the script go on after a failure.
#[test]
fn a_replaced_exit_does_not_let_a_failed_run_go_on() {
    let f = Fixture::new();
    f.save(
        "fails",
        "name = 'Fails'\nplace = 'mac'\n[[steps]]\ncommand = 'false'\n[[steps]]\ncommand = 'touch never'\n",
    );
    let mut n = 400;
    for (kind, real) in installed() {
        let cases: [&str; 2] = if matches!(kind, Shell::Fish) {
            [
                "alias exit 'echo detach'\n",
                "function exit; echo detach; end\n",
            ]
        } else {
            ["alias exit='echo detach'\n", "exit() { echo detach; }\n"]
        };
        for rc in cases {
            n += 1;
            let shell = f.shell_with(kind, &real, n, rc);
            let run = plain_row(&f, "fails", &shell, json!({}));
            let done = wait_for(&f.rt, &run["run_id"], |r| r["active"] == false);
            assert_eq!(
                done["steps"],
                json!(["Failed", "NotStarted"]),
                "{} {rc}",
                real.display()
            );
            assert!(session_ended(
                &f.rt,
                &pane_session(&f.rt, &done["pane"]),
                Duration::from_secs(5)
            ));
            std::thread::sleep(Duration::from_millis(300));
            assert!(!f.dir.join("never").exists(), "{} {rc}", real.display());
        }
    }
}

#[test]
fn a_step_sees_only_the_secrets_it_names() {
    let f = Fixture::new();
    f.save(
        "two-secrets",
        "name = 'Two'\nplace = 'mac'\n[[prompts]]\nname = 'a'\nkind = 'secret'\n[[prompts]]\nname = 'b'\nkind = 'secret'\n[[steps]]\ncommand = \"sh -c 'env > env1'; /usr/bin/printf %s {{a}} | wc -c\"\n[[steps]]\ncommand = \"sh -c 'env > env2'; /usr/bin/printf %s {{b}} | wc -c\"\n",
    );
    for (kind, real) in installed() {
        let _ = std::fs::remove_file(f.dir.join("env1"));
        let _ = std::fs::remove_file(f.dir.join("env2"));
        let shell = f.shell_with(kind, &real, 500, "");
        let revision =
            f.rt.call("workflow.get", json!({"id":"two-secrets"}))
                .unwrap()["revision"]
                .clone();
        let run =
            f.rt.call(
                "workflow.run",
                json!({"id":"two-secrets","cwd":f.dir,"shell":shell,
            "own_pane":true,"revision":revision,
            "secrets":{"a":"alpha-secret-111","b":"beta-secret-222"}}),
            )
            .unwrap();
        let done = wait_for(&f.rt, &run["run_id"], |r| r["active"] == false);
        assert_eq!(
            done["steps"],
            json!(["Passed", "Passed"]),
            "{}",
            real.display()
        );
        let (one, two) = (
            std::fs::read_to_string(f.dir.join("env1")).unwrap(),
            std::fs::read_to_string(f.dir.join("env2")).unwrap(),
        );
        assert!(
            one.contains("alpha-secret-111") && !one.contains("beta-secret-222"),
            "{}",
            real.display()
        );
        assert!(
            two.contains("beta-secret-222") && !two.contains("alpha-secret-111"),
            "{}",
            real.display()
        );
    }
}

/// `cd` in, or closing, the pane the run was started from does not touch a running step.
#[test]
fn changing_or_closing_the_source_pane_does_not_kill_a_running_step() {
    for close in [false, true] {
        let dir = unique_dir("pane-source");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(".bash_profile"), "PS1='$ '\n").unwrap();
        let rt = Runtime::try_with_state(Some(dir.join("layout.json"))).unwrap();
        let bash = crate::platform::find_on_path("bash").expect("bash");
        let session = rt.reserve_session_id().unwrap();
        rt.spawn_session_for_with_meta(
            &session,
            &[],
            None,
            None,
            Some(&dir),
            &[
                ("SHELL".into(), bash.to_str().unwrap().into()),
                ("HOME".into(), dir.to_str().unwrap().into()),
                ("INPUTRC".into(), "/dev/null".into()),
                ("SEYAL_SHELL_INTEGRATION".into(), "1".into()),
            ],
            crate::pane_env::PaneRef::Uncredentialed,
            Default::default(),
        )
        .unwrap();
        let pane = rt.get(&session).unwrap();
        wait_until("prompt", || pane.shell_at_prompt());
        rt.call(
            "workflow.save",
            json!({"id":"slow","source":"name = 'Slow'\nplace = 'mac'\n[[steps]]\ncommand = 'sleep 2; touch done'\n[[steps]]\ncommand = 'touch second'\n"}),
        )
        .unwrap();
        let revision = rt.call("workflow.get", json!({"id":"slow"})).unwrap()["revision"].clone();
        let run = rt
            .call(
                "workflow.run",
                json!({"id":"slow","session":session,"own_pane":true,"revision":revision}),
            )
            .unwrap();
        std::thread::sleep(Duration::from_millis(500));
        if close {
            rt.call("session.close", json!({"session": session}))
                .unwrap();
        } else {
            rt.call(
                "session.type_text",
                json!({"session": session, "text": "cd /\n"}),
            )
            .unwrap();
        }
        let done = wait_for(&rt, &run["run_id"], |r| r["active"] == false);
        // The step was not ended; a later step needs the person's consent again, and the
        // folder is no longer the one the run started in, so only the first step is certain.
        assert_eq!(done["steps"][0], "Passed", "close={close}: {done}");
        assert!(dir.join("done").exists(), "close={close}");
        drop(pane);
        rt.shutdown(Duration::from_secs(2));
        drop(rt);
        remove_own(dir).unwrap();
    }
}

fn screen_of(rt: &Arc<Runtime>, session: &str) -> String {
    let read = rt
        .call("session.read", json!({"session": session}))
        .unwrap();
    read["text"].as_str().unwrap_or_default().to_owned()
}

#[test]
fn the_panes_text_holds_only_the_headers_and_the_steps_output() {
    let f = Fixture::new();
    f.save(
        "three",
        "name = 'Three'\nplace = 'mac'\n[[steps]]\ncommand = 'echo out1'\n[[steps]]\ncommand = 'echo out2'\n[[steps]]\ncommand = 'echo out3'\n",
    );
    for (kind, real) in installed() {
        let shell = f.shell_with(kind, &real, 600, "");
        let run = plain_row(&f, "three", &shell, json!({}));
        let done = wait_for(&f.rt, &run["run_id"], |r| r["active"] == false);
        assert_eq!(
            done["steps"],
            json!(["Passed", "Passed", "Passed"]),
            "{}",
            real.display()
        );
        let text = screen_of(&f.rt, &pane_session(&f.rt, &done["pane"]));
        let lines: Vec<&str> = text
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty() && *l != "logout")
            .collect();
        assert_eq!(
            lines,
            [
                "Step 1 of 3  echo out1",
                "out1",
                "Step 2 of 3  echo out2",
                "out2",
                "Step 3 of 3  echo out3",
                "out3"
            ],
            "{}: {text}",
            real.display()
        );
    }
}

#[test]
fn ctrl_c_in_the_pane_is_a_failed_step_that_can_run_again() {
    let f = Fixture::new();
    f.save(
        "slow",
        "name = 'Slow'\nplace = 'mac'\n[[steps]]\ncommand = 'touch started; sleep 30'\n[[steps]]\ncommand = 'touch second'\n",
    );
    for (kind, real) in installed() {
        let _ = std::fs::remove_file(f.dir.join("started"));
        let shell = f.shell_with(kind, &real, 700, "");
        let run = plain_row(&f, "slow", &shell, json!({}));
        wait_until("step running", || f.dir.join("started").exists());
        std::thread::sleep(Duration::from_millis(300));
        let session = live_session(&f.rt, &run);
        f.rt.call(
            "session.send_key",
            json!({"session": session, "key": "c", "ctrl": true}),
        )
        .unwrap();
        let done = wait_for(&f.rt, &run["run_id"], |r| r["active"] == false);
        assert_eq!(
            done["steps"],
            json!(["Failed", "NotStarted"]),
            "{}",
            real.display()
        );
        assert!(!f.dir.join("second").exists());
    }
}

/// When saving the run record fails while a step runs, Core stops following: the script must
/// end with it (the guard), not wait for a go that never comes.
#[test]
fn a_failing_save_ends_the_pane_instead_of_leaving_it_waiting() {
    let f = Fixture::new();
    f.save(
        "save",
        "name = 'Save'\nplace = 'mac'\n[[steps]]\ncommand = 'touch started; sleep 1'\n[[steps]]\ncommand = 'touch second'\n",
    );
    let (kind, real) = installed().into_iter().next().unwrap();
    let shell = f.shell_with(kind, &real, 800, "");
    let run = plain_row(&f, "save", &shell, json!({}));
    wait_until("step running", || f.dir.join("started").exists());
    let session = live_session(&f.rt, &run);
    // The state folder goes, so the next write of the record fails.
    let _ = std::fs::remove_dir_all(&f.state);
    std::fs::write(&f.state, "").unwrap();
    wait_for(&f.rt, &run["run_id"], |r| r["active"] == false);
    assert!(
        session_ended(&f.rt, &session, Duration::from_secs(5)),
        "the pane kept waiting"
    );
    assert!(!f.dir.join("second").exists());
}

/// Whatever makes Core stop following a run, the step that is running ends with it.
#[test]
fn when_core_cannot_follow_a_run_its_running_step_ends() {
    let f = Fixture::new();
    f.save(
        "follow",
        "name = 'Follow'\nplace = 'mac'\n[[steps]]\ncommand = 'touch one'\n[[steps]]\ncommand = \"sh -c 'echo $$ > pid; exec sleep 60'\"\n",
    );
    for (n, (kind, real)) in installed().into_iter().enumerate() {
        let _ = std::fs::remove_file(f.dir.join("pid"));
        let shell = f.shell_with(kind, &real, 900 + n, "");
        let run = plain_row(&f, "follow", &shell, json!({}));
        wait_until("second step", || {
            std::fs::read_to_string(f.dir.join("pid")).is_ok_and(|t| !t.trim().is_empty())
        });
        let pid: i32 = std::fs::read_to_string(f.dir.join("pid"))
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        let session = live_session(&f.rt, &run);
        f.rt.workflows
            .test_follow_error
            .store(true, std::sync::atomic::Ordering::SeqCst);
        wait_for(&f.rt, &run["run_id"], |r| r["active"] == false);
        wait_until("step ended", || !running(pid));
        assert!(
            session_ended(&f.rt, &session, Duration::from_secs(5)),
            "{}",
            real.display()
        );
    }
}

/// A step that ran is never called "could not start" or left Running, whatever closes the pane
/// around the go.
#[test]
fn closing_the_pane_around_the_go_never_calls_a_step_that_ran_failed() {
    let f = Fixture::new();
    f.save(
        "pair2",
        "name = 'Pair2'\nplace = 'mac'\n[[steps]]\ncommand = 'touch one; sleep 0.3'\n[[steps]]\ncommand = 'touch second; sleep 1'\n",
    );
    let mut bad = Vec::new();
    for (kind, real) in installed() {
        let shell = f.shell_with(kind, &real, 950, "");
        for n in 0..24u64 {
            let _ = std::fs::remove_file(f.dir.join("one"));
            let _ = std::fs::remove_file(f.dir.join("second"));
            let run = plain_row(&f, "pair2", &shell, json!({}));
            wait_until("first step", || f.dir.join("one").exists());
            live_session(&f.rt, &run);
            let pane = row(&f.rt, &run["run_id"])["pane"].clone();
            std::thread::sleep(Duration::from_millis(280 + (n * 7) % 160));
            let _ =
                f.rt.call("pane.close", json!({"pane": pane, "confirm": true}));
            let done = wait_for(&f.rt, &run["run_id"], |r| r["active"] == false);
            std::thread::sleep(Duration::from_millis(150));
            let done = row(&f.rt, &run["run_id"])
                .clone()
                .as_object()
                .map_or(done.clone(), |_| row(&f.rt, &run["run_id"]));
            let second = &done["steps"][1];
            let ran = f.dir.join("second").exists();
            if *second == "Running" || (ran && *second != "Unknown" && *second != "Passed") {
                bad.push(format!("{} ran={ran} {}", real.display(), done["steps"]));
            }
        }
    }
    assert!(bad.is_empty(), "{bad:#?}");
}

/// A results folder that cannot be written or read after the go proves nothing about the next
/// step unless `begin` is missing: it is never Running, and Failed only if it did not run.
#[test]
fn a_results_folder_that_turns_read_only_or_unreadable_after_the_go_ends_in_one_of_several_safe_outcomes()
 {
    use std::os::unix::fs::PermissionsExt;
    let f = Fixture::new();
    f.save(
        "pair3",
        "name = 'Pair3'\nplace = 'mac'\n[[steps]]\ncommand = 'sleep 0.3'\n[[steps]]\ncommand = 'touch second'\n",
    );
    let mut bad = Vec::new();
    for (kind, real) in installed() {
        let shell = f.shell_with(kind, &real, 960, "");
        for (n, mode) in [0o500, 0o000, 0o500, 0o000, 0o500, 0o000]
            .into_iter()
            .enumerate()
        {
            let _ = std::fs::remove_file(f.dir.join("second"));
            let run = plain_row(&f, "pair3", &shell, json!({}));
            let id = run["run_id"].as_str().unwrap().to_owned();
            wait_until("results folder", || {
                f.rt.workflows.test_results.locked().contains_key(&id)
            });
            let path =
                f.rt.workflows
                    .test_results
                    .locked()
                    .get(&id)
                    .cloned()
                    .unwrap();
            wait_until("the go", || std::fs::metadata(path.join("1.go")).is_ok());
            let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(mode));
            eprintln!("case {} n={n} mode={mode:o}", real.display());
            let mut last = json!(null);
            let end = Instant::now() + Duration::from_secs(8);
            while Instant::now() < end {
                last = row(&f.rt, &run["run_id"]);
                if last["active"] == false {
                    break;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700));
            assert!(last["active"] == false, "still active: {last}");
            let done = last;
            let second = done["steps"][1].clone();
            let ran = f.dir.join("second").exists();
            let acceptable = if ran {
                second == "Unknown" || second == "Passed"
            } else {
                second == "Failed" || second == "Unknown" || second == "NotStarted"
            };
            if !acceptable || second == "Running" {
                bad.push(format!(
                    "{} n={n} ran={ran} {}",
                    real.display(),
                    done["steps"]
                ));
            }
            f.rt.workflows.test_results.locked().remove(&id);
        }
    }
    assert!(bad.is_empty(), "{bad:#?}");
}

/// In fish a step that calls `exit 0` ends the shell; the next step is marked as not started,
/// and Run Again goes on with it without running the first step again.
#[test]
fn in_fish_exit_zero_then_run_again_goes_on_with_the_next_step() {
    let Some((_, fish)) = installed()
        .into_iter()
        .find(|(k, _)| matches!(k, Shell::Fish))
    else {
        crate::test_support::skipped("fish is not installed");
        return;
    };
    let f = Fixture::new();
    f.save(
        "bye",
        "name = 'Bye'\nplace = 'mac'\n[[steps]]\ncommand = 'echo x >> count; exit 0'\n[[steps]]\ncommand = 'touch second'\n",
    );
    let shell = f.shell_with(Shell::Fish, &fish, 970, "");
    let run = plain_row(&f, "bye", &shell, json!({}));
    let done = wait_for(&f.rt, &run["run_id"], |r| r["active"] == false);
    assert_eq!(done["steps"], json!(["Passed", "Failed"]));
    f.rt.call("workflow.resume", json!({"run_id": run["run_id"]}))
        .unwrap();
    let again = wait_for(&f.rt, &run["run_id"], |r| {
        r["steps"] == json!(["Passed", "Passed"])
    });
    assert!(f.dir.join("second").exists(), "{again}");
    assert_eq!(
        std::fs::read_to_string(f.dir.join("count"))
            .unwrap()
            .lines()
            .count(),
        1
    );
}

/// A folder that can be listed but not searched proves nothing: a first step that ran (its
/// `ready` was seen) is never called "could not start".
#[test]
fn a_listable_but_not_searchable_results_folder_leaves_a_running_step_unknown() {
    use std::os::unix::fs::PermissionsExt;
    let f = Fixture::new();
    f.save(
        "listable",
        "name = 'Listable'\nplace = 'mac'\n[[steps]]\ncommand = 'touch second; sleep 3'\n[[steps]]\ncommand = 'true'\n",
    );
    let (kind, real) = installed().into_iter().next().unwrap();
    let shell = f.shell_with(kind, &real, 980, "");
    let run = plain_row(&f, "listable", &shell, json!({}));
    let id = run["run_id"].as_str().unwrap().to_owned();
    wait_until("step", || f.dir.join("second").exists());
    let path =
        f.rt.workflows
            .test_results
            .locked()
            .get(&id)
            .cloned()
            .unwrap();
    // Let the loop see the reports before the folder changes.
    std::thread::sleep(Duration::from_millis(300));
    let session = live_session(&f.rt, &run);
    let _ = session;
    let pane = row(&f.rt, &run["run_id"])["pane"].clone();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o400)).unwrap();
    f.rt.call("pane.close", json!({"pane": pane, "confirm": true}))
        .unwrap();
    let done = wait_for(&f.rt, &run["run_id"], |r| r["active"] == false);
    let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700));
    assert_eq!(done["steps"][0], "Unknown", "{done}");
}

/// With a state folder the reports live in it, and nothing is left there after the run.
#[test]
fn the_reports_of_a_run_live_in_the_state_folder_and_are_removed_after_it() {
    let f = Fixture::new();
    f.save("two", TWO);
    let run = f.run("two", Path::new("/bin/bash"), json!({}));
    let id = run["run_id"].as_str().unwrap().to_owned();
    wait_until("folder", || {
        f.rt.workflows.test_results.locked().contains_key(&id)
    });
    let path =
        f.rt.workflows
            .test_results
            .locked()
            .get(&id)
            .cloned()
            .unwrap();
    assert!(
        path.starts_with(f.state.join("workflow-results")),
        "{path:?}"
    );
    wait_for(&f.rt, &run["run_id"], |r| {
        r["steps"] == json!(["Passed", "Passed"])
    });
    wait_until("removed", || !path.exists());
}
