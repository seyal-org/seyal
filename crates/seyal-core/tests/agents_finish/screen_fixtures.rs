//! Helpers for running the recorded first-screen classification fixtures.

use std::path::{Path, PathBuf};

use seyal_core::runtime::Runtime;

use super::start;

pub(super) fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/screens")
        .join(name)
}

pub(super) fn show_file(
    r: &std::sync::Arc<Runtime>,
    agent: &str,
    kind: &str,
    file: &Path,
    wrap: bool,
) {
    let script = if kind == "codex"
        && file
            .file_name()
            .is_some_and(|name| name == "codex-first.txt")
    {
        format!("cat '{}'; printf '\\033[19;2H'; sleep 60", file.display())
    } else if wrap {
        // A launcher in front: banner lines and a gutter on every line, as a container or VM
        // wrapper would draw them.
        format!(
            "echo '[wrapper] starting sandbox...'; sed 's/^/| /' '{}'; sleep 60",
            file.display()
        )
    } else {
        format!("cat '{}'; sleep 60", file.display())
    };
    start(r, agent, kind, &script);
}
