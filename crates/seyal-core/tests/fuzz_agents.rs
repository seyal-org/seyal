//! F17 fuzz: the parsers of untrusted agent data. A manifest (JSON) and a profile (TOML) a
//! person or a plugin loads, and a hook payload an agent sends: bad input is an error or no
//! mapping, never a panic, and the checks a loader makes (`validate`) hold for what it accepts.
//! The transcript parser has no public entry (it runs behind `thread.transcript`), so it is
//! not covered here.
//!
//! Replay and long runs: `docs/fuzzing.md`.
mod common;
mod fuzz_support;

use fuzz_support::{Rng, corpus, mutate, mutate_value, rand_value, run};
use serde_json::Value;
use seyal_core::agents::{
    manifest::{HookProfile, Manifest},
    profile,
};
use seyal_core::hooks;

const PROFILES: &[&str] = &[
    include_str!("../src/agents/profiles/claude.toml"),
    include_str!("../src/agents/profiles/codex.toml"),
    include_str!("../src/agents/profiles/generic.toml"),
    include_str!("../src/agents/profiles/gemini.toml"),
];

fn hook_profiles() -> Vec<HookProfile> {
    Manifest::builtin()
        .kinds
        .values()
        .filter_map(|k| k.hooks.clone())
        .collect()
}

/// A manifest from bytes: whatever parses is validated; neither step may panic.
fn manifest_case(bytes: &[u8]) {
    if let Ok(m) = serde_json::from_slice::<Manifest>(bytes) {
        let _ = m.validate();
    }
}

#[test]
fn manifests_that_are_mutated_or_arbitrary_never_panic() {
    let builtin = serde_json::to_value(Manifest::builtin()).unwrap();
    run("agents-manifest", 300, |case| {
        let mut v = builtin.clone();
        for _ in 0..case.rng.range(1, 3) {
            mutate_value(&mut case.rng, &mut v);
        }
        let mut bytes = serde_json::to_vec(&v).unwrap();
        if case.rng.chance(1, 4) {
            mutate(&mut case.rng, &mut bytes);
        }
        case.record(&bytes);
        manifest_case(&bytes);
    });
    for (_, bytes) in corpus("agents-manifest") {
        manifest_case(&bytes);
    }
}

fn profile_case(text: &str) {
    if let Ok(p) = profile::parse(text) {
        drop(p);
    }
}

#[test]
fn profiles_that_are_mutated_or_arbitrary_never_panic() {
    run("agents-profile", 300, |case| {
        let base = *case.rng.pick(PROFILES);
        let mut bytes = base.as_bytes().to_vec();
        for _ in 0..case.rng.range(1, 4) {
            mutate(&mut case.rng, &mut bytes);
        }
        case.record(&bytes);
        profile_case(&String::from_utf8_lossy(&bytes));
    });
    for (_, bytes) in corpus("agents-profile") {
        profile_case(&String::from_utf8_lossy(&bytes));
    }
}

fn payload(rng: &mut Rng) -> Value {
    let mut v = rand_value(rng, 3);
    if let Some(o) = v.as_object_mut() {
        for k in [
            "notification_type",
            "tool_name",
            "transcript_path",
            "message",
        ] {
            if rng.chance(1, 2) {
                o.insert(k.into(), rand_value(rng, 1));
            }
        }
    }
    v
}

#[test]
fn hook_payloads_never_panic_the_mapper() {
    let profiles = hook_profiles();
    assert!(!profiles.is_empty());
    let events = [
        "Notification",
        "PermissionRequest",
        "Stop",
        "UserPromptSubmit",
        "SessionStart",
        "",
        "\u{0}",
    ];
    run("agents-hook", 600, |case| {
        let profile = case.rng.pick(&profiles).clone();
        let event = *case.rng.pick(&events);
        let fields = payload(&mut case.rng);
        case.record(fields.to_string().as_bytes());
        let _ = hooks::map_event(&profile, event, &fields);
        let _ = hooks::transcript_field_value(&profile, &fields);
        let names = hooks::fields_read(&profile, event);
        let bounded = hooks::bound_named(&fields, &names);
        let _ = hooks::map_event(&profile, event, &Value::Object(bounded));
    });
}
