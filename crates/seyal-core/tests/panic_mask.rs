//! F09 residual: a panic message can carry a credential; the daemon's panic hook masks it before it
//! reaches stderr (which is a log file under launchd and systemd).
mod common;

use std::process::Command;

const SECRET: &str = "hunter2-very-secret";
const TOKEN: &str = "syt_0123456789abcdef";
/// A pattern a person configured with `privacy.config` (no built-in shape matches it).
const CONFIGURED: &str = "project-nightingale";

/// Child mode: panic with a credential in the message, with or without the daemon's hook.
#[test]
fn child_panics() {
    let Ok(mode) = std::env::var("SEYAL_PANIC_CHILD") else {
        return; // run by the parent below, never on its own
    };
    if mode == "masked" {
        seyal_core::redact::set_panic_literals(vec![CONFIGURED.into()]);
        seyal_core::redact::install_panic_hook();
    }
    let _ = std::thread::Builder::new()
        .name("worker".into())
        .spawn(|| panic!("login failed: password={SECRET} bearer {TOKEN} for {CONFIGURED}"))
        .unwrap()
        .join();
}

fn stderr_of(mode: &str) -> String {
    stderr_with(mode, None)
}

fn stderr_with(mode: &str, backtrace: Option<&str>) -> String {
    let mut c = Command::new(std::env::current_exe().unwrap());
    match backtrace {
        Some(v) => c.env("RUST_BACKTRACE", v),
        None => c.env_remove("RUST_BACKTRACE"),
    };
    let o = c
        .args(["--exact", "child_panics", "--nocapture", "--test-threads=1"])
        .env("SEYAL_PANIC_CHILD", mode)
        .output()
        .unwrap();
    String::from_utf8_lossy(&o.stderr).into_owned()
}

#[test]
fn the_daemons_panic_hook_masks_credentials_and_keeps_the_place() {
    // Control: the default hook prints the credential (the problem).
    let plain = stderr_of("default");
    assert!(plain.contains(SECRET), "{plain}");
    let masked = stderr_of("masked");
    assert!(!masked.contains(SECRET), "{masked}");
    assert!(!masked.contains(TOKEN), "{masked}");
    assert!(
        masked.contains("thread 'worker' panicked at") && masked.contains("panic_mask.rs"),
        "the panic is still reported with its thread and place: {masked}"
    );
    assert!(masked.contains("login failed"), "{masked}");
    assert!(
        !masked.contains(CONFIGURED),
        "a privacy.config pattern reached stderr: {masked}"
    );
    assert!(plain.contains(CONFIGURED), "control: {plain}");
}

#[test]
fn the_hook_keeps_the_backtrace_when_asked_and_masks_it_too() {
    let none = stderr_with("masked", None);
    assert!(!none.contains("stack backtrace:"), "{none}");
    assert!(none.contains("RUST_BACKTRACE=1"), "{none}");
    let bt = stderr_with("masked", Some("1"));
    assert!(bt.contains("stack backtrace:"), "{bt}");
    assert!(!bt.contains(SECRET) && !bt.contains(CONFIGURED), "{bt}");
}

#[test]
fn a_non_text_payload_is_reported_without_a_message() {
    // This case exercises a qualified hook with a known-empty configuration.
    seyal_core::redact::set_panic_literals(Vec::new());
    let t = seyal_core::redact::panic_text("t", None, &42u32);
    assert!(
        t.starts_with("thread 't' panicked:\n(non-text panic payload)"),
        "{t}"
    );
}
