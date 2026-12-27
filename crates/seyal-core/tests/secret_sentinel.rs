//! F09 step 3b: a configured secret literal (the sentinel) never reaches what Seyal logs,
//! persists or exports. Live reads by the person of their own terminal output are theirs and are
//! not covered; everything below is a log, an event, an error, a health or diagnostics report, an
//! export, or a file in the state directory.
mod common;

use std::{
    fs,
    path::{Path, PathBuf},
    sync::Arc,
    thread,
    time::{Duration, Instant},
};

use serde_json::json;
use seyal_core::runtime::Runtime;

const SENTINEL: &str = "SNTL-9b3f61c0e7a24d58";

fn setup(name: &str) -> (Arc<Runtime>, PathBuf) {
    let base = fs::canonicalize(common::unique_dir(name)).unwrap();
    let state = base.join("state");
    fs::create_dir_all(&state).unwrap();
    let rt = Runtime::with_state(Some(state.join("layout.json")));
    rt.call("privacy.config", json!({"redact": [SENTINEL]}))
        .unwrap();
    (rt, state)
}

fn until<T>(what: &str, mut f: impl FnMut() -> Option<T>) -> T {
    let end = Instant::now() + Duration::from_secs(20);
    while Instant::now() < end {
        if let Some(v) = f() {
            return v;
        }
        thread::sleep(Duration::from_millis(20));
    }
    panic!("timed out waiting for {what}");
}

/// Every file under `dir`, with its text.
fn files_with_sentinel(dir: &Path) -> Vec<String> {
    let mut found = vec![];
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        for e in fs::read_dir(&d).into_iter().flatten().flatten() {
            let p = e.path();
            let Ok(m) = fs::symlink_metadata(&p) else {
                continue;
            };
            if m.is_dir() {
                stack.push(p);
            } else if m.is_file()
                && fs::read(&p).is_ok_and(|b| String::from_utf8_lossy(&b).contains(SENTINEL))
            {
                found.push(p.display().to_string());
            }
        }
    }
    found
}

#[test]
fn the_sentinel_reaches_no_event_error_health_diagnostic_export_or_file() {
    let (rt, state) = setup("sentinel");
    rt.call("history.policy", json!({"enabled": true, "max_lines": 100}))
        .unwrap();
    // The sentinel enters in a command line, an environment value, program output, typed text,
    // a failing request's parameters and a setting.
    let job = rt
        .call(
            "job.start",
            json!({"argv": ["/bin/sh", "-c", format!("echo out-{SENTINEL}; echo err-{SENTINEL} >&2")], "env": {"TOKEN_VALUE": SENTINEL}}),
        )
        .unwrap();
    until("the job", || {
        (rt.call("job.get", json!({"job": job["job"]})).unwrap()["state"] != "running")
            .then_some(())
    });
    let sid = rt
        .call(
            "session.create",
            json!({"argv": ["/bin/sh", "-c", format!("echo live-{SENTINEL}; printf 'AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA{SENTINEL}\\n'; sleep 20")]}),
        )
        .unwrap()["session"]
        .as_str()
        .unwrap()
        .to_string();
    until("screen text", || {
        let t = rt.call("session.read", json!({"session": sid})).ok()?;
        t["text"].as_str()?.contains("live-").then_some(())
    });
    let live_screen = rt.call("session.read", json!({"session": sid})).unwrap();
    assert!(live_screen["text"].as_str().unwrap().contains(SENTINEL));
    // A crash: an action that panics with the secret in its message is contained, recorded in
    // health and the diagnostics bundle, and the record is masked.
    rt.register_untargeted_action(
        seyal_core::runtime::ActionSpec {
            name: "crash.test",
            description: "panics",
            scope: "read",
            params: "{}",
        },
        |_| panic!("boom {SENTINEL}"),
    )
    .unwrap();
    let _ = seyal_core::runtime::state::contain(&rt, "action crash.test", || {
        rt.call("crash.test", json!({}))
    });
    let health = rt.call("core.health", json!({})).unwrap();
    assert!(
        health["status"] != "ok" || health.to_string().contains("fault"),
        "the crash was not recorded: {health}"
    );
    let mut errors = vec![];
    for (m, p) in [
        ("session.read", json!({"session": format!("s-{SENTINEL}")})),
        ("job.get", json!({"job": format!("j-{SENTINEL}")})),
        (
            "host.exec",
            json!({"host_id": format!("h-{SENTINEL}"), "command": "true"}),
        ),
        (
            "settings.set",
            json!({"key": format!("k.{SENTINEL}"), "value": SENTINEL}),
        ),
        ("agent.get", json!({"agent": format!("a-{SENTINEL}")})),
        ("nope.nothing", json!({"x": SENTINEL})),
    ] {
        if let Err(e) = rt.call(m, p) {
            errors.push(format!("{m}: {} {}", e.code, e.message));
        }
    }
    let saved = rt.call("history.save", json!({"session": sid})).unwrap();
    assert!(
        saved.to_string().contains("session"),
        "history was not saved: {saved}"
    );
    assert!(state.join("more/history").read_dir().unwrap().count() > 0);
    let saved_history = rt.call("history.get", json!({"session": sid})).unwrap();
    assert!(
        !saved_history.to_string().contains(SENTINEL),
        "{saved_history}"
    );
    let mut surfaces: Vec<(&str, String)> = vec![
        ("errors", errors.join("\n")),
        (
            "events",
            serde_json::to_string(&rt.events_after(0, Duration::ZERO)).unwrap(),
        ),
        (
            "core.health",
            rt.call("core.health", json!({})).unwrap().to_string(),
        ),
        (
            "core.info",
            rt.call("core.info", json!({})).unwrap().to_string(),
        ),
        (
            "diagnostics.bundle",
            rt.call("diagnostics.bundle", json!({}))
                .unwrap()
                .to_string(),
        ),
        (
            "privacy.export",
            rt.call("privacy.export", json!({})).unwrap().to_string(),
        ),
        (
            "job.list",
            rt.call("job.list", json!({})).unwrap().to_string(),
        ),
        (
            "job.get",
            rt.call("job.get", json!({"job": job["job"]}))
                .unwrap()
                .to_string(),
        ),
        (
            "session.list",
            rt.call("session.list", json!({})).unwrap().to_string(),
        ),
        (
            "history.get",
            rt.call("history.get", json!({"session": sid}))
                .unwrap()
                .to_string(),
        ),
        (
            "activity",
            rt.call("activity.state", json!({}))
                .map(|v| v.to_string())
                .unwrap_or_default(),
        ),
        (
            "work export",
            rt.call("work.list", json!({}))
                .map(|v| v.to_string())
                .unwrap_or_default(),
        ),
    ];
    surfaces.push((
        "settings",
        rt.call("settings.list", json!({})).unwrap().to_string(),
    ));
    for (name, text) in &surfaces {
        assert!(
            !text.contains(SENTINEL),
            "the sentinel reached {name}: {}",
            &text[..text.len().min(400)]
        );
    }
    // The only file allowed to hold it is the pattern list itself (it cannot mask what it does
    // not know), and that one is private to the user.
    let on_disk: Vec<String> = files_with_sentinel(&state)
        .into_iter()
        .filter(|p| !p.ends_with("privacy.json"))
        .collect();
    assert!(
        on_disk.is_empty(),
        "the sentinel was written to disk: {on_disk:?}"
    );
    let mode = fs::metadata(state.join("privacy.json"))
        .unwrap()
        .permissions();
    assert_eq!(
        std::os::unix::fs::PermissionsExt::mode(&mode) & 0o777,
        0o600
    );
    // The spool shows that something was masked rather than nothing.
    let spool = fs::read_to_string(state.join("jobs/j1.jsonl")).unwrap();
    assert!(spool.contains("out-***"), "{spool}");
}

#[test]
fn a_secret_split_across_two_reads_never_reaches_the_job_spool() {
    let (rt, state) = setup("split");
    let half = SENTINEL.len() / 2;
    let (a, b) = SENTINEL.split_at(half);
    let sync = state.join("go");
    let script = format!(
        "printf '%s' {a}; while [ ! -e {} ]; do sleep 0.02; done; printf '%s\\n' {b}; echo tail",
        sync.display()
    );
    let job = rt
        .call("job.start", json!({"argv": ["/bin/sh", "-c", script]}))
        .unwrap();
    // The first half has been read and may be on disk; the second half arrives later.
    thread::sleep(Duration::from_millis(300));
    fs::write(&sync, "").unwrap();
    until("the job", || {
        (rt.call("job.get", json!({"job": job["job"]})).unwrap()["state"] != "running")
            .then_some(())
    });
    let on_disk: Vec<String> = files_with_sentinel(&state)
        .into_iter()
        .filter(|p| !p.ends_with("privacy.json"))
        .collect();
    assert!(
        on_disk.is_empty(),
        "a split secret reached disk: {on_disk:?}"
    );
    let spool =
        fs::read_to_string(state.join(format!("jobs/{}.jsonl", job["job"].as_str().unwrap())))
            .unwrap();
    assert!(spool.contains("***") && spool.contains("tail"), "{spool}");
    // The halves sit on different lines, so a scan of the raw bytes cannot see a leak: join the
    // text a reader gets back and look there.
    let joined = spool_text(&state.join(format!("jobs/{}.jsonl", job["job"].as_str().unwrap())));
    assert!(
        !joined.contains(SENTINEL),
        "the halves joined back into the secret: {joined:?}"
    );
    assert!(
        !joined.contains(&SENTINEL[..half]) || joined.contains("***"),
        "{joined:?}"
    );
}

/// The `text` of every line of a spool file, joined (what a reader of the log gets).
fn spool_text(path: &Path) -> String {
    fs::read_to_string(path)
        .unwrap()
        .lines()
        .filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok())
        .filter_map(|v| v["text"].as_str().map(String::from))
        .collect()
}

const MARKER: &str = "PLAIN-MARKER-41d0";

#[test]
fn retention_expiry_and_deletion_remove_data_from_disk_and_exports() {
    let (rt, state) = setup("retention");
    rt.call("history.policy", json!({"enabled": true, "max_lines": 10}))
        .unwrap();
    // Plain (non-secret) text, so what is stored and later gone can be seen.
    let keep = rt
        .call(
            "job.start",
            json!({"argv": ["/bin/sh", "-c", format!("echo {MARKER}-keep")]}),
        )
        .unwrap();
    let short = rt
        .call(
            "job.start",
            json!({"argv": ["/bin/sh", "-c", format!("echo {MARKER}-short")], "retain_secs": 1}),
        )
        .unwrap();
    let sid = rt
        .call(
            "session.create",
            json!({"argv": ["/bin/sh", "-c", format!("i=0; while [ $i -lt 60 ]; do echo {MARKER}-line$i; i=$((i+1)); done; sleep 30")]}),
        )
        .unwrap()["session"]
        .as_str()
        .unwrap()
        .to_string();
    until("jobs to finish", || {
        let l = rt.call("job.list", json!({})).unwrap();
        l.as_array()
            .unwrap()
            .iter()
            .all(|j| j["state"] != "running")
            .then_some(())
    });
    until("scrollback", || {
        rt.call("session.read", json!({"session": sid}))
            .ok()
            .and_then(|t| t["text"].as_str().map(|s| s.contains("-line59")))
            .filter(|b| *b)
    });
    let marker_files = |dir: &Path| -> Vec<String> {
        let mut found = vec![];
        let mut stack = vec![dir.to_path_buf()];
        while let Some(d) = stack.pop() {
            for e in fs::read_dir(&d).into_iter().flatten().flatten() {
                let p = e.path();
                if p.is_dir() {
                    stack.push(p);
                } else if fs::read_to_string(&p).is_ok_and(|t| t.contains(MARKER)) {
                    found.push(p.display().to_string());
                }
            }
        }
        found
    };
    let short_file = state.join(format!("jobs/{}.jsonl", short["job"].as_str().unwrap()));
    assert!(short_file.exists());
    // History is bounded by the configured retention: 10 lines, newest.
    rt.call("history.save", json!({"session": sid})).unwrap();
    let h = rt.call("history.get", json!({"session": sid})).unwrap();
    assert!(
        h["total"].as_u64().unwrap() <= 10,
        "history ignored max_lines: {h}"
    );
    let text = h.to_string();
    assert!(
        text.contains("line59") && text.contains("line50") && !text.contains("line49"),
        "not the newest lines: {text}"
    );
    assert!(
        !rt.call("privacy.export", json!({}))
            .unwrap()
            .to_string()
            .contains("line59"),
        "saved terminal history entered privacy export"
    );
    // A job past its retention is dropped, and its log file goes with it.
    until("the expired job to be dropped", || {
        let l = rt.call("job.list", json!({})).unwrap();
        (!l.to_string().contains(short["job"].as_str().unwrap()) && !short_file.exists())
            .then_some(())
    });
    // privacy.delete removes jobs and history on disk, and the export no longer has them.
    assert!(!marker_files(&state).is_empty());
    assert!(
        rt.call("privacy.export", json!({}))
            .unwrap()
            .to_string()
            .contains(MARKER)
    );
    rt.call(
        "privacy.delete",
        json!({"what": ["jobs", "history"], "confirm": "delete"}),
    )
    .unwrap();
    let deleted_through = fs::read_to_string(state.join("more/history-deleted-through")).unwrap();
    assert!(
        deleted_through.trim().parse::<u64>().unwrap() >= sid[1..].parse::<u64>().unwrap(),
        "suppression watermark did not cover the live session: {deleted_through}"
    );
    seyal_core::persistence::restore::save_all(&rt);
    assert!(rt.call("history.get", json!({"session": sid})).is_err());
    assert!(
        !state.join("more/history").exists(),
        "autosave recreated deleted history"
    );
    let left = marker_files(&state);
    assert!(left.is_empty(), "deleted data is still on disk: {left:?}");
    let export = rt.call("privacy.export", json!({})).unwrap().to_string();
    assert!(!export.contains(MARKER), "{export}");
    assert_eq!(
        rt.call("job.list", json!({}))
            .unwrap()
            .as_array()
            .unwrap()
            .len(),
        0
    );
    // An explicit authorized resave is allowed; what was on the screen at the deletion stays
    // deleted, and the export still omits terminal text.
    rt.call("history.save", json!({"session": sid})).unwrap();
    let explicit = rt.call("history.get", json!({"session": sid})).unwrap();
    assert!(!explicit.to_string().contains(MARKER), "{explicit}");
    let export = rt.call("privacy.export", json!({})).unwrap().to_string();
    assert!(
        !export.contains("line59"),
        "terminal history entered privacy export"
    );
    let _ = keep;
}

#[test]
fn deleted_history_stays_gone_after_reopen_but_new_sessions_can_autosave() {
    let (rt, state) = setup("history-reopen");
    rt.call("history.policy", json!({"enabled": true, "max_lines": 5}))
        .unwrap();
    let sid = rt
        .call(
            "session.create",
            json!({"argv": ["/bin/sh", "-c", "echo old-history; sleep 20"]}),
        )
        .unwrap()["session"]
        .as_str()
        .unwrap()
        .to_owned();
    until("old history output", || {
        rt.call("session.read", json!({"session": sid}))
            .ok()
            .and_then(|v| {
                v["text"]
                    .as_str()
                    .map(|s| s.contains("old-history"))
                    .filter(|v| *v)
            })
    });
    rt.call("history.save", json!({"session": sid})).unwrap();
    rt.call(
        "privacy.delete",
        json!({"what": ["history"], "confirm": "delete"}),
    )
    .unwrap();
    drop(rt);
    let reopened = Runtime::with_state(Some(state.join("layout.json")));
    assert_eq!(
        reopened
            .call("history.get", json!({"session": sid}))
            .unwrap_err()
            .code,
        "not_found"
    );
    let fresh = reopened
        .call(
            "session.create",
            json!({"argv": ["/bin/sh", "-c", "echo new-history; sleep 20"]}),
        )
        .unwrap()["session"]
        .as_str()
        .unwrap()
        .to_owned();
    until("new history output", || {
        reopened
            .call("session.read", json!({"session": fresh}))
            .ok()
            .and_then(|v| {
                v["text"]
                    .as_str()
                    .map(|s| s.contains("new-history"))
                    .filter(|v| *v)
            })
    });
    seyal_core::persistence::restore::save_all(&reopened);
    assert!(
        reopened
            .call("history.get", json!({"session": fresh}))
            .is_ok(),
        "new session was incorrectly suppressed"
    );
}

#[test]
fn corrupt_history_watermark_fails_closed_and_reports_incomplete_delete() {
    let (rt, state) = setup("history-corrupt-watermark");
    rt.call("history.policy", json!({"enabled": true, "max_lines": 5}))
        .unwrap();
    let sid = rt
        .call(
            "session.create",
            json!({"argv": ["/bin/sh", "-c", "echo retained; sleep 20"]}),
        )
        .unwrap()["session"]
        .as_str()
        .unwrap()
        .to_owned();
    until("history output", || {
        rt.call("session.read", json!({"session": sid}))
            .ok()
            .and_then(|v| {
                v["text"]
                    .as_str()
                    .map(|s| s.contains("retained"))
                    .filter(|v| *v)
            })
    });
    rt.call("history.save", json!({"session": sid})).unwrap();
    fs::write(state.join("more/history-deleted-through"), "corrupt").unwrap();
    let deleted = rt
        .call(
            "privacy.delete",
            json!({"what": ["history"], "confirm": "delete"}),
        )
        .unwrap();
    assert_eq!(deleted["complete"], false, "{deleted}");
    assert!(
        !deleted["failed"].as_array().unwrap().is_empty(),
        "{deleted}"
    );
    assert!(rt.call("history.get", json!({"session": sid})).is_ok());
    assert!(rt.call("history.save", json!({"session": sid})).is_err());
}

#[test]
fn patterns_are_long_enough_overlap_safely_and_mask_hostile_text_in_bounded_time() {
    let (rt, _state) = setup("patterns");
    // One to three ASCII letters would mangle ordinary words everywhere: refused, typed.
    for short in ["e", "ab", "abc"] {
        let e = rt
            .call("privacy.config", json!({"redact": [short]}))
            .unwrap_err();
        assert_eq!(e.code, "invalid_params", "{short}");
    }
    assert_eq!(rt.redact_text("the error message"), "the error message");
    // Patterns that are only space, control or zero-width characters hide nothing and are refused.
    for blank in [
        "    ",
        "\t\t\t\t",
        "\u{200B}",
        "\u{200B}\u{200B}\u{200B}\u{200B}",
        "\u{202E}\u{202E}",
    ] {
        let e = rt
            .call("privacy.config", json!({"redact": [blank]}))
            .unwrap_err();
        assert_eq!(e.code, "invalid_params", "{blank:?}");
    }
    // Overlap at different offsets leaves nothing of either pattern, in any order.
    for order in [["zabc", "abcdefgh"], ["abcdefgh", "zabc"]] {
        rt.call("privacy.config", json!({"redact": order})).unwrap();
        assert_eq!(rt.redact_text("x zabcdefgh y"), "x *** y", "{order:?}");
    }
    // Overlapping patterns: the longer one is masked whole, whatever order they were given in.
    for order in [["abcd", "abcdefgh"], ["abcdefgh", "abcd"]] {
        rt.call("privacy.config", json!({"redact": order})).unwrap();
        assert_eq!(rt.redact_text("x abcdefgh y"), "x *** y", "{order:?}");
    }
    // Near-miss text against the largest allowed pattern set is linear, not patterns x length.
    let pats: Vec<String> = (0..32)
        .map(|i| format!("{}b{i:02}", "a".repeat(120)))
        .collect();
    rt.call("privacy.config", json!({"redact": pats})).unwrap();
    let hostile = "a".repeat(2 << 20);
    let started = Instant::now();
    let out = rt.redact_text(&hostile);
    assert_eq!(out.len(), hostile.len());
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "masking hostile text took {:?}",
        started.elapsed()
    );
}

#[test]
fn privacy_delete_reports_what_it_could_not_remove_and_clears_set_aside_logs() {
    let (rt, state) = setup("deletereport");
    let job = rt
        .call(
            "job.start",
            json!({"argv": ["/bin/sh", "-c", format!("echo {MARKER}-x")]}),
        )
        .unwrap();
    until("the job", || {
        (rt.call("job.get", json!({"job": job["job"]})).unwrap()["state"] != "running")
            .then_some(())
    });
    let jobs = state.join("jobs");
    // A log set aside as corrupt at an earlier start (it may hold output from before masking),
    // and a spool entry that cannot be removed (a non-empty directory under a log's name).
    fs::write(jobs.join("old.corrupt"), format!("{MARKER}-old")).unwrap();
    fs::create_dir_all(jobs.join("stuck.jsonl")).unwrap();
    fs::write(jobs.join("stuck.jsonl/inner"), "x").unwrap();
    let r = rt
        .call(
            "privacy.delete",
            json!({"what": ["jobs", "history"], "confirm": "delete"}),
        )
        .unwrap();
    assert_eq!(r["complete"], false, "{r}");
    assert_eq!(r["deleted"], json!(["history"]), "{r}");
    let failed = r["failed"].as_array().unwrap();
    assert_eq!(failed.len(), 1, "{r}");
    assert_eq!(failed[0]["what"], "jobs");
    assert!(
        failed[0]["problems"].to_string().contains("stuck.jsonl"),
        "{r}"
    );
    assert!(
        !jobs.join("old.corrupt").exists(),
        "a set-aside log survived the deletion"
    );
    assert!(
        !jobs
            .join(format!("{}.jsonl", job["job"].as_str().unwrap()))
            .exists()
    );
    // Once the obstacle is gone the same request completes.
    common::remove_own(jobs.join("stuck.jsonl")).unwrap();
    let r = rt
        .call(
            "privacy.delete",
            json!({"what": ["jobs"], "confirm": "delete"}),
        )
        .unwrap();
    assert_eq!(r["complete"], true, "{r}");
}
