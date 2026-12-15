mod common;

use serde_json::json;
use std::process::Command;

#[test]
fn fractional_wheel_reaches_the_tracking_pane_under_the_pointer() {
    let dir = common::unique_dir("wheel");
    let script = dir.join("steps.json");
    std::fs::write(
        &script,
        json!([
            {"action":"pane.restore","params":{"argv":["/bin/sh","-c",
                "stty raw -echo; printf '\\033[?1049;1007;1000;1006hready\\r\\n'; exec cat -v"]}},
            {"assert_pane_text":{"pane":0,"contains":"ready"}},
            {"action":"pane.split","params":{"dir":"right"}},
            {"assert_views":2},
            {"mouse":"wheel","x":350,"y":250,"lines":0.5,"mods":["ctrl"]},
            {"mouse":"wheel","x":350,"y":250,"lines":0.5,"mods":["ctrl"]},
            {"assert_pane_text":{"pane":0,"contains":"^[[<80;"}},
            {"assert_pane_text":{"pane":1,"absent":"^[[<80;"}}
        ])
        .to_string(),
    )
    .unwrap();
    let run = Command::new(env!("CARGO_BIN_EXE_seyal-term"))
        .arg("--snapshot")
        .arg(dir.join("wheel.png"))
        .args(["--size", "800x500", "--script"])
        .arg(script)
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&run.stderr);
    if common::no_gpu(&stderr) {
        common::skipped(&format!("wheel GPU test: {stderr}"));
        return;
    }
    assert!(run.status.success(), "{stderr}");
    eprintln!("{stderr}");
}
