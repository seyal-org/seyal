//! ARCH-F19-07: the settings and work files are written outside their locks, but a reply still
//! means the change is on disk. These tests run the real `seyald`, SIGKILL (or SIGTERM) it right
//! after replies, restart it, and look at what a client sees: acknowledged changes are all
//! there, ids are not issued twice, a recorded receipt keeps a mutation from running again, a
//! claim is not handed to a second holder, and the file is never torn.
mod common;

use std::{
    path::Path,
    process::{Command, Stdio},
};

use serde_json::{Value, json};
use seyal_core::client::Client;

const RUNS: usize = 3;

fn start(state: &Path, sock: &Path) -> common::Daemon {
    let child = Command::new(env!("CARGO_BIN_EXE_seyald"))
        .arg(sock)
        .env("SEYAL_STATE_DIR", state)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    common::Daemon {
        child,
        extra: vec![],
    }
}

fn up(d: &Path) -> (common::Daemon, Client) {
    let sock = d.join("core.sock");
    let c = start(d, &sock);
    common::wait_ready(&sock);
    (c, Client::connect(&sock).unwrap())
}

fn kill(mut c: common::Daemon) {
    c.kill().unwrap();
    c.wait().unwrap();
}

/// The `data` of the work file, parsed whole (a torn file panics here).
fn work_file(state: &Path) -> Value {
    let bytes = std::fs::read(state.join("work").join("work.json")).unwrap_or_default();
    if bytes.is_empty() {
        return json!({});
    }
    serde_json::from_slice::<Value>(&bytes).expect("work.json is torn")["data"].clone()
}

fn id_of(v: &Value) -> String {
    v["id"].as_str().unwrap().to_string()
}

#[test]
fn an_acknowledged_task_keeps_its_id_after_sigkill() {
    for i in 0..RUNS {
        let d = common::unique_dir(&format!("kill-ids-{i}"));
        let (p, mut c) = up(&d);
        let mut ids = vec![];
        for n in 0..5 {
            ids.push(id_of(
                &c.call("task.create", json!({"title": format!("t{n}")}))
                    .unwrap(),
            ));
        }
        kill(p);
        let (p, mut c) = up(&d);
        for id in &ids {
            assert!(
                c.call("task.get", json!({"id": id})).is_ok(),
                "{id} vanished"
            );
        }
        let fresh = id_of(&c.call("task.create", json!({"title": "after"})).unwrap());
        assert!(!ids.contains(&fresh), "{fresh} was issued again");
        kill(p);
    }
}

#[test]
fn a_recorded_mutation_receipt_still_guards_the_mutation_after_sigkill() {
    for i in 0..RUNS {
        let d = common::unique_dir(&format!("kill-receipt-{i}"));
        let (p, mut c) = up(&d);
        c.call("work.create", json!({"objective": "filler", "owner": "me"}))
            .unwrap();
        let args = json!({"actor": "agent", "target": "git push origin main",
                          "inputs": {"ref": "abc"}, "mutation": true});
        let rid = id_of(&c.call("receipt.start", args.clone()).unwrap());
        kill(p);
        let (p, mut c) = up(&d);
        let got = c.call("receipt.get", json!({"id": rid})).unwrap();
        assert_eq!(got["outcome"], "unknown", "{got}");
        assert!(
            c.call("receipt.start", args).is_err(),
            "the same mutation was allowed to start again"
        );
        kill(p);
    }
}

#[test]
fn claims_policy_stage_and_artifacts_survive_sigkill() {
    for i in 0..RUNS {
        let d = common::unique_dir(&format!("kill-records-{i}"));
        let (p, mut c) = up(&d);
        let t = id_of(&c.call("task.create", json!({"title": "job"})).unwrap());
        let t2 = id_of(&c.call("task.create", json!({"title": "job2"})).unwrap());
        c.call("task.claim", json!({"id": t, "holder": "agentA"}))
            .unwrap();
        c.call(
            "task.claim",
            json!({"id": t2, "holder": "agentA", "ttl_ms": 600000}),
        )
        .unwrap();
        c.call("task.policy", json!({"require_review": true}))
            .unwrap();
        let staged = c
            .call(
                "task.stage",
                json!({"id": t, "stage": "doing", "actor": "agentA"}),
            )
            .unwrap();
        let f = d.join("art.txt");
        std::fs::write(&f, "x").unwrap();
        let art = id_of(
            &c.call("artifact.register", json!({"path": f.to_str().unwrap()}))
                .unwrap(),
        );
        kill(p);
        let (p, mut c) = up(&d);
        assert!(
            c.call("task.claim", json!({"id": t2, "holder": "agentB"}))
                .is_err(),
            "the claim went to a second holder"
        );
        assert_eq!(
            c.call("task.policy", json!({})).unwrap()["require_review"],
            json!(true)
        );
        assert_eq!(
            c.call("task.get", json!({"id": t})).unwrap()["stage"],
            staged["stage"]
        );
        assert!(
            c.call("artifact.list", json!({}))
                .unwrap()
                .to_string()
                .contains(&format!("\"{art}\""))
        );
        kill(p);
    }
}

#[test]
fn attachment_gc_never_leaves_a_record_without_its_blob_after_sigkill() {
    for i in 0..RUNS {
        let d = common::unique_dir(&format!("kill-gc-{i}"));
        let (p, mut c) = up(&d);
        let a = c
            .call(
                "attachment.put",
                json!({"name": "n.txt", "media_type": "text/plain", "data": "aGVsbG8="}),
            )
            .unwrap();
        let h = a["sha256"].as_str().unwrap().to_string();
        c.call("attachment.gc", json!({})).unwrap();
        kill(p);
        let (p, mut c) = up(&d);
        let listed = c
            .call("attachment.list", json!({}))
            .unwrap()
            .to_string()
            .contains(&h);
        let get = c.call("attachment.get", json!({"sha256": h}));
        assert!(
            !(listed && get.is_err()),
            "a record dangles without its blob"
        );
        // The gc was acknowledged: its record removal is on disk.
        assert!(!listed, "the acknowledged gc did not survive");
        kill(p);
    }
}

#[test]
fn acknowledged_settings_survive_sigkill_and_sigterm() {
    for i in 0..RUNS {
        let d = common::unique_dir(&format!("kill-settings-{i}"));
        let (p, mut c) = up(&d);
        c.call(
            "settings.set",
            json!({"key": "term.font_size", "value": 15}),
        )
        .unwrap();
        c.call(
            "settings.set",
            json!({"key": "term.font_size", "value": 19}),
        )
        .unwrap();
        kill(p);
        let (p, mut c) = up(&d);
        assert_eq!(
            c.call("settings.get", json!({"key": "term.font_size"}))
                .unwrap()["value"],
            19
        );
        c.call(
            "settings.set",
            json!({"key": "mcp.tools_deny", "value": "danger"}),
        )
        .unwrap();
        // SIGTERM has no handler: the process dies on the spot, like SIGKILL.
        Command::new("kill")
            .arg("-TERM")
            .arg(p.id().to_string())
            .status()
            .unwrap();
        let mut p = p;
        p.wait().unwrap();
        let (p, mut c) = up(&d);
        assert_eq!(
            c.call("settings.get", json!({"key": "mcp.tools_deny"}))
                .unwrap()["value"],
            "danger"
        );
        kill(p);
    }
}

/// Sustained updates, killed at different moments: the file is whole and holds exactly the last
/// acknowledged change (the counter in task t1's title).
#[test]
fn sigkill_during_sustained_updates_loses_nothing_and_never_tears_the_file() {
    for round in 0..RUNS {
        let d = common::unique_dir(&format!("kill-updates-{round}"));
        let (p, mut c) = up(&d);
        let id = id_of(&c.call("task.create", json!({"title": "u0"})).unwrap());
        let mut last = 0u64;
        for n in 1..=(40 + 25 * round as u64) {
            c.call("task.update", json!({"id": id, "title": format!("u{n}")}))
                .unwrap();
            last = n;
        }
        kill(p);
        let title = work_file(&d)["tasks"][0]["title"]
            .as_str()
            .unwrap()
            .to_string();
        assert_eq!(title, format!("u{last}"), "round {round}");
        let (p, mut c) = up(&d);
        assert_eq!(
            c.call("task.get", json!({"id": id})).unwrap()["title"],
            format!("u{last}")
        );
        kill(p);
    }
}
