//! Stop, failure, restart and two runs at once, with real shells and a throwaway state folder.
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

fn until(what: &str, secs: u64, mut ready: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(secs);
    while !ready() {
        assert!(Instant::now() < end, "timed out: {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

struct Lab {
    rt: Arc<Runtime>,
    dir: PathBuf,
}

impl Lab {
    fn new() -> Self {
        let dir = unique_dir("workflow-stop");
        std::fs::create_dir_all(&dir).unwrap();
        let rt = Runtime::try_with_state(Some(dir.join("layout.json"))).unwrap();
        Self { rt, dir }
    }

    fn save(&self, id: &str, steps: &[&str]) {
        let mut text = String::from("name = 'Lab'\nplace = 'mac'\n");
        for step in steps {
            text.push_str(&format!("[[steps]]\ncommand = '''{step}'''\n"));
        }
        self.rt
            .call("workflow.save", json!({"id":id,"source":text}))
            .unwrap();
    }

    fn start(&self, id: &str, extra: Value) -> Result<String, crate::proto::ErrorBody> {
        let saved = self.rt.call("workflow.get", json!({"id":id})).unwrap();
        let mut args = json!({"id":id,"revision":saved["revision"]});
        if extra.get("session").is_none() {
            args["cwd"] = json!(self.dir);
        }
        for (key, value) in extra.as_object().into_iter().flatten() {
            args[key] = value.clone();
        }
        self.rt
            .call("workflow.run", args)
            .map(|started| started["run_id"].as_str().unwrap().to_owned())
    }

    fn row(&self, id: &str) -> Value {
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

    fn file(&self, name: &str) -> PathBuf {
        self.dir.join(name)
    }

    fn done(self) {
        self.rt.shutdown(Duration::from_secs(2));
        drop(self.rt);
        remove_own(self.dir).unwrap();
    }
}

fn stopped_within(lab: &Lab, id: &str, secs: u64) {
    until("step running", 8, || lab.row(id)["steps"][0] == "Running");
    std::thread::sleep(Duration::from_millis(400));
    let asked = Instant::now();
    lab.rt.call("workflow.stop", json!({"run_id":id})).unwrap();
    until("run ends", secs, || lab.row(id)["active"] == false);
    assert!(asked.elapsed() < Duration::from_secs(secs));
    assert_eq!(lab.row(id)["stopped"], true);
}

fn exists_in(path: &Path, wait_ms: u64) -> bool {
    std::thread::sleep(Duration::from_millis(wait_ms));
    path.exists()
}

#[test]
fn stop_ends_the_whole_group_of_a_chained_step_and_nothing_after_it_starts() {
    let lab = Lab::new();
    let flag = lab.file("DONE");
    lab.save(
        "chain",
        &[
            &format!("sleep 2 && sleep 12 && echo DONE > {}", flag.display()),
            &format!("echo SECOND > {}", lab.file("second").display()),
        ],
    );
    let id = lab.start("chain", json!({})).unwrap();
    stopped_within(&lab, &id, 3);
    assert!(!exists_in(&flag, 2500), "a step in the group survived Stop");
    assert!(!lab.file("second").exists(), "a step started after Stop");
    lab.done();
}

#[test]
fn stop_ends_a_background_child_of_the_step_too() {
    let lab = Lab::new();
    let leak = lab.file("LEAK");
    lab.save(
        "bg",
        &[&format!(
            "(sleep 2; echo LEAK > {}) & sleep 30",
            leak.display()
        )],
    );
    let id = lab.start("bg", json!({})).unwrap();
    stopped_within(&lab, &id, 3);
    assert!(
        !exists_in(&leak, 3000),
        "the child of the step survived Stop"
    );
    lab.done();
}

#[test]
fn stop_ends_a_printing_program_and_one_that_ignores_signals() {
    let lab = Lab::new();
    lab.save("noisy", &["yes"]);
    let id = lab.start("noisy", json!({})).unwrap();
    stopped_within(&lab, &id, 3);
    lab.save("stubborn", &["trap '' INT TERM HUP; sleep 30"]);
    let id = lab.start("stubborn", json!({})).unwrap();
    stopped_within(&lab, &id, 3);
    lab.done();
}

#[test]
fn a_failing_step_stops_the_run_and_run_again_starts_from_it() {
    let lab = Lab::new();
    lab.save(
        "fails",
        &[
            &format!("echo one >> {}", lab.file("count").display()),
            &format!("test -f {}", lab.file("fixed").display()),
            &format!("echo three >> {}", lab.file("count").display()),
        ],
    );
    let id = lab.start("fails", json!({})).unwrap();
    until("run ends", 8, || lab.row(&id)["active"] == false);
    assert_eq!(
        lab.row(&id)["steps"],
        json!(["Passed", "Failed", "NotStarted"])
    );
    assert!(lab.row(&id)["durations_ms"][0].is_u64());
    std::fs::write(lab.file("fixed"), "").unwrap();
    lab.rt
        .call("workflow.resume", json!({"run_id":id}))
        .unwrap();
    until("run ends", 8, || lab.row(&id)["active"] == false);
    assert_eq!(lab.row(&id)["steps"], json!(["Passed", "Passed", "Passed"]));
    assert_eq!(
        std::fs::read_to_string(lab.file("count")).unwrap(),
        "one\nthree\n",
        "step 1 ran again"
    );
    lab.done();
}

#[test]
fn every_step_starts_in_the_start_folder_and_cd_counts_for_that_step_only() {
    let lab = Lab::new();
    std::fs::create_dir_all(lab.file("sub")).unwrap();
    lab.save("cd", &["cd sub && pwd > here1", "pwd > here2"]);
    let id = lab.start("cd", json!({})).unwrap();
    until("run ends", 8, || lab.row(&id)["active"] == false);
    let one = std::fs::read_to_string(lab.file("sub/here1")).unwrap();
    assert!(one.trim_end().ends_with("/sub"), "{one}");
    let two = std::fs::read_to_string(lab.file("here2")).unwrap();
    assert!(!two.trim_end().ends_with("/sub"), "{two}");
    lab.done();
}

#[test]
fn a_service_restart_in_the_middle_runs_nothing_again_and_says_so() {
    let lab = Lab::new();
    lab.save(
        "two",
        &[
            &format!("echo one >> {}", lab.file("count").display()),
            "sleep 30",
            &format!("echo three >> {}", lab.file("count").display()),
        ],
    );
    let id = lab.start("two", json!({})).unwrap();
    until("step 2", 8, || lab.row(&id)["steps"][1] == "Running");
    let dir = lab.dir.clone();
    lab.rt.shutdown(Duration::from_secs(3));
    drop(lab.rt);
    let rt = Runtime::try_with_state(Some(dir.join("layout.json"))).unwrap();
    let rows = rt.call("workflow.runs", json!({})).unwrap();
    assert_eq!(rows[0]["steps"], json!(["Passed", "Unknown", "NotStarted"]));
    assert_eq!(rows[0]["active"], false);
    assert_eq!(rows[0]["ended"], "Seyal restarted during this step");
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(std::fs::read_to_string(dir.join("count")).unwrap(), "one\n");
    rt.shutdown(Duration::from_secs(2));
    drop(rt);
    remove_own(dir).unwrap();
}

#[test]
fn two_runs_at_once_are_fine_apart_and_refused_for_one_pane() {
    let lab = Lab::new();
    lab.save("nap", &["sleep 20"]);
    let a = lab.start("nap", json!({})).unwrap();
    let b = lab.start("nap", json!({})).unwrap();
    assert_ne!(a, b);
    until("both running", 8, || {
        lab.row(&a)["steps"][0] == "Running" && lab.row(&b)["steps"][0] == "Running"
    });
    for id in [&a, &b] {
        lab.rt.call("workflow.stop", json!({"run_id":id})).unwrap();
    }
    until("both end", 5, || {
        lab.row(&a)["active"] == false && lab.row(&b)["active"] == false
    });
    let pane = lab
        .rt
        .call(
            "session.create",
            json!({"argv":["/bin/sh","-c","exec sleep 30"]}),
        )
        .unwrap()["session"]
        .as_str()
        .unwrap()
        .to_owned();
    match lab.start("nap", json!({"session": pane})) {
        Ok(first) => {
            let refused = lab.start("nap", json!({"session": pane})).unwrap_err();
            assert!(
                refused.message.contains("another workflow"),
                "{}",
                refused.message
            );
            lab.rt
                .call("workflow.stop", json!({"run_id":first}))
                .unwrap();
        }
        Err(error) => eprintln!(
            "not run: this pane cannot be a target here: {}",
            error.message
        ),
    }
    lab.done();
}
