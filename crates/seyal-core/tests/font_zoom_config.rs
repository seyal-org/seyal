//! `font.adjust` with a font size that comes from the terminal's config file. The test runs itself
//! again in a process whose config directory is private.
mod common;

use serde_json::json;
use seyal_core::runtime::Runtime;

#[test]
fn zoom_steps_from_the_configured_size() {
    let Some(config_home) = std::env::var_os("SEYAL_TEST_ZOOM_CONFIG") else {
        let home = common::root().join("xdg");
        let done = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "zoom_steps_from_the_configured_size",
                "--nocapture",
            ])
            .env("XDG_CONFIG_HOME", &home)
            .env("SEYAL_TEST_ZOOM_CONFIG", &home)
            .status()
            .unwrap();
        assert!(done.success());
        return;
    };
    let dir = std::path::Path::new(&config_home).join("ghostty");
    std::fs::create_dir_all(&dir).unwrap();
    let config = |size: &str| {
        std::fs::write(dir.join("config"), format!("font-size = {size}\n")).unwrap();
        Runtime::new()
    };
    let call = |rt: &std::sync::Arc<Runtime>, m: &str, p| rt.call(m, p).unwrap();
    let zoom = |rt: &std::sync::Arc<Runtime>, step: &str| {
        let reply = call(rt, "font.adjust", json!({"step": step}));
        let now = call(rt, "font.resolve", json!({}))["size"]
            .as_f64()
            .unwrap();
        assert_eq!(reply["size"].as_f64(), Some(now), "{step}: {reply}");
        now as i64
    };
    let rt = config("18");
    assert_eq!(zoom(&rt, "in"), 19);
    assert_eq!(zoom(&rt, "out"), 18);
    assert_eq!(zoom(&rt, "reset"), 14);
    // Outside the setting's range: never moved the wrong way.
    let rt = config("14.4");
    assert_eq!(zoom(&rt, "reset"), 14);
    let rt = config("96.4");
    call(&rt, "settings.reset", json!({"key": "term.font_size"}));
    assert_eq!(zoom(&rt, "in"), 96);
    assert_eq!(zoom(&rt, "out"), 71);
    let rt = config("4");
    call(&rt, "settings.reset", json!({"key": "term.font_size"}));
    assert_eq!(zoom(&rt, "out"), 4);
    assert_eq!(zoom(&rt, "in"), 7);
}
