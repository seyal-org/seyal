//! A mixed tab comes back after restart using real PTYs and only local stand-in programs.
mod common;

use std::{
    path::Path,
    sync::Arc,
    time::{Duration, Instant},
};

use serde_json::{Value, json};
use seyal_core::{
    access::{self, Caller},
    runtime::Runtime,
};

fn ok(rt: &Arc<Runtime>, method: &str, params: Value) -> Value {
    rt.call(method, params)
        .unwrap_or_else(|error| panic!("{method}: {} {}", error.code, error.message))
}

fn wait_count(path: &Path, count: usize) -> String {
    let until = Instant::now() + Duration::from_secs(10);
    loop {
        let text = std::fs::read_to_string(path).unwrap_or_default();
        if text.lines().count() == count {
            return text;
        }
        assert!(
            Instant::now() < until,
            "expected {count} launches in {path:?}, saw {text:?}"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn restart_restores_each_kind_with_a_persons_approval_and_never_replays_npm() {
    let dir = std::fs::canonicalize(common::unique_dir("mixed-closed-tab")).unwrap();
    let path = dir.join("layout.json");
    let ssh = dir.join("ssh");
    let npm = dir.join("npm");
    let provider = dir.join("conversation");
    let ssh_log = dir.join("ssh-ran");
    let npm_log = dir.join("npm-ran");
    let provider_log = dir.join("conversation-ran");
    for (program, log) in [
        (&ssh, &ssh_log),
        (&npm, &npm_log),
        (&provider, &provider_log),
    ] {
        common::write_program(
            program,
            format!(
                "#!/bin/sh\nprintf '%s\\n' \"$*\" >> {}\nexec sleep 60\n",
                seyal_core::remote::quote(log.to_str().unwrap())
            ),
        );
    }
    common::use_ssh(&ssh);

    let rt = Runtime::with_state(Some(path.clone()));
    let w = ok(&rt, "workspace.create", json!({"name":"fixture"}));
    let tab = ok(
        &rt,
        "tab.create",
        json!({
            "workspace":w["workspace"], "name":"Mixed tab", "argv":[npm,"run","dev"], "cwd":dir,
        }),
    );
    let host = ok(
        &rt,
        "host.add",
        json!({"host":"orders-db.invalid","label":"orders-db"}),
    );
    let server = ok(
        &rt,
        "remote.open_session",
        json!({
            "host_id":host["host_id"],"placement":"split","pane":tab["pane"],
        }),
    );
    ok(
        &rt,
        "agent.manifest_load",
        json!({"json": format!(r#"
id = "fixture"
version = "1"
engine = 1
display = "Fixture"

[detect]
process_names = ["conversation"]
identify = ["fixture conversation"]

[launch]
command = ["{}"]
resume = ["{}", "--resume", "{{session}}"]
"#, provider.display(), provider.display())}),
    );
    let agent = ok(
        &rt,
        "agent.start",
        json!({
            "kind":"fixture", "name":"work", "placement":"split", "anchor":tab["pane"], "resume":"conversation-42",
        }),
    );
    let agent_pane = agent["pane"]
        .as_str()
        .expect("agent belongs to the mixed tab");
    assert_eq!(wait_count(&npm_log, 1).trim(), "run dev");
    assert!(wait_count(&ssh_log, 1).contains("orders-db.invalid"));
    assert_eq!(
        wait_count(&provider_log, 1).trim(),
        "--resume conversation-42"
    );
    assert_ne!(agent_pane, server["pane"]);
    ok(&rt, "tab.close", json!({"tab":tab["tab"], "confirm":true}));
    assert_eq!(
        ok(&rt, "closed.list", json!({}))["items"][0]["restore"],
        "as it was"
    );
    rt.shutdown(Duration::from_secs(5));
    drop(rt);

    let restarted = Runtime::with_state(Some(path.clone()));
    let list = ok(&restarted, "closed.list", json!({}));
    let item = &list["items"][0];
    assert_eq!(item["pane_count"], 3);
    assert_eq!(item["restore"], "its layout");
    assert_eq!(item["reconnect_required"], true);
    assert!(item["panes"].to_string().contains("conversation-42"));
    assert!(item["panes"].to_string().contains("orders-db"));
    let args = json!({"id":item["id"]});
    assert_eq!(
        restarted
            .call("closed.reopen", args.clone())
            .unwrap_err()
            .code,
        "confirmation_required"
    );

    let limited = Caller {
        scopes: vec!["read".into(), "control".into(), "approve".into()],
        panes: Some(vec![tab["pane"].as_str().unwrap().into()]),
        ..Caller::full()
    };
    access::with_caller(Some(limited.clone()), || {
        let list = ok(&restarted, "closed.list", json!({}));
        assert_eq!(list["items"], json!([]));
        assert!(
            !list.to_string().contains("orders-db")
                && !list.to_string().contains("conversation-42")
        );
        assert!(!list.to_string().contains(dir.to_str().unwrap()));
        assert_eq!(
            restarted
                .call("closed.reopen", json!({"id": item["id"], "confirm":true}))
                .unwrap_err()
                .code,
            "not_found"
        );
    });
    let approval = ok(
        &restarted,
        "approval.request",
        json!({"action":"closed.reopen", "params":args}),
    );
    let answer = json!({"id":approval["request"], "approve":true});
    access::with_caller(Some(limited), || {
        assert_eq!(
            restarted
                .call("request.answer", answer.clone())
                .unwrap_err()
                .code,
            "denied"
        );
    });
    let run = json!({"action":"closed.reopen","params":args,"approval":approval["approval"],"nonce":approval["nonce"]});
    assert_eq!(
        restarted
            .call("approval.run", run.clone())
            .unwrap_err()
            .code,
        "not_approved"
    );
    assert_eq!(
        std::fs::read_to_string(&ssh_log).unwrap().lines().count(),
        1
    );
    assert_eq!(
        std::fs::read_to_string(&provider_log)
            .unwrap()
            .lines()
            .count(),
        1
    );

    ok(&restarted, "request.answer", answer);
    let occupant = ok(
        &restarted,
        "agent.start",
        json!({
            "name":"work", "kind":"generic", "argv":["/bin/cat"],
        }),
    );
    let opened = ok(&restarted, "approval.run", run);
    assert_eq!(opened["result"]["panes"].as_array().unwrap().len(), 3);
    assert!(
        opened["result"]["notice"]
            .as_str()
            .unwrap()
            .contains("work-2")
    );
    assert_eq!(
        ok(&restarted, "agent.get", json!({"agent":"work"}))["session"],
        occupant["session"]
    );
    assert!(
        wait_count(&ssh_log, 2)
            .lines()
            .all(|line| line.ends_with("orders-db.invalid"))
    );
    assert!(
        wait_count(&provider_log, 2)
            .lines()
            .all(|line| line == "--resume conversation-42")
    );
    assert_eq!(std::fs::read_to_string(&npm_log).unwrap().trim(), "run dev");
    assert_eq!(ok(&restarted, "closed.list", json!({}))["items"], json!([]));
    restarted.shutdown(Duration::from_secs(5));

    let saved = std::fs::read_to_string(path.with_file_name("closed-items.json")).unwrap();
    assert!(!saved.contains("run dev"));
    assert!(!saved.contains("conversation-42"));
}
