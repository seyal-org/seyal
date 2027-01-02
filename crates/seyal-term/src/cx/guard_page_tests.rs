//! A page tab in front: nothing reaches a hidden shell, and every way out leaves the page.

use super::*;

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
fn nothing_reaches_the_shell_from_either_page_with_and_without_layers() {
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
fn a_click_lands_on_no_hidden_pane_under_a_card() {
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
fn a_hidden_tab_that_ends_leaves_either_page_in_front() {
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
fn choosing_a_tab_in_the_palette_shows_it() {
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
fn an_agent_row_in_the_tab_before_shows_that_tab() {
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
fn palette_layout_and_move_do_not_act_on_the_hidden_tab() {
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
fn a_toast_over_the_page_is_pressed_not_the_page() {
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
fn reopening_a_closed_tab_shows_it() {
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
fn closing_a_busy_pane_from_the_sidebar_can_be_answered() {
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

// ---- the third review: a pane the person chose, and every way out
fn busy_pane_behind_a_page(name: &str) -> (App, String) {
    let (mut app, _) = app_with_real_tabs(1);
    app.viewport_size = (1280, 720);
    let ws = app.workspace.clone();
    app.call(
        "tab.create",
        json!({"workspace":ws,"name":name,"argv":["/bin/sh","-c","sleep 31"]}),
    );
    app.refresh_layout();
    page_in_front(&mut app, false);
    let pane = app.focused.clone();
    (app, pane)
}

#[test]
fn answering_close_over_the_page_closes_the_pane() {
    let (mut app, pane) = busy_pane_behind_a_page("busy");
    app.request_pane_close(&pane);
    assert!(app.strip.is_some(), "it asks");
    press(&mut app, WinitKey::Named(NamedKey::Tab), None);
    press(&mut app, WinitKey::Named(NamedKey::Enter), None);
    app.refresh_layout();
    assert!(
        !app.last_layout["model"]["panes"]
            .to_string()
            .contains(&format!("\"{pane}\"")),
        "Close was pressed and the pane is still there; toast={} notice={:?}",
        app.undo_toast.is_some(),
        app.popup_layout().first().map(|p| p.id)
    );
}

#[test]
fn a_pane_renamed_from_its_sidebar_row_is_renamed() {
    let (mut app, pane) = busy_pane_behind_a_page("busy");
    app.rename_pane_at(&pane);
    app.ime_commit("zzname".into());
    press(&mut app, WinitKey::Named(NamedKey::Enter), None);
    app.refresh_layout();
    assert!(
        app.last_layout.to_string().contains("zzname"),
        "the new name is dropped"
    );
}

#[test]
fn every_way_out_leaves_the_page() {
    type Way = (&'static str, fn(&mut App, &[String]));
    let ways: Vec<Way> = vec![
        ("workspace", |a, _| {
            let w = a.workspace.clone();
            a.launch_action("workspace.activate".into(), json!({"workspace":w}));
        }),
        ("new tab", |a, _| a.new_tab()),
        ("sidebar tab", |a, t| a.focus_tab(t[0].clone(), None)),
        ("same tab", |a, _| {
            let t = a.tab.clone();
            a.activate_tab(&t);
        }),
        ("command 1", |a, _| {
            a.run_command(crate::app::keys::Command::TabAt(1))
        }),
        ("step", |a, _| {
            a.run_command(crate::app::keys::Command::NextTab)
        }),
        ("reveal", |a, _| {
            let p = a.focused.clone();
            a.reveal_pane(p);
        }),
        ("slot", |a, _| {
            a.run_command(crate::app::keys::Command::WorkspaceSlot(1))
        }),
        ("agent preset", |a, _| {
            a.launch_action("agent.start_preset".into(), json!({"preset":"none"}))
        }),
        ("kube logs", |a, _| {
            a.launch_action("kube.logs_pane".into(), json!({"context":"none","pod":"p"}))
        }),
        ("kube shell", |a, _| {
            a.launch_action("kube.exec_pane".into(), json!({"context":"none","pod":"p"}))
        }),
        ("layout template", |a, _| {
            a.launch_action("layout.template.load".into(), json!({"name":"none"}))
        }),
        ("kind pane row", |a, t| {
            let p = a.focused.clone();
            a.set_overlay(Overlay::Palette);
            a.filtered = vec![json!({"kind":"pane","tab":t[0],"pane":p,"workspace":a.workspace})];
            a.run_palette_entry(0);
        }),
    ];
    let mut stuck = vec![];
    for review in [false, true] {
        for (name, way) in &ways {
            let (mut app, tabs) = app_with_real_tabs(2);
            app.viewport_size = (1280, 720);
            page_in_front(&mut app, review);
            way(&mut app, &tabs);
            app.refresh_layout();
            if app.page_front() {
                stuck.push(format!("{name} review={review}"));
            }
        }
    }
    assert!(stuck.is_empty(), "{stuck:?}");
}

#[test]
fn the_palette_goes_from_one_page_to_the_other() {
    let (mut app, _) = app_with_real_tabs(1);
    app.viewport_size = (1280, 720);
    page_in_front(&mut app, false);
    page_in_front(&mut app, true);
    app.launch_action("tab.activate".into(), json!({"tab":"window:connections"}));
    assert!(app.connections_front());
    app.launch_action("tab.close".into(), json!({"tab":"window:connections"}));
    assert!(app.window_tabs.get("window:connections").is_none());
}

#[test]
fn strip_up_sends_nothing_to_a_shell() {
    let mut rec = recording("yystrip", "");
    let app = &mut rec.app;
    page_in_front(app, false);
    let pane = app.focused.clone();
    app.request_pane_close(&pane);
    for c in ["q", "x"] {
        press(app, WinitKey::Character(c.into()), Some(c));
    }
    app.ime_commit("ime".into());
    app.dropped_file(std::path::Path::new("/etc/hostname"));
    app.handle_paste();
    app.strip = None;
    app.cx_reset_for_test();
    assert_eq!(rec.received(), SENTINEL);
}

#[test]
fn answering_close_with_the_page_left_works() {
    let (mut app, pane) = busy_pane_behind_a_page("busy");
    app.leave_window_tab();
    app.request_pane_close(&pane);
    press(&mut app, WinitKey::Named(NamedKey::Tab), None);
    press(&mut app, WinitKey::Named(NamedKey::Enter), None);
    app.refresh_layout();
    assert!(
        !app.last_layout["model"]["panes"]
            .to_string()
            .contains(&format!("\"{pane}\"")),
        "the control"
    );
}

#[test]
fn control_rename_without_a_page() {
    let (mut app, pane) = busy_pane_behind_a_page("busy");
    app.leave_window_tab();
    app.rename_pane_at(&pane);
    app.ime_commit("zzname".into());
    press(&mut app, WinitKey::Named(NamedKey::Enter), None);
    app.refresh_layout();
    assert!(app.last_layout.to_string().contains("zzname"));
}

// ---- an answer never takes the keyboard from a person who used the page again
#[test]
fn a_late_answer_does_not_pull_a_person_who_came_back_and_types() {
    for review in [false, true] {
        for name in [
            "agent.start",
            "agent.start_preset",
            "kube.logs_pane",
            "layout.template.load",
            "worktree.create",
            "remote.open_session",
        ] {
            let mut rec = recording("xxlate", "");
            let app = &mut rec.app;
            page_in_front(app, review);
            // Asked for from the page; the page steps aside.
            assert!(
                !app.page_refuses(name, &json!({})) && !app.page_front(),
                "{name}"
            );
            // It takes its time; the person goes back and types.
            page_in_front(app, review);
            press(app, WinitKey::Character("a".into()), Some("a"));
            let pane = app.focused.clone();
            app.note_action_result(name, &json!({"pane":pane,"tab":app.tab}));
            for c in ["r", "m"] {
                press(app, WinitKey::Character(c.into()), Some(c));
            }
            let front = app.page_front();
            app.cx_reset_for_test();
            assert_eq!(
                (front, rec.received().as_str()),
                (true, SENTINEL),
                "{name} review={review}"
            );
        }
    }
}

#[test]
fn an_agents_own_pane_or_a_read_leaves_the_page_in_front() {
    for review in [false, true] {
        let (mut app, _) = app_with_real_tabs(1);
        app.viewport_size = (1280, 720);
        page_in_front(&mut app, review);
        let ws = app.workspace.clone();
        let made = app.call(
            "tab.create",
            json!({"workspace":ws,"name":"x","argv":["/bin/sh","-c","sleep 30"]}),
        );
        app.apply_events(json!([{"seq": 9_200, "kind": "layout.changed", "data": made}]));
        app.refresh_layout();
        for name in [
            "host.status",
            "edit.history",
            "run.list",
            "agent.list",
            "changes.get",
        ] {
            app.note_action_result(name, &json!({"pane":"p1","tab":"t1","panes":["p1"]}));
        }
        assert!(app.page_front(), "review={review}");
    }
}

// ---- every use of a page counts, so a late answer leaves it alone
#[test]
fn any_use_of_a_page_since_a_launch_keeps_the_page_in_front_when_the_answer_comes() {
    for review in [false, true] {
        // Untouched: the new pane comes to the front.
        let (mut app, _) = app_with_real_tabs(1);
        app.viewport_size = (1280, 720);
        page_in_front(&mut app, review);
        assert!(!app.page_refuses("kube.port_forward", &json!({})));
        app.note_action_result("kube.port_forward", &json!({"pane":"p1"}));
        assert!(!app.page_front(), "untouched, review={review}");
        type Use = (&'static str, fn(&mut App));
        let uses: [Use; 8] = [
            ("key", |a| {
                press(a, WinitKey::Character("x".into()), Some("x"))
            }),
            ("ime", |a| a.ime_commit("x".into())),
            ("paste", |a| {
                use crate::clipboard::{Clipboard, RealClipboard};
                RealClipboard.set_text("zz").unwrap();
                a.handle_paste();
                RealClipboard::reset();
            }),
            ("drop", |a| {
                a.dropped_file(std::path::Path::new("/etc/hostname"))
            }),
            ("wheel", |a| {
                move_to(a, [700.0, 400.0]);
                a.wheel(MouseScrollDelta::LineDelta(0.0, -3.0));
            }),
            ("click", |a| {
                move_to(a, [700.0, 400.0]);
                a.left_press();
                a.left_release();
            }),
            ("other page and back", |a| {
                let r = a.review_front();
                page_in_front(a, !r);
                page_in_front(a, r);
            }),
            ("pane and back", |a| {
                let r = a.review_front();
                let t = a.tab.clone();
                a.activate_tab(&t);
                page_in_front(a, r);
            }),
        ];
        for (name, using) in uses {
            page_in_front(&mut app, review);
            // Launched from the page: it steps aside. The person comes back and uses it.
            app.page_refuses("kube.port_forward", &json!({}));
            page_in_front(&mut app, review);
            using(&mut app);
            app.set_overlay(Overlay::None);
            app.note_action_result("kube.port_forward", &json!({"pane":"p1"}));
            assert!(app.page_front(), "{name} review={review}");
        }
    }
}

#[test]
fn two_launches_in_flight_never_pull_a_page_that_was_used() {
    for name in ["agent.start", "kube.port_forward"] {
        let (mut app, _) = app_with_real_tabs(1);
        app.viewport_size = (1280, 720);
        page_in_front(&mut app, false);
        app.page_refuses(name, &json!({}));
        page_in_front(&mut app, false);
        app.page_refuses(name, &json!({}));
        page_in_front(&mut app, false);
        press(&mut app, WinitKey::Character("x".into()), Some("x"));
        app.note_action_result(name, &json!({"pane":"p1"}));
        press(&mut app, WinitKey::Character("x".into()), Some("x"));
        app.note_action_result(name, &json!({"pane":"p2"}));
        assert!(app.page_front(), "{name}");
    }
}
