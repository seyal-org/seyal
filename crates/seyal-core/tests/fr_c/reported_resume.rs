use super::*;

// ---- STATE-006, STATE-007: resume protocol and detection rules end to end across a restart --

#[test]
fn reported_and_detected_resume_run_only_in_restored_panes_with_identity_and_expiry_checked() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tmp("resume2");
    let work = std::fs::canonicalize(tmp("resumecwd")).unwrap();
    let prog = dir.join("prog");
    let record = dir.join("ran.txt");
    std::fs::write(
        &prog,
        format!(
            "#!/bin/sh\necho \"ARGS:$* CWD:$(pwd -P) PID:$$\" >> {}\nsleep 6031\n",
            record.display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&prog, std::fs::Permissions::from_mode(0o755)).unwrap();
    let prog = prog.display().to_string();
    let cwd = work.display().to_string();
    let sock = dir.join("core.sock");
    let mut d = start_daemon(&sock);
    let mut c = Client::connect(&sock).unwrap();
    let sess = echo_tab(&mut c);
    // Only an allowlisted absolute executable with allowed flags may report.
    let rep = json!({"session": sess, "exe": prog, "cwd": cwd, "args": ["--ok"], "id": "conv-1"});
    assert!(
        c.call("resume.report", rep.clone())
            .unwrap_err()
            .to_string()
            .contains("denied")
    );
    c.call(
        "resume.allow",
        json!({"set": [{"exe": prog, "flags": ["--ok"]}]}),
    )
    .unwrap();
    let r = c.call("resume.report", rep).unwrap();
    let rec = r["record"].as_str().unwrap().to_string();
    // Detection rule for a command that reports nothing: the plan replaces the executable.
    c.call("resume.rules", json!({"enabled": true, "rules": [{"command": "tool", "keep_flags": ["--keep"], "value_flags": ["--model"], "drop_flags": ["--yolo"], "replace_exe": prog}]})).unwrap();
    let plan = c
        .call(
            "resume.plan",
            json!({"argv": ["tool", "--keep", "--yolo", "--model", "m1"], "cwd": cwd}),
        )
        .unwrap();
    assert_eq!(plan["argv"], json!([prog, "--keep", "--model", "m1"]));
    let det = plan["record"].as_str().unwrap().to_string();
    // A live (not restored) pane is never resumed over.
    let e = c
        .call(
            "resume.run",
            json!({"record": rec, "session": sess, "confirm": true}),
        )
        .unwrap_err();
    assert!(e.to_string().contains("not_resumable"), "{e}");
    drop(c);

    // Cold restart: the pane comes back as a new shell; records persisted.
    let o = Command::new(env!("CARGO_BIN_EXE_seyald"))
        .args(["--stop", "--restart"])
        .arg(&sock)
        .output()
        .unwrap();
    assert!(o.status.success());
    let _ = d.wait();
    wait_for("restarted", 20, || {
        Client::connect(&sock).is_ok_and(|mut c| {
            c.call("session.list", json!({}))
                .is_ok_and(|l| l[0]["origin"] == "restored")
        })
    });
    let mut c = Client::connect(&sock).unwrap();
    assert_eq!(
        c.call("resume.list", json!({}))
            .unwrap()
            .as_array()
            .unwrap()
            .len(),
        2
    );
    // Identity: a record reported for one session is refused for another.
    let e = c
        .call(
            "resume.run",
            json!({"record": rec, "session": "s999", "confirm": true}),
        )
        .unwrap_err();
    assert!(
        e.to_string().contains("denied") || e.to_string().contains("not_found"),
        "{e}"
    );
    // Running needs explicit confirmation, then starts the exact argv in the validated cwd.
    assert!(
        c.call("resume.run", json!({"record": rec, "session": sess}))
            .unwrap_err()
            .to_string()
            .contains("confirm_required")
    );
    c.call(
        "resume.run",
        json!({"record": rec, "session": sess, "confirm": true}),
    )
    .unwrap();
    wait_for("program ran", 20, || {
        std::fs::read_to_string(&record).is_ok_and(|t| t.contains("ARGS:--ok"))
    });
    let ran = std::fs::read_to_string(&record).unwrap();
    assert!(ran.contains(&format!("CWD:{cwd}")), "{ran}");
    // Resumed once: the pane is no longer "restored", so it cannot be resumed again.
    let e = c
        .call(
            "resume.run",
            json!({"record": det, "session": sess, "confirm": true}),
        )
        .unwrap_err();
    assert!(e.to_string().contains("not_resumable"), "{e}");
    // Expiry: a record with a short life is refused once it has passed.
    let soon = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as u64
        + 1000;
    let short = c
        .call(
            "resume.report",
            json!({"session": sess, "exe": prog, "cwd": cwd, "args": [], "expires_ms": soon}),
        )
        .unwrap();
    thread::sleep(Duration::from_millis(1300));
    let e = c
        .call(
            "resume.run",
            json!({"record": short["record"], "session": sess, "confirm": true}),
        )
        .unwrap_err();
    assert!(e.to_string().contains("expired"), "{e}");
    assert!(
        c.call(
            "resume.report",
            json!({"session": sess, "exe": prog, "cwd": cwd, "expires_ms": 1})
        )
        .is_err()
    );
    // What it started goes on until `session.close`, as its policy says.
    let policy = seyal_core::policy::of_name("resume.run").unwrap();
    assert_eq!(policy.cancellation.name(), "cancellable");
    let pid = ran.trim().rsplit("PID:").next().unwrap().to_string();
    let alive = || {
        Command::new("kill")
            .args(["-0", &pid])
            .stderr(std::process::Stdio::null())
            .status()
            .is_ok_and(|s| s.success())
    };
    assert!(alive(), "the resumed program is not running: {ran}");
    c.call("session.close", json!({"session": sess})).unwrap();
    wait_for("session.close to end the resumed program", 20, || !alive());
    let _ = c.call("core.stop", json!({"restore": false}));
    let _ = d.wait();
    let _ = Command::new("pkill").args(["-f", "sleep 6031"]).status();
}
