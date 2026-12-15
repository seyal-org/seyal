//! seyalctl: command-line client (see `seyal_core::seyalctl`).
#![deny(clippy::unwrap_used, clippy::expect_used)]

fn main() -> anyhow::Result<()> {
    seyal_core::redact::install_panic_hook();
    seyal_core::seyalctl::run(std::env::args().skip(1).collect())
}
