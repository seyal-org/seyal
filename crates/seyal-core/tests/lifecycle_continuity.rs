//! #147: what a pane's process is after a restart. Live, restored layout, restarted shell and an
//! agent that is unavailable are told apart from recorded facts only. Nothing is re-run and no
//! pane is ever called running because the saved layout says it once was.
mod common;

use std::{path::Path, sync::Arc, time::Duration};

use serde_json::{Value, json};
use seyal_core::runtime::Runtime;

fn rt_in(d: &Path) -> Arc<Runtime> {
    Runtime::with_state(Some(d.join("layout.json")))
}

fn continuity(rt: &Arc<Runtime>) -> Vec<(String, String)> {
    let mut v: Vec<(String, String)> = rt
        .call("session.list", json!({}))
        .unwrap()
        .as_array()
        .unwrap()
        .iter()
        .map(|s| {
            (
                s["session"].as_str().unwrap().into(),
                s["continuity"].as_str().unwrap().into(),
            )
        })
        .collect();
    v.sort();
    v
}

fn two_tabs(rt: &Arc<Runtime>, argv: &[&str]) -> Vec<String> {
    let ws = rt.call("workspace.create", json!({"name": "w"})).unwrap()["workspace"]
        .as_str()
        .unwrap()
        .to_string();
    for _ in 0..2 {
        rt.call("tab.create", json!({"workspace": ws, "argv": argv}))
            .unwrap();
    }
    rt.call("session.list", json!({}))
        .unwrap()
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["session"].as_str().unwrap().to_string())
        .collect()
}

#[test]
fn a_session_started_now_is_live_and_a_restored_one_is_never_called_running() {
    let d = common::unique_dir("continuity-basic");
    let marker = d.join("ran-again");
    let sessions = {
        let rt = rt_in(&d);
        let argv = [
            "/bin/sh",
            "-c",
            &format!("touch {}; exec sleep 600", marker.display()),
        ];
        let s = two_tabs(&rt, &argv);
        assert!(continuity(&rt).iter().all(|(_, c)| c == "live"));
        rt.shutdown(Duration::from_secs(5));
        s
    };
    // The command ran once, in the first life. It must not run in the second.
    wait_file(&marker);
    std::fs::remove_file(&marker).unwrap();

    let rt = rt_in(&d);
    let out = rt.cold_restore();
    assert_eq!(
        out["restored"].as_array().unwrap().len(),
        sessions.len(),
        "{out}"
    );
    let got = continuity(&rt);
    assert_eq!(got.len(), sessions.len());
    assert!(got.iter().all(|(_, c)| c == "restored_layout"), "{got:?}");

    let sum = rt.call("restore.summary", json!({})).unwrap();
    assert_eq!(sum["tabs"], 2, "{sum}");
    assert_eq!(sum["fresh_shells"], 2, "{sum}");
    assert_eq!(sum["resumable_agents"], 0, "{sum}");
    assert_eq!(sum["live"], 0, "{sum}");
    assert_eq!(sum["nothing_rerun"], true);
    // No saved command came back: the new shell is a login shell, not the old argv.
    std::thread::sleep(Duration::from_millis(300));
    assert!(!marker.exists(), "the old command was run again");
    rt.shutdown(Duration::from_secs(5));
}

#[test]
fn restored_pane_with_a_resume_record_is_unavailable_until_asked_and_then_restarted() {
    use std::os::unix::fs::PermissionsExt;
    let d = common::unique_dir("continuity-agent");
    let prog = d.join("prog");
    let ran = d.join("ran.txt");
    std::fs::write(
        &prog,
        format!(
            "#!/bin/sh\necho started >> {}\nexec sleep 600\n",
            ran.display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&prog, std::fs::Permissions::from_mode(0o755)).unwrap();
    let prog_s = prog.display().to_string();
    let cwd = std::fs::canonicalize(&d).unwrap().display().to_string();
    let with_record = {
        let rt = rt_in(&d);
        let s = two_tabs(&rt, &["/bin/sh"]);
        rt.call(
            "resume.allow",
            json!({"set": [{"exe": prog_s, "flags": []}]}),
        )
        .unwrap();
        rt.call(
            "resume.report",
            json!({"session": s[0], "exe": prog_s, "cwd": cwd, "args": []}),
        )
        .unwrap();
        rt.shutdown(Duration::from_secs(5));
        s[0].clone()
    };
    let rt = rt_in(&d);
    rt.cold_restore();
    let got = continuity(&rt);
    let of = |id: &str| got.iter().find(|(s, _)| s == id).unwrap().1.clone();
    assert_eq!(of(&with_record), "agent_unavailable", "{got:?}");
    assert_eq!(
        got.iter().filter(|(_, c)| c == "restored_layout").count(),
        1,
        "{got:?}"
    );
    let sum: Value = rt.call("restore.summary", json!({})).unwrap();
    assert_eq!(sum["resumable_agents"], 1, "{sum}");
    assert_eq!(sum["fresh_shells"], 1, "{sum}");
    assert_eq!(sum["live"], 0, "{sum}");
    // Nothing started the program by itself.
    assert!(!ran.exists(), "the program was started without a request");

    // Only an explicit, confirmed request starts it; the pane is then a restarted shell.
    let rec = rt.call("resume.list", json!({})).unwrap()[0]["record"].clone();
    assert!(
        rt.call("resume.run", json!({"record": rec, "session": with_record}))
            .is_err()
    );
    rt.call(
        "resume.run",
        json!({"record": rec, "session": with_record, "confirm": true}),
    )
    .unwrap();
    wait_file(&ran);
    let got = continuity(&rt);
    assert_eq!(of_in(&got, &with_record), "restarted_shell", "{got:?}");
    rt.shutdown(Duration::from_secs(5));
}

/// Polls (30 s deadline, no fixed sleep) until the file exists.
fn wait_file(p: &Path) {
    let end = std::time::Instant::now() + Duration::from_secs(30);
    while !p.exists() {
        assert!(
            std::time::Instant::now() < end,
            "{} never appeared",
            p.display()
        );
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn of_in(got: &[(String, String)], id: &str) -> String {
    got.iter().find(|(s, _)| s == id).unwrap().1.clone()
}

#[test]
fn restore_off_leaves_nothing_restored_and_the_summary_says_so() {
    let d = common::unique_dir("continuity-off");
    {
        let rt = rt_in(&d);
        two_tabs(&rt, &["/bin/sh"]);
        rt.shutdown(Duration::from_secs(5));
    }
    let rt = rt_in(&d);
    rt.call(
        "settings.set",
        json!({"key": "core.restore", "value": "off"}),
    )
    .unwrap();
    let out = rt.cold_restore();
    assert_eq!(out["restored"], json!([]), "{out}");
    assert!(continuity(&rt).is_empty());
    let sum = rt.call("restore.summary", json!({})).unwrap();
    assert_eq!(sum["restore_setting"], "off", "{sum}");
    assert_eq!(sum["fresh_shells"], 0);
    assert_eq!(sum["live"], 0, "no process, so not live: {sum}");
    rt.shutdown(Duration::from_secs(5));
}

// ---- a daemon killed under a window, then started again, on a private socket --------------------

use std::process::{Child, Command, Stdio};

fn start_daemon(sock: &Path, state: &Path) -> Child {
    Command::new(env!("CARGO_BIN_EXE_seyald"))
        .arg(sock)
        .env("SEYAL_STATE_DIR", state)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap()
}

fn pid_alive(pid: i32) -> bool {
    // `kill -0` only tests for existence; no unsafe code is needed for it.
    Command::new("kill")
        .args(["-0", &pid.to_string()])
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

#[test]
fn after_a_daemon_kill_and_restart_the_layout_is_back_with_new_shells_and_nothing_rerun() {
    use seyal_client::Client;
    let d = common::unique_dir("continuity-kill");
    let sock = d.join("core.sock");
    let pidfile = d.join("shell.pid");
    let runs = d.join("runs.txt");
    let mut daemon = start_daemon(&sock, &d);
    common::wait_ready(&sock);
    let mut c = Client::connect(&sock).unwrap();
    let ws = c.call("workspace.create", json!({"name": "w"})).unwrap()["workspace"]
        .as_str()
        .unwrap()
        .to_string();
    let script = format!(
        "echo $$ > {}; echo run >> {}; exec sleep 600",
        pidfile.display(),
        runs.display()
    );
    let tab = c
        .call(
            "tab.create",
            json!({"workspace": ws, "argv": ["/bin/sh", "-c", script]}),
        )
        .unwrap();
    let session = tab["session"].as_str().unwrap().to_string();
    wait_file(&runs);
    let old_pid = loop {
        if let Ok(s) = std::fs::read_to_string(&pidfile)
            && let Ok(p) = s.trim().parse::<i32>()
        {
            break p;
        }
        std::thread::sleep(Duration::from_millis(5));
    };
    assert_eq!(
        c.call("session.list", json!({})).unwrap()[0]["continuity"],
        "live"
    );

    daemon.kill().unwrap();
    daemon.wait().unwrap();
    // The orphan hangs up with its terminal: observable, not assumed.
    let end = std::time::Instant::now() + Duration::from_secs(30);
    while pid_alive(old_pid) {
        assert!(
            std::time::Instant::now() < end,
            "the old shell outlived its terminal"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    // The pane was a saved SSH location: the restored shell is local, and must say so.
    let layout = d.join("layout.json");
    let mut v: Value = serde_json::from_slice(&std::fs::read(&layout).unwrap()).unwrap();
    v["model"]["panes"][0]["saved_host"] =
        json!({"id": "h1", "label": "build box", "endpoint": "build.example.invalid"});
    std::fs::write(&layout, serde_json::to_vec(&v).unwrap()).unwrap();

    let mut daemon = start_daemon(&sock, &d);
    common::wait_ready(&sock);
    let mut fresh = Client::connect(&sock).unwrap();
    let rows = fresh.call("session.list", json!({})).unwrap();
    let row = rows
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["session"] == session)
        .unwrap();
    assert_eq!(row["continuity"], "restored_layout", "{row}");
    assert_eq!(row["origin"], "restored");
    assert_eq!(row["previous_host"], "build box", "{row}");
    let sum = fresh.call("restore.summary", json!({})).unwrap();
    assert_eq!(
        (
            sum["tabs"].clone(),
            sum["fresh_shells"].clone(),
            sum["live"].clone()
        ),
        (json!(1), json!(1), json!(0)),
        "{sum}"
    );
    // The old command did not run again and its process id was not carried over.
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(std::fs::read_to_string(&runs).unwrap().lines().count(), 1);
    assert!(!pid_alive(old_pid));
    fresh.call("core.stop", json!({})).ok();
    let _ = daemon.wait();
}

#[test]
fn a_fresh_shell_started_in_a_pane_whose_program_ended_is_a_restarted_shell() {
    let d = common::unique_dir("continuity-pane-restore");
    let rt = rt_in(&d);
    let s = two_tabs(&rt, &["/bin/sh"]);
    let pane = rt.call("layout.get", json!({})).unwrap()["model"]["panes"][0]["id"]
        .as_str()
        .unwrap()
        .to_string();
    let out = rt.call("pane.restore", json!({"pane": pane})).unwrap();
    let new_session = out["session"].as_str().unwrap();
    let got = continuity(&rt);
    let of = |id: &str| got.iter().find(|(s, _)| s == id).unwrap().1.clone();
    assert_eq!(of(new_session), "restarted_shell", "{got:?}");
    // The other pane is untouched and still live; the summary counts the restarted shell apart.
    assert!(
        got.iter().filter(|(_, c)| c == "live").count() == s.len() - 1,
        "{got:?}"
    );
    let sum = rt.call("restore.summary", json!({})).unwrap();
    assert_eq!(sum["restarted_shells"], 1, "{sum}");
    assert_eq!(sum["fresh_shells"], 0, "{sum}");
    rt.shutdown(Duration::from_secs(5));
}

/// A restored pane with a resume record, shared by the first-input tests. Returns the dir, the
/// session that holds the record and the marker the program writes when it starts.
fn restored_with_record(tag: &str) -> (std::path::PathBuf, String, std::path::PathBuf) {
    use std::os::unix::fs::PermissionsExt;
    let d = common::unique_dir(tag);
    let prog = d.join("prog");
    let ran = d.join("ran.txt");
    std::fs::write(
        &prog,
        format!(
            "#!/bin/sh\necho started >> {}\nexec sleep 600\n",
            ran.display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&prog, std::fs::Permissions::from_mode(0o755)).unwrap();
    let prog_s = prog.display().to_string();
    let cwd = std::fs::canonicalize(&d).unwrap().display().to_string();
    let rt = rt_in(&d);
    let s = two_tabs(&rt, &["/bin/sh"]);
    rt.call(
        "resume.allow",
        json!({"set": [{"exe": prog_s, "flags": []}]}),
    )
    .unwrap();
    rt.call(
        "resume.report",
        json!({"session": s[0], "exe": prog_s, "cwd": cwd, "args": []}),
    )
    .unwrap();
    rt.shutdown(Duration::from_secs(5));
    (d, s[0].clone(), ran)
}

fn records_for(rt: &Arc<Runtime>, session: &str) -> Vec<Value> {
    rt.call("resume.list", json!({}))
        .unwrap()
        .as_array()
        .unwrap()
        .iter()
        .filter(|r| r["session"] == session)
        .cloned()
        .collect()
}

#[test]
fn the_first_input_to_a_restored_pane_drops_its_resume_record_for_every_window() {
    let (d, session, ran) = restored_with_record("continuity-first-input");
    let rt = rt_in(&d);
    rt.cold_restore();
    assert_eq!(of_in(&continuity(&rt), &session), "agent_unavailable");

    // Automated input is not the person choosing to carry on: the offer stays.
    rt.call(
        "session.send_text",
        json!({"session": session, "text": "true\n"}),
    )
    .unwrap();
    let recs = records_for(&rt, &session);
    assert_eq!(recs.len(), 1, "automated input dropped the offer");
    let rec = recs[0]["record"].clone();

    let after = rt.last_seq();
    rt.call(
        "session.type_text",
        json!({"session": session, "text": "x"}),
    )
    .unwrap();
    assert!(
        records_for(&rt, &session).is_empty(),
        "typing kept the offer"
    );
    assert_eq!(of_in(&continuity(&rt), &session), "restored_layout");
    let sum = rt.call("restore.summary", json!({})).unwrap();
    assert_eq!(sum["resumable_agents"], 0, "{sum}");
    assert_eq!(
        rt.call(
            "resume.run",
            json!({"record": rec, "session": session, "confirm": true})
        )
        .unwrap_err()
        .code,
        "not_found"
    );
    let events = rt.call("events.poll", json!({"after": after})).unwrap();
    let dropped: Vec<&Value> = events
        .as_array()
        .unwrap()
        .iter()
        .filter(|e| e["kind"] == "resume.dropped")
        .collect();
    assert_eq!(dropped.len(), 1, "{events}");
    assert_eq!(dropped[0]["data"]["session"], session.as_str());
    assert_eq!(dropped[0]["data"]["records"], 1);
    assert_eq!(dropped[0]["data"]["reason"], "input");
    // A second keystroke finds nothing left to drop and says nothing.
    rt.call(
        "session.type_text",
        json!({"session": session, "text": "y"}),
    )
    .unwrap();
    let again = rt.call("events.poll", json!({"after": after})).unwrap();
    assert_eq!(
        again
            .as_array()
            .unwrap()
            .iter()
            .filter(|e| e["kind"] == "resume.dropped")
            .count(),
        1,
        "{again}"
    );
    rt.shutdown(Duration::from_secs(5));

    // The drop was saved: a later life does not offer it again.
    let rt = rt_in(&d);
    rt.cold_restore();
    assert!(records_for(&rt, &session).is_empty());
    assert_eq!(of_in(&continuity(&rt), &session), "restored_layout");
    std::thread::sleep(Duration::from_millis(300));
    assert!(!ran.exists(), "the program was started without a request");
    rt.shutdown(Duration::from_secs(5));
}

// ---- damaged state on disk: restore what is whole, say what was set aside, run nothing ----------

const CORRUPT_LAYOUT: &[u8] = include_bytes!("fixtures/lifecycle/layout-corrupt.json");

fn state_info(rt: &Arc<Runtime>) -> Value {
    rt.call("state.info", json!({})).unwrap()
}

#[test]
fn a_corrupt_layout_fixture_restores_what_it_can_and_says_so() {
    assert!(serde_json::from_slice::<Value>(CORRUPT_LAYOUT).is_err());
    for with_prev in [true, false] {
        let d = common::unique_dir(if with_prev {
            "continuity-corrupt-prev"
        } else {
            "continuity-corrupt-bare"
        });
        let marker = d.join("ran-again");
        let argv = [
            "/bin/sh",
            "-c",
            &format!("touch {}; exec sleep 600", marker.display()),
        ];
        let sessions = {
            let rt = rt_in(&d);
            let s = two_tabs(&rt, &argv);
            // A program in the first tab can be resumed, so a damaged resume store has
            // something to lose.
            let cwd = std::fs::canonicalize(&d).unwrap().display().to_string();
            rt.call(
                "resume.allow",
                json!({"set": [{"exe": "/bin/sleep", "flags": []}]}),
            )
            .unwrap();
            rt.call(
                "resume.report",
                json!({"session": s[0], "exe": "/bin/sleep", "cwd": cwd, "args": []}),
            )
            .unwrap();
            rt.shutdown(Duration::from_secs(5));
            s
        };
        wait_file(&marker);
        std::fs::remove_file(&marker).unwrap();
        let layout = d.join("layout.json");
        let prev = d.join("layout.json.prev");
        if with_prev {
            // The last good snapshot, as the next save would have kept it.
            std::fs::copy(&layout, &prev).unwrap();
        } else {
            let _ = std::fs::remove_file(&prev);
        }
        std::fs::write(&layout, CORRUPT_LAYOUT).unwrap();
        // The resume store is cut off too: it is set aside, never read as an offer.
        let more = d.join("more/more.json");
        let bytes = std::fs::read(&more).unwrap();
        std::fs::write(&more, &bytes[..bytes.len() / 2]).unwrap();

        let rt = rt_in(&d);
        let out = rt.cold_restore();
        let info = state_info(&rt);
        assert!(info["quarantined"].is_string(), "{info}");
        assert!(info["stores"]["more"]["quarantined"].is_string(), "{info}");
        assert_eq!(rt.call("resume.list", json!({})).unwrap(), json!([]));
        // What a client shows: which of the two happened, and the kept file by name only.
        let layout = rt.call("restore.summary", json!({})).unwrap()["layout"].clone();
        let want = if with_prev {
            "recovered_previous"
        } else {
            "started_empty"
        };
        assert_eq!(layout["outcome"], want, "{layout}");
        let aside = layout["set_aside"].as_str().unwrap();
        assert!(aside.starts_with("layout.json.corrupt-"), "{layout}");
        assert!(d.join(aside).is_file(), "{layout}");
        assert_eq!(
            rt.call("core.health", json!({})).unwrap()["status"],
            "degraded"
        );
        let got = continuity(&rt);
        assert!(
            got.iter()
                .all(|(_, c)| c != "live" && c != "agent_unavailable"),
            "{got:?}"
        );
        if with_prev {
            assert!(info["recovered_from"].is_string(), "{info}");
            let mut want = sessions.clone();
            want.sort();
            assert_eq!(
                got.iter().map(|(s, _)| s.clone()).collect::<Vec<_>>(),
                want,
                "{out}"
            );
            assert!(got.iter().all(|(_, c)| c == "restored_layout"), "{got:?}");
            let sum = rt.call("restore.summary", json!({})).unwrap();
            assert_eq!(
                (sum["tabs"].clone(), sum["resumable_agents"].clone()),
                (json!(2), json!(0)),
                "{sum}"
            );
        } else {
            assert!(info["recovered_from"].is_null(), "{info}");
            assert!(got.is_empty(), "{got:?}");
            // An empty layout that still works: a new tab opens.
            let ws =
                rt.call("workspace.create", json!({"name": "w"})).unwrap()["workspace"].clone();
            rt.call("tab.create", json!({"workspace": ws})).unwrap();
            assert_eq!(continuity(&rt).len(), 1);
        }
        std::thread::sleep(Duration::from_millis(300));
        assert!(!marker.exists(), "the old command was run again");
        rt.shutdown(Duration::from_secs(5));
    }
}

/// One injected fault: the process "dies" at `step` of the layout write.
struct CrashAt(seyal_core::private::Step);

impl seyal_core::private::Inject for CrashAt {
    fn at(
        &self,
        step: seyal_core::private::Step,
        _target: &Path,
    ) -> Option<seyal_core::private::Fault> {
        (step == self.0).then_some(seyal_core::private::Fault::Crash)
    }
}

fn layout_temps(d: &Path) -> Vec<String> {
    std::fs::read_dir(d)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|n| n.contains(".tmp-"))
        .collect()
}

#[test]
fn an_interrupted_layout_write_restores_the_last_complete_layout_with_nothing_rerun() {
    use seyal_core::{layout::Model, persistence::persist, private::Step};
    let d = common::unique_dir("continuity-torn-write");
    let marker = d.join("ran-again");
    let argv = [
        "/bin/sh",
        "-c",
        &format!("touch {}; exec sleep 600", marker.display()),
    ];
    let mut sessions = {
        let rt = rt_in(&d);
        let s = two_tabs(&rt, &argv);
        rt.shutdown(Duration::from_secs(5));
        s
    };
    sessions.sort();
    wait_file(&marker);
    std::fs::remove_file(&marker).unwrap();
    let layout = d.join("layout.json");

    for step in [Step::Create, Step::Write, Step::Sync, Step::Rename] {
        // Revision N is on disk; the save of N+1 (a different, empty layout) dies part-way.
        let n = persist::load(Some(&layout)).revision;
        let r = persist::write_with(&layout, &Model::default(), n + 1, &CrashAt(step));
        assert!(r.is_err(), "{step:?}");

        let rt = rt_in(&d);
        rt.cold_restore();
        let info = state_info(&rt);
        assert_eq!(info["layout_revision"], n, "{step:?}: {info}");
        assert!(info["quarantined"].is_null(), "{step:?}: {info}");
        let got = continuity(&rt);
        assert_eq!(
            got.iter().map(|(s, _)| s.clone()).collect::<Vec<_>>(),
            sessions,
            "{step:?}"
        );
        assert!(
            got.iter().all(|(_, c)| c == "restored_layout"),
            "{step:?}: {got:?}"
        );
        assert!(layout_temps(&d).is_empty(), "{step:?}: temp file left");
        std::thread::sleep(Duration::from_millis(300));
        assert!(!marker.exists(), "{step:?}: the old command was run again");
        rt.shutdown(Duration::from_secs(5));
    }
}

/// Reports a fresh record for `session`, as the program running in it would.
fn report(rt: &Arc<Runtime>, d: &Path, session: &str) -> String {
    let cwd = std::fs::canonicalize(d).unwrap().display().to_string();
    rt.call(
        "resume.report",
        json!({"session": session, "exe": d.join("prog").display().to_string(), "cwd": cwd, "args": []}),
    )
    .unwrap()["record"]
        .as_str()
        .unwrap()
        .to_string()
}

/// Every human-input action ends the offer when the person uses it.
#[test]
fn each_human_input_action_drops_the_resume_record() {
    type Params = fn(&str) -> Value;
    let cases: [(&str, Params); 5] = [
        ("session.send_key", |s| json!({"session": s, "key": "a"})),
        ("session.type_text", |s| json!({"session": s, "text": "x"})),
        ("session.paste", |s| json!({"session": s, "text": "x"})),
        (
            "session.paste_image",
            |s| json!({"session": s, "path": "/tmp/shot.png"}),
        ),
        (
            "session.insert_path",
            |s| json!({"session": s, "path": "/tmp"}),
        ),
    ];
    for (method, params) in cases {
        let (d, session, ran) = restored_with_record(&format!(
            "continuity-input-{}",
            method.trim_start_matches("session.")
        ));
        let rt = rt_in(&d);
        rt.cold_restore();
        assert_eq!(records_for(&rt, &session).len(), 1, "{method}");
        rt.call(method, params(&session)).unwrap();
        assert!(
            records_for(&rt, &session).is_empty(),
            "{method} kept the offer"
        );
        assert_eq!(
            of_in(&continuity(&rt), &session),
            "restored_layout",
            "{method}"
        );
        assert!(!ran.exists(), "{method} started the program");
        rt.shutdown(Duration::from_secs(5));
    }
}

/// Agents and tools are not the person: MCP (an action allowlist), a pane token (one session) and
/// a grant typing into a restored pane leave the person's offer alone.
#[test]
fn input_from_a_restricted_caller_does_not_drop_the_resume_record() {
    use seyal_core::access::{Caller, with_caller};
    let (d, session, _) = restored_with_record("continuity-input-restricted");
    let rt = rt_in(&d);
    rt.cold_restore();
    let callers = [
        (
            "action allowlist",
            Caller {
                actions: Some(vec![
                    "session.send_key".into(),
                    "session.type_text".into(),
                    "session.paste".into(),
                ]),
                ..Caller::full()
            },
        ),
        (
            "one session",
            Caller {
                sessions: Some(vec![session.clone()]),
                ..Caller::full()
            },
        ),
        (
            "grant",
            Caller {
                remote_grant: Some("remote:test".into()),
                ..Caller::full()
            },
        ),
    ];
    for (who, caller) in callers {
        with_caller(Some(caller), || {
            for (method, params) in [
                (
                    "session.send_key",
                    json!({"session": session, "key": "Enter"}),
                ),
                (
                    "session.type_text",
                    json!({"session": session, "text": "x"}),
                ),
                ("session.paste", json!({"session": session, "text": "x"})),
            ] {
                rt.call(method, params)
                    .unwrap_or_else(|e| panic!("{who} {method}: {}", e.message));
            }
        });
        assert_eq!(
            records_for(&rt, &session).len(),
            1,
            "{who} dropped the offer"
        );
        assert_eq!(
            of_in(&continuity(&rt), &session),
            "agent_unavailable",
            "{who}"
        );
    }
    // The person's own keystroke still ends it.
    rt.call("session.send_key", json!({"session": session, "key": "a"}))
        .unwrap();
    assert!(records_for(&rt, &session).is_empty());
    rt.shutdown(Duration::from_secs(5));
}

/// A record reported after the restore belongs to a program running there now: typing into it
/// must not drop it, whether it was started by resume or by anything else.
#[test]
fn a_record_reported_after_the_restore_survives_the_first_keystroke() {
    // Resume, the resumed program reports, the person types.
    let (d, session, ran) = restored_with_record("continuity-resume-report");
    let rt = rt_in(&d);
    rt.cold_restore();
    let rec = records_for(&rt, &session)[0]["record"].clone();
    rt.call(
        "resume.run",
        json!({"record": rec, "session": session, "confirm": true}),
    )
    .unwrap();
    wait_file(&ran);
    let fresh = report(&rt, &d, &session);
    rt.call(
        "session.type_text",
        json!({"session": session, "text": "x"}),
    )
    .unwrap();
    assert!(
        records_for(&rt, &session)
            .iter()
            .any(|r| r["record"] == fresh.as_str()),
        "typing in the resumed program dropped what it reported"
    );
    rt.shutdown(Duration::from_secs(5));

    // Something else started a program in the untouched pane; it reports; the person types.
    let (d, session, _) = restored_with_record("continuity-report-type");
    let rt = rt_in(&d);
    rt.cold_restore();
    let old = records_for(&rt, &session)[0]["record"].clone();
    rt.call(
        "session.send_text",
        json!({"session": session, "text": "true\n"}),
    )
    .unwrap();
    let fresh = report(&rt, &d, &session);
    rt.call(
        "session.type_text",
        json!({"session": session, "text": "x"}),
    )
    .unwrap();
    assert!(
        records_for(&rt, &session)
            .iter()
            .any(|r| r["record"] == fresh.as_str()),
        "typing dropped a record reported after the restore"
    );
    // The record of the program that ended with the restart is gone: no window offers it over
    // the one running now.
    assert!(
        records_for(&rt, &session)
            .iter()
            .all(|r| r["record"] != old),
        "the record from before the restart survived the person's first keystroke"
    );
    rt.shutdown(Duration::from_secs(5));
}

/// The production path: windows and the CLI type over the service socket as a plain connection,
/// and that ends the offer; an MCP adapter's connection (profile `mcp`) does not.
#[test]
fn over_the_service_socket_a_plain_connection_ends_the_offer_and_an_mcp_one_does_not() {
    use seyal_client::Client;
    use std::os::unix::fs::PermissionsExt;
    let d = common::unique_dir("continuity-socket-input");
    let sock = d.join("core.sock");
    let prog = d.join("prog");
    std::fs::write(&prog, "#!/bin/sh\nexec sleep 600\n").unwrap();
    std::fs::set_permissions(&prog, std::fs::Permissions::from_mode(0o755)).unwrap();
    let prog_s = prog.display().to_string();
    let cwd = std::fs::canonicalize(&d).unwrap().display().to_string();
    let records = |c: &mut Client, session: &str| -> usize {
        c.call("resume.list", json!({}))
            .unwrap()
            .as_array()
            .unwrap()
            .iter()
            .filter(|r| r["session"] == session)
            .count()
    };

    let mut daemon = start_daemon(&sock, &d);
    common::wait_ready(&sock);
    let mut c = Client::connect(&sock).unwrap();
    let ws = c.call("workspace.create", json!({"name": "w"})).unwrap()["workspace"].clone();
    let sessions: Vec<String> = (0..2)
        .map(|_| {
            c.call("tab.create", json!({"workspace": ws, "argv": ["/bin/sh"]}))
                .unwrap()["session"]
                .as_str()
                .unwrap()
                .to_string()
        })
        .collect();
    c.call(
        "resume.allow",
        json!({"set": [{"exe": prog_s, "flags": []}]}),
    )
    .unwrap();
    for s in &sessions {
        c.call(
            "resume.report",
            json!({"session": s, "exe": prog_s, "cwd": cwd, "args": []}),
        )
        .unwrap();
    }
    c.call("core.stop", json!({})).unwrap();
    daemon.wait().unwrap();

    let mut daemon = start_daemon(&sock, &d);
    common::wait_ready(&sock);
    let mut person = Client::connect(&sock).unwrap();
    for s in &sessions {
        assert_eq!(
            records(&mut person, s),
            1,
            "{s} came back without its record"
        );
    }
    person
        .call("settings.set", json!({"key": "mcp.grant", "value": true}))
        .unwrap();
    let mut mcp = Client::connect(&sock).unwrap();
    mcp.call("core.restrict", json!({"profile": "mcp"}))
        .unwrap();
    mcp.call(
        "session.send_key",
        json!({"session": sessions[1], "key": "a"}),
    )
    .unwrap();
    assert_eq!(
        records(&mut person, &sessions[1]),
        1,
        "an MCP connection's keystroke ended the person's offer"
    );
    person
        .call(
            "session.type_text",
            json!({"session": sessions[0], "text": "x"}),
        )
        .unwrap();
    assert_eq!(
        records(&mut person, &sessions[0]),
        0,
        "the person's typing over the socket kept the offer"
    );
    assert_eq!(records(&mut person, &sessions[1]), 1);
    person.call("core.stop", json!({})).ok();
    let _ = daemon.wait();
}

/// Only a program that ended with the restart is "not running, can be resumed". One that reports
/// after the restore runs in the pane now: its record never turns the pane `agent_unavailable`, and
/// `restore.summary` counts what `session.list` says.
#[test]
fn a_record_reported_after_the_restore_or_the_first_input_does_not_make_the_pane_unavailable() {
    let (d, with_record, _) = restored_with_record("continuity-late-report");
    let rt = rt_in(&d);
    rt.cold_restore();
    let without = continuity(&rt)
        .into_iter()
        .map(|(s, _)| s)
        .find(|s| *s != with_record)
        .unwrap();
    let consistent = |rt: &Arc<Runtime>| {
        let got = continuity(rt);
        let n = |c: &str| got.iter().filter(|(_, x)| x == c).count();
        let sum = rt.call("restore.summary", json!({})).unwrap();
        assert_eq!(
            sum["resumable_agents"],
            n("agent_unavailable"),
            "{sum} {got:?}"
        );
        assert_eq!(sum["fresh_shells"], n("restored_layout"), "{sum} {got:?}");
        got
    };

    // A pane that came back with no record: a program started there later reports.
    report(&rt, &d, &without);
    let got = consistent(&rt);
    assert_eq!(of_in(&got, &without), "restored_layout", "{got:?}");
    assert_eq!(of_in(&got, &with_record), "agent_unavailable", "{got:?}");

    // The pane that had one: the person types (the old record goes), then a program reports.
    rt.call(
        "session.type_text",
        json!({"session": with_record, "text": "x"}),
    )
    .unwrap();
    let fresh = report(&rt, &d, &with_record);
    assert_eq!(
        records_for(&rt, &with_record).len(),
        1,
        "the new record is kept"
    );
    let got = consistent(&rt);
    assert_eq!(of_in(&got, &with_record), "restored_layout", "{got:?}");
    let sum = rt.call("restore.summary", json!({})).unwrap();
    assert_eq!(sum["resumable_agents"], 0, "{sum}");
    rt.shutdown(Duration::from_secs(5));

    // The next restart ends the programs that reported: both panes now came back with a record
    // and can be resumed.
    let rt = rt_in(&d);
    rt.cold_restore();
    assert!(
        records_for(&rt, &with_record)
            .iter()
            .any(|r| r["record"] == fresh.as_str()),
        "the record kept in the last life is gone"
    );
    let got = consistent(&rt);
    assert_eq!(of_in(&got, &with_record), "agent_unavailable", "{got:?}");
    assert_eq!(of_in(&got, &without), "agent_unavailable", "{got:?}");
    rt.shutdown(Duration::from_secs(5));
}

/// A layout file this build must not replace stays byte for byte, and the summary says why it is
/// not in use. A healthy start says `ok`.
#[test]
fn a_layout_that_cannot_be_used_is_left_untouched_and_the_summary_says_why() {
    use seyal_core::persistence::persist;
    let d = common::unique_dir("continuity-untouched");
    let layout = d.join("layout.json");
    {
        let rt = rt_in(&d);
        two_tabs(&rt, &["/bin/sh"]);
        let sum = rt.call("restore.summary", json!({})).unwrap();
        assert_eq!(sum["layout"]["outcome"], "ok", "{sum}");
        assert_eq!(sum["failed_panes"], 0, "{sum}");
        rt.shutdown(Duration::from_secs(5));
    }
    let mut v: Value = serde_json::from_slice(&std::fs::read(&layout).unwrap()).unwrap();
    v["schema"] = json!(9999);
    let newer = serde_json::to_vec(&v).unwrap();
    std::fs::write(&layout, &newer).unwrap();
    {
        let rt = rt_in(&d);
        rt.cold_restore();
        let sum = rt.call("restore.summary", json!({})).unwrap();
        assert_eq!(sum["layout"]["outcome"], "left_untouched", "{sum}");
        assert_eq!(sum["layout"]["reason"], "newer_format", "{sum}");
        assert!(sum["layout"]["set_aside"].is_null(), "{sum}");
        // A rollback replaces the file. What happened at the start stays as it was, and the
        // store now says why it is not saving, so a client can tell the two apart.
        std::fs::write(persist::backup_path(&layout, 2), b"{}").unwrap();
        rt.call("state.rollback", json!({})).unwrap();
        let sum = rt.call("restore.summary", json!({})).unwrap();
        assert_eq!(sum["layout"]["outcome"], "left_untouched", "{sum}");
        assert_eq!(sum["layout"]["reason"], "newer_format", "{sum}");
        let health = rt.call("core.health", json!({})).unwrap();
        assert_eq!(health["frozen_stores"][0]["reason"], "rolled_back");
        std::fs::write(&layout, &newer).unwrap();
        rt.shutdown(Duration::from_secs(5));
    }
    assert_eq!(std::fs::read(&layout).unwrap(), newer);

    // Present but not a readable file (works for root too, unlike a permission bit).
    std::fs::remove_file(&layout).unwrap();
    std::fs::create_dir(&layout).unwrap();
    let rt = rt_in(&d);
    rt.cold_restore();
    let sum = rt.call("restore.summary", json!({})).unwrap();
    assert_eq!(sum["layout"]["outcome"], "left_untouched", "{sum}");
    assert_eq!(sum["layout"]["reason"], "unreadable", "{sum}");
    rt.shutdown(Duration::from_secs(5));
    assert!(layout.is_dir());
}
