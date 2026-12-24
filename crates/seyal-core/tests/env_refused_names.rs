//! `env.refused_names` extends the code floor of environment names a workspace or pane may not
//! set; it cannot lower it, and an entry that is not a name is reported, not ignored.
mod common;

use std::sync::Arc;

use serde_json::{Value, json};
use seyal_core::runtime::Runtime;

fn make(r: &Arc<Runtime>, name: &str, var: &str) -> Result<Value, String> {
    r.call("workspace.create", json!({"name": name, "env": {var: "x"}}))
        .map_err(|e| format!("{}: {}", e.code, e.message))
}

#[test]
fn the_floor_stays_with_an_empty_list_and_the_list_adds_names_and_prefixes() {
    let r = Runtime::new();
    for floor in ["PATH", "SEYAL_X", "ld_preload", "DYLD_X", "NODE_OPTIONS"] {
        assert!(make(&r, "a", floor).is_err(), "{floor} must be refused");
    }
    assert!(make(&r, "w1", "MYCO_TOKEN").is_ok());
    r.call(
        "settings.set",
        json!({"key": "env.refused_names", "value": "FOO_KEY, myco_*"}),
    )
    .unwrap();
    assert!(make(&r, "w2", "FOO_KEY").is_err(), "an added name");
    assert!(make(&r, "w3", "MYCO_TOKEN").is_err(), "an added prefix");
    assert!(
        make(&r, "w4", "myco_other").is_err(),
        "case does not matter"
    );
    assert!(make(&r, "w5", "FOO_KEYS").is_ok(), "a name is exact");
    assert!(make(&r, "w6", "PATH").is_err(), "the floor still holds");
    // The setting cannot lower the floor: listing a floor name changes nothing, and an empty
    // list returns to the floor alone.
    r.call(
        "settings.set",
        json!({"key": "env.refused_names", "value": ""}),
    )
    .unwrap();
    assert!(make(&r, "w7", "FOO_KEY").is_ok());
    assert!(make(&r, "w8", "PATH").is_err());
    let _ = r.shutdown(std::time::Duration::from_secs(1));
}

#[test]
fn an_entry_that_is_not_a_name_is_refused_and_reported_by_config_check() {
    let r = Runtime::new();
    for bad in ["A B", "1ABC", "*", "FOO=bar", "A-B"] {
        let e = r
            .call(
                "settings.set",
                json!({"key": "env.refused_names", "value": bad}),
            )
            .expect_err(bad);
        assert!(e.message.contains("env.refused_names"), "{bad}: {e:?}");
    }
    let (ok, bad) = seyal_core::childenv::parse_refused_extra("GOOD, bad name, PRE_*, ");
    assert_eq!(
        (ok, bad),
        (
            vec!["GOOD".into(), "PRE_*".into()],
            vec!["bad name".to_owned()]
        )
    );
    let path = seyal_core::userconfig::path().expect("config path under the private HOME");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(
        &path,
        "version = 1\n[env]\nrefused_names = \"GOOD, not a name\"\n",
    )
    .unwrap();
    let check = r.call("config.check", json!({})).unwrap().to_string();
    assert!(
        check.contains("env.refused_names") && check.contains("not a name"),
        "{check}"
    );
    common::remove_own(&path).unwrap();
}
