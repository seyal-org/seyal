//! Agent profiles as data (AGT-052, ADR-0006): the bundled TOML profiles are the built-in
//! registry, a profile file adds or overrides a kind with no Rust change, and what a person loads
//! survives a restart.
mod common;

use serde_json::Value;
use seyal_core::agents::{
    manifest::{GENERIC, Manifest},
    profile,
};

/// A manifest as the consumers read it: JSON, without the profile bookkeeping.
fn flat(m: &Manifest) -> Value {
    let mut v = serde_json::to_value(m).unwrap();
    for kind in v["kinds"].as_object_mut().unwrap().values_mut() {
        kind.as_object_mut().unwrap().remove("profile");
    }
    v
}

/// The registry built from the bundled TOML equals the manifest Seyal shipped before profiles
/// existed, kind by kind and field by field (the golden file was recorded from that manifest).
#[test]
fn bundled_profiles_equal_the_recorded_builtin_manifest() {
    let golden: Value =
        serde_json::from_str(include_str!("fixtures/agents/builtin-manifest.json")).unwrap();
    let got = flat(&profile::bundled());
    for (kind, want) in golden["kinds"].as_object().unwrap() {
        assert_eq!(&got["kinds"][kind], want, "kind {kind}");
    }
    assert_eq!(
        got["kinds"].as_object().unwrap().len(),
        golden["kinds"].as_object().unwrap().len(),
        "same set of kinds"
    );
    assert_eq!(got["wrappers"], golden["wrappers"]);
    assert_eq!(got["version"], golden["version"]);
    assert!(got["kinds"][GENERIC]["rules"].as_array().unwrap().len() > 40);
}

/// While the Rust tables still existed they were the oracle: the same comparison, against them.
#[test]
fn bundled_profiles_equal_the_rust_tables() {
    assert_eq!(flat(&profile::bundled()), flat(&Manifest::builtin()));
}
