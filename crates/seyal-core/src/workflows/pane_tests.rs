//! Steps that run in the person's pane, with a real shell in a throwaway state folder.
use crate::{
    runtime::Runtime,
    test_support::{remove_own, unique_dir},
};
use serde_json::{Value, json};
use std::{
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant},
};

struct Fixture {
    rt: Arc<Runtime>,
    dir: PathBuf,
    session: String,
}

fn source(steps: &[&str]) -> String {
    let mut text = String::from("name = 'Release'\nplace = 'mac'\n");
    for step in steps {
        text.push_str(&format!("[[steps]]\ncommand = '''{step}'''\n"));
    }
    text
}

fn until(what: &str, mut ready: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(20);
    while !ready() {
        assert!(Instant::now() < end, "timed out: {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

impl Fixture {
    fn new(shell: &str, integrated: bool) -> Option<Self> {
        // The system bash is 3.2.
        let path = std::path::PathBuf::from(format!("/bin/{shell}"));
        if !path.exists() {
            return None;
        }
        let dir = unique_dir("workflow-pane");
        std::fs::create_dir_all(&dir).unwrap();
        let rt = Runtime::try_with_state(Some(dir.join("layout.json"))).unwrap();
        let session = rt.reserve_session_id().unwrap();
        let mut env = vec![
            ("SHELL".into(), path.to_str().unwrap().to_owned()),
            ("HOME".into(), dir.to_str().unwrap().to_owned()),
            ("INPUTRC".into(), "/dev/null".into()),
            (
                "HISTFILE".into(),
                dir.join("history").to_str().unwrap().to_owned(),
            ),
        ];
        env.push((
            "SEYAL_SHELL_INTEGRATION".into(),
            if integrated { "1" } else { "0" }.into(),
        ));
        spawn::login_shell(&rt, &session, &dir, &env);
        let pane = rt.get(&session).unwrap();
        if integrated {
            until("idle prompt", || pane.shell_at_prompt());
        } else {
            std::thread::sleep(Duration::from_millis(1500));
        }
        Some(Self { rt, dir, session })
    }

    fn save(&self, id: &str, steps: &[&str]) -> Value {
        self.rt
            .call("workflow.save", json!({"id":id,"source":source(steps)}))
            .unwrap()
    }

    fn start(&self, id: &str) -> Value {
        let saved = self.rt.call("workflow.get", json!({"id":id})).unwrap();
        self.rt
            .call(
                "workflow.run",
                json!({"id":id,"session":self.session,"revision":saved["revision"]}),
            )
            .unwrap()
    }

    fn run(&self, id: &str) -> Value {
        self.rt
            .call("workflow.runs", json!({}))
            .unwrap()
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["run_id"] == id)
            .cloned()
            .unwrap()
    }

    fn finished(&self, id: &str) -> Value {
        until("run ends", || self.run(id)["active"] == false);
        self.run(id)
    }

    fn screen(&self) -> String {
        let pane = self.rt.get(&self.session).unwrap();
        pane.history_text(0, 10_000, false, true)
            .unwrap()
            .map(|(text, _)| text)
            .unwrap_or_default()
    }

    fn finish(self) {
        self.rt.shutdown(Duration::from_secs(2));
        drop(self.rt);
        remove_own(self.dir).unwrap();
    }
}

#[test]
fn zsh_runs_steps_in_the_pane_and_stops_at_the_failed_one() {
    let Some(f) = Fixture::new("zsh", true) else {
        return;
    };
    f.save(
        "rel",
        &[
            "echo first-visible >> count",
            "test -f fixed && echo two-visible",
            "echo third-ran >> count",
        ],
    );
    let started = f.start("rel");
    assert_eq!(started["mode"], "pane");
    let id = started["run_id"].as_str().unwrap().to_owned();
    let row = f.finished(&id);
    assert_eq!(row["steps"], json!(["Passed", "Failed", "NotStarted"]));
    assert!(row["durations_ms"][0].is_u64() && row["durations_ms"][1].is_u64());
    let screen = f.screen();
    assert!(screen.contains("echo first-visible >> count"), "{screen}");
    assert!(screen.contains("test -f fixed"), "{screen}");
    assert!(!screen.contains("third-ran"), "{screen}");
    // Fix the cause, then run again from step 2: step 1 is not repeated.
    std::fs::write(f.dir.join("fixed"), "").unwrap();
    f.rt.call("workflow.resume", json!({"run_id":id})).unwrap();
    let row = f.finished(&id);
    assert_eq!(row["steps"], json!(["Passed", "Passed", "Passed"]));
    assert!(f.screen().contains("two-visible"));
    let count = std::fs::read_to_string(f.dir.join("count")).unwrap();
    assert_eq!(count, "first-visible\nthird-ran\n");
    f.finish();
}

#[test]
fn zsh_multi_line_quotes_and_the_persons_aliases_and_functions() {
    let Some(f) = Fixture::new("zsh", true) else {
        return;
    };
    f.rt.call(
        "session.run",
        json!({"session":f.session,"command":"alias hi='echo alias-ok'; greet() { echo function-$1; }"}),
    )
    .unwrap();
    until("prompt", || f.rt.get(&f.session).unwrap().shell_at_prompt());
    f.save(
        "mix",
        &["echo 'a b' \"c d\"\necho second-line-ran", "hi", "greet it"],
    );
    let id = f.start("mix")["run_id"].as_str().unwrap().to_owned();
    let row = f.finished(&id);
    assert_eq!(
        row["steps"],
        json!(["Passed", "Passed", "Passed"]),
        "{}",
        f.screen()
    );
    let screen = f.screen();
    for text in ["a b c d", "second-line-ran", "alias-ok", "function-it"] {
        assert!(screen.contains(text), "{text}: {screen}");
    }
    f.finish();
}

#[test]
fn zsh_an_interactive_step_blocks_the_next_until_it_ends() {
    let Some(f) = Fixture::new("zsh", true) else {
        return;
    };
    f.save("ask", &["read answer", "echo after-read >> count"]);
    let id = f.start("ask")["run_id"].as_str().unwrap().to_owned();
    std::thread::sleep(Duration::from_millis(800));
    assert_eq!(f.run(&id)["steps"], json!(["Running", "NotStarted"]));
    f.rt.call(
        "session.send_text",
        json!({"session":f.session,"text":"yes\r"}),
    )
    .unwrap();
    let row = f.finished(&id);
    assert_eq!(row["steps"], json!(["Passed", "Passed"]));
    f.finish();
}

#[test]
fn zsh_waits_while_the_person_has_typed_and_never_mixes() {
    let Some(f) = Fixture::new("zsh", true) else {
        return;
    };
    f.save("slow", &["sleep 1", "echo second >> count"]);
    let id = f.start("slow")["run_id"].as_str().unwrap().to_owned();
    std::thread::sleep(Duration::from_millis(300));
    f.rt.get(&f.session).unwrap().type_text("echo mine".into());
    until("waiting", || f.run(&id)["waiting"] == true);
    std::thread::sleep(Duration::from_millis(600));
    assert_eq!(f.run(&id)["steps"], json!(["Passed", "NotStarted"]));
    assert!(!f.dir.join("count").exists());
    f.rt.get(&f.session).unwrap().type_text("\r".into());
    let row = f.finished(&id);
    assert_eq!(row["steps"], json!(["Passed", "Passed"]));
    assert!(f.screen().contains("mine"));
    f.finish();
}

#[test]
fn zsh_stop_interrupts_only_the_running_step_and_keeps_the_shell() {
    let Some(f) = Fixture::new("zsh", true) else {
        return;
    };
    f.save("nap", &["sleep 30", "echo never >> count"]);
    let id = f.start("nap")["run_id"].as_str().unwrap().to_owned();
    std::thread::sleep(Duration::from_millis(600));
    f.rt.call("workflow.stop", json!({"run_id":id})).unwrap();
    let row = f.finished(&id);
    assert_eq!(row["stopped"], true);
    assert!(!f.dir.join("count").exists());
    let pane = f.rt.get(&f.session).unwrap();
    until("prompt back", || pane.shell_at_prompt());
    f.finish();
}

#[test]
fn zsh_closing_the_pane_ends_the_run_honestly() {
    let Some(f) = Fixture::new("zsh", true) else {
        return;
    };
    f.save("nap", &["sleep 30", "echo never >> count"]);
    let id = f.start("nap")["run_id"].as_str().unwrap().to_owned();
    std::thread::sleep(Duration::from_millis(600));
    f.rt.call("session.close", json!({"session":f.session}))
        .unwrap();
    let row = f.finished(&id);
    assert_eq!(row["ended"], "The pane was closed");
    assert!(!f.dir.join("count").exists());
    f.finish();
}

#[test]
fn a_service_restart_during_step_two_runs_nothing_again() {
    let Some(f) = Fixture::new("zsh", true) else {
        return;
    };
    f.save("two", &["echo one >> count", "sleep 30"]);
    let id = f.start("two")["run_id"].as_str().unwrap().to_owned();
    until("step 2", || f.run(&id)["steps"][1] == "Running");
    let dir = f.dir.clone();
    f.rt.shutdown(Duration::from_secs(3));
    drop(f.rt);
    let rt = Runtime::try_with_state(Some(dir.join("layout.json"))).unwrap();
    let rows = rt.call("workflow.runs", json!({})).unwrap();
    assert_eq!(rows[0]["steps"], json!(["Passed", "Unknown"]));
    assert_eq!(rows[0]["active"], false);
    assert_eq!(rows[0]["ended"], "Seyal restarted during this step");
    assert_eq!(std::fs::read_to_string(dir.join("count")).unwrap(), "one\n");
    rt.shutdown(Duration::from_secs(2));
    drop(rt);
    remove_own(dir).unwrap();
}

#[test]
fn a_shell_that_does_not_report_gets_one_joined_line() {
    let Some(f) = Fixture::new("bash", false) else {
        return;
    };
    f.save("j", &["touch a", "false", "touch c"]);
    let started = f.start("j");
    assert_eq!(started["mode"], "joined");
    let id = started["run_id"].as_str().unwrap().to_owned();
    let row = f.finished(&id);
    assert_eq!(row["steps"], json!(["Unknown", "Unknown", "Unknown"]));
    until("first step", || f.dir.join("a").exists());
    std::thread::sleep(Duration::from_millis(500));
    assert!(
        !f.dir.join("c").exists(),
        "the shell must stop at the failure"
    );
    assert!(
        f.screen()
            .contains("{ touch a; } && { false; } && { touch c; }")
    );
    // A step that cannot be grouped is refused with its reason.
    f.save("k", &["touch a\ntouch b"]);
    let saved = f.rt.call("workflow.get", json!({"id":"k"})).unwrap();
    let refused =
        f.rt.call(
            "workflow.run",
            json!({"id":"k","session":f.session,"revision":saved["revision"]}),
        )
        .unwrap_err();
    assert!(refused.message.contains("step 1"), "{}", refused.message);
    f.finish();
}

#[test]
fn a_secret_is_never_typed_and_the_step_is_marked_outside_the_pane() {
    let Some(f) = Fixture::new("zsh", true) else {
        return;
    };
    const VALUE: &str = "fixture-secret-9f3a7c";
    let source = "name = 'Login'\nplace = 'mac'\n[[prompts]]\nname = 'token'\nkind = 'secret'\n[[steps]]\ncommand = 'echo before'\n[[steps]]\ncommand = 'test -n {{token}}'\n";
    f.rt.call("workflow.save", json!({"id":"login","source":source}))
        .unwrap();
    let saved = f.rt.call("workflow.get", json!({"id":"login"})).unwrap();
    let started = f
        .rt
        .call(
            "workflow.run",
            json!({"id":"login","session":f.session,"revision":saved["revision"],"secrets":{"token":VALUE}}),
        )
        .unwrap();
    let id = started["run_id"].as_str().unwrap().to_owned();
    let row = f.finished(&id);
    assert_eq!(row["steps"], json!(["Passed", "Passed"]));
    assert_eq!(row["outside"], json!([false, true]));
    let mut seen = f.screen();
    seen.push_str(&serde_json::to_string(&f.rt.call("workflow.runs", json!({})).unwrap()).unwrap());
    seen.push_str(
        &serde_json::to_string(
            &f.rt
                .call("session.command_results", json!({"session":f.session}))
                .unwrap(),
        )
        .unwrap(),
    );
    for entry in std::fs::read_dir(&f.dir).unwrap().flatten() {
        if entry.path().is_file() {
            seen.push_str(&std::fs::read_to_string(entry.path()).unwrap_or_default());
        }
    }
    assert!(!seen.contains(VALUE));
    f.finish();
}

#[test]
fn a_limited_grant_types_nothing_and_the_person_runs_it() {
    use crate::access::{Caller, with_caller};
    let Some(f) = Fixture::new("zsh", true) else {
        return;
    };
    f.save("p", &["echo protected-ran >> count"]);
    let saved = f.rt.call("workflow.get", json!({"id":"p"})).unwrap();
    // A grant for another pane cannot type into this one.
    let limited = Caller {
        scopes: vec!["read".into(), "input".into(), "control".into()],
        sessions: Some(vec!["other-pane".into()]),
        ..Caller::full()
    };
    let denied = with_caller(Some(limited), || {
        f.rt.call(
            "workflow.run",
            json!({"id":"p","session":f.session,"revision":saved["revision"]}),
        )
    })
    .unwrap_err();
    assert_eq!(denied.code, "denied");
    assert!(!f.dir.join("count").exists());
    // The same caller as the person still runs it in the pane.
    let id = f.start("p")["run_id"].as_str().unwrap().to_owned();
    assert_eq!(f.finished(&id)["steps"], json!(["Passed"]));
    assert!(f.screen().contains("protected-ran"));
    f.finish();
}

impl Fixture {
    /// The pane belongs to a protected environment and has neither a host nor an origin label.
    fn protect(&self) {
        use crate::sync::LockExt;
        self.rt
            .call(
                "host.add",
                json!({"label":"orders-db","host":"orders-db.invalid","environment":"prod"}),
            )
            .unwrap();
        self.rt
            .st
            .meta
            .locked()
            .entry(self.session.clone())
            .or_default()
            .environment = Some("prod".into());
    }
}

#[test]
fn a_protected_pane_with_no_host_or_origin_label_answers_and_does_not_hang() {
    let Some(f) = Fixture::new("zsh", true) else {
        return;
    };
    f.save("p", &["echo protected-ran >> count"]);
    f.protect();
    let saved = f.rt.call("workflow.get", json!({"id":"p"})).unwrap();
    let (tx, rx) = std::sync::mpsc::channel();
    let rt = f.rt.clone();
    let args = json!({"id":"p","session":f.session,"revision":saved["revision"]});
    std::thread::spawn(move || {
        let _ = tx.send(rt.call("workflow.run", args));
    });
    // A lock taken twice in one thread never answers; a second is plenty for a real one.
    let end = Instant::now() + Duration::from_secs(10);
    let answer = loop {
        match rx.try_recv() {
            Ok(answer) => break answer.unwrap(),
            Err(_) => {
                assert!(
                    Instant::now() < end,
                    "the protected pane did not answer in time"
                );
                std::thread::sleep(Duration::from_millis(20));
            }
        }
    };
    assert_eq!(answer["review"], "ask_production");
    // With no label the pane is named by its id.
    assert_eq!(answer["protected_targets"][0]["target"], json!(f.session));
    f.finish();
}

#[test]
fn a_protected_pane_asks_first_no_types_nothing_and_yes_runs_the_steps_in_view() {
    let Some(f) = Fixture::new("zsh", true) else {
        return;
    };
    f.save("p", &["echo asked-first >> count", "echo second-visible"]);
    f.protect();
    let saved = f.rt.call("workflow.get", json!({"id":"p"})).unwrap();
    let args = json!({"id":"p","session":f.session,"revision":saved["revision"]});
    // The question comes first; nothing is typed and no run exists.
    let ask = f.rt.call("workflow.run", args.clone()).unwrap();
    assert_eq!(ask["review"], "ask_production");
    assert!(ask["confirm_target"].is_string());
    // No: the person leaves the question, and the pane never sees the steps.
    std::thread::sleep(Duration::from_millis(600));
    assert!(!f.screen().contains("asked-first"), "{}", f.screen());
    assert!(!f.screen().contains("second-visible"), "{}", f.screen());
    assert!(!f.dir.join("count").exists());
    assert_eq!(f.rt.call("workflow.runs", json!({})).unwrap(), json!([]));
    // Yes: the same run with the token Core gave runs step by step in the pane.
    let mut yes = args;
    yes["confirm_target"] = ask["confirm_target"].clone();
    let started = f.rt.call("workflow.run", yes).unwrap();
    assert_eq!(started["mode"], "pane");
    let id = started["run_id"].as_str().unwrap().to_owned();
    assert_eq!(f.finished(&id)["steps"], json!(["Passed", "Passed"]));
    let screen = f.screen();
    assert!(screen.contains("echo asked-first >> count"), "{screen}");
    assert!(screen.contains("second-visible"), "{screen}");
    f.finish();
}

impl Fixture {
    fn try_start(&self, id: &str) -> Result<Value, crate::proto::ErrorBody> {
        let saved = self.rt.call("workflow.get", json!({"id":id})).unwrap();
        self.rt.call(
            "workflow.run",
            json!({"id":id,"session":self.session,"revision":saved["revision"]}),
        )
    }

    /// Raw bytes as a person's keys: the line editor of the shell reads them.
    fn keys(&self, text: &str) {
        self.rt
            .call(
                "session.send_text",
                json!({"session":self.session,"text":text}),
            )
            .unwrap();
    }

    fn waits(&self, id: &str) {
        until("waiting", || self.run(id)["waiting"] == true);
        std::thread::sleep(Duration::from_millis(700));
    }
}

#[test]
fn review_1_a_half_typed_line_is_never_joined_by_a_step_and_a_second_run_is_refused() {
    let Some(f) = Fixture::new("zsh", true) else {
        return;
    };
    f.save("two", &["sleep 1", "echo STEP2 >> count"]);
    let id = f.start("two")["run_id"].as_str().unwrap().to_owned();
    // A second run in the same pane is refused with its reason.
    f.save("other", &["true"]);
    let refused = f.try_start("other").unwrap_err();
    assert!(
        refused.message.contains("another workflow"),
        "{}",
        refused.message
    );
    std::thread::sleep(Duration::from_millis(300));
    f.keys("echo MINE ");
    f.waits(&id);
    // Long after the person's last key, the half line is still theirs: nothing was typed.
    assert_eq!(f.run(&id)["steps"], json!(["Passed", "NotStarted"]));
    assert!(!f.dir.join("count").exists());
    assert!(!f.screen().contains("MINE echo STEP2"), "{}", f.screen());
    // The person clears their line; only then does the step go.
    f.keys("\x15");
    let row = f.finished(&id);
    assert_eq!(row["steps"], json!(["Passed", "Passed"]), "{}", f.screen());
    assert_eq!(
        std::fs::read_to_string(f.dir.join("count")).unwrap(),
        "STEP2\n"
    );
    assert!(!f.screen().contains("MINE echo"), "{}", f.screen());
    f.finish();
}

#[test]
fn review_2_a_continuation_prompt_and_a_recalled_line_are_not_empty_prompts() {
    let Some(f) = Fixture::new("zsh", true) else {
        return;
    };
    std::fs::write(f.dir.join("keep"), "").unwrap();
    f.save("two", &["sleep 1", "touch marker"]);
    let id = f.start("two")["run_id"].as_str().unwrap().to_owned();
    std::thread::sleep(Duration::from_millis(300));
    // `rm -f \` and Return: the shell now shows its continuation prompt.
    f.keys("rm -f \\\r");
    f.waits(&id);
    assert!(!f.dir.join("marker").exists(), "{}", f.screen());
    assert!(f.dir.join("keep").exists());
    f.keys("\x03");
    let row = f.finished(&id);
    assert_eq!(row["steps"], json!(["Passed", "Passed"]), "{}", f.screen());
    assert!(
        f.dir.join("keep").exists(),
        "the person's line was never completed"
    );
    // A line recalled with Up is the person's too.
    f.save("recall", &["sleep 1", "touch marker2"]);
    let id = f.start("recall")["run_id"].as_str().unwrap().to_owned();
    std::thread::sleep(Duration::from_millis(300));
    f.keys("\x1b[A");
    f.waits(&id);
    assert!(!f.dir.join("marker2").exists(), "{}", f.screen());
    f.keys("\x15");
    assert_eq!(f.finished(&id)["steps"], json!(["Passed", "Passed"]));
    f.finish();
}

#[test]
fn review_3_stop_works_while_the_step_prints_without_pause() {
    let Some(f) = Fixture::new("zsh", true) else {
        return;
    };
    f.save("noisy", &["yes", "echo never >> count"]);
    let id = f.start("noisy")["run_id"].as_str().unwrap().to_owned();
    std::thread::sleep(Duration::from_millis(800));
    assert_eq!(f.run(&id)["steps"][0], "Running");
    f.rt.call("workflow.stop", json!({"run_id":id})).unwrap();
    let row = f.finished(&id);
    assert_eq!(row["stopped"], true);
    assert_ne!(
        row["ended"],
        "Stop was sent, but the step is still running in the pane"
    );
    assert!(!f.dir.join("count").exists());
    let pane = f.rt.get(&f.session).unwrap();
    until("prompt back", || pane.shell_at_prompt());
    f.finish();
}

#[test]
fn review_4_a_step_with_cd_is_not_killed_and_resume_follows_the_persons_folder() {
    let Some(f) = Fixture::new("zsh", true) else {
        return;
    };
    f.save(
        "moves",
        &["mkdir -p sub && cd sub", "pwd > where", "test -f fixed"],
    );
    let id = f.start("moves")["run_id"].as_str().unwrap().to_owned();
    let row = f.finished(&id);
    assert_eq!(row["steps"], json!(["Passed", "Passed", "Failed"]), "{row}");
    let where_ = std::fs::read_to_string(f.dir.join("sub/where")).unwrap();
    assert!(where_.trim_end().ends_with("/sub"), "{where_}");
    std::fs::write(f.dir.join("sub/fixed"), "").unwrap();
    f.rt.call("workflow.resume", json!({"run_id":id})).unwrap();
    let row = f.finished(&id);
    assert_eq!(row["steps"], json!(["Passed", "Passed", "Passed"]), "{row}");
    f.finish();
}

#[test]
fn review_5_bash_with_its_reports_on_goes_to_one_joined_line_and_runs_every_step() {
    let Some(f) = Fixture::new("bash", true) else {
        return;
    };
    f.save(
        "three",
        &["echo 1 >> count", "echo 2 >> count", "echo 3 >> count"],
    );
    let started = f.start("three");
    assert_eq!(started["mode"], "joined", "{started}");
    let id = started["run_id"].as_str().unwrap().to_owned();
    f.finished(&id);
    until("all steps", || {
        std::fs::read_to_string(f.dir.join("count")).is_ok_and(|c| c == "1\n2\n3\n")
    });
    f.finish();
}

#[test]
fn review_6_a_step_an_interactive_shell_reads_differently_keeps_its_private_child() {
    use super::pane::differs_in_a_pane;
    for plain in [
        "echo 'a # b'",
        "echo \"a # b\"",
        "echo $# ${#PATH}",
        "echo 'hi!'",
        "! false",
        "[ a != b ]",
        "echo a\\!b",
        "ls *(N)",
    ] {
        assert!(!differs_in_a_pane(plain), "{plain}");
    }
    for odd in [
        "rm -f nothing # old",
        "echo hi !x",
        "echo \"hi !x\"",
        "a #b",
    ] {
        assert!(differs_in_a_pane(odd), "{odd}");
    }
    let Some(f) = Fixture::new("zsh", true) else {
        return;
    };
    std::fs::write(f.dir.join("old"), "").unwrap();
    f.save("odd", &["rm -f nothing # old", "echo bang !x >> count"]);
    let id = f.start("odd")["run_id"].as_str().unwrap().to_owned();
    let row = f.finished(&id);
    assert_eq!(row["steps"], json!(["Passed", "Passed"]), "{row}");
    assert_eq!(row["outside"], json!([true, true]));
    assert!(
        f.dir.join("old").exists(),
        "`# old` is a comment, not an argument"
    );
    assert!(!f.screen().contains("event not found"), "{}", f.screen());
    f.finish();
}

#[test]
fn review_10_a_shell_running_a_program_that_reads_lines_is_not_a_free_prompt() {
    let Some(f) = Fixture::new("bash", false) else {
        return;
    };
    f.keys("read -s secret\r");
    std::thread::sleep(Duration::from_millis(600));
    f.save("j", &["touch a"]);
    let refused = f.try_start("j").unwrap_err();
    assert!(
        refused.message.contains("empty shell prompt"),
        "{}",
        refused.message
    );
    f.keys("done\r");
    until("free again", || {
        f.rt.get(&f.session).unwrap().workflow_pane_state().free()
    });
    let id = f.try_start("j").unwrap()["run_id"]
        .as_str()
        .unwrap()
        .to_owned();
    f.finished(&id);
    until("step", || f.dir.join("a").exists());
    f.finish();
}

#[cfg(test)]
mod spawn {
    use crate::runtime::Runtime;

    /// A login shell of the given environment, as a person's pane starts one.
    pub(super) fn login_shell(
        rt: &Runtime,
        session: &str,
        dir: &std::path::Path,
        env: &[(String, String)],
    ) {
        rt.spawn_session_for_with_meta(
            session,
            &[],
            None,
            None,
            Some(dir),
            env,
            crate::pane_env::PaneRef::Uncredentialed,
            Default::default(),
        )
        .unwrap();
    }
}
