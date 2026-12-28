//! Compatibility baseline between a window (or any client) and the service (roadmap A3,
//! docs/design/frozen-formats.md): a committed snapshot of what an older client depends on, and
//! a test that fails on a breaking change and passes on an additive one.
//!
//! FROZEN (in `fixtures/compat-baseline.json`): protocol major range and feature names; the frame
//! header and envelope field names; `core.hello` request and reply fields; every error code; every
//! action name with each parameter's name, type and whether it is required (read from `api.schema`
//! `inputs`, the registry export, not a new format); every event kind raised by a literal
//! `emit("kind"`; the `disabled` error detail; the schema number of each persisted store; and the
//! marker texts other programs read (hook marker, `SEYAL_CLI`, `SEYAL_PANE`).
//!
//! BREAKING (fails): an action or parameter removed or renamed; a parameter's type changed; an
//! optional parameter made required, or a new required one added; an error code or event kind
//! removed; a frame, hello or detail field removed; the protocol range narrowed; a feature name
//! removed; a store schema number changed (a bump freezes the store for the older build, so it is
//! a decision); a limit made smaller.
//! ADDITIVE (passes): new actions, new optional parameters, new error codes, new events, new
//! fields, a wider protocol range, a larger limit, a required parameter made optional.
//!
//! NOT FROZEN: result shapes (the contract types results as `json`, `api.schema` `result`), action
//! descriptions and scopes (the policy snapshot, `fixtures/policy-snapshot.json`, covers scopes),
//! event `data` bodies, and setting values. Result shapes are additive by rule but are not checked
//! here because the registry declares none.
//!
//! TO CHANGE DELIBERATELY: a breaking change needs a design note (docs/design/) naming the change,
//! the version bump and the old-build behaviour. Then regenerate the baseline with
//! `SEYAL_UPDATE_COMPAT_BASELINE=1 scripts/test.sh -p seyal-core --test compat_baseline` and commit
//! the new fixture with the note. Never regenerate to make a failure disappear.
//!
//! Also here: an older-schema file of each persisted store still opens, and a newer one is left
//! untouched and read-only (the store runs empty and frozen) instead of being read or overwritten.

mod common;

use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    sync::Arc,
};

use serde_json::{Value, json};
use seyal_core::{runtime::Runtime, store_schema};

const FIXTURE: &str = "tests/fixtures/compat-baseline.json";

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn runtime(name: &str) -> (Arc<Runtime>, PathBuf) {
    let d = common::unique_dir(name);
    (Runtime::with_state(Some(d.join("layout.json"))), d)
}

/// Every `emit("kind"` literal in the service sources, sorted.
fn emitted_events() -> Vec<String> {
    fn walk(d: &Path, out: &mut Vec<PathBuf>) {
        for e in fs::read_dir(d).unwrap().flatten() {
            let p = e.path();
            if p.is_dir() {
                walk(&p, out);
            } else if p.extension().is_some_and(|x| x == "rs") {
                out.push(p);
            }
        }
    }
    let mut files = vec![];
    walk(&root().join("src"), &mut files);
    let mut kinds = std::collections::BTreeSet::new();
    for f in files {
        let text = fs::read_to_string(f).unwrap();
        let mut rest = text.as_str();
        while let Some(at) = rest.find("emit(") {
            rest = &rest[at + 5..];
            let t = rest.trim_start();
            if let Some(t) = t.strip_prefix('"')
                && let Some(end) = t.find('"')
            {
                let k = &t[..end];
                if !k.is_empty()
                    && k.chars()
                        .all(|c| c.is_ascii_lowercase() || c == '_' || c == '.')
                {
                    kinds.insert(k.to_owned());
                }
            }
        }
    }
    kinds.into_iter().collect()
}

/// The marker texts other programs read, and the source file that owns each.
const MARKERS: &[(&str, &str)] = &[
    ("# seyal-hook", "src/hooks.rs"),
    ("SEYAL_CLI", "src/pane_env.rs"),
    ("SEYAL_PANE", "src/pane_env.rs"),
];

/// The surface as it is now.
fn current() -> Value {
    let (rt, _d) = runtime("compat-current");
    let schema = rt.call("api.schema", json!({})).unwrap();
    let mut methods = BTreeMap::new();
    for m in schema["methods"].as_array().unwrap() {
        let inputs: Vec<Value> = m["inputs"]
            .as_array()
            .unwrap()
            .iter()
            .map(|i| json!({"name": i["name"], "type": i["type"], "required": i["required"]}))
            .collect();
        methods.insert(m["name"].as_str().unwrap().to_owned(), json!(inputs));
    }
    let hello = rt.call("core.hello", json!({"protocol": 1})).unwrap();
    let mut hello_reply: Vec<&String> = hello.as_object().unwrap().keys().collect();
    hello_reply.sort();
    let sorted = |v: &Value| {
        let mut s: Vec<String> = v
            .as_array()
            .unwrap()
            .iter()
            .map(|x| x.as_str().unwrap().to_owned())
            .collect();
        s.sort();
        s
    };
    json!({
        "baseline": 1,
        "protocol": {
            "version": schema["protocol"],
            "min": hello["min_protocol"],
            "features": sorted(&hello["features"]),
        },
        "frame": {
            "length_prefix": "u32 big-endian, then that many bytes of JSON",
            "request": ["id", "method", "params"],
            "response": ["id", "ok", "result", "error"],
            "error": ["code", "message"],
            "event": ["seq", "kind", "data"],
            "control_frame_bytes": seyal_protocol::limits::CONTROL_FRAME_BYTES,
            "max_frame_bytes": seyal_protocol::limits::MAX_FRAME_BYTES,
        },
        "hello": {
            "request": ["protocol", "min_protocol", "require"],
            "reply": hello_reply,
        },
        "errors": sorted(&schema["errors"]),
        "error_details": {
            "disabled": {
                "carried": "one JSON object at the end of the message",
                "fields": ["pack", "reason", "can_enable_by"],
            },
        },
        "events": emitted_events(),
        "methods": methods,
        "stores": {
            "layout": {"file": "layout.json", "schema": store_schema::LAYOUT_SCHEMA},
            "settings": {"file": "settings.json", "schema": seyal_core::settings::STORE_SCHEMA},
            "tokens": {"file": "ext/tokens.json", "schema": seyal_core::security::token::STORE_SCHEMA},
            "work": {"file": "work/work.json", "schema": seyal_core::work::STORE_SCHEMA},
            "more": {"file": "more.json", "schema": seyal_core::runtime::more_store::MARKER_SCHEMA},
        },
        "markers": MARKERS.iter().map(|(m, _)| m).collect::<Vec<_>>(),
        "screen_sync_version": seyal_protocol::screen_sync::VERSION,
    })
}

fn names(v: &Value) -> Vec<String> {
    v.as_array()
        .map(|a| {
            a.iter()
                .filter_map(|x| x.as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default()
}

/// Every way `now` breaks a client built against `base`. Empty means compatible.
fn breaking(base: &Value, now: &Value) -> Vec<String> {
    let mut out = vec![];
    let (bp, np) = (&base["protocol"], &now["protocol"]);
    if np["version"].as_u64() < bp["version"].as_u64() || np["min"].as_u64() > bp["min"].as_u64() {
        out.push(format!("protocol range narrowed: {bp} -> {np}"));
    }
    for f in names(&bp["features"]) {
        if !names(&np["features"]).contains(&f) {
            out.push(format!("feature removed: {f}"));
        }
    }
    for section in ["request", "response", "error", "event"] {
        for f in names(&base["frame"][section]) {
            if !names(&now["frame"][section]).contains(&f) {
                out.push(format!("frame {section} field removed: {f}"));
            }
        }
    }
    if base["frame"]["length_prefix"] != now["frame"]["length_prefix"] {
        out.push("frame length prefix changed".into());
    }
    for limit in ["control_frame_bytes", "max_frame_bytes"] {
        if now["frame"][limit].as_u64() < base["frame"][limit].as_u64() {
            out.push(format!("frame limit made smaller: {limit}"));
        }
    }
    for part in ["request", "reply"] {
        for f in names(&base["hello"][part]) {
            if !names(&now["hello"][part]).contains(&f) {
                out.push(format!("core.hello {part} field removed: {f}"));
            }
        }
    }
    for c in names(&base["errors"]) {
        if !names(&now["errors"]).contains(&c) {
            out.push(format!("error code removed: {c}"));
        }
    }
    for (code, d) in base["error_details"].as_object().unwrap() {
        for f in names(&d["fields"]) {
            if !names(&now["error_details"][code]["fields"]).contains(&f) {
                out.push(format!("error detail {code} field removed: {f}"));
            }
        }
    }
    for e in names(&base["events"]) {
        if !names(&now["events"]).contains(&e) {
            out.push(format!("event removed: {e}"));
        }
    }
    for (name, old) in base["methods"].as_object().unwrap() {
        let Some(new) = now["methods"].get(name) else {
            out.push(format!("action removed or renamed: {name}"));
            continue;
        };
        let find = |name: &str| {
            new.as_array()
                .unwrap()
                .iter()
                .find(|i| i["name"] == name)
                .cloned()
        };
        for p in old.as_array().unwrap() {
            let pn = p["name"].as_str().unwrap();
            match find(pn) {
                None => out.push(format!("{name}: parameter removed or renamed: {pn}")),
                Some(n) => {
                    if n["type"] != p["type"] {
                        out.push(format!("{name}.{pn}: type {} -> {}", p["type"], n["type"]));
                    }
                    if p["required"] == false && n["required"] == true {
                        out.push(format!("{name}.{pn}: optional became required"));
                    }
                }
            }
        }
        let old_names: Vec<&str> = old
            .as_array()
            .unwrap()
            .iter()
            .map(|p| p["name"].as_str().unwrap())
            .collect();
        for n in new.as_array().unwrap() {
            if n["required"] == true && !old_names.contains(&n["name"].as_str().unwrap()) {
                out.push(format!("{name}: new required parameter {}", n["name"]));
            }
        }
    }
    for (store, b) in base["stores"].as_object().unwrap() {
        if now["stores"][store] != *b {
            out.push(format!(
                "store {store} changed: {b} -> {} (a schema bump freezes older builds)",
                now["stores"][store]
            ));
        }
    }
    for m in names(&base["markers"]) {
        if !names(&now["markers"]).contains(&m) {
            out.push(format!("marker removed: {m}"));
        }
    }
    if now["screen_sync_version"] != base["screen_sync_version"] {
        out.push("screen-sync version changed".into());
    }
    out
}

fn baseline() -> Value {
    let path = root().join(FIXTURE);
    if std::env::var_os("SEYAL_UPDATE_COMPAT_BASELINE").is_some() {
        let text = serde_json::to_string_pretty(&current()).unwrap() + "\n";
        fs::write(&path, text).unwrap();
    }
    serde_json::from_str(&fs::read_to_string(path).unwrap()).unwrap()
}

#[test]
fn the_current_surface_is_compatible_with_the_committed_baseline() {
    let base = baseline();
    let now = current();
    let broken = breaking(&base, &now);
    assert!(
        broken.is_empty(),
        "breaking change to the frozen client surface (needs a design note, see the header of \
         tests/compat_baseline.rs): {broken:#?}"
    );
}

#[test]
fn guarded_pane_navigation_keeps_its_identity_parameter_optional() {
    let now = current();
    for action in ["pane.focus", "pane.reveal"] {
        let params = now["methods"][action]
            .as_array()
            .expect("registry action parameters");
        let pane = params
            .iter()
            .find(|param| param["name"] == "pane")
            .expect("required pane parameter remains");
        assert_eq!(pane["required"], true, "{action}");
        let expected_session = params
            .iter()
            .find(|param| param["name"] == "expected_session")
            .expect("optional pane identity guard is registered");
        assert_eq!(expected_session["type"], "string", "{action}");
        assert_eq!(expected_session["required"], false, "{action}");
    }
}

#[test]
fn the_baseline_lists_what_the_roadmap_says_is_frozen() {
    let base = baseline();
    let methods = base["methods"].as_object().unwrap();
    for must in [
        "core.hello",
        "core.info",
        "api.schema",
        "events.poll",
        "packs.list",
        "settings.get",
        "settings.set",
        "session.create",
    ] {
        assert!(methods.contains_key(must), "baseline lacks {must}");
    }
    assert!(names(&base["errors"]).contains(&"disabled".to_owned()));
    assert!(names(&base["errors"]).contains(&"incompatible_protocol".to_owned()));
    assert!(names(&base["events"]).contains(&"pack.changed".to_owned()));
    assert_eq!(
        names(&base["error_details"]["disabled"]["fields"]),
        ["pack", "reason", "can_enable_by"]
    );
    assert_eq!(base["stores"].as_object().unwrap().len(), 5);
    for (marker, file) in MARKERS {
        let text = fs::read_to_string(root().join(file)).unwrap();
        assert!(text.contains(marker), "{file} no longer holds {marker}");
    }
}

#[test]
fn removed_renamed_and_retyped_things_fail_and_additions_pass() {
    let base = current();
    assert!(breaking(&base, &base).is_empty());

    let mut m = base.clone();
    m["methods"].as_object_mut().unwrap().remove("session.list");
    assert!(breaking(&base, &m)[0].contains("action removed or renamed: session.list"));

    let mut m = base.clone();
    let first = m["methods"]["session.create"][0]["name"].clone();
    m["methods"]["session.create"][0]["name"] = json!("renamed_param");
    let out = breaking(&base, &m);
    assert!(
        out.iter()
            .any(|e| e.contains("parameter removed or renamed")),
        "{out:?}"
    );
    m["methods"]["session.create"][0]["name"] = first;

    let mut m = base.clone();
    m["methods"]["session.create"][0]["type"] = json!("a-different-type");
    assert!(breaking(&base, &m)[0].contains("type"));

    let mut m = base.clone();
    m["errors"].as_array_mut().unwrap().pop();
    assert!(breaking(&base, &m)[0].contains("error code removed"));

    let mut m = base.clone();
    m["events"].as_array_mut().unwrap().pop();
    assert!(breaking(&base, &m)[0].contains("event removed"));

    let mut m = base.clone();
    m["stores"]["settings"]["schema"] = json!(99);
    assert!(breaking(&base, &m)[0].contains("store settings changed"));

    // Additive changes pass.
    let mut a = base.clone();
    a["errors"].as_array_mut().unwrap().push(json!("new_code"));
    a["events"].as_array_mut().unwrap().push(json!("new.event"));
    a["methods"].as_object_mut().unwrap().insert(
        "new.action".into(),
        json!([{"name": "x", "type": "any", "required": false}]),
    );
    a["methods"]["session.create"]
        .as_array_mut()
        .unwrap()
        .push(json!({"name": "extra", "type": "any", "required": false}));
    a["hello"]["reply"]
        .as_array_mut()
        .unwrap()
        .push(json!("later"));
    a["protocol"]["version"] = json!(2);
    assert!(breaking(&base, &a).is_empty(), "{:?}", breaking(&base, &a));

    // A new required parameter, or an optional one made required, is breaking.
    let mut r = base.clone();
    r["methods"]["session.create"]
        .as_array_mut()
        .unwrap()
        .push(json!({"name": "must", "type": "any", "required": true}));
    assert!(breaking(&base, &r)[0].contains("new required parameter"));
}

// ---- older and newer store files ----

fn write(d: &Path, rel: &str, body: &Value) -> Vec<u8> {
    let f = d.join(rel);
    fs::create_dir_all(f.parent().unwrap()).unwrap();
    let bytes = serde_json::to_vec(body).unwrap();
    fs::write(&f, &bytes).unwrap();
    bytes
}

fn frozen(rt: &Arc<Runtime>) -> Vec<(String, String)> {
    rt.call("core.health", json!({})).unwrap()["frozen_stores"]
        .as_array()
        .cloned()
        .unwrap_or_default()
        .iter()
        .map(|s| {
            (
                s["store"].as_str().unwrap().to_owned(),
                s["reason"].as_str().unwrap().to_owned(),
            )
        })
        .collect()
}

/// The layout of a running service, written as the older formats stored it: schema 1 was the
/// bare model, schema 2 added `revision` and the `model` wrapper.
fn layout_formats() -> (Value, Value) {
    let (rt, d) = runtime("compat-layout-source");
    rt.call("session.create", json!({"argv": ["/bin/sh"]}))
        .unwrap();
    rt.call("workspace.create", json!({"name": "second"}))
        .unwrap();
    // The layout is saved by the writer thread shortly after the change.
    let file = d.join("layout.json");
    let until = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while !file.exists() && std::time::Instant::now() < until {
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    let v: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    let model = v["model"].clone();
    let v1 = model.clone();
    let v2 = json!({"schema": 2, "revision": 7, "model": model});
    (v1, v2)
}

#[test]
fn an_older_layout_file_still_opens() {
    let (v1, v2) = layout_formats();
    for (tag, body) in [("v1", v1), ("v2", v2)] {
        let d = common::unique_dir(&format!("compat-layout-{tag}"));
        write(&d, "layout.json", &body);
        let rt = Runtime::with_state(Some(d.join("layout.json")));
        let tabs = rt.call("layout.get", json!({})).unwrap();
        assert!(
            tabs["model"]["workspaces"]
                .as_array()
                .unwrap()
                .iter()
                .any(|w| w["name"] == "second"),
            "{tag}: the older layout did not load: {tabs}"
        );
        assert!(
            frozen(&rt).is_empty(),
            "{tag}: an older file froze the store"
        );
    }
}

#[test]
fn an_older_settings_work_tokens_and_more_file_still_opens() {
    let d = common::unique_dir("compat-older-stores");
    // settings: schema 0 was the bare map. work: schema 0 was the bare store.
    write(&d, "settings.json", &json!({"appearance.font_size": 17}));
    write(&d, "work/work.json", &json!({}));
    // tokens: schema 0 was the bare array; schema 1 had no `next`.
    write(&d, "ext/tokens.json", &json!([]));
    // more: schema 0 was the bare payload.
    write(&d, "more.json", &json!({}));
    let rt = Runtime::with_state(Some(d.join("layout.json")));
    assert_eq!(rt.call("token.list", json!({})).unwrap(), json!([]));
    assert!(frozen(&rt).is_empty(), "{:?}", frozen(&rt));
    for f in [
        "settings.json",
        "work/work.json",
        "ext/tokens.json",
        "more.json",
    ] {
        assert!(
            d.join(format!("{f}.v0.bak")).exists() || d.join(f).exists(),
            "{f} was lost"
        );
    }
    // A migrated file keeps the older bytes next to it, so an older build can be put back.
    assert!(d.join("ext/tokens.json.v0.bak").exists());
}

#[test]
fn a_newer_store_file_opens_read_only_and_is_left_byte_for_byte() {
    let d = common::unique_dir("compat-newer-stores");
    let newer = |data: Value| json!({"store_schema": 99, "data": data});
    let kept: Vec<(&str, Vec<u8>)> = [
        ("settings.json", newer(json!({}))),
        ("ext/tokens.json", newer(json!([]))),
        ("work/work.json", newer(json!({}))),
        ("more.json", newer(json!({}))),
        ("layout.json", json!({"schema": 99, "model": {}})),
    ]
    .into_iter()
    .map(|(f, body)| (f, write(&d, f, &body)))
    .collect();
    let rt = Runtime::with_state(Some(d.join("layout.json")));
    // The service starts and answers; the newer stores are empty and refuse writes.
    assert_eq!(rt.call("token.list", json!({})).unwrap(), json!([]));
    let e = rt
        .call(
            "token.issue",
            json!({"label":"t","kind":"agent","subject":"s","scopes":["read"],"ttl_secs":600}),
        )
        .unwrap_err();
    assert_eq!(e.code, "store_frozen");
    let stores: Vec<String> = frozen(&rt).into_iter().map(|(s, _)| s).collect();
    for s in ["settings", "tokens"] {
        assert!(
            stores.contains(&s.to_owned()),
            "{s} not reported frozen: {stores:?}"
        );
    }
    for (f, bytes) in kept {
        assert_eq!(fs::read(d.join(f)).unwrap(), bytes, "{f} was changed");
    }
}
