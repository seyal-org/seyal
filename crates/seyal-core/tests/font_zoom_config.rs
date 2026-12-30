//! `font.adjust` with a font size that comes from the terminal's config file. Its own binary: it
//! points the process at a private config directory.
mod common;

use serde_json::json;
use seyal_core::runtime::Runtime;

#[test]
fn zoom_and_reset_follow_the_configured_size() {
    let dir = common::root().join("xdg/ghostty");
    std::fs::create_dir_all(&dir).unwrap();
    // SAFETY: the only test of this binary, before anything else reads the environment.
    unsafe { std::env::set_var("XDG_CONFIG_HOME", common::root().join("xdg")) };
    let config = |size: u32| {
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
    let rt = config(18);
    assert_eq!(zoom(&rt, "reset"), 18, "nothing to clear");
    assert_eq!(zoom(&rt, "in"), 19);
    assert_eq!(zoom(&rt, "reset"), 18);
    assert_eq!(zoom(&rt, "out"), 17);
    // Outside the setting's range: never moved the wrong way.
    let rt = config(96);
    call(&rt, "settings.reset", json!({"key": "term.font_size"}));
    assert_eq!(zoom(&rt, "in"), 96);
    assert_eq!(zoom(&rt, "out"), 71);
    assert_eq!(zoom(&rt, "reset"), 96);
    let rt = config(4);
    call(&rt, "settings.reset", json!({"key": "term.font_size"}));
    assert_eq!(zoom(&rt, "out"), 4);
    assert_eq!(zoom(&rt, "in"), 7);
}
