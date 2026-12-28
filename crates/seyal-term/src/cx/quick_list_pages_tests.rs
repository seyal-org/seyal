//! The SSH config read in Core's compact pages: nothing is decided on half a file.

use super::*;

const PATH: &str = "/srv/team/config";

fn twin() -> Stub {
    hosts(&[saved("h1", "Web", "a.example")])
}

/// The page of `size` aliases from `from`, of `total`; the very last one is `web`.
fn compact(path: &str, total: usize, from: usize, size: usize) -> Value {
    let to = (from + size).min(total);
    let rows: Vec<Value> = (from..to)
        .map(|i| {
            let alias = if i + 1 == total {
                "web".to_owned()
            } else {
                format!("a{i:04}")
            };
            json!({"alias": alias, "status": "new",
                "effective": {"hostname": "c.example", "user": "me", "port": 22,
                    "proxy_jump": null}})
        })
        .collect();
    json!({"path": path, "dry_run": true, "candidates": rows,
        "next": (to < total).then_some(to), "total": total, "problems": 0})
}

/// The parameters of each config read asked for.
fn asked(app: &App) -> Vec<Value> {
    launched(app)
        .iter()
        .filter(|(name, _)| name == IMPORT_DRY_RUN)
        .map(|(_, params)| params.clone())
        .collect()
}

fn contexts_read(app: &mut App) {
    if app.cx.quick.awaiting_contexts.is_some() {
        answer(app, "kube.contexts", json!({"contexts": [], "recent": []}));
    }
}

fn ran(app: &App) -> String {
    format!("{:?}", acts(app))
}

/// Return runs the text as typed: neither the saved twin nor a row of a half-read file.
fn runs_as_typed(app: &mut App) {
    contexts_read(app);
    enter(app, ModifiersState::empty());
    let done = acts(app);
    assert_eq!(done.len(), 1, "{done:?}");
    assert_eq!(done[0].0, "remote.open_typed", "{done:?}");
    assert_eq!(done[0].1["text"], "web", "{done:?}");
}

#[test]
fn an_exact_alias_on_the_last_page_wins_over_a_saved_case_twin() {
    for total in [300, 1000] {
        for pill in [false, true] {
            let mut app = typed_into(twin(), pill, "web");
            contexts_read(&mut app);
            assert_eq!(asked(&app), [json!({"names_only": true, "limit": 256})]);
            let mut from = 0;
            while from + 100 < total {
                answer(&mut app, IMPORT_DRY_RUN, compact(PATH, total, from, 100));
                from += 100;
                assert_eq!(default_of(&app), None, "{total} {from}: still unread");
                enter(&mut app, ModifiersState::empty());
                assert!(acts(&app).is_empty(), "{}", ran(&app));
                assert_eq!(
                    asked(&app).last(),
                    Some(&json!({"names_only": true, "after": from, "limit": 256}))
                );
            }
            // Return was pressed while the pages were out: it acts on the whole file.
            answer(&mut app, IMPORT_DRY_RUN, compact(PATH, total, from, 100));
            assert_eq!(asked(&app).len(), total.div_ceil(100));
            let done = ran(&app);
            assert!(done.contains("ssh -F"), "{total} {pill}: {done}");
            assert!(done.contains(PATH) && !done.contains("h1"), "{done}");
        }
    }
}

#[test]
fn a_file_named_between_pages_drops_what_was_read() {
    // Said by an event: the page still out is not taken, and the read starts again.
    let mut app = typed_into(twin(), false, "web");
    contexts_read(&mut app);
    answer(&mut app, IMPORT_DRY_RUN, compact(PATH, 300, 0, 100));
    let old = app.cx.quick.config_asked.expect("out");
    app.cx_event(&json!({"kind": "settings.changed",
        "data": {"key": "remote.ssh_config_path"}}));
    let mut late = compact(PATH, 300, 100, 200);
    crate::app::cx::requests::attach(&mut late, &crate::app::cx::requests::tag("quick", old));
    app.cx_answered(IMPORT_DRY_RUN, &late);
    assert!(app.cx.quick.data.config.is_empty() && !app.cx.quick.data.config_read);
    assert_eq!(
        asked(&app).last(),
        Some(&json!({"names_only": true, "limit": 256}))
    );
    // Said only by the page itself.
    let mut app = typed_into(twin(), false, "web");
    answer(&mut app, IMPORT_DRY_RUN, compact(PATH, 300, 0, 100));
    let other = compact("/srv/other/config", 300, 100, 200);
    answer(&mut app, IMPORT_DRY_RUN, other);
    assert!(app.cx.quick.data.config.is_empty());
    assert!(app.cx.quick.data.config_cut);
    runs_as_typed(&mut app);
}

#[test]
fn a_later_page_that_fails_keeps_nothing_and_an_exact_text_runs_as_typed() {
    let mut app = typed_into(twin(), false, "web");
    contexts_read(&mut app);
    answer(&mut app, IMPORT_DRY_RUN, compact(PATH, 300, 0, 100));
    let failed = json!({"error": {"code": "unavailable", "message": "ssh did not run"}});
    answer(&mut app, IMPORT_DRY_RUN, failed);
    assert!(app.cx.quick.data.config.is_empty() && app.cx.quick.data.barred_config.is_empty());
    assert_eq!(asked(&app).len(), 2, "no further read at once");
    runs_as_typed(&mut app);
}

#[test]
fn a_listing_core_says_is_incomplete_lets_an_exact_text_run_as_typed() {
    let mut app = typed_into(twin(), false, "web");
    contexts_read(&mut app);
    let mut reply = compact(PATH, 50, 0, 49);
    reply["next"] = Value::Null;
    reply["problems"] = json!(1);
    answer(&mut app, IMPORT_DRY_RUN, reply);
    assert_eq!(
        app.cx.quick.data.config.len(),
        49,
        "what was read is listed"
    );
    runs_as_typed(&mut app);
}

/// A service from before the names-only read refuses it: no alias is listed, since reading
/// them any other way would run `ssh`, and the text runs as typed.
#[test]
fn a_service_from_before_the_names_read_lists_no_alias() {
    let refused = json!({"error": {"code": "invalid_params", "message": "unknown field"}});
    let mut app = typed_into(twin(), false, "web");
    contexts_read(&mut app);
    answer(&mut app, IMPORT_DRY_RUN, refused);
    assert_eq!(asked(&app).len(), 1);
    assert!(app.cx.quick.data.config.is_empty());
    runs_as_typed(&mut app);
}

/// Names pages follow the last alias and a stamp of the files; a file that changed between two
/// pages is read again from the start, and only so often.
#[test]
fn a_names_read_follows_the_stamp_and_starts_again_when_the_file_changed() {
    let row = |alias: &str| json!({"alias": alias, "status": "new", "written": {}});
    let page = |alias: &str, next: Value, stamp: &str| {
        json!({"path": PATH, "dry_run": true, "names_only": true, "stamp": stamp,
            "candidates": [row(alias)], "next": next})
    };
    let changed = json!({"path": PATH, "changed": true, "stamp": "b", "candidates": [],
        "next": null});
    let mut app = typed_into(twin(), false, "web");
    answer(&mut app, IMPORT_DRY_RUN, page("a", json!("a"), "a1"));
    let second = json!({"names_only": true, "limit": 256, "after": "a", "stamp": "a1"});
    assert_eq!(asked(&app).last(), Some(&second));
    answer(&mut app, IMPORT_DRY_RUN, changed.clone());
    let first = json!({"names_only": true, "limit": 256});
    assert_eq!(asked(&app).last(), Some(&first));
    answer(&mut app, IMPORT_DRY_RUN, page("web", Value::Null, "b"));
    assert_eq!(
        app.cx.quick.data.config.len(),
        1,
        "nothing of the old pages"
    );
    // One that never holds still is given up, and nothing weaker passes for an alias of it.
    let mut app = typed_into(twin(), false, "web");
    for _ in 0..4 {
        answer(&mut app, IMPORT_DRY_RUN, changed.clone());
    }
    assert_eq!(asked(&app).len(), 4);
    assert!(app.cx.quick.data.config.is_empty() && app.cx.quick.data.config_cut);
}
