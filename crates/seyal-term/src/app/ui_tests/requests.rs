use super::*;
use seyal_core::runtime::Runtime;

fn app_with_requests(list: serde_json::Value) -> App {
    let mut app = App::with_runtime(None, Runtime::new());
    app.snapshot_mode = true;
    app.pending_requests = list.as_array().cloned().unwrap_or_default();
    app.attention_focused = true;
    app.attention_shown_at = Some(Instant::now() - Duration::from_secs(60));
    app
}

/// A key that answers the request first in line, at `at`: what the key handler asks.
fn y_at(app: &App, at: Instant) -> Option<bool> {
    approval_answer("y", true, app.attention_focused, app.attention_shown_at, at)
}

#[test]
fn answering_a_prompt_or_a_pick_restarts_the_wait_for_the_approval_behind_it() {
    // Type ahead: `y` right after the Enter that answered a prompt must not approve the next one.
    for kind in ["prompt", "pick"] {
        let mut app = app_with_requests(json!([
            {"id":"q1","kind":kind,"status":"pending"},
            {"id":"a1","kind":"approve","status":"pending"}
        ]));
        app.drop_request("q1");
        assert_eq!(app.eligible_request().unwrap()["id"], "a1");
        assert_eq!(y_at(&app, Instant::now()), None, "{kind}: an immediate y");
        assert_eq!(
            y_at(&app, Instant::now() + Duration::from_millis(600)),
            Some(true)
        );
    }
}

#[test]
fn reloading_the_list_restarts_the_wait_when_another_request_comes_to_the_front() {
    // Leader+A and the attention button clear the dismissed set and reload the list.
    let mut app = app_with_requests(json!([{"id":"a1","kind":"approve","status":"pending"}]));
    app.dismissed_approvals.insert("a1".into());
    app.pending_requests = vec![
        json!({"id":"a1","kind":"approve","status":"pending"}),
        json!({"id":"a2","kind":"approve","status":"pending"}),
    ];
    // a2 is first in line while a1 stays dismissed; clearing the dismissal brings a1 forward.
    assert_eq!(app.eligible_request().unwrap()["id"], "a2");
    app.attention_shown_at = Some(Instant::now() - Duration::from_secs(60));
    app.replace_pending(|a| a.dismissed_approvals.clear());
    assert_eq!(app.eligible_request().unwrap()["id"], "a1");
    assert_eq!(y_at(&app, Instant::now()), None);
    // The same request staying in front keeps its time.
    app.attention_shown_at = Some(Instant::now() - Duration::from_secs(60));
    app.replace_pending(|a| {
        a.pending_requests
            .push(json!({"id":"a3","kind":"approve","status":"pending"}))
    });
    assert_eq!(y_at(&app, Instant::now()), Some(true));
}

#[test]
fn what_was_selected_or_typed_for_one_request_never_reaches_the_next() {
    // (a) pick A answered with Enter, then Enter again (a second press or a key repeat): B is in
    // front with A's highlighted option, and must neither keep it nor answer at once.
    let mut app = app_with_requests(json!([
        {"id":"p1","kind":"pick","options":["x","y","z"],"status":"pending"},
        {"id":"p2","kind":"pick","options":["x","y","z"],"status":"pending"}
    ]));
    app.selected = 2;
    app.drop_request("p1");
    assert_eq!(app.eligible_request().unwrap()["id"], "p2");
    assert_eq!(
        app.selected, 0,
        "A's highlighted option does not carry over"
    );
    let now = Instant::now();
    assert!(
        !answer_enabled(false, true, app.attention_shown_at, now),
        "the first Enter on B"
    );
    assert!(
        !answer_enabled(true, true, Some(now - Duration::from_secs(60)), now),
        "a key repeat"
    );
    assert!(answer_enabled(
        false,
        true,
        app.attention_shown_at,
        now + Duration::from_millis(600)
    ));
    // (b) text typed into prompt A, then A is answered elsewhere and a refresh brings prompt B
    // to the front: the text is dropped, not submitted to B.
    let mut app = app_with_requests(json!([
        {"id":"q1","kind":"prompt","status":"pending"},
        {"id":"q2","kind":"prompt","status":"pending"}
    ]));
    app.attention_query = "typed for q1".into();
    app.replace_pending(|a| a.pending_requests.retain(|r| r["id"] != "q1"));
    assert_eq!(app.eligible_request().unwrap()["id"], "q2");
    assert!(app.attention_query.is_empty());
    assert!(!answer_enabled(
        false,
        true,
        app.attention_shown_at,
        Instant::now()
    ));
    // The same request staying in front keeps what was typed.
    app.attention_query = "typed for q2".into();
    app.replace_pending(|a| {
        a.pending_requests
            .push(json!({"id":"q3","kind":"prompt","status":"pending"}))
    });
    assert_eq!(app.attention_query, "typed for q2");
}

#[test]
fn escape_and_a_script_refresh_go_through_the_same_mutation_point() {
    let mut app = app_with_requests(json!([
        {"id":"a1","kind":"approve","status":"pending"},
        {"id":"a2","kind":"approve","status":"pending"}
    ]));
    // Escape dismisses a1: a2 comes to the front and starts its own wait.
    app.replace_pending(|a| {
        a.dismissed_approvals.insert("a1".into());
    });
    assert_eq!(app.eligible_request().unwrap()["id"], "a2");
    assert_eq!(y_at(&app, Instant::now()), None);
}

#[test]
fn an_approval_can_be_answered_only_after_a_frame_showed_it_for_the_wait_and_closing_forgets_it() {
    let mut app = app_with_requests(json!([{"id":"a1","kind":"approve","status":"pending"}]));
    let now = Instant::now();
    // Never drawn: not answerable, whatever the timers say.
    assert!(!app.drawn_long_enough("a1", now + Duration::from_secs(60)));
    *app.drawn_approval.borrow_mut() = Some(("a1".into(), now));
    assert!(
        !app.drawn_long_enough("a1", now + Duration::from_millis(100)),
        "the wait runs from the first frame"
    );
    assert!(app.drawn_long_enough("a1", now + Duration::from_millis(600)));
    assert!(
        !app.drawn_long_enough("a2", now + Duration::from_secs(60)),
        "another request was not drawn"
    );
    // Closing the popover forgets what was drawn: a reopened one must be drawn again.
    app.set_overlay(Overlay::Attention);
    app.set_overlay(Overlay::None);
    assert!(app.drawn_approval.borrow().is_none());
}

#[test]
fn a_frame_whose_approval_text_was_cut_by_the_renderer_cannot_be_answered() {
    let app = app_with_requests(json!([{"id":"a1","kind":"approve","status":"pending"}]));
    let now = Instant::now();
    *app.drawn_approval.borrow_mut() = Some(("a1".into(), now));
    app.note_frame_clipped(false);
    assert!(app.drawn_long_enough("a1", now + Duration::from_secs(60)));
    app.note_frame_clipped(true);
    assert!(!app.drawn_long_enough("a1", now + Duration::from_secs(60)));
}

// ---- listings through the window's local backend (F19) ------------------------------------

fn app_with_pending_requests(n: usize) -> (App, Arc<Runtime>) {
    let rt = Runtime::new();
    let detail = "d".repeat(16_000);
    for i in 0..n {
        rt.call(
            "request.create",
            json!({"kind": "approve", "title": format!("r{i}"), "detail": detail}),
        )
        .unwrap();
    }
    (App::with_runtime(None, rt.clone()), rt)
}

/// 100 pending requests with the largest detail are 1.6 MB: the window still reads them (a page at
/// a time), shows one with its detail whole, and counts them all on the badge.
#[test]
fn the_window_reads_many_large_pending_requests_and_counts_them_all() {
    let (mut app, _rt) = app_with_pending_requests(100);
    app.refresh_pending();
    assert!(!app.pending_requests.is_empty(), "no request was read");
    assert_eq!(app.pending_total, 100);
    assert!(app.attention_count() >= 100);
    let shown = app.eligible_request().expect("one to show");
    assert_eq!(shown["detail"].as_str().unwrap().len(), 16_000);
}

/// Dismissing every request on the first page must not hide the ones behind it.
#[test]
fn dismissed_requests_do_not_hide_the_pages_behind_them() {
    let (mut app, _rt) = app_with_pending_requests(100);
    app.refresh_pending();
    let first_page: Vec<String> = app
        .pending_requests
        .iter()
        .map(|r| r["id"].as_str().unwrap().to_string())
        .collect();
    assert!(first_page.len() < 100);
    app.dismissed_approvals.extend(first_page.iter().cloned());
    app.refresh_pending();
    let next = app
        .eligible_request()
        .expect("a request behind the dismissed page");
    assert!(!first_page.contains(&next["id"].as_str().unwrap().to_string()));
}

/// The local backend answers like the socket: an oversized reply is the typed `too_large` (the
/// window's `call` shows it as an error value), not an unbounded in-process answer.
#[test]
fn the_local_backend_applies_the_reply_class() {
    let rt = Runtime::new();
    for i in 0..2000 {
        rt.call(
            "task.create",
            json!({"title": format!("t{i}"), "prompt": "p".repeat(200)}),
        )
        .unwrap();
    }
    let app = App::with_runtime(None, rt);
    let e = app.rt.call("task.list", json!({})).unwrap_err();
    assert_eq!(e.code, "too_large");
}

/// A layout that cannot be read is not an empty one: no workspace is created over it.
#[test]
fn an_unreadable_layout_creates_nothing_and_says_so() {
    let rt = Runtime::new();
    let mut app = App::with_runtime(None, rt.clone());
    rt.shutdown(Duration::from_secs(2));
    app.workspace = "keep".into();
    app.setup_layout();
    assert_eq!(app.workspace, "keep");
    // The notice stays (it is not a two-second toast) and names the remedy.
    let notice = app.layout_notice.clone().expect("a notice");
    assert!(notice.contains("Could not read the layout"), "{notice}");
    assert!(
        notice.contains("restart") && notice.contains("layout.json"),
        "{notice}"
    );
}

/// The snapshot driver fills in the focused pane for `pane.*` steps that declare one and leaves
/// `pane.reopen` (which takes none) alone.
#[test]
fn the_snapshot_driver_adds_the_pane_only_where_an_action_takes_one() {
    let mut app = App::with_runtime(None, Runtime::new());
    app.focused = "p9".into();
    let mut reopen = json!({});
    snapshot_cli::default_pane(&app, "pane.reopen", &mut reopen);
    assert!(reopen.get("pane").is_none(), "{reopen}");
    let mut focus = json!({});
    snapshot_cli::default_pane(&app, "pane.focus", &mut focus);
    assert_eq!(focus["pane"], "p9");
    let mut given = json!({"pane": "p1"});
    snapshot_cli::default_pane(&app, "pane.focus", &mut given);
    assert_eq!(given["pane"], "p1", "a pane the script names is kept");
    let mut other = json!({});
    snapshot_cli::default_pane(&app, "session.list", &mut other);
    assert!(other.get("pane").is_none());
}

/// 120 approvals whose details are the largest allowed and four bytes a character: a page holds
/// only a few of them, so the first 110 dismissed ones span far more pages than any fixed page
/// count would cover. The window must still find the first one it can show, and count them all.
#[test]
fn dismissing_many_large_approvals_never_hides_the_rest() {
    let rt = Runtime::new();
    let detail = "\u{1D11E}".repeat(16_000);
    let mut ids = vec![];
    for i in 0..120 {
        let r = rt
            .call(
                "request.create",
                json!({"kind": "approve", "title": format!("r{i}"), "detail": detail}),
            )
            .unwrap();
        ids.push(r["id"].as_str().unwrap().to_string());
    }
    let mut app = App::with_runtime(None, rt);
    app.dismissed_approvals.extend(ids[..110].iter().cloned());
    app.refresh_pending();
    let shown = app.eligible_request().expect("one of the last ten");
    assert!(ids[110..].contains(&shown["id"].as_str().unwrap().to_string()));
    assert_eq!(app.pending_total, 120);
    assert!(app.attention_count() >= 120);
}

/// Answering a request here lowers the badge at once (the next read confirms it).
#[test]
fn answering_a_request_lowers_the_badge_count() {
    let (mut app, _rt) = app_with_pending_requests(30);
    app.refresh_pending();
    assert_eq!(app.pending_total, 30);
    let id = app.pending_requests[0]["id"].as_str().unwrap().to_string();
    app.drop_request(&id);
    assert_eq!(app.pending_total, 29);
    // A request that was not in the list changes nothing.
    app.drop_request("nope");
    assert_eq!(app.pending_total, 29);
}

/// The window's reload paths (Leader+A, the attention button, answering) read through the same
/// paging: 100 large requests still show approvals, none of them fails as `too_large`.
#[test]
fn reloading_and_replacing_the_pending_list_still_shows_approvals_when_the_store_is_large() {
    let (mut app, _rt) = app_with_pending_requests(100);
    app.reload_pending(true);
    assert!(
        !app.pending_requests.is_empty(),
        "nothing to approve: the list read failed"
    );
    assert_eq!(app.pending_total, 100);
    let first = app.eligible_request().expect("one to show")["id"]
        .as_str()
        .unwrap()
        .to_owned();
    // Answer it through the same helper the key handler uses: the next one comes up, with its
    // own wait, and the reload that follows keeps working.
    app.attention_shown_at = Some(Instant::now() - Duration::from_secs(60));
    app.drop_request(&first);
    assert_ne!(app.eligible_request().unwrap()["id"], first.as_str());
    assert!(!answer_enabled(
        false,
        true,
        app.attention_shown_at,
        Instant::now()
    ));
    app.replace_pending(|a| a.refresh_pending());
    assert!(!app.pending_requests.is_empty());
    app.reload_pending(false);
    assert!(app.eligible_request().is_some());
}
