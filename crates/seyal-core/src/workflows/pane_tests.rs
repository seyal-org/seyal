//! Runs in a pane of their own, with real shells and real panes in a throwaway state folder.
use super::{fill::Shell, pane_run};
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
    let run = f.run("two", Path::new("/bin/zsh"), json!({}));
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
    wait_until("child gone", || !crate::childenv::pid_alive(pid));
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
    let shells = [
        ("/bin/bash", Shell::Bash),
        ("/bin/zsh", Shell::Zsh),
        ("bash5", Shell::Bash),
        ("fish", Shell::Fish),
    ];
    for (program, kind) in shells {
        let path = if program.starts_with('/') {
            Some(PathBuf::from(program))
        } else {
            crate::platform::find_on_path(program)
        };
        let Some(path) = path.filter(|p| p.exists()) else {
            crate::test_support::skipped(&format!("{program} is not installed"));
            continue;
        };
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
