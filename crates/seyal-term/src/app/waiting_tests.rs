//! Window tests for the messages waiting for an agent (D13): with a real Core and real agents
//! (two messages, edit, remove and undo, Send Now, an agent that fails, asks or ended, a pane
//! without room, a window that restarts) and with injected data (placement over recorded
//! prompts and small screens).

use super::ui_tests::{serve_for_window_tests, window_on};
use super::waiting::{self, Button, Msg, Queue, Why};
use super::waiting_draw::{Content, Extra};
use super::*;
use seyal_core::runtime::Runtime;

fn settle(app: &mut App) {
    let geometry = app.geometry();
    app.settle_waiting(&geometry);
}

fn frame(app: &mut App) {
    app.force_dirty = true;
    app.sync();
}

/// A claude-kind agent in its own tab that is busy (or asks, or failed) as `state` says.
fn start(app: &mut App, name: &str, script: &str, state: &str) -> String {
    app.rt
        .call(
            "agent.start",
            json!({"name": name, "kind": "claude", "placement": "tab", "argv": ["/bin/sh", "-c", script]}),
        )
        .unwrap();
    app.rt
        .call("agent.report", json!({"agent": name, "state": state}))
        .unwrap();
    app.call("agent.focus", json!({"agent": name}));
    app.refresh_layout();
    app.refresh_panels();
    app.refresh_agent_status();
    frame(app);
    app.waiting_pane_of(name)
        .expect("the agent's pane is shown")
}

const BUSY: &str = "printf 'thinking (esc to interrupt)\\n'; sleep 60";
/// Fills the screen to its last line, so no free rows are left.
const FULL: &str = "seq 1 200; sleep 60";

/// Queues through Core, as a CLI or an agent would, and tells the window the way Core's
/// `agent.queue_changed` event does.
fn queue(app: &mut App, name: &str, text: &str) -> u64 {
    app.waiting_events(&json!([{"kind": "agent.queue_changed", "data": {"agent": name}}]));
    app.rt
        .call("agent.queue_reply", json!({"agent": name, "text": text}))
        .unwrap()["id"]
        .as_u64()
        .unwrap()
}

fn core_list(app: &App, name: &str) -> Value {
    app.rt
        .call("agent.queue_messages", json!({"agent": name}))
        .unwrap()
}

fn texts(app: &App, pane: &str) -> Vec<String> {
    app.waiting_queue(pane)
        .map(|(_, q)| q.items.iter().map(|m| m.text.clone()).collect())
        .unwrap_or_default()
}

fn wait_until(app: &mut App, what: &str, mut done: impl FnMut(&mut App) -> bool) {
    let end = Instant::now() + Duration::from_secs(15);
    while Instant::now() < end {
        settle(app);
        frame(app);
        if done(app) {
            return;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    panic!(
        "never saw {what}: lists {:?} known {:?} asking {:?} stale {:?} views {:?}",
        app.waiting.lists,
        app.waiting.known,
        app.waiting.asking,
        app.waiting.stale,
        app.views.iter().map(|v| v.pane.clone()).collect::<Vec<_>>()
    );
}

fn window() -> (App, std::path::PathBuf) {
    let sock = serve_for_window_tests(Runtime::new());
    (window_on(&sock), sock)
}

#[test]
fn two_messages_are_a_strip_that_covers_no_text_and_no_typing() {
    let (mut app, _) = window();
    let pane = start(&mut app, "strip", BUSY, "working");
    queue(&mut app, "strip", "Fix this, and keep the 409 for refunded");
    queue(&mut app, "strip", "Then run all tests once more");
    // The strip needs the agent's screen, which reaches the window a moment after the messages.
    wait_until(&mut app, "both messages in a strip", |a| {
        texts(a, &pane).len() == 2
            && a.waiting
                .placed
                .get(&pane)
                .is_some_and(|place| place.strip.is_some())
    });
    let place = app.waiting.placed.get(&pane).cloned().expect("placed");
    let rect = place
        .strip
        .expect("a busy agent with a blank screen has room");
    let (screen, _) = app
        .rt
        .screen(&app.views.iter().find(|v| v.pane == pane).unwrap().session)
        .unwrap();
    let view = app.views.iter().find(|v| v.pane == pane).unwrap().clone();
    let geo = app.geometry().view(&view);
    let ch = app.cell.1 / app.scale;
    let first = ((rect[1] - geo.content[1]) / ch).floor().max(0.0) as usize;
    let last = (((rect[1] + rect[3] - geo.content[1]) / ch).ceil() as usize).min(screen.rows.len());
    for row in first..last {
        assert!(
            screen.rows[row].iter().all(|c| c.text.trim().is_empty()),
            "text under the strip at row {row}"
        );
        assert_ne!(
            screen.cursor.map(|c| usize::from(c.y)),
            Some(row),
            "the typing line"
        );
    }
    assert_eq!(app.waiting.placed[&pane].count, 2);
    // Drawing makes no call of its own to Core.
    super::waiting::OWN_CALLS.with(|n| n.set(0));
    for _ in 0..5 {
        frame(&mut app);
    }
    assert_eq!(super::waiting::OWN_CALLS.with(std::cell::Cell::get), 0);
}

#[test]
fn a_window_that_restarts_shows_the_same_messages_again() {
    let (mut app, sock) = window();
    let pane = start(&mut app, "again", BUSY, "working");
    queue(&mut app, "again", "first");
    queue(&mut app, "again", "second");
    drop(app);
    let mut app = window_on(&sock);
    app.call("agent.focus", json!({"agent": "again"}));
    app.refresh_layout();
    app.refresh_panels();
    app.refresh_agent_status();
    let pane2 = app.waiting_pane_of("again").expect("pane");
    let _ = pane;
    wait_until(&mut app, "the messages", |a| texts(a, &pane2).len() == 2);
    assert_eq!(texts(&app, &pane2), ["first", "second"]);
}

#[test]
fn edit_saves_on_return_and_a_message_sent_meanwhile_refuses_the_edit() {
    let (mut app, _) = window();
    let pane = start(&mut app, "edit", BUSY, "working");
    let one = queue(&mut app, "edit", "old words");
    let two = queue(&mut app, "edit", "other");
    wait_until(&mut app, "both", |a| texts(a, &pane).len() == 2);
    app.waiting_act(&pane, 0, Button::Edit);
    assert_eq!(app.overlay, Overlay::Palette);
    let mut form = app.form.clone().expect("the shared text field is open");
    assert_eq!(form.fields[0].text, "old words");
    // Esc leaves it as it was.
    app.form = None;
    app.set_overlay(Overlay::None);
    assert_eq!(core_list(&app, "edit")["items"][0]["text"], "old words");
    // Return saves.
    app.waiting_act(&pane, 0, Button::Edit);
    form = app.form.clone().unwrap();
    form.fields[0].text = "new words".into();
    app.waiting_edit_run(form);
    assert!(app.form.is_none());
    assert_eq!(core_list(&app, "edit")["items"][0]["text"], "new words");
    // Sent (here: taken away) while it was being edited: the edit is refused and says so.
    app.waiting_act(&pane, 1, Button::Edit);
    let mut form = app.form.clone().unwrap();
    app.rt
        .call("agent.queue_remove", json!({"agent": "edit", "id": two}))
        .unwrap();
    form.fields[0].text = "too late".into();
    app.form = Some(form.clone());
    app.waiting_edit_run(form);
    let error = app.form.as_ref().unwrap().fields[0].error.clone().unwrap();
    assert!(error.contains("nothing was changed"), "{error}");
    assert_eq!(core_list(&app, "edit")["items"][1]["text"], "other");
    let _ = one;
}

#[test]
fn remove_shows_a_notice_with_undo_and_undo_puts_it_back() {
    let (mut app, _) = window();
    let pane = start(&mut app, "rm", BUSY, "working");
    queue(&mut app, "rm", "keep me");
    queue(&mut app, "rm", "remove me");
    wait_until(&mut app, "both", |a| texts(a, &pane).len() == 2);
    app.waiting_act(&pane, 1, Button::Remove);
    assert_eq!(texts(&app, &pane), ["keep me"]);
    assert!(app.waiting.undo.is_some());
    assert!(matches!(
        super::waiting_draw::content(&app, &pane).unwrap().extra,
        Some(Extra::Undo)
    ));
    assert_eq!(core_list(&app, "rm")["items"][1]["status"], "removed");
    app.waiting_undo();
    wait_until(&mut app, "both again", |a| texts(a, &pane).len() == 2);
    assert_eq!(texts(&app, &pane), ["keep me", "remove me"]);
    assert!(app.waiting.undo.is_none());
}

#[test]
fn an_agent_that_asks_keeps_the_messages_says_why_and_nothing_is_typed_into_it() {
    let (mut app, _) = window();
    let pane = start(&mut app, "asks", BUSY, "blocked");
    queue(&mut app, "asks", "sneak in");
    wait_until(&mut app, "the message", |a| texts(a, &pane).len() == 1);
    let (_, queue) = app.waiting_queue(&pane).unwrap();
    assert_eq!(queue.why, Why::Asks);
    assert!(Why::Asks.title().contains("asks you a question"));
    assert!(
        Why::Asks.refuses().is_some(),
        "Send Now is dimmed with a reason"
    );
    // Send Now is refused by Core, and the window shows the refusal.
    app.waiting_act(&pane, 0, Button::SendNow);
    assert!(
        app.waiting
            .sending
            .iter()
            .any(|(a, _, id)| a == "asks" && *id == 1),
        "the row says Sending"
    );
    app.waiting_act(&pane, 0, Button::SendNow);
    wait_until(&mut app, "Core's refusal", |a| a.waiting.note.is_some());
    assert!(app.waiting.sending.is_empty());
    let (_, note) = app.waiting.note.clone().expect("the refusal is shown");
    assert!(!note.is_empty());
    assert_eq!(texts(&app, &pane), ["sneak in"]);
    assert_eq!(core_list(&app, "asks")["items"][0]["status"], "queued");
    let read = app
        .rt
        .call("agent.read", json!({"agent": "asks", "redact": false}))
        .unwrap();
    assert!(!read["text"].as_str().unwrap_or("").contains("sneak in"));
}

#[test]
fn an_agent_that_failed_keeps_its_messages_and_says_so() {
    let (mut app, _) = window();
    let pane = start(&mut app, "fails", BUSY, "working");
    queue(&mut app, "fails", "after the failure");
    app.rt
        .call("agent.report", json!({"agent": "fails", "state": "failed"}))
        .unwrap();
    app.waiting.stale.insert("fails".into());
    wait_until(&mut app, "the failed state", |a| {
        a.waiting_queue(&pane)
            .is_some_and(|(_, q)| q.why == Why::Failed)
    });
    assert_eq!(texts(&app, &pane), ["after the failure"]);
    assert!(Why::Failed.title().contains("failed"));
    assert!(Why::Failed.refuses().is_some());
}

#[test]
fn a_pane_without_room_shows_a_count_that_opens_the_same_list() {
    let (mut app, _) = window();
    let pane = start(&mut app, "full", FULL, "working");
    queue(&mut app, "full", "one");
    queue(&mut app, "full", "two");
    queue(&mut app, "full", "three");
    // The screen is full of text to its last line: no free rows.
    wait_until(&mut app, "text at the bottom", |a| {
        let session = a
            .views
            .iter()
            .find(|v| v.pane == pane)
            .unwrap()
            .session
            .clone();
        a.rt.screen(&session).is_some_and(|(s, _)| {
            s.rows
                .get(s.rows.len().saturating_sub(2))
                .is_some_and(|r| r.iter().any(|c| !c.text.trim().is_empty()))
                && texts(a, &pane).len() == 3
        })
    });
    // The text may have come after the last frame was placed: the next one sees it.
    frame(&mut app);
    let place = app.waiting.placed.get(&pane).cloned().unwrap();
    assert!(place.strip.is_none(), "no strip over text");
    // The count opens the list, whose buttons act.
    let centre = |r: Rect| [r[0] + r[2] / 2.0, r[1] + r[3] / 2.0];
    let at = centre(place.chip.expect("a count in the header"));
    app.pointer = (f64::from(at[0] * app.scale), f64::from(at[1] * app.scale));
    assert!(app.waiting_press());
    assert!(app.waiting.popover.is_some());
    frame(&mut app);
    // Keys: Down, Right to Send Now, Left back to Edit, Backspace removes.
    assert!(app.waiting_key(&WinitKey::Named(NamedKey::ArrowDown), false));
    assert_eq!(app.waiting.popover.as_ref().unwrap().row, 1);
    assert!(app.waiting_key(&WinitKey::Named(NamedKey::Backspace), false));
    assert_eq!(texts(&app, &pane), ["one", "three"]);
    assert!(app.waiting.undo.is_some());
    assert!(app.waiting_key(&WinitKey::Named(NamedKey::Escape), false));
    assert!(app.waiting.popover.is_none());
}

#[test]
fn the_palette_command_opens_the_list_of_the_focused_agent_and_the_tree_has_real_buttons() {
    use accesskit::{Action, NodeId, Role};
    let (mut app, _) = window();
    let pane = start(&mut app, "tree", BUSY, "working");
    queue(&mut app, "tree", "alpha");
    queue(&mut app, "tree", "beta");
    wait_until(&mut app, "both", |a| texts(a, &pane).len() == 2);
    assert!(
        app.palette_extras()
            .iter()
            .any(|r| r["name"] == "Waiting Messages\u{2026}")
    );
    app.start_palette_action(
        "Waiting Messages\u{2026}".into(),
        &json!({"name": "Waiting Messages\u{2026}"}),
        false,
    );
    assert!(app.waiting.popover.is_some());
    app.waiting.popover = None;
    frame(&mut app);
    let geometry = app.geometry();
    let update = app.accessible_tree(&mut Default::default(), &[], &geometry);
    let base = super::waiting_a11y::A11Y_WAITING;
    let node = |id: u64| {
        update
            .nodes
            .iter()
            .find(|(n, _)| *n == NodeId(id))
            .map(|(_, n)| n.clone())
    };
    for offset in [1, 8, 9, 10, 11, 12, 13] {
        let node = node(base + offset).unwrap_or_else(|| panic!("node {offset}"));
        assert_eq!(node.role(), Role::Button);
        assert!(node.supports_action(Action::Click));
    }
    assert!(
        node(base + 8)
            .unwrap()
            .label()
            .unwrap()
            .starts_with("Edit message 1: alpha")
    );
    // Remove message 2 through its node.
    assert!(app.waiting_a11y_click(NodeId(base + 13)));
    assert_eq!(texts(&app, &pane), ["alpha"]);
    frame(&mut app);
    let update = app.accessible_tree(&mut Default::default(), &[], &geometry);
    assert!(
        update.nodes.iter().any(|(n, _)| *n == NodeId(base + 2)),
        "Undo"
    );
}

fn content_of(n: usize) -> Content {
    Content {
        agent: "a".into(),
        why: Why::Working,
        items: (0..n)
            .map(|i| super::waiting::Msg {
                id: i as u64,
                text: format!("m{i}"),
                unsent: false,
                maybe_sent: false,
            })
            .collect(),
        extra: None,
    }
}

fn blank_screen(cols: u16, rows: usize) -> Screen {
    Screen {
        cols,
        rows: vec![vec![seyal_protocol::screen::Cell::default(); usize::from(cols)]; rows],
        ..Screen::default()
    }
}

#[test]
fn a_50_by_10_pane_a_full_screen_agent_and_text_at_the_bottom_get_no_strip() {
    let content = content_of(2);
    let ch = 16.0;
    let free = blank_screen(80, 24);
    assert!(super::waiting_draw::strip_rows(&free, &content, ch, 600.0).is_some());
    assert!(super::waiting_draw::strip_rows(&blank_screen(50, 10), &content, ch, 400.0).is_none());
    let mut full_screen = blank_screen(80, 24);
    full_screen.alt_screen = true;
    assert!(super::waiting_draw::strip_rows(&full_screen, &content, ch, 600.0).is_none());
    let mut text_below = blank_screen(80, 24);
    text_below.rows[23][3].text = "x".into();
    assert!(super::waiting_draw::strip_rows(&text_below, &content, ch, 600.0).is_none());
    let mut typing = blank_screen(80, 24);
    typing.cursor = Some(seyal_protocol::screen::Cursor { x: 2, y: 22 });
    assert!(super::waiting_draw::strip_rows(&typing, &content, ch, 600.0).is_none());
    assert!(
        super::waiting_draw::strip_rows(&free, &content, ch, 200.0).is_none(),
        "too narrow"
    );
}

#[test]
fn no_recorded_prompt_has_its_typing_line_or_text_under_a_strip() {
    let rt = Runtime::new();
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/prompts");
    let (mut with_room, mut without) = (0, 0);
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_none_or(|e| e != "vt") {
            continue;
        }
        for (cols, rows) in [(60u16, 24u16), (80, 24), (140, 40), (50, 10)] {
            let argv = [
                "/bin/sh".to_owned(),
                "-c".into(),
                format!("cat '{}'; sleep 20", path.display()),
            ];
            let s = rt
                .call(
                    "session.create",
                    json!({"argv":argv,"cols":cols,"rows":rows}),
                )
                .unwrap();
            let id = s["session"].as_str().unwrap().to_owned();
            let session = rt.session(&id).unwrap();
            let end = Instant::now() + Duration::from_secs(10);
            let screen = loop {
                let screen = session.snapshot().screen;
                let text: String = screen
                    .rows
                    .iter()
                    .flatten()
                    .map(|c| c.text.as_str())
                    .collect();
                if text.contains("exit") || Instant::now() > end {
                    break screen;
                }
                std::thread::sleep(Duration::from_millis(20));
            };
            for n in [1, 2, 5] {
                let content = content_of(n);
                match super::waiting_draw::strip_rows(&screen, &content, 16.0, 600.0) {
                    Some(needed) => {
                        with_room += 1;
                        let total = screen.rows.len();
                        for row in total - needed..total {
                            assert!(
                                screen.rows[row].iter().all(|c| c.text.trim().is_empty()),
                                "{path:?} {cols}x{rows}: text under the strip at {row}"
                            );
                            assert_ne!(screen.cursor.map(|c| usize::from(c.y)), Some(row));
                            assert_ne!(screen.input_start.map(|c| usize::from(c.y)), Some(row));
                        }
                    }
                    None => without += 1,
                }
            }
            let _ = rt.call("session.close", json!({"session": id}));
        }
    }
    // Every recording ends with the prompt on the bottom line, where the person types: a strip
    // never fits there (the count in the header opens the list instead).
    assert_eq!(with_room, 0);
    assert!(without > 0);
}

/// A pane with its list in the popover (a full screen), for the tests of the count.
fn full_pane(app: &mut App, name: &str) -> String {
    let pane = start(app, name, FULL, "working");
    queue(app, name, "one");
    queue(app, name, "two");
    wait_until(app, "both", |a| texts(a, &pane).len() == 2);
    pane
}

fn inside(inner: Rect, outer: Rect) -> bool {
    inner[0] >= outer[0]
        && inner[1] >= outer[1]
        && inner[0] + inner[2] <= outer[0] + outer[2] + 0.5
        && inner[1] + inner[3] <= outer[1] + outer[3] + 0.5
}

#[test]
fn without_pane_headers_there_is_no_count_no_hit_area_and_no_room_kept_for_it() {
    let (mut app, _) = window();
    let pane = full_pane(&mut app, "bare");
    assert!(app.waiting.placed[&pane].chip.is_some());
    app.appearance.show_header = false;
    frame(&mut app);
    let place = app.waiting.placed.get(&pane).cloned().unwrap();
    assert!(place.chip.is_none(), "a count would cover terminal text");
    assert_eq!(app.waiting_chip_left(&pane), None);
    let old = [app
        .geometry()
        .view(app.views.iter().find(|v| v.pane == pane).unwrap())
        .content];
    let c = old[0];
    for at in [
        [c[0] + c[2] - 60.0, c[1] + 5.0],
        [c[0] + c[2] - 120.0, c[1] + 8.0],
    ] {
        assert_eq!(super::waiting_draw::hit_at(&app, at), None);
    }
    // The palette command still opens the list, in the middle of the pane, where a person asked.
    app.open_waiting_list();
    frame(&mut app);
    assert!(app.waiting.popover.is_some());
    let place = app.waiting.placed.get(&pane).cloned().unwrap();
    assert!(inside([place.anchor[0], place.anchor[1], 0.0, 0.0], c));
    assert!(matches!(
        super::waiting_draw::hit_at(&app, [place.anchor[0], place.anchor[1] + 20.0]),
        Some(super::waiting_draw::Hit::Inside | super::waiting_draw::Hit::Button { .. })
    ));
}

#[test]
fn a_popped_out_card_over_the_header_takes_the_count_and_its_clicks() {
    let (mut app, _) = window();
    let pane = full_pane(&mut app, "under");
    let chip = app.waiting.placed[&pane].chip.expect("a count");
    let view = app.views.iter().find(|v| v.pane == pane).unwrap().clone();
    let mut card = view;
    card.pane = "popped-out".into();
    card.floating = true;
    app.views.push(card);
    frame(&mut app);
    let place = app.waiting.placed.get(&pane).cloned().unwrap();
    assert!(place.chip.is_none(), "{:?} would be under the card", chip);
    assert_eq!(app.waiting_chip_left(&pane), None);
    let at = [chip[0] + chip[2] / 2.0, chip[1] + chip[3] / 2.0];
    assert_eq!(super::waiting_draw::hit_at(&app, at), None);
}

#[test]
fn the_count_stays_in_the_header_of_a_zoomed_and_of_a_popped_out_pane() {
    let (mut app, _) = window();
    let pane = full_pane(&mut app, "zoomy");
    app.activate_pane_control(&pane, chrome::PaneControl::SplitRight);
    app.refresh_layout();
    app.refresh_panels();
    frame(&mut app);
    app.activate_pane_control(&pane, chrome::PaneControl::Zoom);
    app.refresh_layout();
    frame(&mut app);
    let view = app
        .views
        .iter()
        .find(|v| v.pane == pane)
        .cloned()
        .expect("zoomed pane");
    let header = app.geometry().view(&view).header;
    if let Some(chip) = app.waiting.placed.get(&pane).and_then(|p| p.chip) {
        assert!(inside(chip, header), "{chip:?} in {header:?}");
    }
    app.activate_pane_control(&pane, chrome::PaneControl::Zoom);
    app.refresh_layout();
    app.activate_pane_control(&pane, chrome::PaneControl::PopOut);
    app.refresh_layout();
    frame(&mut app);
    if let Some(view) = app
        .views
        .iter()
        .find(|v| v.pane == pane && v.floating)
        .cloned()
    {
        let header = app.geometry().view(&view).header;
        let chip = app
            .waiting
            .placed
            .get(&pane)
            .and_then(|p| p.chip)
            .expect("its own count");
        assert!(inside(chip, header), "{chip:?} in {header:?}");
    }
}

#[test]
fn a_list_left_open_closes_when_its_agent_leaves_the_pane_and_takes_no_key() {
    let (mut app, _) = window();
    let pane = full_pane(&mut app, "leaves");
    app.open_waiting_list();
    assert!(app.waiting.popover.is_some());
    // The agent ended to its shell: the pane has no agent any more.
    let rows = panels::pane_rows(
        &json!({"rows":[{"pane": pane, "tab": "t", "workspace": "w", "title": "sh"}]}),
    );
    app.panels.replace_pane_rows(rows);
    frame(&mut app);
    assert!(app.waiting.popover.is_none());
    assert!(!app.waiting_key(&WinitKey::Named(NamedKey::Enter), false));
}

#[test]
fn a_held_key_acts_once_not_on_one_message_after_another() {
    let (mut app, _) = window();
    let pane = full_pane(&mut app, "held");
    app.open_waiting_list();
    assert!(app.waiting_key(&WinitKey::Named(NamedKey::Backspace), false));
    assert_eq!(texts(&app, &pane).len(), 1);
    for _ in 0..5 {
        assert!(
            app.waiting_key(&WinitKey::Named(NamedKey::Backspace), true),
            "used, not acted on"
        );
        assert!(app.waiting_key(&WinitKey::Named(NamedKey::Enter), true));
    }
    assert_eq!(texts(&app, &pane).len(), 1);
}

#[test]
fn a_lost_events_gap_reads_every_list_again() {
    let (mut app, _) = window();
    let pane = full_pane(&mut app, "gap");
    assert!(app.waiting.stale.is_empty());
    app.waiting_events(&json!([{"kind": backend::GAP_KIND}]));
    assert!(app.waiting.stale.contains("gap"));
    super::waiting::OWN_CALLS.with(|n| n.set(0));
    wait_until(&mut app, "read again", |a| a.waiting.stale.is_empty());
    assert_eq!(
        super::waiting::OWN_CALLS.with(std::cell::Cell::get),
        0,
        "never on the window thread"
    );
    let _ = pane;
}

#[test]
fn the_count_stands_beside_the_arrows_through_a_requests_agents_not_on_them() {
    let (mut app, _) = window();
    start(&mut app, "lead", BUSY, "working");
    let lead = app.waiting_pane_of("lead").unwrap();
    for (name, place) in [
        (
            "w1",
            json!({"placement": "split", "anchor": lead, "focus": false}),
        ),
        ("w2", json!({})),
    ] {
        let mut p = json!({"name": name, "kind": "claude", "parent": "lead", "argv": ["/bin/sh", "-c", FULL]});
        for (key, value) in place.as_object().unwrap() {
            p[key] = value.clone();
        }
        let pane = app.rt.call("agent.start", p).unwrap()["pane"].clone();
        if name == "w2" && pane.is_string() {
            app.rt.call("pane.detach", json!({"pane": pane})).unwrap();
        }
    }
    // w2 was given a tab and taken out of it: the lead's tab is the one in front again.
    let tab = app.rt.call("agent.get", json!({"agent": "lead"})).unwrap()["tab"]["id"].clone();
    app.rt.call("tab.activate", json!({"tab": tab})).unwrap();
    app.rt.call("pane.focus", json!({"pane": lead})).unwrap();
    app.rt
        .call("agent.report", json!({"agent": "w1", "state": "working"}))
        .unwrap();
    app.viewport_size = (1280, 760);
    app.refresh_layout();
    app.refresh_panels();
    app.refresh_agent_status();
    frame(&mut app);
    let pane = app
        .views
        .iter()
        .find(|view| view.pane != lead)
        .expect("w1 beside its lead")
        .pane
        .clone();
    queue(&mut app, "w1", "one");
    wait_until(&mut app, "the count", |a| {
        a.waiting
            .placed
            .get(&pane)
            .is_some_and(|place| place.chip.is_some() && place.strip.is_none())
    });
    let chip = app.waiting.placed[&pane].chip.unwrap();
    let view = app.views.iter().find(|v| v.pane == pane).cloned().unwrap();
    let header = app.geometry().view(&view).header;
    let pager = app
        .agent_pager(&pane, header)
        .expect("two agents to page through");
    assert!(
        chip[0] + chip[2] <= pager.left(header),
        "{chip:?} lies on the arrows at {}",
        pager.left(header)
    );
    assert!(chip[0] > header[0]);
}

#[test]
fn a_message_another_client_put_back_is_shown_again_but_a_stale_answer_does_not_bring_it_back() {
    let (mut app, _) = window();
    let pane = start(&mut app, "back", BUSY, "working");
    queue(&mut app, "back", "come and go");
    wait_until(&mut app, "the message", |a| texts(a, &pane).len() == 1);
    app.waiting_act(&pane, 0, Button::Remove);
    assert!(texts(&app, &pane).is_empty());
    // An answer to a list asked for before the removal is old news.
    let agent = "back".to_owned();
    let q = app.waiting.lists["back"].clone();
    let old = Queue {
        items: vec![Msg {
            id: 1,
            text: "come and go".into(),
            unsent: false,
            maybe_sent: false,
        }],
        ..q.clone()
    };
    app.waiting_store(&agent, Some(old.clone()), 0);
    assert!(texts(&app, &pane).is_empty(), "a stale answer stays hidden");
    // Another client took it back; the next list this window asks for shows it.
    let fresh = app.waiting.asks + 1;
    app.waiting_store(&agent, Some(old), fresh);
    assert_eq!(texts(&app, &pane).len(), 1, "a fresh answer is believed");
}

#[test]
fn a_message_that_was_not_sent_says_so_and_keeps_edit_as_the_way_to_change_it() {
    let unsent = Msg {
        id: 7,
        text: "words".into(),
        unsent: true,
        maybe_sent: false,
    };
    let maybe = Msg {
        maybe_sent: true,
        ..unsent.clone()
    };
    assert!(waiting::title_of(Why::Working, std::slice::from_ref(&unsent)).starts_with("Not sent"));
    assert!(waiting::title_of(Why::Working, &[maybe]).starts_with("Not sent"));
    let waiting_one = Msg {
        unsent: false,
        ..unsent
    };
    assert_eq!(
        waiting::title_of(Why::Working, &[waiting_one]),
        Why::Working.title()
    );
    let parsed = Queue::parse(&serde_json::json!({
        "session": "s1", "agent_state": "idle",
        "items": [{"id": 1u64 << 40, "status": "unsent", "text": "kept", "maybe_sent": true}]
    }))
    .unwrap();
    assert!(parsed.items[0].unsent && parsed.items[0].maybe_sent);
}

#[test]
fn a_message_for_an_agent_that_is_gone_is_a_row_in_the_centre_that_names_the_agent() {
    let (mut app, _) = window();
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as u64;
    app.waiting_gone_store(
        vec![
            waiting::Gone {
                agent: "gone-one".into(),
                id: 1 << 40,
                text: "please check the build".into(),
                queued_ms: now - 3 * 3_600_000,
                maybe_sent: false,
            },
            waiting::Gone {
                agent: "gone-two".into(),
                id: (1 << 40) + 1,
                text: "second".into(),
                queued_ms: now,
                maybe_sent: true,
            },
        ],
        1,
    );
    app.panels.bell = app.centre_rows();
    let entries = app.inbox_entries();
    let rows: Vec<_> = entries
        .iter()
        .filter(|e| e.title.starts_with("Not sent"))
        .collect();
    assert_eq!(rows.len(), 2);
    assert!(rows[0].title.contains("gone-one") || rows[1].title.contains("gone-one"));
    assert!(rows.iter().any(|e| e.detail.contains("May have been sent")));
    for e in &rows {
        assert_eq!(
            e.acts,
            [
                panels::Act::CopyText,
                panels::Act::SendText,
                panels::Act::RemoveText
            ]
        );
    }
    // Send to Another Agent opens the agent picker on the text; nothing is removed yet.
    let index = entries
        .iter()
        .position(|e| e.detail.contains("build"))
        .unwrap();
    app.inbox_act(index, panels::Act::SendText);
    let form = app.form.as_ref().expect("the agent picker");
    assert!(form.title.starts_with("Give"));
    assert_eq!(app.waiting.gone.len(), 2);
}

#[test]
fn the_text_of_a_message_that_was_not_sent_can_still_be_changed_before_it_is_sent() {
    let (mut app, _) = window();
    let pane = start(&mut app, "keeps", BUSY, "working");
    let session = {
        queue(&mut app, "keeps", "placeholder");
        wait_until(&mut app, "the message", |a| texts(a, &pane).len() == 1);
        app.waiting.lists["keeps"].session.clone()
    };
    app.waiting.lists.insert(
        "keeps".into(),
        Queue {
            session,
            why: Why::Working,
            next: None,
            items: vec![Msg {
                id: 1 << 40,
                text: "old words".into(),
                unsent: true,
                maybe_sent: false,
            }],
        },
    );
    app.waiting_act(&pane, 0, Button::Edit);
    let form = app.form.as_ref().expect("the edit card opens");
    assert_eq!(form.fields[0].text, "old words");
}

/// Events as the window gets them: what Core's event stream says since `after`.
fn core_events(app: &App, after: &mut u64) -> Value {
    let reply = app
        .rt
        .call(
            "events.poll",
            json!({"after": *after, "timeout_ms": 0, "limit": 128}),
        )
        .unwrap();
    backend::normalize_poll(&reply, after)
}

fn task_status(app: &App, task: &str) -> Value {
    app.rt
        .call("agent.delegation", json!({"task": task}))
        .unwrap()["status"]
        .clone()
}

/// The card's Start Now button, when the pane shows a card.
fn start_now_at(app: &App, pane: &str) -> Option<[f32; 2]> {
    let rect = app.waiting.placed.get(pane)?.next?;
    let (_, queue) = app.waiting_queue(pane)?;
    let button = queue
        .next
        .as_ref()?
        .choices(rect)
        .into_iter()
        .find(|(choice, _)| *choice == panels::failed_task::Choice::Now)?
        .1;
    Some([button[0] + button[2] * 0.5, button[1] + button[3] * 0.5])
}

/// D1.2: an agent already on screen is given a task that waits, and the card appears from what
/// Core's events and the pane rows say (no hand-made event); a press on Start Now starts exactly
/// that task; a start from outside (the CLI) takes the card away.
#[test]
fn d1_a_waiting_pane_has_the_next_card_and_start_now_starts_exactly_that_task() {
    let (mut app, _) = window();
    start(&mut app, "api", BUSY, "working");
    let pane = start(&mut app, "tests", "sleep 60", "idle");
    // The agent is known, with nothing waiting, before the task exists.
    wait_until(&mut app, "the list of the idle agent", |a| {
        a.waiting.lists.contains_key("tests")
    });
    assert!(
        app.waiting
            .placed
            .get(&pane)
            .is_none_or(|p| p.next.is_none())
    );
    let mut after = 0;
    core_events(&app, &mut after);
    let first = app
        .rt
        .call(
            "agent.task",
            json!({"to":"api","task":"Add refund endpoint","access":"read"}),
        )
        .unwrap();
    let second = app
        .rt
        .call(
            "agent.task",
            json!({"to":"tests","task":"Write refund tests","after":[first["task"]],"access":"read"}),
        )
        .unwrap();
    let (first, task) = (
        first["task"].as_str().unwrap().to_owned(),
        second["task"].as_str().unwrap().to_owned(),
    );
    assert_eq!(task_status(&app, &task), "waiting");
    let api_before = task_status(&app, &first);
    // Only what the window would receive: Core's events, then the asynchronous panel reads.
    let events = core_events(&app, &mut after);
    app.waiting_events(&events);
    app.apply_events(events);
    app.refresh_panels();
    app.refresh_agent_status();
    wait_until(&mut app, "the card on the waiting pane", |a| {
        a.refresh_panels();
        a.refresh_agent_status();
        a.waiting
            .placed
            .get(&pane)
            .is_some_and(|p| p.next.is_some())
    });
    let (_, queue) = app.waiting_queue(&pane).expect("queue");
    let card = queue.next.clone().expect("the waiting task");
    assert_eq!(
        (card.title.as_str(), card.task.as_str()),
        ("Write refund tests", task.as_str())
    );
    assert_eq!(card.waits_for, ["api"]);
    assert_eq!(card.headline(), "Next: Write refund tests");
    // The card lies on free rows: none of the terminal's text is under it.
    let rect = app.waiting.placed[&pane].next.unwrap();
    let geometry = app.geometry();
    let view = app.views.iter().find(|v| v.pane == pane).unwrap();
    let content = geometry.view(view).content;
    assert!(rect[1] > content[1] + 3.0 * (app.cell.1 / app.scale));
    // The press lands on Start Now, twice (the second finds nothing left to start).
    for _ in 0..2 {
        let Some(at) = start_now_at(&app, &pane) else {
            break;
        };
        app.pointer = (f64::from(at[0] * app.scale), f64::from(at[1] * app.scale));
        assert!(app.waiting_press());
        wait_until(&mut app, "the reading after the press", |a| {
            a.waiting.asking.is_empty()
        });
    }
    assert_ne!(
        task_status(&app, &task),
        "waiting",
        "Start Now started the task"
    );
    assert_eq!(
        task_status(&app, &first),
        api_before,
        "no other task was touched"
    );
    let events = core_events(&app, &mut after);
    app.waiting_events(&events);
    wait_until(&mut app, "the card gone once the task runs", |a| {
        a.refresh_panels();
        a.waiting.placed.get(&pane).is_none_or(|p| p.next.is_none())
    });
}

/// D1.2: the task is started from outside (the CLI): the card does not stay.
#[test]
fn d1_a_task_started_from_outside_takes_the_card_away() {
    let (mut app, _) = window();
    start(&mut app, "api", BUSY, "working");
    let pane = start(&mut app, "tests", "sleep 60", "idle");
    let mut after = 0;
    core_events(&app, &mut after);
    let first = app
        .rt
        .call(
            "agent.task",
            json!({"to":"api","task":"Add endpoint","access":"read"}),
        )
        .unwrap();
    let second = app
        .rt
        .call(
            "agent.task",
            json!({"to":"tests","task":"Write tests","after":[first["task"]],"access":"read"}),
        )
        .unwrap();
    let task = second["task"].as_str().unwrap().to_owned();
    let events = core_events(&app, &mut after);
    app.waiting_events(&events);
    wait_until(&mut app, "the card", |a| {
        a.refresh_panels();
        a.refresh_agent_status();
        a.waiting
            .placed
            .get(&pane)
            .is_some_and(|p| p.next.is_some())
    });
    let run = app
        .rt
        .call("agent.delegation", json!({"task": task}))
        .unwrap()["run_id"]
        .clone();
    app.rt
        .call("agent.task_start_now", json!({"task": task, "run": run}))
        .unwrap();
    let events = core_events(&app, &mut after);
    app.waiting_events(&events);
    wait_until(&mut app, "the card gone", |a| {
        a.refresh_panels();
        a.refresh_agent_status();
        a.waiting.placed.get(&pane).is_none_or(|p| p.next.is_none())
    });
}
