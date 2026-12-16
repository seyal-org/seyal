#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]
// The snapshot, screenshot and bench paths are reached only from the embedded modes.
#![cfg_attr(
    not(feature = "embedded"),
    allow(
        dead_code,
        reason = "snapshot, screenshot, bench and scripted-key code is used only by the embedded modes"
    )
)]
mod app;
mod clipboard;
mod lock;
mod perf;
/// Private roots and exact-path cleanup for unit tests (the same code as `tests/common`).
#[cfg(test)]
#[path = "../tests/common/mod.rs"]
mod test_support;
mod trace;

fn main() {
    trace::init();
    app::run();
}
