//! F11 (#525): pane, tab and workspace ids are issued only under a durable mark. Faults are
//! injected into the mark write at every step, the process "crashes" (the runtime is dropped
//! and the layout file lost), and the restarted service must never issue an id that was handed
//! out before. The `F11 |` lines record the fault point, the expected and the observed state.

use std::collections::BTreeSet;
use std::path::Path;
use std::sync::Arc;

use serde_json::{Value, json};

use super::Runtime;
use super::layout_ids::LAYOUT_ID_BLOCK;
use crate::private::{Fault, Inject, Step};

struct At(Step, Fault);

impl Inject for At {
    fn at(&self, step: Step, _target: &Path) -> Option<Fault> {
        (step == self.0).then_some(self.1)
    }
}

fn mark_on_disk(d: &Path) -> Option<u64> {
    std::fs::read_to_string(d.join("layout-id-hwm"))
        .ok()
        .and_then(|t| t.trim().parse().ok())
}

fn number(id: &str) -> u64 {
    id[1..].parse().unwrap()
}

fn create(rt: &Arc<Runtime>, name: &str) -> Result<String, crate::proto::ErrorBody> {
    rt.call("workspace.create", json!({"name": name}))
        .map(|v| v["workspace"].as_str().unwrap().to_string())
}

#[test]
fn a_fault_at_any_step_of_the_id_mark_write_never_lets_a_restart_reissue_an_id() {
    let steps = [
        Step::Create,
        Step::Write,
        Step::Sync,
        Step::Rename,
        Step::DirSync,
    ];
    let faults = [Fault::Fail(std::io::ErrorKind::StorageFull), Fault::Crash];
    let mut cases: Vec<Option<(Step, Fault)>> = vec![None];
    cases.extend(
        steps
            .iter()
            .flat_map(|s| faults.iter().map(move |f| Some((*s, *f)))),
    );
    for case in cases {
        let d = crate::test_support::unique_dir("lid-matrix");
        let layout = d.join("layout.json");
        let rt = Runtime::with_state(Some(layout.clone()));
        // A healthy allocation reserves the first block: w1, with the mark at the block's end.
        let mut issued = BTreeSet::new();
        issued.insert(create(&rt, "first").unwrap());
        assert_eq!(mark_on_disk(&d), Some(LAYOUT_ID_BLOCK));
        if let Some((step, fault)) = case {
            rt.set_layout_mark_inject(Some(Arc::new(At(step, fault))));
        }
        // Use the block up; the id after it needs a new mark, which the fault stops.
        let mut refused = None;
        for i in 0..LAYOUT_ID_BLOCK + 1 {
            match create(&rt, &format!("w {i}")) {
                Ok(id) => assert!(issued.insert(id)),
                Err(e) => {
                    let before = rt.call("layout.get", json!({})).unwrap()["model"].clone();
                    let again = create(&rt, "again").unwrap_err();
                    let after = rt.call("layout.get", json!({})).unwrap()["model"].clone();
                    assert_eq!(before, after, "a refused creation changed the layout");
                    assert_eq!(again.code, "unavailable");
                    refused = Some(e);
                    break;
                }
            }
        }
        let highest = issued.iter().map(|id| number(id)).max().unwrap();
        let mark_before_crash = mark_on_disk(&d);
        // A crash, and the layout file lost: only the mark keeps ids from being issued again.
        drop(rt);
        let _ = std::fs::remove_file(&layout);
        let again = Runtime::with_state(Some(layout));
        let next = create(&again, "after restart").unwrap();
        let point = case.map_or("no fault".to_string(), |(s, f)| format!("{s:?} {f:?}"));
        let expected = match case {
            None => {
                format!("ids past {LAYOUT_ID_BLOCK} issued under a new block, restart above all")
            }
            Some(_) => format!(
                "id {} refused (unavailable), restart above {highest}",
                LAYOUT_ID_BLOCK + 1
            ),
        };
        eprintln!(
            "F11 | {point} | expected {expected} | observed issued_up_to={highest} refused={} mark_on_disk={mark_before_crash:?} restart_issued={next}",
            refused.as_ref().map_or("none".to_string(), |e| format!(
                "{} ({})",
                e.code, e.message
            )),
        );
        assert!(
            !issued.contains(&next) && number(&next) > highest,
            "{point}: {next} issued again after restart (issued before: up to {highest})"
        );
        match case {
            None => {
                assert!(refused.is_none(), "{point}: {refused:?}");
                assert_eq!(highest, LAYOUT_ID_BLOCK + 2);
            }
            Some(_) => {
                let e = refused.unwrap_or_else(|| panic!("{point}: nothing was refused"));
                assert_eq!(e.code, "unavailable", "{point}");
                assert!(
                    e.message.contains("cannot record the layout id"),
                    "{point}: {}",
                    e.message
                );
                // Every id up to the durable mark, and none past it.
                assert_eq!(highest, LAYOUT_ID_BLOCK, "{point}");
            }
        }
    }
}

fn sessions(rt: &Arc<Runtime>) -> Value {
    rt.call("session.list", json!({})).unwrap()
}

/// A refused action changes nothing: the layout is as it was, no program was started, no
/// event announced a change and no id appears anywhere.
#[test]
fn a_layout_action_refused_for_its_id_leaves_no_trace() {
    let d = crate::test_support::unique_dir("lid-refusal");
    let rt = Runtime::with_state(Some(d.join("layout.json")));
    let ws = create(&rt, "main").unwrap();
    let first = rt
        .call(
            "tab.create",
            json!({"workspace": ws, "argv": ["/bin/sh", "-c", "sleep 30"]}),
        )
        .unwrap();
    let pane = first["pane"].as_str().unwrap().to_string();
    // Every program started from here on: a refused action must start none.
    let started = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    *rt.session_start_checkpoint.lock().unwrap() = Some(Arc::new({
        let started = Arc::clone(&started);
        move |_, point, _| {
            if point == crate::runtime::SessionStartCheckpoint::ProcessStarted {
                started.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            }
        }
    }));
    // Leave exactly one id under the mark, then make the next mark write fail.
    while rt.model.locked().id_mark() < LAYOUT_ID_BLOCK - 1 {
        create(&rt, "filler").unwrap();
    }
    rt.set_layout_mark_inject(Some(Arc::new(At(
        Step::Create,
        Fault::Fail(std::io::ErrorKind::StorageFull),
    ))));
    let attempts = [
        // Needs a tab and a pane id: refused before its program starts.
        (
            "tab.create",
            json!({"workspace": ws, "argv": ["/bin/sh", "-c", "sleep 30"]}),
        ),
        // Needs a workspace, a tab and a pane id.
        (
            "workspace.activate_slot",
            json!({"slot": 9, "create": true}),
        ),
    ];
    for (method, params) in &attempts {
        let model = rt.call("layout.get", json!({})).unwrap()["model"].clone();
        let running = sessions(&rt);
        let seq = rt.last_seq();
        let e = rt.call(method, params.clone()).unwrap_err();
        assert_eq!(e.code, "unavailable", "{method}: {}", e.message);
        assert_eq!(
            rt.call("layout.get", json!({})).unwrap()["model"],
            model,
            "{method} changed the layout"
        );
        assert_eq!(sessions(&rt), running, "{method} started a program");
        let events = rt.call("events.poll", json!({"after": seq})).unwrap();
        assert!(
            events
                .as_array()
                .unwrap()
                .iter()
                .all(|ev| !ev["kind"].as_str().unwrap_or("").ends_with(".changed")),
            "{method} announced a change: {events}"
        );
        let next = format!("{}", LAYOUT_ID_BLOCK);
        assert!(
            !format!("{e:?}").contains(&next) && !events.to_string().contains(&format!("p{next}")),
            "{method} advertised an id"
        );
    }
    // A saved-host new tab needs a tab and a pane id: refused before ssh would start.
    saved_host_refused(&rt, new_tab(&pane));
    // The last id under the mark is still issued; then a split, which needs one more, is refused.
    let last = create(&rt, "last").unwrap();
    assert_eq!(number(&last), LAYOUT_ID_BLOCK);
    let model = rt.call("layout.get", json!({})).unwrap()["model"].clone();
    let running = sessions(&rt);
    let e = rt
        .call(
            "pane.split",
            json!({"pane": pane, "dir": "right", "argv": ["/bin/sh", "-c", "sleep 30"]}),
        )
        .unwrap_err();
    assert_eq!(e.code, "unavailable", "{}", e.message);
    assert_eq!(rt.call("layout.get", json!({})).unwrap()["model"], model);
    assert_eq!(sessions(&rt), running, "the split started a program");
    saved_host_refused(
        &rt,
        crate::runtime::PanePlacement::Split {
            anchor: pane.clone(),
            dir: crate::layout::Dir::Right,
        },
    );
    assert_eq!(
        started.load(std::sync::atomic::Ordering::SeqCst),
        0,
        "a refused action started a program"
    );
}

fn new_tab(anchor: &str) -> crate::runtime::PanePlacement {
    crate::runtime::PanePlacement::NewTab {
        anchor: anchor.into(),
    }
}

/// A saved-host launch refused for its layout ids: nothing placed, published or started.
fn saved_host_refused(rt: &Arc<Runtime>, placement: crate::runtime::PanePlacement) {
    let model = rt.call("layout.get", json!({})).unwrap()["model"].clone();
    let running = sessions(rt);
    let session = rt.reserve_session_id().unwrap();
    let e = rt
        .spawn_placed_session(
            &session,
            &["/bin/sh".into(), "-c".into(), "exec sleep 30".into()],
            placement,
            crate::runtime::state::SessMeta {
                pane_origin: Some(crate::runtime::state::PaneOrigin {
                    pack: "remote",
                    id: "h1".into(),
                    label: String::new(),
                    route: String::new(),
                }),
                host: Some("me@host".into()),
                ..Default::default()
            },
        )
        .unwrap_err();
    assert_eq!(e.code, "unavailable", "{}", e.message);
    assert_eq!(rt.call("layout.get", json!({})).unwrap()["model"], model);
    assert_eq!(
        sessions(rt),
        running,
        "the saved-host launch started a program"
    );
    assert!(!rt.sessions.locked().contains_key(&session));
}
