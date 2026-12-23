//! `seyalctl config check` prints the consent changes held for approval, not only what is wrong
//! with the file (#377).
mod common;

use std::{
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::Arc,
};

use serde_json::{Value, json};
use seyal_core::{ctl_cfg, runtime::Runtime};

fn ok(r: &Arc<Runtime>, m: &str, p: Value) -> Value {
    r.call(m, p)
        .unwrap_or_else(|e| panic!("{m}: {} {}", e.code, e.message))
}

/// A runtime that has settled on the file it started with.
fn settled(name: &str, text: &str) -> (Arc<Runtime>, PathBuf) {
    let d = std::env::temp_dir().join(format!("sycheck-{}-{name}", std::process::id()));
    let _ = common::remove_own(&d);
    std::fs::create_dir_all(&d).unwrap();
    let r = Runtime::with_state(Some(d.join("layout.json")));
    let f = d.join("config.toml");
    edit(&r, &f, text);
    (r, f)
}

fn edit(r: &Arc<Runtime>, f: &Path, text: &str) {
    std::fs::write(f, text).unwrap();
    ok(r, "config.reload", json!({"path": f}));
}

fn check(r: &Arc<Runtime>, f: &Path) -> (String, i32) {
    ctl_cfg::render("config.check", &ok(r, "config.check", json!({"path": f})))
}

fn answer(r: &Arc<Runtime>, yes: bool) {
    let asks = ok(r, "request.list", json!({"status": "pending"}));
    let id = &asks[0]["id"];
    ok(r, "request.answer", json!({"id": id, "approve": yes}));
}

const PLAIN: &str = "version = 1\n[term]\nfont_size = 14\n";
const SNAP_ON: &str = "version = 1\n[timeline]\nsnapshots = true\n";

#[test]
fn held_rows_show_the_setting_the_file_value_and_the_state() {
    let (r, f) = settled("rows", PLAIN);
    let src = f.display();
    assert_eq!(check(&r, &f), (format!("{src}: ok"), 0), "nothing is held");
    // Written but not read yet, then held, then declined.
    std::fs::write(&f, SNAP_ON).unwrap();
    let row = |state: &str| {
        format!(
            "{src}: ok\n{src}:3: timeline.snapshots: the file says on, Seyal keeps off ({state})"
        )
    };
    assert_eq!(check(&r, &f), (row("would be held for approval"), 0));
    ok(&r, "config.reload", json!({"path": f}));
    assert_eq!(check(&r, &f), (row("held for approval"), 0));
    answer(&r, false);
    assert_eq!(check(&r, &f), (row("declined"), 0));
}

#[test]
fn an_approved_change_is_no_longer_printed() {
    let (r, f) = settled("approved", PLAIN);
    edit(&r, &f, SNAP_ON);
    answer(&r, true);
    assert_eq!(check(&r, &f), (format!("{}: ok", f.display()), 0));
}

#[test]
fn problems_and_held_rows_are_both_printed_and_problems_set_the_exit_code() {
    let (r, f) = settled("both", PLAIN);
    edit(&r, &f, &format!("{SNAP_ON}[term]\nfont_size = \"big\"\n"));
    let (text, code) = check(&r, &f);
    assert_eq!(code, 1, "{text}");
    assert!(!text.contains(": ok"), "{text}");
    assert!(text.contains(":5: term.font_size: "), "{text}");
    assert!(
        text.ends_with("timeline.snapshots: the file says on, Seyal keeps off (held for approval)"),
        "{text}"
    );
}

#[test]
fn a_setting_taken_out_of_the_file_is_printed_while_it_is_held() {
    let (r, f) = settled("removed", PLAIN);
    edit(&r, &f, SNAP_ON);
    answer(&r, true);
    edit(&r, &f, PLAIN);
    let src = f.display();
    assert_eq!(
        check(&r, &f),
        (
            format!(
                "{src}: ok\n{src}: timeline.snapshots: no longer in the file, which means off; \
                 Seyal keeps on (held for approval)"
            ),
            0
        )
    );
    // It is that file that asks, not any other one.
    let other = f.with_file_name("other.toml");
    std::fs::write(&other, PLAIN).unwrap();
    assert_eq!(check(&r, &other).0, format!("{}: ok", other.display()));
}

#[test]
fn a_value_cannot_write_to_the_terminal() {
    let v = json!({"source": "c.toml", "errors": [], "held": [
        {"key": "update.release_source", "value": "x\u{1b}[2J\u{9b}2J\ny", "line": 3, "current": "", "state": "held for approval"}]});
    let (text, _) = ctl_cfg::render("config.check", &v);
    assert_eq!(text.lines().count(), 2, "{text:?}");
    assert!(
        !text.chars().any(|c| c.is_control() && c != '\n'),
        "{text:?}"
    );
}

/// Ends the service when the test does, pass or fail.
struct Service(Child);
impl Drop for Service {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[test]
fn the_command_prints_held_rows_from_the_running_service() {
    let d = common::unique_dir("check-held");
    let (f, sock) = (d.join("config.toml"), d.join("a.sock"));
    let run = |program: &str, args: &[&str]| {
        let mut c = Command::new(program);
        c.args(args)
            .env("SEYAL_CONFIG", &f)
            .env("SEYAL_SOCKET", &sock)
            .env("HOME", &d)
            .env_remove("SEYAL_STANDALONE")
            .stdin(Stdio::null());
        c
    };
    let ctl = |args: &[&str]| {
        let o = run(env!("CARGO_BIN_EXE_seyalctl"), args).output().unwrap();
        assert!(o.status.success(), "{args:?}: {o:?}");
        String::from_utf8(o.stdout).unwrap().trim_end().to_owned()
    };
    std::fs::write(&f, PLAIN).unwrap();
    let _service = Service(
        run(env!("CARGO_BIN_EXE_seyald"), &[sock.to_str().unwrap()])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap(),
    );
    common::wait_ready(&sock);
    ctl(&["config", "reload"]);
    let src = f.display();
    assert_eq!(ctl(&["config", "check"]), format!("{src}: ok"));

    std::fs::write(&f, SNAP_ON).unwrap();
    ctl(&["config", "reload"]);
    assert_eq!(
        ctl(&["config", "check"]),
        format!(
            "{src}: ok\n{src}:3: timeline.snapshots: the file says on, Seyal keeps off (held for approval)"
        )
    );

    // Approved, then the whole file goes: the change back to the default is held as well.
    let asks = ctl(&["--json", "request.list", r#"{"status":"pending"}"#]);
    let asks: Value = serde_json::from_str(&asks).unwrap();
    let yes = json!({"id": asks[0]["id"], "approve": true}).to_string();
    ctl(&["request.answer", &yes]);
    std::fs::remove_file(&f).unwrap();
    ctl(&["config", "reload"]);
    assert_eq!(
        ctl(&["config", "check"]),
        "no config file\nconfig: timeline.snapshots: no longer in the \
         file, which means off; Seyal keeps on (held for approval)"
    );
}

/// "Held" is said only of the change that waits: this file, this value.
#[test]
fn a_candidate_that_asks_for_something_else_is_not_called_held() {
    let conf = |mins: u32| format!("version = 1\n[timeline]\nmax_age_mins = {mins}\n");
    let state = |r: &Arc<Runtime>, f: &Path| {
        let held = ok(r, "config.check", json!({"path": f}))["held"].clone();
        let rows = held.as_array().unwrap();
        assert!(rows.len() < 2, "{held}");
        rows.first()
            .map(|h| (h["value"].clone(), h["state"].as_str().unwrap().to_owned()))
    };
    let would = "would be held for approval";
    let (r, f) = settled("other-value", PLAIN);
    edit(&r, &f, &conf(3));
    assert_eq!(state(&r, &f), Some((json!(3), "held for approval".into())));
    // Edited again and not read yet.
    std::fs::write(&f, conf(4)).unwrap();
    assert_eq!(state(&r, &f), Some((json!(4), would.into())));
    // The same value in a file that was never read is not the one that waits.
    let other = f.with_file_name("other.toml");
    std::fs::write(&other, conf(3)).unwrap();
    assert_eq!(state(&r, &other), Some((json!(3), would.into())));
    // Read from there, it is the same ask, now naming that file; the person is not asked twice.
    ok(&r, "config.reload", json!({"path": other}));
    assert_eq!(
        state(&r, &other),
        Some((json!(3), "held for approval".into()))
    );
    let asks = ok(&r, "request.list", json!({"status": "pending"}));
    assert_eq!(asks.as_array().unwrap().len(), 1, "{asks}");
}

/// Taking a setting out of the file asks for its default, whether or not that has been read.
#[test]
fn a_setting_taken_out_is_printed_before_the_file_is_read_and_after_a_no() {
    let (r, f) = settled("removed-early", PLAIN);
    edit(&r, &f, SNAP_ON);
    answer(&r, true);
    std::fs::write(&f, PLAIN).unwrap();
    let row = |state: &str| {
        let src = f.display();
        format!(
            "{src}: ok\n{src}: timeline.snapshots: no longer in the file, which means off; \
             Seyal keeps on ({state})"
        )
    };
    assert_eq!(check(&r, &f).0, row("would be held for approval"));
    ok(&r, "config.reload", json!({"path": f}));
    assert_eq!(check(&r, &f).0, row("held for approval"));
    // Saying off outright is another change from the same one left out.
    std::fs::write(&f, SNAP_ON.replace("true", "false")).unwrap();
    assert!(check(&r, &f).0.ends_with("(would be held for approval)"));
    std::fs::write(&f, PLAIN).unwrap();
    answer(&r, false);
    assert_eq!(check(&r, &f).0, row("declined"));
}
