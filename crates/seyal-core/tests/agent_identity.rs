//! Who may say what an agent is doing, and what a screen-only prompt waits for.
//! FXR-06 / HNB-10 (report source and `seq` bounds), FXR-07 (screen prompts declare a kind).
mod common;

use std::{
    sync::Arc,
    thread,
    time::{Duration, Instant},
};

use serde_json::{Value, json};
use seyal_core::runtime::Runtime;

fn until(what: &str, mut f: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(30);
    while Instant::now() < end {
        if f() {
            return;
        }
        thread::sleep(Duration::from_millis(40));
    }
    panic!("timed out waiting for {what}");
}

fn start(rt: &Arc<Runtime>, name: &str, script: &str) {
    rt.call(
        "agent.start",
        json!({"name": name, "kind": "generic", "argv": ["/bin/sh", "-c", script]}),
    )
    .unwrap();
}

/// The agent's own token, which only its process (its environment) knows.
fn token_of(rt: &Arc<Runtime>, name: &str, file: &std::path::Path) -> String {
    let _ = rt;
    let _ = name;
    until("the agent to write its token", || file.exists());
    std::fs::read_to_string(file).unwrap().trim().to_string()
}

#[test]
fn a_report_is_bounded_and_a_wrong_token_is_refused_but_the_agents_own_token_is_free() {
    let rt = Runtime::new();
    let file = std::env::temp_dir().join(format!("ident-{}.tok", std::process::id()));
    let _ = std::fs::remove_file(&file);
    start(
        &rt,
        "rep",
        &format!(
            "printf %s \"$SEYAL_AGENT_TOKEN\" > {}; sleep 120",
            file.display()
        ),
    );
    // A control caller cannot push the counter to the top: that would refuse the agent's own
    // later reports (HNB-10).
    let far = rt
        .call(
            "agent.report",
            json!({"agent": "rep", "state": "working", "seq": u64::MAX}),
        )
        .unwrap_err();
    assert_eq!(far.code, "invalid_params");
    let wrong = rt
        .call(
            "agent.report",
            json!({"agent": "rep", "state": "working", "seq": 1, "agent_token": "nope"}),
        )
        .unwrap_err();
    assert_eq!(wrong.code, "denied");
    // A near seq is applied and its source is recorded as the control caller.
    rt.call(
        "agent.report",
        json!({"agent": "rep", "state": "working", "seq": 1}),
    )
    .unwrap();
    let got = rt.call("agent.get", json!({"agent": "rep"})).unwrap();
    assert_eq!(got["report"]["via"], "control", "{got}");
    // The agent's own token vouches for the report.
    let token = token_of(&rt, "rep", &file);
    rt.call(
        "agent.report",
        json!({"agent": "rep", "state": "blocked", "seq": 5000000, "agent_token": token}),
    )
    .unwrap();
    let got = rt.call("agent.get", json!({"agent": "rep"})).unwrap();
    assert_eq!(got["report"]["via"], "token", "{got}");
    let _ = std::fs::remove_file(&file);
}

#[test]
fn agent_meta_seq_cannot_be_pushed_to_the_top() {
    let rt = Runtime::new();
    start(&rt, "meta", "sleep 120");
    let e = rt
        .call(
            "agent.meta",
            json!({"agent": "meta", "set": {"k": "v"}, "seq": u64::MAX}),
        )
        .unwrap_err();
    assert_eq!(e.code, "invalid_params", "{} {}", e.code, e.message);
}

fn wait_kind(rt: &Arc<Runtime>, name: &str) -> Value {
    let mut last = Value::Null;
    until("a blocked screen", || {
        last = rt.call("agent.get", json!({"agent": name})).unwrap();
        last["state"] == "blocked"
    });
    last["wait"]["kind"].clone()
}

#[test]
fn a_screen_prompt_is_an_approval_unless_its_rule_declares_input() {
    let rt = Runtime::new();
    // `permission to` is a rule with answer keys and no declared kind: an approval.
    start(
        &rt,
        "ask",
        "printf 'The tool asks permission to run rm\\n'; sleep 120",
    );
    assert_eq!(wait_kind(&rt, "ask"), "approval");
    // A password prompt declares `input` in the profile.
    start(&rt, "pw", "printf 'password: '; sleep 120");
    assert_eq!(wait_kind(&rt, "pw"), "input");
}

#[test]
fn screen_text_in_get_recap_and_pack_is_masked_and_withheld_when_private() {
    let rt = Runtime::new();
    start(
        &rt,
        "scr",
        "printf 'password=hunter2hunter2\\nvisible line\\n'; sleep 120",
    );
    let text_of = |rt: &Arc<Runtime>| -> String {
        let mut last = String::new();
        until("the screen text", || {
            last = rt.call("agent.get", json!({"agent": "scr"})).unwrap()["text"]
                .as_str()
                .unwrap_or("")
                .to_string();
            last.contains("visible line")
        });
        last
    };
    let shown = text_of(&rt);
    assert!(!shown.contains("hunter2hunter2"), "{shown}");
    let recap = rt.call("thread.recap", json!({"agent": "scr"})).unwrap();
    assert!(!recap["text"].as_str().unwrap().contains("hunter2hunter2"));
    rt.call("agent.label", json!({"agent": "scr", "private": true}))
        .unwrap();
    let got = rt.call("agent.get", json!({"agent": "scr"})).unwrap();
    assert!(got.get("text").is_none(), "{got}");
    assert_eq!(got["text_withheld"], "private");
    assert_eq!(
        rt.call("thread.recap", json!({"agent": "scr"}))
            .unwrap_err()
            .code,
        "private"
    );
    let pack = rt
        .call(
            "context.pack",
            json!({"to": "scr", "from": "scr", "notes": "n", "include_recap": true}),
        )
        .unwrap_err();
    assert_eq!(pack.code, "private");
}

#[test]
fn a_read_caller_never_runs_an_installed_program_and_gets_the_kept_answer() {
    use seyal_core::access::{Caller, with_caller};
    use std::os::unix::fs::PermissionsExt;
    let rt = Runtime::new();
    let dir = std::env::temp_dir().join(format!("ident-probe-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let marker = dir.join("ran");
    let prog = dir.join("probe-agent");
    std::fs::write(
        &prog,
        format!(
            "#!/bin/sh\ntouch '{}'\necho 'probe-agent 1.2.3 --model --effort and a help text long enough to count'\n",
            marker.display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&prog, std::fs::Permissions::from_mode(0o755)).unwrap();
    let m = json!({"version": 1, "kinds": {"probe": {"command": [prog.to_str().unwrap()]}}});
    rt.call("agent.manifest_load", json!({"json": m.to_string()}))
        .unwrap();
    let mut reader = Caller::full();
    reader.scopes = vec!["read".to_string()];
    let as_reader =
        |method: &str, p: Value| with_caller(Some(reader.clone()), || rt.call(method, p));
    // HND-05: a read caller asking to verify runs nothing and learns nothing it was not kept.
    let kind_of = |v: &Value| {
        v.as_array()
            .unwrap()
            .iter()
            .find(|k| k["kind"] == "probe")
            .cloned()
            .unwrap()
    };
    let cold = kind_of(&as_reader("agent.presets", json!({"verify": true})).unwrap());
    assert!(!marker.exists(), "a read caller ran a manifest program");
    assert_eq!(cold["verified_against"], false, "{cold}");
    // A caller with control runs it, and what it saw is kept for the readers.
    rt.call("agent.presets", json!({"verify": true})).unwrap();
    assert!(marker.exists());
    std::fs::remove_file(&marker).unwrap();
    let kept = kind_of(&as_reader("agent.presets", json!({"verify": true})).unwrap());
    assert!(!marker.exists(), "the reader ran it again");
    assert_eq!(kept["verified_against"], true, "{kept}");
    let _ = std::fs::remove_dir_all(&dir);
}
