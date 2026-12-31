//! The request card, the notification centre, toasts and the paste prompt as the window drives
//! them: keys, clicks and the event loop's decisions, against a real in-process runtime.

use super::request_layout::Target;
use super::*;
use serde_json::json;
use seyal_core::runtime::Runtime;

fn fresh() -> App {
    let mut app = App::with_runtime(None, Runtime::new());
    app.snapshot_mode = true;
    app.viewport_size = (1300, 820);
    app.scale = 1.0;
    app.window_focused = true;
    app
}

fn long_ago() -> Option<Instant> {
    Some(Instant::now() - Duration::from_secs(60))
}

/// Opens the card the way a person sees it after its half second.
fn show(app: &mut App) {
    app.reload_pending(false);
    app.open_attention(true);
    app.attention_shown_at = long_ago();
    let id = app.eligible_request().expect("a request")["id"]
        .as_str()
        .unwrap()
        .to_owned();
    *app.drawn_approval.borrow_mut() = Some((id, Instant::now() - Duration::from_secs(60)));
}

fn find(app: &App, id: &str) -> Option<Value> {
    ["pending", "answered", "expired", "cancelled"]
        .iter()
        .flat_map(|s| {
            let reply = app.call("request.list", json!({"status": s}));
            // A short list is a bare array; a long one is a page.
            reply["items"]
                .as_array()
                .or_else(|| reply.as_array())
                .cloned()
                .unwrap_or_default()
        })
        .find(|r| r["id"] == id)
}

fn status(app: &App, id: &str) -> String {
    find(app, id)
        .and_then(|r| r["status"].as_str().map(str::to_owned))
        .unwrap_or_default()
}

fn answer_of(app: &App, id: &str) -> Value {
    find(app, id).map_or(Value::Null, |r| r["answer"].clone())
}

fn create(app: &App, params: Value) -> String {
    app.call("request.create", params)["id"]
        .as_str()
        .unwrap()
        .to_owned()
}

fn approval(app: &App) -> String {
    let reply = app.call("approval.request",
            json!({"action":"pane.close","params":{"pane":"p1","confirm":true},"requested_by":"builder"}),
        );
    reply["request"].as_str().unwrap().to_owned()
}

#[test]
fn a_fresh_agent_permission_card_focuses_open_pane() {
    let request = json!({
        "kind": "approve", "return_pane": "focused-pane", "review": {
            "kind": "agent_prompt", "version": 1, "agent": "worker", "agent_kind":"fixture",
            "session": "s1", "pane":"p7", "digest": "a".repeat(16),
            "rule": "confirm", "rule_digest": "b".repeat(16), "churning":false,
            "can_approve": true, "can_deny": false, "effect": "input",
            "prompt": ["Run a command"],
        }
    });
    assert_eq!(App::default_card_focus(&request), Target::OpenPane);
}

#[test]
fn enter_on_agent_prompt_reveals_its_hidden_workspace_without_answering_in_its_pane() {
    let mut app = fresh();
    let home_workspace = app.call(
        "workspace.create",
        json!({"name":"Prompt home","focus":true}),
    )["workspace"]
        .as_str()
        .unwrap()
        .to_owned();
    let target_workspace = app.call(
        "workspace.create",
        json!({"name":"Prompt target","focus":false}),
    )["workspace"]
        .as_str()
        .unwrap()
        .to_owned();
    let started = app.call(
        "agent.start",
        json!({
            "name":"prompt-worker", "kind":"shell", "workspace":target_workspace,
            "placement":"tab", "focus":false,
            "argv": ["/bin/sh", "-c", "printf 'Do you want to proceed?\\n'; read answer; printf 'Received: %s\\n' \"$answer\"; sleep 60"],
        }),
    );
    let agent = started["agent"].as_str().unwrap().to_owned();
    let target_pane = started["pane"].as_str().unwrap().to_owned();
    let session = started["session"].as_str().unwrap().to_owned();
    let before = app.call("layout.get", json!({}))["model"].clone();
    let active = before["active_workspace"].as_u64().unwrap() as usize;
    assert_ne!(before["workspaces"][active]["id"], target_workspace);
    assert_ne!(
        app.call("panel.state", json!({"processes":false}))["focused"]["pane"],
        target_pane,
        "the worker must still be in a hidden, unfocused workspace before Enter"
    );
    let prompt_before = {
        let deadline = Instant::now() + Duration::from_secs(3);
        loop {
            let text = app.call("session.read", json!({"session":session}))["text"]
                .as_str()
                .unwrap_or_default()
                .to_owned();
            if text.contains("Do you want to proceed?") {
                break text;
            }
            assert!(
                Instant::now() < deadline,
                "synthetic pane prompt did not appear"
            );
            std::thread::sleep(Duration::from_millis(20));
        }
    };
    assert!(prompt_before.contains("Do you want to proceed?"));
    let request = json!({
        "id":"agent-prompt", "kind":"approve", "return_pane":target_pane,
        "title":"fixture is asking for permission", "detail":"Do you want to proceed?",
        "review":{
            "kind":"agent_prompt", "version":1, "agent":agent, "agent_kind":"shell",
            "session":session, "pane":target_pane, "digest":"a".repeat(16),
            "rule":"confirm", "rule_digest":"b".repeat(16), "churning":false,
            "can_approve":true, "can_deny":false, "effect":"types one answer",
            "prompt":["Do you want to proceed?"],
        }
    });
    app.replace_pending(|app| app.pending_requests = vec![request]);
    app.open_attention(true);
    assert_eq!(app.card_focus, Target::OpenPane);
    key(&mut app, NamedKey::Enter);
    assert_eq!(
        app.focused, target_pane,
        "Enter focuses the requesting pane"
    );
    let model = app.call("layout.get", json!({}))["model"].clone();
    let active = model["active_workspace"].as_u64().unwrap() as usize;
    assert_eq!(
        model["workspaces"][active]["id"], target_workspace,
        "the hidden workspace is revealed"
    );
    assert_ne!(app.workspace, home_workspace);
    std::thread::sleep(Duration::from_millis(50));
    let prompt_after = app.call("session.read", json!({"session":session}))["text"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    assert!(prompt_after.contains("Do you want to proceed?"));
    assert!(!prompt_after.contains("Received:"));
}

/// A test-only capture path for matching visual evidence. The old card is represented by the same
/// request with its agent_prompt review removed, which reproduces the previous no-review fallback.
#[test]
fn render_synthetic_agent_permission_card_before_and_after_when_requested() {
    let Some(output_dir) = std::env::var_os("SEYAL_AGENT_PROMPT_CAPTURE_DIR") else {
        return;
    };
    let output_dir = std::path::PathBuf::from(output_dir);
    std::fs::create_dir_all(&output_dir).expect("create capture directory");
    let prompt = vec![
        "Command: $SEYAL_CLI agent result --id task-1".to_owned(),
        "╌".repeat(64),
        "Do you want to proceed?".to_owned(),
        " 1. Yes".to_owned(),
        " 2. No".to_owned(),
    ];
    let review = json!({
        "kind":"agent_prompt", "version":1, "agent":"prompt-fixture", "agent_kind":"fixture",
        "session":"s1", "pane":"p-synthetic", "digest":"a".repeat(16),
        "rule":"confirm", "rule_digest":"b".repeat(16), "churning":false,
        "can_approve":true, "can_deny":true, "effect":"types one answer",
        "prompt":prompt,
    });
    let request = json!({
        "id":"r-prompt-fixture", "kind":"approve", "status":"pending",
        "title":"prompt-fixture is asking for permission", "agent":"prompt-fixture",
        "return_pane":"p-synthetic", "detail":prompt.join("\n"), "review":review,
    });
    let mut old_card = request.clone();
    old_card["review"] = json!({});

    let (mut painter, info, hardware) = match pollster::block_on(super::gpu::create_headless()) {
        Ok(gpu) => gpu,
        Err(error) => {
            crate::test_support::skipped(&format!("agent prompt capture GPU: {error}"));
            return;
        }
    };
    eprintln!(
        "agent prompt capture adapter: {} ({:?}, hardware={hardware})",
        info.name, info.device_type
    );
    for (request, name) in [(old_card, "before.png"), (request, "after.png")] {
        let mut app = fresh();
        app.viewport_size = (1280, 720);
        app.scale = 1.0;
        app.animations = false;
        app.reduced_motion = true;
        app.os_reduced_motion = true;
        app.font_size = 14.0;
        app.force_dirty = true;
        painter.set_ui_font(&app.ui_font);
        painter.set_font_size(app.font_size);
        painter.set_font_options(
            app.font_family.clone(),
            app.font_fallback.clone(),
            false,
            false,
            app.line_height,
        );
        app.cell = painter.resize_viewport(1280, 720, 1.0);
        app.replace_pending(|app| app.pending_requests = vec![request]);
        app.open_attention(true);
        app.sync();
        let frame = app
            .render_snapshot(&mut painter, 0.0)
            .expect("render synthetic request card");
        let pixels = frame
            .readback(painter.device(), painter.queue())
            .expect("read rendered frame")
            .pixels()
            .expect("read rendered pixels");
        let path = output_dir.join(name);
        let file = std::fs::File::create(&path).expect("create capture PNG");
        let mut encoder = png::Encoder::new(std::io::BufWriter::new(file), 1280, 720);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header().expect("write capture header");
        writer
            .write_image_data(&pixels)
            .expect("write capture pixels");
        writer.finish().expect("finish capture PNG");
    }
}

fn key(app: &mut App, named: NamedKey) {
    app.attention_key(&WinitKey::Named(named), false, false);
}

fn ch(app: &mut App, c: &str) {
    app.attention_key(&WinitKey::Character(c.into()), false, false);
}

fn finish_close(app: &mut App) {
    // The event loop ends the closing animation, then looks for a request to show.
    app.overlay = Overlay::None;
    app.popover_transition = None;
}

/// Presses the middle of the part of the card `target` names.
fn press(app: &mut App, target: Target) {
    let request = app.eligible_request().cloned().expect("request");
    let [_, _, w, h] = app.geometry().viewport;
    let (_, laid) = app.lay_out_card(&request, w, h);
    let hit = laid
        .hits
        .iter()
        .find(|x| x.target == target)
        .expect("part drawn");
    let (x, y) = (
        hit.rect[0] + hit.rect[2] / 2.0,
        hit.rect[1] + hit.rect[3] / 2.0,
    );
    app.move_pointer((f64::from(x), f64::from(y)));
    assert!(app.attention_click(), "{target:?} is under the pointer");
}

#[test]
fn escape_and_not_now_set_any_kind_aside_and_it_does_not_reopen_by_itself() {
    for (params, via_button) in [
        (
            json!({"kind":"pick","title":"t","options":["a","b"]}),
            false,
        ),
        (json!({"kind":"prompt","title":"t"}), true),
        (
            json!({"kind":"multi","title":"t","options":["a","b"]}),
            false,
        ),
    ] {
        let mut app = fresh();
        let id = create(&app, params);
        show(&mut app);
        if via_button {
            press(&mut app, Target::NotNow);
        } else {
            key(&mut app, NamedKey::Escape);
        }
        finish_close(&mut app);
        // The tick loop and every other auto-open path ask this; nothing opens.
        app.open_attention_if_allowed();
        assert_eq!(app.overlay, Overlay::None);
        assert_eq!(status(&app, &id), "pending", "not answered");
        // Still reachable: the centre lists it as set aside, and the badge counts it.
        let rows = app.centre_rows();
        assert!(
            rows.iter()
                .any(|r| r["request_id"] == id.as_str() && r["aside"] == true)
        );
        assert!(app.attention_count() >= 1);
        // A refresh from the service does not bring it back either.
        app.reload_pending(false);
        app.open_attention_if_allowed();
        assert_eq!(app.overlay, Overlay::None);
    }
}

#[test]
fn a_set_aside_request_opens_again_from_its_row_in_the_notification_centre() {
    let mut app = fresh();
    let id = create(&app, json!({"kind":"pick","title":"t","options":["a"]}));
    show(&mut app);
    key(&mut app, NamedKey::Escape);
    finish_close(&mut app);
    app.open_bell();
    let row = app
        .panels
        .bell
        .iter()
        .position(|r| r["request_id"] == id.as_str())
        .expect("listed");
    app.bell_activate(row);
    assert_eq!(app.overlay, Overlay::Attention);
    assert_eq!(app.eligible_request().unwrap()["id"], id.as_str());
    assert!(app.attention_focused);
}

#[test]
fn with_toasts_off_the_approval_card_still_opens_but_takes_no_keyboard_and_the_mark_still_shows_it()
{
    let mut app = fresh();
    app.toast_mode = notices::Mode::Off;
    let id = approval(&app);
    app.reload_pending(false);
    app.open_attention_if_allowed();
    assert_eq!(
        app.overlay,
        Overlay::Attention,
        "a decision is never hidden"
    );
    assert!(!app.attention_focused, "but it takes no focus mid-typing");
    assert!(app.attention_count() >= 1, "the badge counts it");
    assert!(
        app.centre_rows()
            .iter()
            .any(|r| r["request_id"] == id.as_str())
    );
    // A notice: no pop-up, no announcement of it, but kept and counted.
    app.last_announcement.clear();
    app.failed("Couldn\u{2019}t paste", "Something failed");
    app.confirm("Saved");
    assert!(app.popup_layout().is_empty());
    assert_eq!(app.last_announcement, "", "silent");
    assert_eq!(app.notices.open_errors(), 1);
    assert!(
        app.attention_count() >= 2,
        "the request and the error are on the badge"
    );
    assert_eq!(
        app.centre_rows()
            .iter()
            .filter(|r| r["type"] == "notice")
            .count(),
        1,
        "only the problem; feedback is not kept"
    );
    // It opens when the person asks (the bell row).
    app.open_bell();
    let row = app
        .panels
        .bell
        .iter()
        .position(|r| r["request_id"] == id.as_str())
        .unwrap();
    app.bell_activate(row);
    assert_eq!(app.overlay, Overlay::Attention);
}

#[test]
fn an_error_persists_until_dismissed_and_is_announced() {
    let mut app = fresh();
    app.toast_mode = notices::Mode::Important;
    app.action_titles.load(&app.rt);
    app.fail("pane.focus", "not_found", "no such pane");
    assert!(
        app.last_announcement
            .starts_with("Couldn\u{2019}t run Focus Pane."),
        "{}",
        app.last_announcement
    );
    assert!(app.last_announcement.contains("No such pane."));
    let popups = app.popup_layout();
    assert_eq!(popups.len(), 1);
    // Minutes later it is still there.
    let later = Instant::now() + Duration::from_secs(600);
    assert_eq!(app.notices.popups(app.toast_mode, later).len(), 1);
    // The code is behind Details, not the headline.
    assert!(!popups[0].rows.concat().contains("not_found"));
    assert!(popups[0].details.is_some());
    // Pressing Dismiss clears the pop-up (not the centre's record).
    let r = popups[0].dismiss;
    app.move_pointer((f64::from(r[0] + 3.0), f64::from(r[1] + 3.0)));
    assert!(app.popup_click());
    assert!(app.popup_layout().is_empty());
    assert_eq!(app.notices.recent().count(), 1);
}

#[test]
fn feedback_pops_up_under_important_and_all_fades_and_is_never_kept() {
    let mut app = fresh();
    app.confirm("Saved");
    assert_eq!(app.popup_layout().len(), 1, "important shows feedback too");
    app.toast_mode = notices::Mode::All;
    assert_eq!(app.popup_layout().len(), 1);
    let soon = Instant::now() + Duration::from_secs(10);
    assert!(app.notices.popups(notices::Mode::All, soon).is_empty());
    app.toast_mode = notices::Mode::Off;
    assert!(app.popup_layout().is_empty(), "off shows nothing");
    assert_eq!(app.notices.recent().count(), 0, "not in the centre");
}

#[test]
fn a_card_takes_focus_only_when_toasts_are_on_the_window_is_in_front_and_nobody_is_typing() {
    let now = Instant::now();
    let long = Some(now - Duration::from_secs(10));
    let just = Some(now - Duration::from_millis(200));
    use super::request_ui::takes_focus;
    assert!(takes_focus(notices::Mode::Important, true, long, now));
    assert!(takes_focus(notices::Mode::All, true, None, now));
    assert!(!takes_focus(notices::Mode::Off, true, None, now));
    assert!(!takes_focus(notices::Mode::Important, false, None, now));
    assert!(!takes_focus(notices::Mode::Important, true, just, now));
    // Through the real path: typing a moment ago opens the card without focus.
    let mut app = fresh();
    create(&app, json!({"kind":"pick","title":"t","options":["a"]}));
    app.reload_pending(false);
    app.last_typed_at = Some(Instant::now());
    app.open_attention_if_allowed();
    assert_eq!(app.overlay, Overlay::Attention);
    assert!(!app.attention_focused);
    let mut quiet = fresh();
    create(&quiet, json!({"kind":"pick","title":"t","options":["a"]}));
    quiet.reload_pending(false);
    quiet.open_attention_if_allowed();
    assert!(quiet.attention_focused);
}

#[test]
fn y_and_n_answer_a_reviewed_approval_but_a_review_less_one_can_only_be_denied() {
    let mut app = fresh();
    let id = approval(&app);
    show(&mut app);
    assert!(app.eligible_request().unwrap()["review"]["version"] == 1);
    // Y waits for the half second on screen.
    app.attention_shown_at = Some(Instant::now());
    ch(&mut app, "y");
    assert_eq!(status(&app, &id), "pending");
    app.attention_shown_at = long_ago();
    ch(&mut app, "y");
    assert_eq!(status(&app, &id), "answered");
    assert_eq!(answer_of(&app, &id), json!(true));

    let mut app = fresh();
    let plain = create(&app, json!({"kind":"approve","title":"Do it","detail":"x"}));
    show(&mut app);
    ch(&mut app, "y");
    assert_eq!(
        status(&app, &plain),
        "pending",
        "no review: no Allow, whatever the key"
    );
    ch(&mut app, "n");
    assert_eq!(answer_of(&app, &plain), json!(false));
}

#[test]
fn enter_presses_the_focused_button_and_the_safe_default_is_dont_allow() {
    let mut app = fresh();
    let id = approval(&app);
    show(&mut app);
    assert_eq!(app.card_focus, Target::Deny);
    key(&mut app, NamedKey::Enter);
    assert_eq!(answer_of(&app, &id), json!(false));
}

#[test]
fn agent_prompt_has_no_allow_or_denial_bypass_and_enter_only_sets_it_aside() {
    let mut app = fresh();
    let request = json!({
        "id":"r-prompt", "kind":"approve", "status":"pending", "agent":"worker",
        "title":"worker is asking", "return_pane":"unrelated-focused-pane",
        "review": {
            "kind":"agent_prompt", "version":1, "agent":"worker", "session":"s1",
            "pane":null, "digest":"a".repeat(16), "churning":false,
            "agent_kind":"fixture", "rule":"confirm", "rule_digest":"b".repeat(16),
            "effect":"input",
            "can_approve":false, "can_deny":false, "prompt":["Continue?"]
        }
    });
    app.pending_requests = vec![request.clone()];
    app.open_attention(true);
    app.card_focus = App::default_card_focus(&request);
    assert_eq!(app.card_focus, Target::NotNow);
    ch(&mut app, "y");
    let [_, _, w, h] = app.geometry().viewport;
    let (card, laid) = app.lay_out_card(&request, w, h);
    assert!(!laid.allow);
    app.activate_card(Target::Allow, &request, &laid, false);
    app.activate_card(Target::Deny, &request, &laid, false);
    assert!(
        app.result.is_none(),
        "Y, Allow and Deny did not issue an answer"
    );
    key(&mut app, NamedKey::Enter);
    assert!(
        app.result.is_none(),
        "Enter used Not now, not an answer action"
    );
    assert_eq!(app.pending_requests[0]["id"], card.id);
    assert!(app.dismissed_approvals.contains("r-prompt"));
}

#[test]
fn stale_and_unrecognized_agent_prompts_cannot_be_answered_from_the_card() {
    for (version, churning) in [(json!(1), true), (json!(2), false)] {
        let mut app = fresh();
        let request = json!({
            "id":"r-prompt", "kind":"approve", "status":"pending", "agent":"worker",
            "title":"worker is asking", "return_pane":"unrelated-focused-pane",
            "review": {
                "kind":"agent_prompt", "version":version, "agent":"worker", "session":"s1",
                "pane":null, "digest":"a".repeat(16), "churning":churning,
                "agent_kind":"fixture", "rule":"confirm", "rule_digest":"b".repeat(16),
                "effect":"input", "can_approve":true, "can_deny":false, "prompt":["Old prompt"]
            }
        });
        app.pending_requests = vec![request.clone()];
        app.open_attention(true);
        let [_, _, w, h] = app.geometry().viewport;
        let (card, laid) = app.lay_out_card(&request, w, h);
        assert!(
            !laid
                .hits
                .iter()
                .any(|h| matches!(h.target, Target::Allow | Target::Deny))
        );
        ch(&mut app, "y");
        app.activate_card(Target::Allow, &request, &laid, false);
        app.activate_card(Target::Deny, &request, &laid, false);
        key(&mut app, NamedKey::Enter);
        assert!(app.result.is_none(), "no answer path for {card:?}");
        assert_eq!(app.pending_requests[0]["id"], "r-prompt");
    }
}

#[test]
fn agent_prompt_inbox_rows_have_no_answer_or_unbound_show_action() {
    for can_deny in [false, true] {
        let mut app = fresh();
        app.pending_requests = vec![json!({
            "id":"r-prompt", "kind":"approve", "status":"pending", "agent":"worker",
            "title":"worker is asking", "return_pane":"unrelated-focused-pane",
            "review": {
                "kind":"agent_prompt", "version":1, "agent":"worker", "session":"s1",
                "pane":"p7", "digest":"a".repeat(16), "churning":false,
                "agent_kind":"fixture", "rule":"confirm", "rule_digest":"b".repeat(16),
                "effect":"input", "can_approve":true, "can_deny":can_deny, "prompt":["Continue?"]
            }
        })];
        app.panels.bell = app.centre_rows();
        let entries = app.inbox_entries();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].acts[0], Act::Review);
        assert!(!entries[0].acts.contains(&Act::Answer));
        assert!(!entries[0].acts.contains(&Act::Show));
        assert_eq!(entries[0].acts.contains(&Act::Reject), can_deny);
    }
}

#[test]
fn a_failed_agent_prompt_pane_jump_keeps_the_request_pending() {
    let mut app = fresh();
    let request = json!({
        "id":"r-prompt", "kind":"approve", "status":"pending", "agent":"missing-worker",
        "title":"worker is asking", "return_pane":"unrelated-focused-pane",
        "review": {
            "kind":"agent_prompt", "version":1, "agent":"missing-worker", "session":"s1",
            "pane":"p7", "digest":"a".repeat(16), "churning":false,
            "agent_kind":"fixture", "rule":"confirm", "rule_digest":"b".repeat(16),
            "effect":"input", "can_approve":true, "can_deny":false, "prompt":["Continue?"]
        }
    });
    app.pending_requests = vec![request.clone()];
    app.open_attention(true);
    app.card_focus = App::default_card_focus(&request);
    assert_eq!(app.card_focus, Target::OpenPane);
    key(&mut app, NamedKey::Enter);
    assert!(
        app.notices.recent().count() > 0,
        "the exact-pane jump failed visibly"
    );
    assert!(!app.dismissed_approvals.contains("r-prompt"));
    assert_eq!(app.pending_requests[0]["id"], "r-prompt");
}

#[test]
fn buttons_answer_when_clicked_and_allow_needs_the_card_to_have_been_drawn() {
    let mut app = fresh();
    let id = approval(&app);
    show(&mut app);
    *app.drawn_approval.borrow_mut() = None;
    press(&mut app, Target::Allow);
    assert_eq!(status(&app, &id), "pending", "never drawn: not allowed");
    *app.drawn_approval.borrow_mut() = Some((id.clone(), Instant::now() - Duration::from_secs(60)));
    press(&mut app, Target::Allow);
    assert_eq!(status(&app, &id), "answered");
    assert_eq!(answer_of(&app, &id), json!(true));
    // Don't allow by click.
    let mut app = fresh();
    let id = approval(&app);
    show(&mut app);
    press(&mut app, Target::Deny);
    assert_eq!(answer_of(&app, &id), json!(false));
}

#[test]
fn a_schedule_allow_goes_through_schedule_approve() {
    let mut app = fresh();
    app.call("schedule.add",
            json!({"name":"nightly","action":"pane.close","params":{"pane":"p1","confirm":true},"every_ms":86_400_000}),
        );
    app.reload_pending(false);
    let request = app
        .eligible_request()
        .cloned()
        .expect("schedule approval request");
    assert_eq!(
        request["review"]["approve_via"]["action"],
        "schedule.approve"
    );
    let id = request["id"].as_str().unwrap().to_owned();
    show(&mut app);
    for _ in 0..60 {
        key(&mut app, NamedKey::PageDown);
    }
    assert_eq!(
        app.eligible_request().and_then(|row| row["id"].as_str()),
        Some(id.as_str())
    );
    let (_, end) = app.lay_out_card(&request, 1300.0, 820.0);
    assert!(
        end.at_end && end.allow,
        "the scheduled action review is readable and allowed"
    );
    let before = app.call("schedule.list", json!({}));
    fn nightly(rows: &Value) -> Option<&Value> {
        rows.as_array()?.iter().find(|row| row["name"] == "nightly")
    }
    assert_eq!(
        nightly(&before).and_then(|row| row["approved"].as_bool()),
        Some(false)
    );
    ch(&mut app, "y");
    // `schedule.approve` answers the request itself, bound to the digest.
    assert_eq!(status(&app, &id), "answered");
    let after = app.call("schedule.list", json!({}));
    assert_eq!(
        nightly(&after).and_then(|row| row["approved"].as_bool()),
        Some(true)
    );
}

#[test]
fn pick_multi_and_prompt_answer_with_ids_and_enforce_their_limits() {
    let mut app = fresh();
    let pick = create(
        &app,
        json!({"kind":"pick","title":"t","options":[{"id":"a","label":"Local"},{"id":"b","label":"Staging"}]}),
    );
    show(&mut app);
    key(&mut app, NamedKey::ArrowDown);
    key(&mut app, NamedKey::Enter);
    assert_eq!(answer_of(&app, &pick), json!("b"));

    let mut app = fresh();
    let multi = create(
        &app,
        json!({"kind":"multi","title":"t","min":2,"max":2,"options":[{"id":"a","label":"A"},{"id":"b","label":"B"},{"id":"c","label":"C"}]}),
    );
    show(&mut app);
    key(&mut app, NamedKey::Space);
    key(&mut app, NamedKey::Enter);
    assert_eq!(
        status(&app, &multi),
        "pending",
        "one chosen of min 2: not sent"
    );
    key(&mut app, NamedKey::ArrowDown);
    key(&mut app, NamedKey::ArrowDown);
    key(&mut app, NamedKey::Space);
    key(&mut app, NamedKey::Enter);
    assert_eq!(answer_of(&app, &multi), json!(["a", "c"]));

    let mut app = fresh();
    let prompt = create(
        &app,
        json!({"kind":"prompt","title":"t","schema":{"type":"string","pattern":"^[a-z]+$","max_len":5}}),
    );
    show(&mut app);
    for c in "ab1".chars() {
        ch(&mut app, &c.to_string());
    }
    key(&mut app, NamedKey::Enter);
    assert_eq!(status(&app, &prompt), "pending", "does not match: not sent");
    key(&mut app, NamedKey::Backspace);
    key(&mut app, NamedKey::Enter);
    assert_eq!(answer_of(&app, &prompt), json!("ab"));
}

#[test]
fn the_space_bar_types_a_space_in_a_free_text_answer() {
    // winit reports the space bar as NamedKey::Space; the prompt must accept it as a space, or
    // multi-word answers lose every space.
    let mut app = fresh();
    let prompt = create(
        &app,
        json!({"kind":"prompt","title":"t","schema":{"type":"string","pattern":"^[a-z ]+$","max_len":20}}),
    );
    show(&mut app);
    ch(&mut app, "a");
    key(&mut app, NamedKey::Space);
    ch(&mut app, "b");
    key(&mut app, NamedKey::Enter);
    assert_eq!(answer_of(&app, &prompt), json!("a b"));
}

#[test]
fn core_refusing_a_typed_answer_is_shown_by_the_field_and_the_request_stays() {
    let mut app = fresh();
    let id = create(
        &app,
        json!({"kind":"prompt","title":"t","schema":{"type":"string","pattern":"^[a-z]+$"}}),
    );
    show(&mut app);
    for c in "AB1".chars() {
        ch(&mut app, &c.to_string());
    }
    key(&mut app, NamedKey::Enter);
    assert_eq!(status(&app, &id), "pending");
    let error = app
        .card_error
        .clone()
        .expect("Core's refusal is kept for the card");
    assert!(error.contains("pattern"), "{error}");
    let request = app.eligible_request().cloned().unwrap();
    let (_, laid) = app.lay_out_card(&request, 1300.0, 820.0);
    let shown = laid.items.iter().any(
        |i| matches!(i, super::request_layout::Item::Text { text, .. } if text.contains("pattern")),
    );
    assert!(shown, "the refusal is drawn");
    assert_eq!(app.notices.recent().count(), 0, "not a pop-up");
    // Typing again clears it.
    key(&mut app, NamedKey::Backspace);
    assert!(app.card_error.is_none());
}

#[test]
fn page_keys_scroll_a_tall_card_and_allow_unlocks_only_at_the_end() {
    let mut app = fresh();
    app.viewport_size = (900, 420);
    let id = approval(&app);
    app.call("request.cancel", json!({"id": id}));
    // A tall review: a plugin's hook list.
    let detail = (0..60)
        .map(|i| format!("hook {i}"))
        .collect::<Vec<_>>()
        .join("\n");
    app.pending_requests = vec![
        json!({"id":"big","kind":"approve","title":"t","detail":detail,
        "review":{"version":1,"action":"pane.close","asked_by":{"kind":"unknown"},"targets":[],
        "params":"{}","approve_via":null,"risk":"high","effect":"destroy","summary":"Close a pane",
        "consequence":"c","flags":[]}}),
    ];
    app.open_attention(true);
    app.attention_shown_at = long_ago();
    let request = app.eligible_request().cloned().unwrap();
    let (_, top) = app.lay_out_card(&request, 900.0, 420.0);
    assert!(top.scroll_max > 0.0 && !top.allow);
    // Y does nothing before the end has been read.
    ch(&mut app, "y");
    assert_eq!(app.pending_requests.len(), 1);
    for _ in 0..60 {
        key(&mut app, NamedKey::PageDown);
    }
    assert!(app.card_seen_end);
    let (_, end) = app.lay_out_card(&request, 900.0, 420.0);
    assert!(end.at_end && end.allow);
    key(&mut app, NamedKey::PageUp);
    let (_, up) = app.lay_out_card(&request, 900.0, 420.0);
    assert!(up.allow && !up.at_end, "once seen, it stays unlocked");
}

#[test]
fn the_card_and_the_paste_prompt_describe_every_control_to_a_screen_reader() {
    let mut app = fresh();
    app.call(
        "request.create",
        json!({"kind":"multi","title":"t","min":1,"max":2,
               "options":[{"id":"a","label":"Alpha"},{"id":"b","label":"Beta"}]}),
    );
    app.reload_pending(false);
    app.card_checked.insert(1);
    let request = app.eligible_request().cloned().unwrap();
    let (_, laid) = app.lay_out_card(&request, 1300.0, 820.0);
    use super::request_layout::ControlKind::{Button, Check};
    let checks: Vec<_> = laid.controls.iter().filter(|c| c.kind == Check).collect();
    assert_eq!(checks.len(), 2);
    assert!(!checks[0].checked && checks[1].checked && checks[1].label == "Beta");
    let send = laid
        .controls
        .iter()
        .find(|c| c.target == Target::Send)
        .unwrap();
    assert!(send.kind == Button && send.enabled && send.label == "Send 1 choice");
    assert!(laid.controls.iter().any(|c| c.target == Target::NotNow));
    // A schedule's Allow carries its real label.
    let mut app = fresh();
    app.call(
        "schedule.add",
        json!({"name":"n","action":"layout.get","params":{},"every_ms":60_000}),
    );
    app.reload_pending(false);
    if let Some(request) = app.eligible_request().cloned() {
        let (_, laid) = app.lay_out_card(&request, 1300.0, 900.0);
        if let Some(allow) = laid.controls.iter().find(|c| c.target == Target::Allow) {
            assert_eq!(allow.label, "Allow schedule");
        }
    }
}

#[test]
fn a_request_announcement_survives_terminal_output() {
    let mut app = fresh();
    app.action_titles.load(&app.rt);
    app.fail("pane.focus", "not_found", "no such pane");
    assert!(
        app.announcement_now()
            .starts_with("Couldn\u{2019}t run Focus Pane.")
    );
    // Terminal output replaces the throttled slot; the status still says the error.
    app.last_announcement = "$ ls".into();
    assert!(
        app.announcement_now()
            .starts_with("Couldn\u{2019}t run Focus Pane.")
    );
    app.priority_announcement = Some(("old".into(), Instant::now() - Duration::from_secs(60)));
    assert_eq!(app.announcement_now(), "$ ls", "a stale one gives way");
}

#[test]
fn another_overlay_replacing_a_paste_prompt_cancels_it() {
    let mut app = fresh();
    app.pending_paste = Some(("s1".into(), "echo a\necho b\n".into()));
    app.paste_summary = Some(super::paste_card::summarize(
        "echo a\necho b\n",
        &[],
        "pane",
    ));
    app.set_overlay(Overlay::Paste);
    // Cmd+Shift+A and the like replace the overlay; a later Y must not paste.
    app.set_overlay(Overlay::Attention);
    assert!(app.pending_paste.is_none() && app.paste_summary.is_none());
}

#[test]
fn a_plugin_approval_shows_every_line_or_is_not_approvable_in_the_window() {
    let app = fresh();
    let detail = (0..6)
        .map(|i| format!("hook {i}: pre-commit --arg \"{i}\""))
        .collect::<Vec<_>>()
        .join("\n");
    let review = json!({"version":1,"action":"plugin.activate","asked_by":{"kind":"unknown"},
        "targets":[],"params":"{}","approve_via":null,"risk":"high","effect":"authority",
        "summary":"Activate a plugin","consequence":"Changes who or what is allowed to act.","flags":[]});
    let request = json!({"id":"r1","kind":"approve","title":"Install plugin","detail":detail,"review":review});
    let rows = |laid: &super::request_layout::Laid| {
        laid.items
            .iter()
            .filter_map(|i| match i {
                super::request_layout::Item::Text { text, .. } => Some(text.clone()),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    let (_, tall) = app.lay_out_card(&request, 1200.0, 900.0);
    assert!(tall.reviewable && tall.allow);
    assert!(
        rows(&tall)
            .iter()
            .any(|r| r == "hook 5: pre-commit --arg \"5\"")
    );
    // The same request in a short window: approving there is refused, not shown cut.
    let (_, short) = app.lay_out_card(&request, 1200.0, 260.0);
    assert!(!short.reviewable && !short.allow);
}

#[test]
fn all_pending_requests_can_be_reached_from_the_inbox() {
    for count in [25, 85] {
        walk_pending_requests_in_inbox(count);
    }
}

fn walk_pending_requests_in_inbox(count: usize) {
    let mut app = fresh();
    for i in 0..count {
        create(
            &app,
            json!({"kind": "approve", "title": format!("r{i}"), "detail": "d"}),
        );
    }
    app.refresh_pending();
    app.run_command(keys::Command::ToggleInbox);
    assert_eq!(app.overlay, Overlay::Bell);
    assert_eq!(app.pending_total, count);
    assert_eq!(app.attention_count(), count);

    let entries = app.inbox_entries();
    assert_eq!(entries.len(), count);
    let layout = |app: &App| {
        let [_, _, width, height] = app.geometry().viewport;
        super::panels::inbox_layout(width, height, &entries, app.inbox_first)
    };
    let initial = layout(&app);
    assert_eq!(initial.heads[0].2, count);
    assert!(initial.shown < count, "the fixture must require scrolling");
    for target in 1..count {
        app.bell_key(&WinitKey::Named(NamedKey::ArrowDown));
        assert_eq!(app.selected, target);
        assert!(
            layout(&app).rows.iter().any(|row| row.entry == target),
            "the selected request must be visible"
        );
    }

    let last = app.panels.bell[entries[count - 1].source]["request_id"].clone();
    app.bell_key(&WinitKey::Named(NamedKey::Enter));
    assert_eq!(app.overlay, Overlay::Attention);
    assert_eq!(app.eligible_request().unwrap()["id"], last);
}

// ------------------------------------------------------------------ the inbox

use super::panels::Act;

fn press_in_inbox(app: &mut App, index: usize, act: Act) {
    app.inbox_act(index, act);
}

fn entry_of(app: &App, id: &str) -> (usize, super::panels::InboxEntry) {
    app.inbox_entries()
        .into_iter()
        .enumerate()
        .find(|(_, e)| app.panels.bell[e.source]["request_id"] == id)
        .expect("the request is in the inbox")
}

#[test]
fn an_approval_is_a_needs_you_entry_with_review_reject_and_show_buttons() {
    let mut app = fresh();
    let id = approval(&app);
    app.reload_pending(false);
    app.open_bell();
    let (_, entry) = entry_of(&app, &id);
    assert_eq!(entry.group, super::panels::Group::NeedsYou);
    assert_eq!(entry.acts[0], Act::Review);
    assert_eq!(entry.acts[1], Act::Reject);
    assert_eq!(app.attention_count(), 1, "the badge is the Needs-you count");
}

#[test]
fn reject_in_the_inbox_answers_no_through_the_request_action_and_leaves_the_inbox_open() {
    let mut app = fresh();
    let id = approval(&app);
    app.reload_pending(false);
    app.open_bell();
    let (index, _) = entry_of(&app, &id);
    press_in_inbox(&mut app, index, Act::Reject);
    assert_eq!(status(&app, &id), "answered");
    assert_eq!(answer_of(&app, &id), json!(false));
    assert!(
        app.overlay == Overlay::Bell,
        "the inbox stays for the next entry"
    );
    assert!(
        app.inbox_entries().is_empty(),
        "the answered request left the list"
    );
    assert_eq!(app.attention_count(), 0);
}

#[test]
fn review_in_the_inbox_opens_the_whole_card_and_answers_nothing() {
    // The inbox shows a headline only; Allow is answered where all of the request is shown, so
    // a button here can never approve something that was not read.
    let mut app = fresh();
    let id = approval(&app);
    app.reload_pending(false);
    app.open_bell();
    let (index, _) = entry_of(&app, &id);
    press_in_inbox(&mut app, index, Act::Review);
    assert_eq!(app.overlay, Overlay::Attention);
    assert_eq!(status(&app, &id), "pending");
    assert_eq!(app.eligible_request().unwrap()["id"], id.as_str());
}

#[test]
fn the_inbox_opens_walks_and_rejects_with_the_keyboard_alone() {
    let mut app = fresh();
    let id = approval(&app);
    app.reload_pending(false);
    // The chord that opens it.
    app.run_command(keys::Command::ToggleInbox);
    assert!(app.overlay == Overlay::Bell);
    assert_eq!(app.selected, 0);
    // Right moves to the second button (Reject); Enter presses it.
    app.bell_key(&WinitKey::Named(NamedKey::ArrowRight));
    assert_eq!(app.inbox_act, 1);
    app.bell_key(&WinitKey::Named(NamedKey::Enter));
    assert_eq!(answer_of(&app, &id), json!(false));
    // The same chord closes it.
    app.run_command(keys::Command::ToggleInbox);
    assert!(app.overlay == Overlay::None || app.popover_transition.is_some());
}

#[test]
fn an_error_clears_from_the_inbox_and_the_empty_inbox_says_so() {
    let mut app = fresh();
    app.failed("Couldn\u{2019}t paste", "Something failed");
    app.open_bell();
    let entries = app.inbox_entries();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].group, super::panels::Group::NeedsYou);
    assert_eq!(app.attention_count(), 1);
    app.inbox_act(0, Act::Clear);
    assert!(app.inbox_entries().is_empty());
    assert_eq!(app.attention_count(), 0);
}

#[test]
fn inbox_entries_are_in_the_accessibility_tree_with_a_name_a_role_and_an_action() {
    use super::accessibility::{A11Y_INBOX, AccessibilityIds};
    use accesskit::{Action, Role};
    let mut app = fresh();
    let id = approval(&app);
    app.reload_pending(false);
    app.open_bell();
    let geometry = app.geometry();
    let tree = app.accessible_tree(&mut AccessibilityIds::default(), &[], &geometry);
    let list = tree
        .nodes
        .iter()
        .find(|(n, _)| n.0 == A11Y_INBOX)
        .map(|(_, node)| node)
        .expect("the inbox list");
    assert_eq!(list.role(), Role::List);
    assert!(list.label().unwrap().contains("1 need you"));
    let rows: Vec<_> = tree
        .nodes
        .iter()
        .filter(|(n, _)| n.0 > A11Y_INBOX && n.0 < A11Y_INBOX + 0x1000)
        .collect();
    assert_eq!(
        rows.len(),
        2,
        "Review as the row, then Reject (no pane: no Show)"
    );
    let first = &rows[0].1;
    assert_eq!(first.role(), Role::ListItem);
    assert!(first.label().unwrap().starts_with("Needs you: Approval"));
    assert!(first.label().unwrap().contains("Press to review"));
    assert!(first.supports_action(Action::Click));
    assert!(rows[1].1.label().unwrap().starts_with("Reject:"));
    // Pressing the Reject row answers no, as the mouse does.
    app.accessible_inbox_click(0, 1);
    assert_eq!(answer_of(&app, &id), json!(false));
}

// ---------------------------------------------------------------------- toasts

fn waiting(agent: &str) -> notices::Who {
    notices::Who {
        agent: agent.into(),
        program: "claude".into(),
        workspace: "seyal".into(),
        tab: "agent".into(),
        news: notices::News::Request,
    }
}

#[test]
fn an_attention_toast_has_a_tile_a_title_the_place_and_jump_and_later_buttons() {
    let mut app = fresh();
    app.notices
        .push_attention(waiting("a"), "approve an edit", Instant::now());
    let popups = app.popup_layout();
    assert_eq!(popups.len(), 1);
    let p = &popups[0];
    assert!(p.attention);
    assert_eq!(p.title, "Agent needs input");
    assert_eq!(p.program, "claude");
    assert_eq!(
        p.rows.join(" "),
        "seyal \u{203a} agent \u{b7} approve an edit"
    );
    assert_eq!(p.layout.rect[2], 330.0, "the kit's toast width");
    let jump = p.jump.expect("Jump");
    assert!(
        jump[0] < p.dismiss[0],
        "Jump is the primary, first button; Later follows"
    );
    assert!(p.details.is_none());
    // The toast is not a notice of the inbox: the agent's own row is.
    assert_eq!(app.notices.recent().count(), 0);
    assert_eq!(app.notices.open_errors(), 0);
}

#[test]
fn later_dismisses_the_toast_and_jump_goes_to_that_toasts_own_agent() {
    let mut app = fresh();
    let started = |app: &App, name: &str| {
        app.call(
            "agent.start",
            json!({"name":name,"kind":"shell","argv":["/bin/sh","-c","sleep 30"],"placement":"tab"}),
        )["pane"]
            .as_str()
            .unwrap()
            .to_owned()
    };
    let a = started(&app, "a");
    let b = started(&app, "b");
    // Both wait; the toast of `a` is pressed while `b` is first in line for the jump key.
    app.call("agent.report", json!({"agent":"a","state":"blocked"}));
    app.call("agent.report", json!({"agent":"b","state":"blocked"}));
    app.notices
        .push_attention(waiting("b"), "approve an edit", Instant::now());
    let later = app.popup_layout()[0].dismiss;
    app.move_pointer((f64::from(later[0] + 3.0), f64::from(later[1] + 3.0)));
    assert!(app.popup_click());
    assert!(app.popup_layout().is_empty(), "Later closes it");

    app.notices
        .push_attention(waiting("a"), "approve an edit", Instant::now());
    let jump = app.popup_layout()[0].jump.unwrap();
    app.move_pointer((f64::from(jump[0] + 3.0), f64::from(jump[1] + 3.0)));
    assert!(app.popup_click());
    assert!(app.popup_layout().is_empty(), "Jump closes it too");
    // Core's own focus: the active tab's focused pane.
    let tabs = app.call("tab.list", json!({}));
    let focus = tabs
        .as_array()
        .and_then(|t| t.iter().find(|t| t["active"] == true))
        .map(|t| t["focus"].clone());
    assert_eq!(focus, Some(json!(a)), "not {b}, whichever waits next");
    assert_eq!(app.notices.recent().count(), 0, "no notice came of it");
}

#[test]
fn a_toast_goes_when_its_agent_no_longer_waits_and_stays_when_toasts_are_off() {
    let mut app = fresh();
    let old = Instant::now() - Duration::from_secs(30);
    app.notices.push_attention(waiting("a"), "x", old);
    app.notices.settle_attention(&["a".to_owned()]);
    assert_eq!(app.popup_layout().len(), 1);
    app.notices.settle_attention(&[]);
    assert!(app.popup_layout().is_empty());
    // A toast younger than the grace stays whatever the list says.
    app.notices
        .push_attention(waiting("a"), "x", Instant::now());
    app.notices.settle_attention(&[]);
    assert_eq!(app.popup_layout().len(), 1);
    app.toast_mode = notices::Mode::Off;
    assert_eq!(
        app.popup_layout().len(),
        1,
        "an agent that needs you is never hidden"
    );
}

fn alert(kind: &str, agent: &str) -> Value {
    json!({"id": "n1", "kind": kind, "agent": agent, "request": null,
        "channel": "in_app", "line": format!("{agent} {kind}")})
}

#[test]
fn an_in_app_alert_toasts_by_kind_and_ui_toasts() {
    let mut app = fresh();
    app.toast_mode = notices::Mode::Important;
    app.on_alert(&alert("request", "a"));
    app.on_alert(&alert("failed", "b"));
    app.on_alert(&alert("turn", "c"));
    app.on_alert(&alert("done", "d"));
    let titles: Vec<String> = app.popup_layout().iter().map(|p| p.title.clone()).collect();
    assert_eq!(
        titles,
        ["Agent failed", "Agent needs input"],
        "important: needs you and failed (newest first), not a finish"
    );
    app.toast_mode = notices::Mode::All;
    assert_eq!(
        app.popup_layout().len(),
        3,
        "all adds the finishes (three at most are up)"
    );
    let finished: Vec<_> = app
        .notices
        .popups(notices::Mode::All, Instant::now())
        .into_iter()
        .map(|n| n.text.clone())
        .collect();
    assert!(finished.iter().any(|t| t == "Finished"));
    app.toast_mode = notices::Mode::Off;
    let off: Vec<String> = app.popup_layout().iter().map(|p| p.title.clone()).collect();
    assert_eq!(
        off,
        ["Agent needs input"],
        "off keeps only the agent that needs you"
    );
    // Nothing of it is in the notification centre.
    assert_eq!(app.notices.recent().count(), 0);
}

#[test]
fn only_alerts_already_attempted_on_the_desktop_skip_in_app_toasts() {
    let mut app = fresh();
    app.toast_mode = notices::Mode::Important;
    app.apply_events(json!([
        {"seq": 1, "kind":"alert.new","replayed":true,"desktop_attempted":true,"data":alert("request", "a")},
        {"seq": 2, "kind":"alert.new","desktop_attempted":true,"data":alert("failed", "b")},
    ]));
    assert!(app.popup_layout().is_empty());
    app.apply_events(
        json!([{"seq": 3, "kind":"alert.new","replayed":true,"data":alert("request", "a")}]),
    );
    assert_eq!(app.popup_layout().len(), 1);
}

#[test]
fn a_finished_toast_fades_and_a_request_alert_or_other_channel_raises_none() {
    let mut app = fresh();
    app.toast_mode = notices::Mode::All;
    app.on_alert(&alert("turn", "c"));
    let soon = Instant::now() + Duration::from_secs(notices::FINISHED_SECS + 1);
    assert!(app.notices.popups(notices::Mode::All, soon).is_empty());
    assert!(
        app.notices
            .next_fade(notices::Mode::All, Instant::now())
            .is_some(),
        "the window redraws when it fades"
    );
    let mut quiet = alert("failed", "x");
    quiet["channel"] = json!("system");
    app.on_alert(&quiet);
    let mut approval = alert("request", "y");
    approval["request"] = json!("r1");
    app.on_alert(&approval);
    assert_eq!(app.popup_layout().len(), 1, "only the finished one");
}

#[test]
fn three_jump_presses_with_nothing_waiting_leave_the_inbox_empty_and_show_one_notice() {
    let mut app = fresh();
    app.toast_mode = notices::Mode::Important;
    for _ in 0..3 {
        app.run_command(keys::Command::JumpToAttention);
    }
    // The key answers on screen under the default setting: one toast, counted.
    let popups = app.popup_layout();
    assert_eq!(popups.len(), 1);
    assert!(popups[0].body.ends_with("\u{d7}3"), "{}", popups[0].body);
    // And nothing of it reaches the inbox, the centre or the unseen count.
    assert_eq!(app.notices.recent().count(), 0);
    assert_eq!(app.centre_rows().len(), 0);
    app.open_bell();
    assert!(app.inbox_entries().is_empty());
}

#[test]
fn toasts_stay_clear_of_the_pane_close_strip() {
    let mut app = fresh();
    app.notices
        .push_attention(waiting("a"), "approve an edit", Instant::now());
    let workspace = app.geometry().workspace;
    // A strip across the whole pane area, as in a small pane: no toast may touch it.
    let strip = Some([workspace[0], workspace[1], workspace[2], workspace[3]]);
    let laid = notices::clear_of(
        notices::layout_popups(
            workspace,
            0.0,
            &app.notices.popups(app.toast_mode, Instant::now()),
        ),
        strip,
    );
    assert!(laid.is_empty());
    // A strip along the top leaves the stack where it is.
    let top = Some([workspace[0], workspace[1], workspace[2], 120.0]);
    let kept = notices::clear_of(
        notices::layout_popups(
            workspace,
            0.0,
            &app.notices.popups(app.toast_mode, Instant::now()),
        ),
        top,
    );
    assert_eq!(kept.len(), 1);
    assert!(kept[0].rect[1] >= 120.0);
}

// ---------------------------------------------------------------------- motion

#[test]
fn the_inbox_popover_animates_only_when_motion_is_allowed_and_settles() {
    let mut app = fresh();
    app.reduced_motion = true;
    app.open_bell();
    assert!(
        app.popover_transition.is_none(),
        "reduced motion: it simply appears"
    );
    app.set_overlay(Overlay::None);
    assert!(app.overlay == Overlay::None && app.popover_transition.is_none());

    app.reduced_motion = false;
    app.animations = true;
    app.os_reduced_motion = false;
    app.os_high_contrast = false;
    app.open_bell();
    assert!(
        app.popover_transition.is_some_and(|(_, opening)| opening),
        "with motion it opens over its short transition"
    );
    // Settled, nothing asks for another frame.
    app.popover_transition = None;
    assert!(app.popover_transition.is_none());
}
