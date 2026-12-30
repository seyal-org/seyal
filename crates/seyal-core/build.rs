//! Lists the bundled agent profiles (`src/agents/profiles/*.toml`) so that adding a kind is adding
//! a file: no Rust list names it. `generic` comes first (its rules are the shared ones), the rest
//! follow sorted by file name. The list is `include_str!` entries written to `OUT_DIR`.

use std::fmt::Write as _;
use std::path::PathBuf;

fn main() {
    if let Err(why) = run() {
        eprintln!("error: bundled agent profiles: {why}");
        std::process::exit(1);
    }
}

fn run() -> Result<(), String> {
    let manifest = std::env::var_os("CARGO_MANIFEST_DIR").ok_or("CARGO_MANIFEST_DIR is not set")?;
    let out = std::env::var_os("OUT_DIR").ok_or("OUT_DIR is not set")?;
    let dir = PathBuf::from(manifest).join("src/agents/profiles");
    println!("cargo:rerun-if-changed={}", dir.display());
    let mut files: Vec<PathBuf> = std::fs::read_dir(&dir)
        .map_err(|e| format!("cannot list {}: {e}", dir.display()))?
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.extension().and_then(|e| e.to_str()) == Some("toml"))
        .collect();
    files.sort();
    let generic = dir.join("generic.toml");
    let Some(at) = files.iter().position(|p| *p == generic) else {
        return Err(format!(
            "{} is missing: the shared profile is required",
            generic.display()
        ));
    };
    let first = files.remove(at);
    files.insert(0, first);
    let mut text = String::from("&[\n");
    for file in &files {
        println!("cargo:rerun-if-changed={}", file.display());
        let _ = writeln!(text, "    include_str!({:?}),", file.display().to_string());
    }
    text.push_str("]\n");
    std::fs::write(PathBuf::from(out).join("bundled_profiles.rs"), text)
        .map_err(|e| format!("cannot write the profile list: {e}"))
}
