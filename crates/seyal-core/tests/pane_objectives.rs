//! A pinned objective remains local unless access to that precise pane and action is explicit.
mod common;

use serde_json::{Value, json};
use seyal_core::{
    access::{Caller, with_caller},
    runtime::Runtime,
};

#[test]
fn broad_reads_search_and_exports_do_not_publish_private_pane_context() {
    let rt = Runtime::new();
    let pane = rt.call("pane.new", json!({"argv":["/bin/cat"]})).unwrap()["pane"].clone();
    let other = rt
        .call(
            "pane.split",
            json!({"pane":pane,"dir":"right","argv":["/bin/cat"]}),
        )
        .unwrap()["pane"]
        .clone();
    let target = "orchard-cedar";
    rt.call(
        "pane.objective.set",
        json!({"pane":pane,"objective":"orchard-cedar password=private-test-value"}),
    )
    .unwrap();
    let pinned = rt.call("pane.objective.get", json!({"pane":pane})).unwrap();
    assert!(pinned["objective"].as_str().unwrap().contains(target));
    assert!(!pinned.to_string().contains("private-test-value"));
    for m in ["layout.get", "privacy.export"] {
        assert!(
            !rt.call(m, json!({})).unwrap().to_string().contains(target),
            "{m}"
        );
    }
    let mut reader = Caller::full();
    reader.scopes = vec!["read".into()];
    with_caller(Some(reader.clone()), || {
        assert!(rt.call("pane.objective.get", json!({"pane":pane})).is_err());
        let hits = rt.call("session.search", json!({"query":target})).unwrap();
        assert_eq!(hits["total"], 0, "{hits}");
        assert_eq!(hits["results"], json!([]));
    });
    reader.panes = Some(vec![pane.as_str().unwrap().into()]);
    reader.actions = Some(vec!["pane.objective.get".into()]);
    with_caller(Some(reader), || {
        assert_eq!(
            rt.call("pane.objective.get", json!({"pane":pane})).unwrap()["objective"],
            pinned["objective"]
        );
        assert!(
            rt.call("pane.objective.get", json!({"pane":other}))
                .is_err()
        );
        assert!(
            rt.call("pane.objective.clear", json!({"pane":pane}))
                .is_err()
        );
    });
    rt.call("pane.objective.clear", json!({"pane":pane}))
        .unwrap();
    assert_eq!(
        rt.call("pane.objective.get", json!({"pane":pane})).unwrap()["objective"],
        Value::Null
    );
}

#[test]
fn empty_or_direction_changing_objectives_never_get_pinned() {
    let rt = Runtime::new();
    let pane = rt.call("pane.new", json!({"argv":["/bin/cat"]})).unwrap()["pane"].clone();
    for text in [
        "  \t\n",
        "looks\u{202e}backwards",
        "a\u{2066}b",
        "x\u{1b}]9;signal\u{7}",
    ] {
        assert!(
            rt.call("pane.objective.set", json!({"pane":pane,"objective":text}))
                .is_err()
        );
    }
    assert!(rt.call("pane.objective.get", json!({"pane":pane})).unwrap()["objective"].is_null());
}
