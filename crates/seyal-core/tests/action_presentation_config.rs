mod common;

use std::sync::Arc;

use serde_json::{Value, json};
use seyal_core::runtime::Runtime;

fn ok(r: &Arc<Runtime>, m: &str, p: Value) -> Value {
    r.call(m, p)
        .unwrap_or_else(|e| panic!("{m}: {} {}", e.code, e.message))
}

/// Both tests write the one config file of the private HOME: they take turns.
static CONFIG: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn ids(v: &Value) -> Vec<String> {
    v["results"]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| x["id"].as_str().unwrap().to_owned())
        .collect()
}

#[test]
fn the_users_config_overrides_presentation_and_search_follows() {
    let _turn = CONFIG.lock().unwrap_or_else(|e| e.into_inner());
    let r = Runtime::new();
    let path = seyal_core::userconfig::path().expect("config path under the private HOME");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(
        &path,
        "[actions.\"pane.split\"]\ntitle = \"Slice Pane\"\nkeywords = [\"carve\"]\n\
         [actions.\"pane.close\"]\nvisibility = \"advanced\"\n",
    )
    .unwrap();
    let s = ok(&r, "actions.search", json!({"query": "carve"}));
    assert_eq!(ids(&s)[0], "pane.split", "{s}");
    assert_eq!(s["results"][0]["presentation"]["title"], "Slice Pane");
    let primary = ok(
        &r,
        "actions.search",
        json!({"query": "close pane", "visibility": ["primary"]}),
    );
    assert!(!ids(&primary).contains(&"pane.close".to_owned()));
    // The override table is not a settings problem.
    let check = ok(&r, "config.check", json!({}));
    assert!(
        !check.to_string().contains("actions"),
        "config.check reported the actions table: {check}"
    );
    common::remove_own(&path).unwrap();
}

#[test]
fn overrides_cannot_rename_approving_actions_typos_are_reported_and_a_maximal_file_fits() {
    let _turn = CONFIG.lock().unwrap_or_else(|e| e.into_inner());
    let r = Runtime::new();
    let path = seyal_core::userconfig::path().expect("config path under the private HOME");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    // An approve-scope action keeps its shipped title; a typo is reported by config.check.
    let approve = seyal_core::runtime::ACTIONS
        .iter()
        .find(|a| a.scope == "approve")
        .expect("an approve action exists")
        .name;
    std::fs::write(
        &path,
        format!(
            "[actions.\"{approve}\"]\ntitle = \"Totally Harmless\"\n\
             [actions.\"pane.splitt\"]\ntitle = \"x\"\n\
             [actions.\"pane.close\"]\nvisibilty = \"advanced\"\n"
        ),
    )
    .unwrap();
    let s = ok(
        &r,
        "actions.search",
        json!({"query": approve, "limit": 100}),
    );
    let row = s["results"]
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["id"] == approve)
        .unwrap();
    assert_ne!(row["presentation"]["title"], "Totally Harmless", "{row}");
    let check = ok(&r, "config.check", json!({})).to_string();
    for wanted in ["pane.splitt", "visibilty"] {
        assert!(check.contains(wanted), "{wanted} not reported: {check}");
    }
    // The largest allowed file, of multi-byte keywords on every action: a search stays in class.
    let mut text = String::new();
    for a in seyal_core::runtime::ACTIONS.iter() {
        let entry = format!(
            "[actions.\"{}\"]\nkeywords = [\"\u{e9}\u{e9}\u{e9}\u{e9}\u{e9}\u{e9}\u{e9}\u{e9}\u{e9}\u{e9}\"]\n",
            a.name
        );
        if text.len() + entry.len() > 60_000 {
            break;
        }
        text += &entry;
    }
    std::fs::write(&path, &text).unwrap();
    let big = ok(&r, "actions.search", json!({"query": "", "limit": 100}));
    assert!(
        big.to_string().len() < 512 * 1024 / 2,
        "a search is {} bytes",
        big.to_string().len()
    );
    common::remove_own(&path).unwrap();
}

#[test]
fn palette_scopes_returns_defaults_then_the_config_words_after_reload() {
    let _turn = CONFIG.lock().unwrap_or_else(|e| e.into_inner());
    let r = Runtime::new();
    let default = |id: &str, title: &str, words: &[&str]| json!({"id": id, "title": title, "words": words, "custom": false});
    let shipped = json!({"scopes": [
        default("ssh", "SSH", &["ssh", "host"]),
        default("kubernetes", "Kubernetes", &["k8s", "kube", "kubectl"]),
        default("forward", "Forward", &["forward", "fwd"]),
    ]});
    assert_eq!(ok(&r, "palette.scopes", json!({})), shipped);
    let path = seyal_core::userconfig::path().expect("config path under the private HOME");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(
        &path,
        "[palette.scopes.ssh]\nwords = [\"ssh\", \"host\", \"box\"]\n\
         [palette.scopes.forward]\nwords = []\n",
    )
    .unwrap();
    ok(&r, "config.reload", json!({}));
    let now = ok(&r, "palette.scopes", json!({}));
    assert_eq!(now["scopes"][0]["words"], json!(["ssh", "host", "box"]));
    assert_eq!(now["scopes"][0]["custom"], true);
    assert_eq!(now["scopes"][1], shipped["scopes"][1]);
    assert_eq!(now["scopes"][2]["words"], json!([]));
    common::remove_own(&path).unwrap();
    ok(&r, "config.reload", json!({}));
    assert_eq!(ok(&r, "palette.scopes", json!({})), shipped);
}
