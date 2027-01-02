//! Nothing reaches a terminal pane while Quick Connect or the Connections view is up. The pane
//! under test runs a program that records every byte its terminal receives, so a leak shows as
//! a byte before the sentinel typed after the overlay closed.

use std::{
    path::PathBuf,
    time::{Duration, Instant},
};

use serde_json::{Value, json};
use winit::{
    dpi::PhysicalPosition,
    event::MouseScrollDelta,
    keyboard::{Key as WinitKey, ModifiersState, NamedKey},
};

use super::*;
use crate::app::keyboard::KeyInput;
use crate::app::kit;
use crate::app::ui_tests::app_with_real_tabs;
use seyal_core::runtime::Runtime;

const BOTH: [View; 2] = [View::Quick, View::Manage];
/// Typed after the overlay closed: everything a pane got before it is a leak.
const SENTINEL: &str = "Z";

struct Recording {
    app: App,
    dir: PathBuf,
}

impl Drop for Recording {
    fn drop(&mut self) {
        let _ = crate::test_support::remove_own(&self.dir);
    }
}

fn wait_for(mut done: impl FnMut() -> bool, what: &str) {
    let end = Instant::now() + Duration::from_secs(10);
    while !done() {
        assert!(Instant::now() < end, "timed out: {what}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn screen_of(app: &App) -> String {
    app.screen
        .as_ref()
        .map(|screen| {
            screen
                .rows
                .iter()
                .map(|row| row.iter().map(|c| c.text.as_str()).collect::<String>())
                .collect::<Vec<_>>()
                .join("\n")
        })
        .unwrap_or_default()
}

/// A window whose focused pane records its input; `modes` are escape sequences the program
/// sets first (mouse reporting).
fn recording(name: &str, modes: &str) -> Recording {
    static RUNS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let n = RUNS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("seyal-cx-{}-{name}-{n}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("input");
    let mut app = App::with_runtime(None, Runtime::new());
    app.viewport_size = (1280, 720);
    app.cell = (8.0, 16.0);
    app.reduced_motion = true;
    app.window_focused = true;
    let workspace = app.call("workspace.create", json!({"name":"W"}))["workspace"]
        .as_str()
        .expect("workspace")
        .to_owned();
    let script = format!(
        "stty raw -echo; printf '{modes}READY'; exec cat > '{}'",
        file.display()
    );
    app.call(
        "tab.create",
        json!({"workspace":workspace,"name":"rec","argv":["/bin/sh","-c",script]}),
    );
    app.refresh_layout();
    let mut rec = Recording { app, dir };
    wait_for(
        || {
            rec.app.force_dirty = true;
            rec.app.sync();
            screen_of(&rec.app).contains("READY")
        },
        "the recording program",
    );
    rec
}

impl Recording {
    /// Types the sentinel at the pane and returns all it ever received.
    fn received(&mut self) -> String {
        assert!(self.app.overlay == Overlay::None, "closed before the check");
        press(
            &mut self.app,
            WinitKey::Character(SENTINEL.into()),
            Some(SENTINEL),
        );
        let file = self.dir.join("input");
        let mut got = Vec::new();
        wait_for(
            || {
                got = std::fs::read(&file).unwrap_or_default();
                got.ends_with(SENTINEL.as_bytes())
            },
            "the sentinel",
        );
        String::from_utf8_lossy(&got).into_owned()
    }
}

fn show(app: &mut App, view: View) {
    app.cx_show(Show {
        view,
        host_id: None,
        page: None,
        tab: None,
        group: None,
        new_host: false,
        refused: None,
        text: None,
    });
    assert!(app.cx_open() && is_up(app, view));
}

/// The surface is up: Quick Connect as a card, Connections as the tab in front.
fn is_up(app: &App, view: View) -> bool {
    match view {
        View::Quick => app.overlay == Overlay::QuickConnect,
        View::Manage => app.connections_front() && app.overlay == Overlay::None,
    }
}

fn press(app: &mut App, key: WinitKey, text: Option<&str>) {
    app.handle_key(&KeyInput {
        logical: key.clone(),
        bare: key,
        text: text.map(str::to_owned),
        repeat: false,
    });
}

fn chord(app: &mut App, mods: ModifiersState, c: &str) {
    app.modifiers = mods;
    press(app, WinitKey::Character(c.into()), None);
    app.modifiers = ModifiersState::empty();
}

fn primary() -> ModifiersState {
    if cfg!(target_os = "macos") {
        ModifiersState::SUPER
    } else {
        ModifiersState::CONTROL
    }
}

fn move_to(app: &mut App, point: [f32; 2]) {
    app.cursor_moved(PhysicalPosition::new(
        f64::from(point[0] * app.scale),
        f64::from(point[1] * app.scale),
    ));
}

/// A point inside the focused pane's text, clear of the Quick Connect card.
fn low_in_pane(app: &App) -> [f32; 2] {
    let view = app.views.iter().find(|v| v.pane == app.focused).unwrap();
    let [x, y, w, h] = app.geometry().view(view).content;
    [x + w * 0.5, y + h - 20.0]
}

#[test]
fn typed_keys_do_not_reach_the_pane() {
    for view in BOTH {
        let mut rec = recording("keys", "");
        let app = &mut rec.app;
        show(app, view);
        for c in "ls -la".chars() {
            let s = c.to_string();
            press(app, WinitKey::Character(s.as_str().into()), Some(&s));
        }
        for named in [
            NamedKey::Enter,
            NamedKey::ArrowUp,
            NamedKey::ArrowDown,
            NamedKey::ArrowLeft,
            NamedKey::ArrowRight,
            NamedKey::Tab,
            NamedKey::Backspace,
            NamedKey::Space,
        ] {
            press(app, WinitKey::Named(named), None);
        }
        chord(app, ModifiersState::CONTROL, "c");
        if view == View::Quick {
            // Backspace took the last letter; a named Space without text types nothing.
            assert_eq!(app.cx.quick.field, "ls -l");
        }
        app.cx_reset_for_test();
        assert_eq!(rec.received(), SENTINEL, "{view:?}");
    }
}

#[test]
fn an_ime_commit_does_not_reach_the_pane() {
    for view in BOTH {
        let mut rec = recording("ime", "");
        show(&mut rec.app, view);
        rec.app.ime_commit("\u{306b}\u{307b}\u{3093}".into());
        if view == View::Quick {
            assert_eq!(rec.app.cx.quick.field, "\u{306b}\u{307b}\u{3093}");
        }
        rec.app.cx_reset_for_test();
        assert_eq!(rec.received(), SENTINEL, "{view:?}");
    }
}

#[test]
fn preedit_is_cleared_on_close() {
    for view in BOTH {
        let (mut app, _) = app_with_real_tabs(1);
        app.preedit = "before".into();
        show(&mut app, view);
        assert!(
            app.preedit.is_empty(),
            "the pane's preedit does not move in"
        );
        app.preedit = "\u{306b}".into();
        match view {
            View::Quick => press(&mut app, WinitKey::Named(NamedKey::Escape), None),
            View::Manage => app.cx_reset_for_test(),
        }
        assert!(
            app.preedit.is_empty() && app.cx.request.is_none(),
            "{view:?}"
        );
    }
}

#[test]
fn a_paste_does_not_reach_the_pane() {
    use crate::clipboard::{Clipboard, RealClipboard};
    for view in BOTH {
        let mut rec = recording("paste", "");
        let app = &mut rec.app;
        show(app, view);
        RealClipboard.set_text("first line\nrm -rf /\n").unwrap();
        app.handle_paste();
        chord(app, primary(), "v");
        assert!(is_up(app, view), "no paste prompt");
        assert!(app.pending_paste.is_none() && app.paste_summary.is_none());
        if view == View::Quick {
            // Two commands: neither is taken.
            assert_eq!(app.cx.quick.field, "");
        }
        // A paste the window started just before, answering now.
        let session = app.views[0].session.clone();
        assert!(!app.paste_answered(
            session,
            Some("a\nb".into()),
            Ok(json!({"needs_confirm": true})),
        ));
        assert!(is_up(app, view) && app.pending_paste.is_none());
        app.cx_reset_for_test();
        RealClipboard::reset();
        assert_eq!(rec.received(), SENTINEL, "{view:?}");
    }
}

#[test]
fn a_dropped_file_does_not_reach_the_pane() {
    for view in BOTH {
        let mut rec = recording("drop", "");
        let app = &mut rec.app;
        let at = low_in_pane(app);
        show(app, view);
        move_to(app, at);
        app.drop_hover();
        assert!(app.drops.highlight.is_none());
        app.dropped_file(std::path::Path::new("/etc/hostname"));
        assert!(app.pending_upload.is_none() && is_up(app, view));
        app.cx_reset_for_test();
        assert_eq!(rec.received(), SENTINEL, "{view:?}");
    }
}

#[test]
fn a_click_and_a_drag_do_not_select_or_focus_a_pane() {
    for view in BOTH {
        let (mut app, _) = app_with_real_tabs(1);
        app.viewport_size = (1280, 720);
        app.cell = (8.0, 16.0);
        app.reduced_motion = true;
        let first = app.focused.clone();
        app.call(
            "pane.split",
            json!({"pane":first,"dir":"right","argv":["/bin/sh","-c","sleep 30"]}),
        );
        app.refresh_layout();
        app.sync();
        let other = app
            .views
            .iter()
            .find(|v| v.pane != app.focused)
            .expect("two panes")
            .clone();
        let focused = app.focused.clone();
        let rects: Vec<_> = app.views.iter().map(|v| v.rect).collect();
        let [x, y, w, h] = app.geometry().view(&other).content;
        let [hx, hy, _, hh] = app.geometry().view(&other).header;
        let divider = app
            .views
            .iter()
            .map(|v| app.geometry().view(v).card)
            .map(|c| [c[0] + c[2] + 2.0, c[1] + c[3] * 0.5])
            .fold([f32::MAX; 2], |a, b| if b[0] < a[0] { b } else { a });
        for point in [
            [x + w * 0.5, y + h - 20.0],
            [hx + 40.0, hy + hh * 0.5],
            divider,
        ] {
            show(&mut app, view);
            move_to(&mut app, point);
            app.left_press();
            move_to(&mut app, [point[0] - 60.0, point[1] - 30.0]);
            app.left_release();
            app.sync();
            assert!(app.selecting.is_none() && app.selection_to_finish.is_none());
            assert!(app.pane_drag.is_none() && app.resize_drag.is_none());
            assert_eq!(app.focused, focused, "{view:?} {point:?}");
            assert_eq!(app.views.iter().map(|v| v.rect).collect::<Vec<_>>(), rects);
            app.cx_reset_for_test();
        }
    }
}

#[test]
fn a_click_outside_the_card_closes_it_and_one_inside_does_not() {
    let (mut app, _) = app_with_real_tabs(1);
    app.viewport_size = (1280, 720);
    app.reduced_motion = true;
    show(&mut app, View::Quick);
    let [x, y, ..] = quick::card(1280.0, 720.0);
    move_to(&mut app, [x + 10.0, y + 10.0]);
    app.left_press();
    assert!(app.overlay == Overlay::QuickConnect);
    move_to(&mut app, [x - 20.0, y + 10.0]);
    app.left_press();
    assert!(app.overlay == Overlay::None);
}

#[test]
fn a_click_on_the_sidebar_leaves_the_tab_open_and_there_is_no_done_button() {
    let (mut app, _) = app_with_real_tabs(1);
    app.viewport_size = (1280, 720);
    app.reduced_motion = true;
    app.animations = false;
    show(&mut app, View::Manage);
    let sidebar = app.geometry().left_panel.expect("a sidebar");
    move_to(&mut app, [sidebar[2] * 0.5, sidebar[1] + sidebar[3] * 0.5]);
    app.left_press();
    assert!(
        app.window_tabs.get("window:connections").is_some(),
        "a press on the sidebar closes no tab"
    );
    show(&mut app, View::Manage);
    let mut scene = UiScene::default();
    app.cx_draw(&mut scene, 1280.0, 720.0);
    assert!(
        scene
            .texts()
            .iter()
            .all(|t| t.text != "Done" && t.text != "esc")
    );
}

#[test]
fn the_wheel_does_not_scroll_the_pane() {
    for view in BOTH {
        let (mut app, _) = app_with_real_tabs(0);
        app.viewport_size = (1280, 720);
        app.cell = (8.0, 16.0);
        app.reduced_motion = true;
        let workspace = app.workspace.clone();
        app.call(
            "tab.create",
            json!({"workspace":workspace,"name":"long",
                "argv":["/bin/sh","-c","seq 1 500; echo END; sleep 30"]}),
        );
        app.refresh_layout();
        // The terminal is resized to the pane after its first frame: wait until it holds still.
        let mut still = (String::new(), Instant::now());
        wait_for(
            || {
                app.force_dirty = true;
                app.sync();
                let now = screen_of(&app);
                if now != still.0 {
                    still = (now, Instant::now());
                }
                still.0.contains("END") && still.1.elapsed() > Duration::from_millis(300)
            },
            "the long output",
        );
        let at = low_in_pane(&app);
        let before = still.0;
        show(&mut app, view);
        move_to(&mut app, at);
        app.wheel(MouseScrollDelta::LineDelta(0.0, 20.0));
        app.cx_reset_for_test();
        app.force_dirty = true;
        app.sync();
        assert_eq!(screen_of(&app), before, "{view:?}");
        // The same turn scrolls once it is closed, so the check above means something.
        app.wheel(MouseScrollDelta::LineDelta(0.0, 20.0));
        wait_for(
            || {
                app.force_dirty = true;
                app.sync();
                screen_of(&app) != before
            },
            "the pane to scroll",
        );
    }
}

#[test]
fn mouse_reporting_panes_get_no_events() {
    for view in BOTH {
        let mut rec = recording("mouse", "\\033[?1003h\\033[?1006h");
        let app = &mut rec.app;
        let session = app.active_session().unwrap().to_owned();
        assert!(app.rt.screen(&session).unwrap().0.mouse, "reporting is on");
        let at = low_in_pane(app);
        show(app, view);
        move_to(app, at);
        app.left_press();
        // Quick Connect closes on a press outside its card: put it back for the rest.
        show(app, view);
        move_to(app, [at[0] + 30.0, at[1] - 30.0]);
        app.left_release();
        app.middle_press();
        app.open_workspace_row_menu();
        app.wheel(MouseScrollDelta::LineDelta(0.0, 3.0));
        assert!(app.mouse_drag.is_none());
        app.cx_reset_for_test();
        assert_eq!(rec.received(), SENTINEL, "{view:?}");
    }
}

#[test]
fn a_press_the_program_was_told_of_is_released_when_an_overlay_opens() {
    let mut rec = recording("release", "\\033[?1003h\\033[?1006h");
    let app = &mut rec.app;
    let at = low_in_pane(app);
    move_to(app, at);
    app.left_press();
    assert!(app.mouse_drag.is_some());
    show(app, View::Manage);
    assert!(app.mouse_drag.is_none());
    app.left_release();
    app.cx_reset_for_test();
    let got = rec.received();
    assert_eq!(got.matches("\u{1b}[<0;").count(), 2, "{got:?}");
    assert!(got.trim_end_matches(SENTINEL).ends_with('m'), "{got:?}");
}

#[test]
fn user_key_bindings_do_not_fire_pane_actions() {
    for view in BOTH {
        let (mut app, _) = app_with_real_tabs(1);
        app.reduced_motion = true;
        let chord_text = crate::app::keyboard::key_chord(
            &WinitKey::Character("j".into()),
            ModifiersState::CONTROL,
        )
        .unwrap();
        app.user_bindings = vec![json!({
            "chord": chord_text, "action": "pane.split", "params": {"dir": "right"}
        })];
        show(&mut app, view);
        let panes = app
            .call("session.list", json!({}))
            .as_array()
            .unwrap()
            .len();
        chord(&mut app, ModifiersState::CONTROL, "j");
        // The window's own leader chords are as quiet. In the Connections tab some of the others
        // are the window's commands about tabs, so it is held to the pane ones.
        let leaders: &[&str] = match view {
            View::Quick => &["d", "z", "r", "p", "s", "a", "t", "w"],
            View::Manage => &["d", "z", "r"],
        };
        for c in leaders {
            chord(&mut app, primary() | ModifiersState::SHIFT, c);
        }
        assert!(is_up(&app, view), "{view:?}");
        assert_eq!(
            app.call("session.list", json!({}))
                .as_array()
                .unwrap()
                .len(),
            panes
        );
        // The chord of the open one closes it.
        let toggle = match view {
            View::Quick => primary() | ModifiersState::SHIFT,
            View::Manage => primary() | ModifiersState::SHIFT | ModifiersState::ALT,
        };
        chord(&mut app, toggle, "k");
        match view {
            View::Quick => assert!(app.overlay == Overlay::None, "{view:?}"),
            // Asking for the tab again goes to it: no chord closes a tab.
            View::Manage => assert!(app.connections_front(), "{view:?}"),
        }
    }
}

#[test]
fn escape_closes_and_the_same_pane_has_the_keyboard_again() {
    for view in BOTH {
        let mut rec = recording("escape", "");
        let app = &mut rec.app;
        let focused = app.focused.clone();
        show(app, view);
        press(app, WinitKey::Named(NamedKey::Escape), None);
        match view {
            View::Quick => assert!(app.overlay == Overlay::None && !app.cx_open()),
            // Esc never closes a tab: ⌘W does, and the pane has its keys again.
            View::Manage => {
                assert!(app.connections_front());
                app.run_command(crate::app::keys::Command::ClosePane);
                assert!(!app.connections_front() && !app.cx_open());
            }
        }
        assert_eq!(app.focused, focused);
        assert_eq!(rec.received(), SENTINEL, "{view:?}");
    }
}

#[test]
fn each_overlay_is_named_in_the_accessibility_tree() {
    for (view, name) in [
        (View::Quick, "Quick Connect"),
        (View::Manage, "Connections"),
    ] {
        let (mut app, _) = app_with_real_tabs(1);
        app.reduced_motion = true;
        show(&mut app, view);
        let panel = app.cx_or_recovery_accessible().expect("a panel");
        assert_eq!(panel.label, name);
        assert!(owns(panel.id) && !panel.rows.is_empty());
        // A reader's press on a pane stops at the overlay.
        assert!(app.cx_accessible_click(accesskit::NodeId(12_345)));
        assert!(is_up(&app, view));
        app.cx_reset_for_test();
        assert!(app.cx_or_recovery_accessible().is_none());
    }
}

#[test]
fn each_overlay_draws_its_title() {
    for (view, words) in [
        (View::Quick, vec![quick::PLACEHOLDER]),
        (View::Manage, vec!["Connections"]),
    ] {
        let (mut app, _) = app_with_real_tabs(1);
        app.reduced_motion = true;
        show(&mut app, view);
        let mut scene = UiScene::default();
        crate::app::popover::draw_overlay(&app, &mut scene, 1280.0, 720.0);
        for word in words {
            assert!(
                scene.texts().iter().any(|t| t.text == word),
                "{view:?} lacks {word}"
            );
        }
        // Quick Connect shows no title of its own: it is named to a screen reader.
        if view == View::Quick {
            let panel = app.cx_or_recovery_accessible().expect("a panel");
            assert_eq!(panel.label, "Quick Connect");
        }
    }
}

#[test]
fn the_tab_has_no_drop_and_quick_connect_has() {
    let mut app = App::with_runtime(None, Runtime::new());
    app.overlay = Overlay::QuickConnect;
    assert!(app.popover_drop());
    app.overlay = Overlay::None;
    app.show_connections_for_test();
    assert!(app.popover_transition.is_none(), "a tab does not pop in");
}

#[test]
fn the_width_classes_follow_the_view() {
    assert_eq!(width_of([0.0, 0.0, 1100.0, 1.0]), Width::Full);
    assert_eq!(width_of([0.0, 0.0, 1099.0, 1.0]), Width::Medium);
    assert_eq!(width_of([0.0, 0.0, 639.0, 1.0]), Width::Narrow);
    assert_eq!(quick_rect(1280.0, 720.0)[2], 720.0);
    assert_eq!(quick_rect(440.0, 720.0)[2], 408.0);
}

/// Applies what Core has emitted since `events` was opened.
fn hear(app: &mut App, events: &mut crate::app::backend::EventSource, after: &mut u64) {
    let last = app.rt.local().expect("embedded").last_seq();
    while *after < last {
        let batch = events.poll(after);
        app.apply_events(batch);
    }
}

// Needs Core's `connections.show` action.
#[test]
fn shift_cmd_k_asks_core_to_show_quick_connect() {
    for (view, mods) in [
        (View::Quick, primary() | ModifiersState::SHIFT),
        (
            View::Manage,
            primary() | ModifiersState::SHIFT | ModifiersState::ALT,
        ),
    ] {
        let (mut app, _) = app_with_real_tabs(1);
        app.reduced_motion = true;
        app.window_focused = true;
        let mut events = app.rt.events();
        let mut after = app.rt.local().unwrap().last_seq();
        chord(&mut app, mods, "k");
        assert!(
            is_up(&app, view),
            "{view:?} is up before the next key can be typed"
        );
        assert_eq!(app.cx.request.as_ref().map(|s| s.view), Some(view));
        // Its own event, coming later, does not open it again once it was closed.
        app.cx_reset_for_test();
        hear(&mut app, &mut events, &mut after);
        assert!(app.overlay == Overlay::None, "{view:?}");
    }
}

#[test]
fn a_dialog_the_view_opens_returns_to_the_view() {
    let (mut app, _) = app_with_real_tabs(1);
    app.window_focused = true;
    app.reduced_motion = true;
    let show = || Show::parse(&json!({"view":"manage","page":"keys"})).unwrap();
    app.cx_show(show());
    app.set_overlay(Overlay::Confirm);
    assert!(app.cx_is_under() && !app.cx_open());
    app.set_overlay(Overlay::None);
    assert!(app.connections_front());
    assert_eq!(app.cx.request, Some(show()), "where it was");
    // A dialog never replaces the tab: it stands over it, asked to stay or not.
    app.set_overlay(Overlay::Confirm);
    app.set_overlay(Overlay::None);
    assert!(app.connections_front() && app.cx.request.is_some());
}

#[test]
fn the_event_opens_the_view_at_a_host_and_tab() {
    let (mut app, _) = app_with_real_tabs(1);
    app.reduced_motion = true;
    app.window_focused = true;
    app.apply_events(json!([{"seq": 9_000, "kind": "connections.show", "data":
        {"view":"manage","host_id":"h1","page":"hosts","tab":"forwards","group":"Lab",
         "new_host":true,"text":"ops@10.0.4.21\nsecond"}}]));
    assert!(app.connections_front());
    assert_eq!(
        app.cx.request,
        Some(Show {
            view: View::Manage,
            host_id: Some("h1".into()),
            page: Some("hosts".into()),
            tab: Some("forwards".into()),
            group: Some("Lab".into()),
            new_host: true,
            // Two lines are no address: nothing is filled in, and the window says why.
            refused: Some(crate::app::form::PASTE_ONE),
            text: None,
        })
    );
    app.apply_events(json!([{"seq": 9_001, "kind": "connections.show",
        "data": {"view":"quick","text":"db"}}]));
    assert!(app.overlay == Overlay::QuickConnect);
    assert_eq!(app.cx.quick.field, "db");
}

#[test]
fn a_replayed_event_opens_nothing() {
    let (mut app, _) = app_with_real_tabs(1);
    app.window_focused = true;
    app.apply_events(
        json!([{"seq": 9_000, "kind": "connections.show", "replayed": true,
        "data": {"view":"quick"}}]),
    );
    assert!(app.overlay == Overlay::None && app.cx.request.is_none());
}

#[test]
fn an_unfocused_window_ignores_the_event() {
    let (mut app, _) = app_with_real_tabs(1);
    app.window_focused = false;
    app.apply_events(json!([{"seq": 9_000, "kind": "connections.show",
        "data": {"view":"quick"}}]));
    assert!(app.overlay == Overlay::None && app.cx.request.is_none());
    // A capture has no focus to give.
    app.snapshot_mode = true;
    app.apply_events(json!([{"seq": 9_001, "kind": "connections.show",
        "data": {"view":"quick"}}]));
    assert!(app.overlay == Overlay::QuickConnect);
}

#[test]
fn a_dialog_waiting_for_an_answer_is_not_replaced() {
    let (mut app, _) = app_with_real_tabs(1);
    app.window_focused = true;
    app.overlay = Overlay::Confirm;
    app.apply_events(json!([{"seq": 9_000, "kind": "connections.show",
        "data": {"view":"manage"}}]));
    assert!(app.overlay == Overlay::Confirm);
}

#[test]
fn a_denied_show_opens_nothing_and_says_why() {
    let (mut app, _) = app_with_real_tabs(1);
    app.window_focused = true;
    let mut events = app.rt.events();
    let mut after = app.rt.local().unwrap().last_seq();
    assert!(app.popup_layout().is_empty());
    app.cx_ask(json!({"view":"nowhere"}));
    hear(&mut app, &mut events, &mut after);
    assert!(app.overlay == Overlay::None && app.cx.request.is_none());
    let said: Vec<String> = app
        .popup_layout()
        .into_iter()
        .flat_map(|p| p.rows)
        .collect();
    assert!(!said.is_empty(), "a notice says why");
}

#[test]
fn key_table_has_open_connections_on_both_platforms() {
    for mac in [true, false] {
        let mods = keys::Mods {
            ctrl: !mac,
            logo: mac,
            alt: true,
            shift: true,
        };
        let command = keys::Command::OpenConnections;
        assert_eq!(
            keys::command(mac, mods, keys::Key::Char('k')),
            Some(command)
        );
        assert_eq!(
            keys::chord_of_command(mac, command),
            Some((mods, keys::Key::Char('k')))
        );
        let quick = keys::Mods { alt: false, ..mods };
        assert_eq!(
            keys::command(mac, quick, keys::Key::Char('k')),
            Some(keys::Command::ToggleConnections)
        );
    }
    assert!(!kit::format_chord("alt+shift+cmd+k", kit::MAC).is_empty());
}

#[test]
fn hostile_event_fields_are_bounded() {
    let long = "x".repeat(10_000);
    let bad = format!("a\u{1b}[31m\u{202e}b\n{long}");
    let show = Show::parse(&json!({"view":"manage","host_id":bad,"page":bad,"tab":bad,
        "group":bad,"new_host":"yes","text":bad}))
    .unwrap();
    for field in [&show.host_id, &show.page, &show.tab, &show.group] {
        let field = field.as_deref().expect("kept");
        assert!(field.chars().count() <= TEXT_MAX);
        assert!(!field.chars().any(|c| c.is_control() || c == '\u{202e}'));
    }
    // The text of a field is not cleaned: it is refused whole.
    assert_eq!(show.text, None);
    assert!(show.refused.is_some());
    assert!(!show.new_host);
    for data in [
        json!({}),
        json!({"view":"other"}),
        json!({"view":7}),
        Value::Null,
    ] {
        assert_eq!(Show::parse(&data), None);
    }
}

#[test]
fn the_pane_hooks_do_nothing_until_filled() {
    let mut rec = recording("hooks", "");
    let app = &mut rec.app;
    let view = app.views[0].clone();
    let [x, y, w, h] = app.geometry().view(&view).header;
    move_to(app, [x + w * 0.5, y + h * 0.5]);
    app.left_press();
    assert!(
        app.pane_drag.is_some(),
        "a header press still starts a drag"
    );
    app.left_release();
    let at = low_in_pane(app);
    move_to(app, at);
    app.left_press();
    assert!(app.selection_to_finish.is_some(), "a press still selects");
    app.left_release();
    assert!(!app.chip_menu_open() && !app.cx_open());
    assert!(app.cx_or_recovery_accessible().is_none());
    press(app, WinitKey::Character("q".into()), Some("q"));
    assert_eq!(rec.received(), format!("q{SENTINEL}"));
}

#[test]
fn the_chip_rectangle_is_where_the_header_draws_the_chip() {
    let (mut app, _) = app_with_real_tabs(1);
    app.viewport_size = (1280, 720);
    app.cell = (8.0, 16.0);
    app.reduced_motion = true;
    app.sync();
    let pane = app.focused.clone();
    assert_eq!(
        app.pane_location_rect(&pane),
        None,
        "a local pane has no chip"
    );
    let session = app.active_session().unwrap().to_owned();
    app.panels.rows = panels::pane_rows(&json!({"rows":[
        {"pane":pane,"session":session,"title":"t","host":"ops@10.0.4.21"}]}));
    let rect = app.pane_location_rect(&pane).expect("a chip");
    app.force_dirty = true;
    app.sync();
    let drawn = app
        .underlay
        .texts()
        .iter()
        .find(|t| t.text.contains("10.0.4.21") && t.rect[0] >= rect[0])
        .expect("the chip's words")
        .rect;
    assert!(
        drawn[0] + 1.0 > rect[0] && drawn[0] < rect[0] + rect[2],
        "{drawn:?} {rect:?}"
    );
    assert!(drawn[1] >= rect[1] - 1.0 && drawn[1] < rect[1] + rect[3]);
}

/// The palette is as modal as the two connection surfaces: no file and no wheel goes under it,
/// with or without a pill, and the wheel moves its own list.
#[test]
fn the_palette_keeps_the_wheel_and_dropped_files_from_the_pane() {
    for pill in [false, true] {
        let mut rec = recording("drop", "");
        let app = &mut rec.app;
        let at = low_in_pane(app);
        app.set_overlay(Overlay::Palette);
        app.refilter_now();
        if pill {
            app.push_palette_query("ssh ");
            app.refilter_now();
        }
        move_to(app, at);
        app.drop_hover();
        assert!(app.drops.highlight.is_none(), "{pill}");
        app.dropped_file(std::path::Path::new("/etc/hostname"));
        assert!(app.pending_upload.is_none() && app.overlay == Overlay::Palette);
        let before = app.selected;
        app.wheel_phased(
            winit::event::MouseScrollDelta::LineDelta(0.0, -1.0),
            winit::event::TouchPhase::Moved,
        );
        if app
            .filtered
            .iter()
            .filter(|r| r["available"] != false)
            .count()
            > 1
        {
            assert_ne!(app.selected, before, "{pill}: the list moved");
        }
        app.set_overlay(Overlay::None);
        assert_eq!(rec.received(), SENTINEL, "{pill}");
    }
}

#[test]
fn the_view_covers_every_pane_header_with_and_without_a_title_bar() {
    for titlebar in [false, true] {
        let (mut app, _) = app_with_real_tabs(2);
        app.viewport_size = (1280, 760);
        app.panels.tabs_titlebar = titlebar;
        app.setup_layout();
        let view = view_rect(&app, 1280.0, 760.0);
        for pane in &app.views {
            let card = app.geometry().view(pane).card;
            assert!(
                // As in 1.0.0 the view may start a few points inside the card; a header is ~40 high.
                view[1] <= card[1] + 4.0 && view[1] + view[3] >= card[1] + card[3] - 4.0,
                "title bar {titlebar}: {view:?} leaves {card:?} uncovered"
            );
        }
    }
}

/// The new service answers with other ids for the same tabs, as after a restart.
fn as_another_service(app: &mut App) {
    let mut renamed = app.last_layout.to_string();
    for id in app.core_tab_ids() {
        renamed = renamed.replace(&format!("\"{id}\""), &format!("\"new-{id}\""));
    }
    let layout: Value = serde_json::from_str(&renamed).unwrap();
    app.apply_layout(layout);
}

#[test]
fn a_service_restart_keeps_the_tab_and_its_text_and_no_key_reaches_a_shell() {
    let mut rec = recording("restart", "");
    let app = &mut rec.app;
    show(app, View::Manage);
    app.cx.panel.drafts.set(
        "h1",
        crate::app::cx::panel::fields::Field::User,
        "ops".into(),
    );
    // A different service run: the window asks for its layout again, the events have a gap.
    app.seen_restarts = u64::MAX;
    app.sync();
    press(app, WinitKey::Character("x".into()), Some("x"));
    app.cx_event(&json!({"seq": 1, "kind": "events.gap"}));
    press(app, WinitKey::Character("y".into()), Some("y"));
    as_another_service(app);
    assert!(
        app.window_tabs.get("window:connections").is_some(),
        "it stays in the list"
    );
    assert!(app.cx_unsaved(), "what was typed is still there");
    // Closing it still asks: the text is not lost on the way.
    app.request_close_window_tab("window:connections");
    assert_eq!(app.overlay, Overlay::Confirm);
    app.close_confirm(false);
    app.activate_tab("window:connections");
    assert!(app.connections_front() && app.cx_unsaved());
    app.leave_window_tab();
    // Only the sentinel, typed after the tab was left, reached the shell.
    assert_eq!(rec.received(), SENTINEL);
}

#[test]
fn a_handoff_keeps_the_tab_in_front_with_its_text_and_no_key_reaches_a_shell() {
    let mut rec = recording("handoff", "");
    let app = &mut rec.app;
    show(app, View::Manage);
    app.cx.panel.drafts.set(
        "h1",
        crate::app::cx::panel::fields::Field::User,
        "ops".into(),
    );
    // The service is replaced by one that keeps the same layout: a gap, the layout again.
    app.cx_event(&json!({"seq": 1, "kind": "events.gap"}));
    press(app, WinitKey::Character("x".into()), Some("x"));
    let same = app.last_layout.clone();
    app.apply_layout(same);
    press(app, WinitKey::Character("y".into()), Some("y"));
    assert!(
        app.connections_front(),
        "the same tab is still the shown one"
    );
    assert!(app.cx_unsaved());
    app.leave_window_tab();
    assert_eq!(rec.received(), SENTINEL);
}

// ---- the page is in front with nothing over it: what the independent review proved

// ---- review probes: each asserts the SAFE behaviour
#[test]
fn a_request_card_over_the_tab_sends_no_key_ime_paste_or_drop_to_a_shell() {
    let mut rec = recording("zzcard", "");
    show(&mut rec.app, View::Manage);
    let app = &mut rec.app;
    press(app, WinitKey::Character("a".into()), Some("a"));
    app.call(
        "request.create",
        json!({"kind":"pick","title":"t","options":["a","b"]}),
    );
    app.reload_pending(false);
    app.open_attention_if_allowed();
    assert!(
        app.overlay == Overlay::Attention,
        "the card is up over the page"
    );
    assert!(!app.attention_focused, "and has not taken the keys");
    for c in ["r", "m"] {
        press(app, WinitKey::Character(c.into()), Some(c));
    }
    app.ime_commit("ime".into());
    app.dropped_file(std::path::Path::new("/etc/hostname"));
    assert!(app.pending_upload.is_none());
    app.overlay = Overlay::None;
    app.popover_transition = None;
    app.cx_reset_for_test();
    assert_eq!(rec.received(), SENTINEL);
}

#[test]
fn a_hidden_tab_that_ends_does_not_pull_the_person_out_of_the_page() {
    let mut rec = recording("zzexit", "");
    let ws = rec.app.workspace.clone();
    let made = rec.app.call(
        "tab.create",
        json!({"workspace":ws,"name":"b","argv":["/bin/sh","-c","sleep 30"]}),
    );
    rec.app.refresh_layout();
    assert_eq!(rec.app.tab, made["tab"].as_str().unwrap());
    show(&mut rec.app, View::Manage);
    // The shell of the tab behind the page ends.
    rec.app
        .call("pane.close", json!({"pane":made["pane"],"confirm":true}));
    rec.app.reap_empty_tabs();
    press(&mut rec.app, WinitKey::Character("x".into()), Some("x"));
    rec.app.cx_reset_for_test();
    assert_eq!(rec.received(), SENTINEL);
}

#[test]
fn menu_and_command_splits_do_not_change_the_hidden_tab() {
    let (mut app, _) = app_with_real_tabs(1);
    app.viewport_size = (1280, 720);
    show(&mut app, View::Manage);
    let n = app.views.len();
    app.run_command(crate::app::keys::Command::SplitRight);
    assert_eq!((app.views.len(), app.connections_front()), (n, true));
}

#[test]
fn the_palette_does_not_split_the_hidden_pane() {
    let (mut app, _) = app_with_real_tabs(2);
    app.viewport_size = (1280, 720);
    show(&mut app, View::Manage);
    let n = app.core_tab_ids().len();
    app.open_palette_for("pane.split");
    let end = Instant::now() + Duration::from_millis(500);
    while Instant::now() < end {
        app.poll_palette();
        std::thread::sleep(Duration::from_millis(10));
    }
    if let Some(form) = app.form.clone() {
        app.run_form(form);
    }
    app.refresh_layout();
    assert_eq!((app.views.len(), app.core_tab_ids().len()), (1, n));
}

#[test]
fn the_tab_is_dragged_by_real_press_move_and_release_events() {
    let (mut app, _) = app_with_real_tabs(2);
    app.viewport_size = (1280, 720);
    app.scale = 1.0;
    app.reduced_motion = true;
    app.panels.tabs_titlebar = true;
    show(&mut app, View::Manage);
    let slots = crate::app::chrome::Toolbar::new(&app, 1280.0).tab_slots();
    let rect = |id: &str| slots.iter().find(|(_, s)| s == id).unwrap().0;
    let w = rect("window:connections");
    let first = slots[0].0;
    move_to(&mut app, [w[0] + 20.0, w[1] + w[3] * 0.5]);
    app.left_press();
    assert!(app.tab_drag.is_some(), "the press starts a drag");
    for x in [w[0] - 20.0, first[0] + 10.0, first[0] + 4.0] {
        move_to(&mut app, [x, w[1] + w[3] * 0.5]);
    }
    app.left_release();
    assert_eq!(app.shown_index("window:connections"), Some(0));
}

#[test]
fn a_host_added_while_away_is_listed_on_return() {
    let (mut app, tabs) = app_with_real_tabs(2);
    app.viewport_size = (1280, 720);
    show(&mut app, View::Manage);
    app.activate_tab(&tabs[0]);
    app.call(
        "host.add",
        json!({"label":"zzlate","host":"late.example","user":"ops"}),
    );
    app.apply_events(json!([{"seq": 9_100, "kind": "host.added", "data": {}}]));
    app.activate_tab("window:connections");
    app.sync();
    assert!(app.cx.view.data.hosts.iter().any(|h| h.label == "zzlate"));
}

#[test]
fn core_is_not_told_the_hidden_tab_is_looked_at() {
    let (mut app, _) = app_with_real_tabs(1);
    app.viewport_size = (1280, 720);
    app.window_focused = true;
    show(&mut app, View::Manage);
    app.report_attention_focus();
    assert_eq!(
        app.alert_focus.as_ref().and_then(|(_, tab)| tab.clone()),
        None
    );
}

#[test]
fn an_answer_that_comes_while_away_is_taken_and_not_waited_for() {
    let (mut app, tabs) = app_with_real_tabs(2);
    app.viewport_size = (1280, 720);
    show(&mut app, View::Manage);
    let n = 777_001;
    app.cx.view.awaiting_contexts = Some(n);
    app.activate_tab(&tabs[0]);
    let mut reply = json!({"contexts": []});
    requests::attach(&mut reply, &requests::tag("view-contexts", n));
    let taken = app.cx_answered("kube.contexts", &reply);
    app.activate_tab("window:connections");
    app.sync();
    assert!(
        app.cx.view.awaiting_contexts != Some(n),
        "swallowed={taken}, still awaited"
    );
}

#[test]
fn the_palette_does_not_close_the_hidden_pane() {
    let (mut app, tabs) = app_with_real_tabs(1);
    app.viewport_size = (1280, 720);
    let ws = app.workspace.clone();
    app.call(
        "tab.create",
        json!({"workspace":ws,"name":"idle","argv":["/bin/sh","-i"]}),
    );
    app.refresh_layout();
    std::thread::sleep(Duration::from_millis(300));
    show(&mut app, View::Manage);
    app.open_palette_for("pane.close");
    let end = Instant::now() + Duration::from_millis(500);
    while Instant::now() < end {
        app.poll_palette();
        std::thread::sleep(Duration::from_millis(10));
    }
    if let Some(form) = app.form.clone() {
        app.run_form(form);
    }
    app.refresh_layout();
    assert!(
        app.core_tab_ids().len() == 2 && app.strip.is_none() && app.connections_front(),
        "tabs={} strip={} confirm={} front={} {tabs:?}",
        app.core_tab_ids().len(),
        app.strip.is_some(),
        app.confirm.is_some(),
        app.connections_front()
    );
}

#[test]
fn an_ordinary_tab_dragged_past_the_window_tab_moves_in_the_list() {
    let (mut app, core) = app_with_real_tabs(2);
    show(&mut app, View::Manage);
    app.move_shown_tab("window:connections", 1);
    assert_eq!(app.shown_index("window:connections"), Some(1));
    let asked = app.move_shown_tab(&core[0], 1);
    if let Some(i) = asked {
        app.call("tab.reorder", json!({"tab":core[0],"index":i}));
        app.refresh_layout();
    }
    assert_eq!(app.shown_index(&core[0]), Some(1), "asked={asked:?}");
}

#[test]
fn a_middle_click_closes_the_tab_while_the_page_is_in_front() {
    let (mut app, _) = app_with_real_tabs(2);
    app.viewport_size = (1280, 720);
    app.scale = 1.0;
    app.panels.tabs_titlebar = true;
    show(&mut app, View::Manage);
    let slots = crate::app::chrome::Toolbar::new(&app, 1280.0).tab_slots();
    let w = slots
        .iter()
        .find(|(_, s)| s == "window:connections")
        .unwrap()
        .0;
    move_to(&mut app, [w[0] + 20.0, w[1] + w[3] * 0.5]);
    app.middle_press();
    assert!(app.window_tabs.is_empty());
}

// ---- the second review: getting away from a page, and the cards over it
fn page_in_front(app: &mut App, review: bool) {
    if review {
        app.show_window_tab(crate::app::window_tabs::WindowTabKind::Review(
            "/nonexistent/page".into(),
        ));
    } else {
        show(app, View::Manage);
    }
    assert!(app.page_front());
}

#[test]
fn zz_nothing_reaches_the_shell_from_either_page_with_and_without_layers() {
    use crate::clipboard::{Clipboard, RealClipboard};
    for review in [false, true] {
        for over in [
            "none",
            "card",
            "card-focused",
            "palette",
            "confirm",
            "bell",
            "sessions",
        ] {
            let mut rec = recording("zzall", "\\033[?1000h\\033[?1006h");
            let app = &mut rec.app;
            page_in_front(app, review);
            match over {
                "card" | "card-focused" => {
                    app.call(
                        "request.create",
                        json!({"kind":"pick","title":"t","options":["a","b"]}),
                    );
                    app.reload_pending(false);
                    app.open_attention(over == "card-focused");
                }
                "palette" => app.open_palette_list(""),
                "confirm" => {
                    let ws = app.workspace.clone();
                    app.confirm_action("workspace.close", "workspace", &ws);
                }
                "bell" => app.show_notifications(),
                "sessions" => app.set_overlay(Overlay::Sessions),
                _ => {}
            }
            RealClipboard.set_text("zzpaste\n").unwrap();
            app.handle_paste();
            for c in ["q", "x", "7"] {
                press(app, WinitKey::Character(c.into()), Some(c));
            }
            for named in [
                NamedKey::ArrowDown,
                NamedKey::Tab,
                NamedKey::Backspace,
                NamedKey::PageUp,
            ] {
                press(app, WinitKey::Named(named), None);
            }
            chord(app, ModifiersState::CONTROL, "c");
            chord(app, primary(), "v");
            app.ime_commit("ime".into());
            app.dropped_file(std::path::Path::new("/etc/hostname"));
            move_to(app, [700.0, 300.0]);
            app.wheel(MouseScrollDelta::LineDelta(0.0, 3.0));
            app.open_workspace_row_menu();
            RealClipboard::reset();
            app.set_overlay(Overlay::None);
            app.overlay = Overlay::None;
            app.pending_paste = None;
            app.cx_reset_for_test();
            assert_eq!(rec.received(), SENTINEL, "review={review} over={over}");
        }
    }
}

#[test]
fn zz_a_click_lands_on_no_hidden_pane_under_a_card() {
    for review in [false, true] {
        let mut rec = recording("zzclick", "\\033[?1000h\\033[?1006h");
        let app = &mut rec.app;
        page_in_front(app, review);
        app.call(
            "request.create",
            json!({"kind":"pick","title":"t","options":["a","b"]}),
        );
        app.reload_pending(false);
        app.open_attention(false);
        for p in [[300.0, 600.0], [700.0, 300.0], [1000.0, 650.0]] {
            move_to(app, p);
            app.left_press();
            app.left_release();
        }
        app.set_overlay(Overlay::None);
        app.overlay = Overlay::None;
        app.cx_reset_for_test();
        assert_eq!(rec.received(), SENTINEL, "review={review}");
    }
}

#[test]
fn zz_a_hidden_tab_that_ends_leaves_either_page_in_front() {
    for review in [false, true] {
        let (mut app, _) = app_with_real_tabs(2);
        app.viewport_size = (1280, 720);
        page_in_front(&mut app, review);
        let pane = app.focused.clone();
        app.call("pane.close", json!({"pane":pane,"confirm":true}));
        app.reap_empty_tabs();
        assert!(app.page_front(), "review={review}");
    }
}

#[test]
fn zz_choosing_a_tab_in_the_palette_shows_it() {
    // With an event loop a palette row goes through launch_action (palette_input.rs).
    let (mut app, tabs) = app_with_real_tabs(2);
    app.viewport_size = (1280, 720);
    page_in_front(&mut app, false);
    app.launch_action("tab.activate".into(), json!({"tab":tabs[0]}));
    app.refresh_layout();
    assert_eq!(
        (app.tab.clone(), app.page_front()),
        (tabs[0].clone(), false)
    );
}

#[test]
fn zz_an_agent_row_in_the_tab_before_shows_that_tab() {
    let (mut app, _) = app_with_real_tabs(2);
    app.viewport_size = (1280, 720);
    app.sync();
    page_in_front(&mut app, false);
    let place = crate::app::panels::Place {
        workspace: app.workspace.clone(),
        tab: app.tab.clone(),
        pane: app.focused.clone(),
    };
    app.panels.activity.active_workspace = app.workspace.clone();
    app.goto_place(&place);
    assert!(
        !app.page_front(),
        "the page stays and nothing is said: {:?}",
        app.result
    );
}

#[test]
fn zz_palette_layout_and_move_do_not_act_on_the_hidden_tab() {
    let (mut app, _) = app_with_real_tabs(2);
    app.viewport_size = (1280, 720);
    page_in_front(&mut app, false);
    app.start_palette_action(
        "layout.choose".into(),
        &json!({"name":"layout.choose"}),
        false,
    );
    let layout = app.overlay == Overlay::ChooseLayout;
    app.set_overlay(Overlay::None);
    app.overlay = Overlay::None;
    app.start_palette_action("pane.move".into(), &json!({"name":"pane.move"}), false);
    let moving = app.pick.is_some();
    assert_eq!((layout, moving), (false, false));
}

#[test]
fn zz_a_toast_over_the_page_is_pressed_not_the_page() {
    let (mut app, _) = app_with_real_tabs(1);
    app.viewport_size = (1280, 720);
    app.scale = 1.0;
    page_in_front(&mut app, false);
    app.failed("Something failed", "detail");
    let laid = app.popup_layout();
    assert!(!laid.is_empty(), "a toast is up");
    let id = laid[0].id;
    let mut hit = None;
    'outer: for x in 0..1280 {
        for y in 0..720 {
            if matches!(crate::app::notices::popup_hit(&laid, [x as f32, y as f32]), Some(crate::app::notices::PopupHit::Dismiss(i)) if i == id)
            {
                hit = Some([x as f32 + 2.0, y as f32 + 2.0]);
                break 'outer;
            }
        }
    }
    move_to(&mut app, hit.expect("a dismiss button"));
    app.left_press();
    assert!(app.popup_layout().iter().all(|p| p.id != id), "still up");
}

#[test]
fn zz_reopening_a_closed_tab_shows_it() {
    let (mut app, tabs) = app_with_real_tabs(2);
    app.viewport_size = (1280, 720);
    app.call("tab.close", json!({"tab":tabs[0],"confirm":true}));
    app.refresh_layout();
    page_in_front(&mut app, false);
    app.run_command(crate::app::keys::Command::ReopenClosed);
    app.refresh_layout();
    assert_eq!((app.core_tab_ids().len(), app.page_front()), (2, false));
}

#[test]
fn zz_closing_a_busy_pane_from_the_sidebar_can_be_answered() {
    let (mut app, _) = app_with_real_tabs(1);
    app.viewport_size = (1280, 720);
    let ws = app.workspace.clone();
    app.call(
        "tab.create",
        json!({"workspace":ws,"name":"busy","argv":["/bin/sh","-c","sleep 31"]}),
    );
    app.refresh_layout();
    page_in_front(&mut app, false);
    let pane = app.focused.clone();
    app.request_pane_close(&pane);
    if app.strip.is_some() {
        press(&mut app, WinitKey::Named(NamedKey::Escape), None);
        assert!(
            app.strip.is_none(),
            "the question cannot be answered over the page"
        );
    }
}
