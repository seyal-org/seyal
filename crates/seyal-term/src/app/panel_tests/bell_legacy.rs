use super::*;

#[test]
fn showing_an_agent_without_exact_pane_identity_keeps_the_inbox_open() {
    use crate::app::panels::Act;
    let (mut app, _) = app_with_real_tabs(1);
    let focused = app.focused.clone();
    app.overlay = Overlay::Bell;
    app.panels.bell = vec![json!({"agent":"worker","state":"working","pane":"old-pane"})];
    assert!(
        app.inbox_entries().is_empty(),
        "the working agent stays in the sidebar"
    );
    app.inbox_act(0, Act::Show);
    assert_eq!(app.overlay, Overlay::Bell);
    assert_eq!(app.focused, focused);
    assert_eq!(app.notices.open_errors(), 0);

    app.panels.bell[0]["state"] = json!("blocked");
    assert_eq!(
        app.inbox_entries().len(),
        1,
        "legacy input still needs attention"
    );
    app.inbox_act(0, Act::Show);
    assert_eq!(app.overlay, Overlay::Bell);
    assert_eq!(app.focused, focused);
    assert_eq!(app.notices.open_errors(), 1);
}

#[test]
fn bell_refresh_clears_mail_from_a_same_name_row_when_its_pane_changed() {
    let (mut app, _) = app_with_real_tabs(1);
    app.overlay = Overlay::Bell;
    app.panels.bell = vec![json!({
        "agent":"worker", "pane":"old-pane", "session":"s1", "run_id":"r1",
        "mail":{"unread_count":1,"unwoken_count":1}
    })];
    app.refresh_open_bell_mail(&json!([{
        "agent":"worker", "state":"working", "pane":"new-pane", "session":"s1", "run_id":"r1",
        "mail":{"unread_count":2,"unwoken_count":1,"last_unwoken_reason":"off"}
    }]));
    assert!(app.panels.bell[0]["mail"].is_null());
    let current = app
        .panels
        .bell
        .iter()
        .find(|row| row["type"] == "mail")
        .expect("the current pane gets a distinct mail row");
    assert_eq!(current["pane"], "new-pane");
    assert_eq!(current["mail"]["unread_count"], 2);
}

#[test]
fn a_failed_agent_counts_for_the_bell_after_the_blocked_ones() {
    let (mut app, _) = app_with_real_tabs(1);
    for name in ["broken", "waiting"] {
        app.call(
            "agent.start",
            json!({"name":name,"kind":"shell","argv":["/bin/sh","-c","sleep 30"],"placement":"split"}),
        );
    }
    app.call("agent.report", json!({"agent":"broken","state":"failed"}));
    app.call("agent.report", json!({"agent":"waiting","state":"blocked"}));
    app.refresh_agent_status();
    assert_eq!(
        app.attention_count(),
        1,
        "a failed agent is Done or Failed, not Needs you"
    );
    let names: Vec<String> = app
        .bell_items()
        .unwrap()
        .iter()
        .map(|a| a["agent"].as_str().unwrap_or("").to_owned())
        .collect();
    assert_eq!(names, ["waiting", "broken"]);
}

#[test]
fn p10c_unwoken_mail_needs_attention_even_while_its_agent_is_working() {
    let (mut app, _) = app_with_real_tabs(1);
    app.agents = json!([{
        "agent":"worker", "state":"working", "pane":"p1", "session":"s1", "run_id":"r1",
        "mail":{"unread_count":1,"unwoken_count":1}
    }]);
    app.panels.bell = app.agents.as_array().unwrap().clone();
    assert_eq!(app.attention_count(), 1);
    let entries = app.inbox_entries();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].group, crate::app::panels::Group::NeedsYou);
}

#[test]
fn p10c_narrow_titlebar_keeps_the_tab_switcher() {
    use crate::app::chrome::Toolbar;
    let (mut app, _) = app_with_real_tabs(3);
    app.viewport_size = (420, 500);
    app.panels.sidebar_on = false;
    app.call(
        "workspace.rename",
        json!({
            "workspace":app.workspace, "name":"A workspace name long enough to fill its full slot"
        }),
    );
    app.refresh_layout();
    let toolbar = Toolbar::new(&app, 420.0);
    assert!(toolbar.sessions_button().is_some());
}

#[test]
fn p10c_bell_badge_and_inbox_follow_the_button_in_all_tab_placements() {
    use crate::app::{
        chrome::{self, Tool, Toolbar},
        panels,
    };
    let (mut app, _) = app_with_real_tabs(3);
    app.agents = json!([{"agent":"review", "state":"blocked", "pane":"a"}]);
    for (width, sidebar, rail, top) in [
        (1000, true, false, false),
        (1000, true, true, false),
        (1000, true, false, true),
        (420, false, false, true),
    ] {
        app.viewport_size = (width, 600);
        app.panels.sidebar_on = sidebar;
        app.panels.rail = rail;
        app.panels.tabs_titlebar = top;
        let bounds = app.inbox_bounds();
        let frame = panels::inbox_layout(bounds, &[], 0).frame;
        let toolbar = Toolbar::new(&app, width as f32);
        let bell = toolbar.control_rect(&Tool::Attention).unwrap();
        let center = bell[0] + bell[2] * 0.5;
        assert!(frame[0] <= center && center <= frame[0] + frame[2]);
        assert!(frame[1] >= bell[1] + bell[3]);
        assert!(frame[0] >= 0.0 && frame[0] + frame[2] <= width as f32);
        assert!(frame[1] + frame[3] <= 600.0);
        let badge = chrome::bell_badge_rect(bell);
        assert!(badge[0] >= bell[0] && badge[0] + badge[2] <= bell[0] + bell[2]);
        assert!(badge[1] >= bell[1] && badge[1] + badge[3] <= bell[1] + bell[3]);

        let colors = app.chrome_colors();
        let mut scene = crate::app::gpu::UiScene::default();
        toolbar.draw(&mut scene, &app, width as f32, colors);
        assert!(
            scene
                .texts()
                .iter()
                .any(|text| text.rect == badge && text.text == "1")
        );
        let ink = crate::app::tokens::text_secondary(colors.dark);
        let glyph: Vec<_> = scene
            .shapes()
            .into_iter()
            .filter(|shape| {
                let [x, y, w, h] = shape.rect;
                (shape.fill == ink || shape.border == ink)
                    && x >= bell[0]
                    && x + w <= bell[0] + bell[2]
                    && y >= bell[1]
                    && y + h <= bell[1] + bell[3]
            })
            .collect();
        assert_eq!(glyph.len(), 3, "the dome, rim and clapper are visible");
        assert!(glyph.iter().all(|shape| {
            let [x, y, w, _] = shape.rect;
            // The number may touch the bell's shoulder, never hide it.
            x + w <= badge[0] + 3.0 || y >= badge[1] + badge[3]
        }));
    }
}

#[test]
fn p10c_agent_context_uses_the_selected_row_and_a_gone_row_cannot_activate_a_tab() {
    use crate::app::accessibility::NavigationTarget;
    let (mut app, _) = app_with_real_tabs(2);
    app.viewport_size = (1000, 600);
    app.panels.activity = super::panels::parse_activity(&json!({"activity":{"agents":[
        {"agent":"lead","session":"s1","run_id":"r1","state":"working","pane":"p1"}
    ]}}));
    app.panels.focus = Some(PanelFocus::Sidebar);
    app.panels.agent_keyboard = Some(super::panels::AgentSelection::new(
        &app.panels.activity.agents[0],
    ));
    app.modifiers = winit::keyboard::ModifiersState::SHIFT;
    assert!(app.panel_key(&WinitKey::Named(NamedKey::F10)));
    let menu = app.panels.workspace_menu.as_ref().unwrap();
    assert_eq!(menu.target, NavigationTarget::Agent("agent:lead".into()));
    assert_eq!(menu.run_id.as_deref(), Some("r1"));
    app.finish_workspace_menu(None);
    app.panels.activity.agents[0].run_id = Some("reused-name".into());
    let focused = app.focused.clone();
    assert!(app.panel_key(&WinitKey::Named(NamedKey::Enter)));
    assert_eq!(app.focused, focused);
    assert_eq!(app.overlay, Overlay::None);
}

#[test]
fn p10c_activity_keeps_live_run_details_when_the_sidebar_cannot_show_them() {
    let (mut app, _) = app_with_real_tabs(2);
    app.viewport_size = (1000, 600);
    app.panels.activity = super::panels::parse_activity(&json!({"activity":{"agents":[
        {"agent":"lead","session":"s1","run_id":"r1","state":"working","pane":"p1"}
    ]}}));
    app.panels.activity.runs = super::panels::parse_runs(&json!({"items":[
        {"run_id":"r1","agent":"lead","started_ms":1,"state":"working","disposition":"live"}
    ]}));
    assert_eq!(app.panels.activity.runs.len(), 1);
    app.panels.activity.runs_notice = Some("History read failed".into());
    app.panels.activity.runs_more = true;
    let _ = app.geometry();
    let rows = app.panels.act_rows();
    assert!(rows.iter().all(|row| row.run_id.is_none()));
    assert!(rows.iter().any(|row| row.sub == "History read failed"));
    assert!(rows.iter().any(|row| row.name == "More run history"));
    app.panels.agents_collapsed = true;
    assert!(
        app.panels
            .act_rows()
            .iter()
            .any(|row| row.run_id.as_deref() == Some("r1"))
    );
    app.panels.agents_collapsed = false;
    app.panels.sidebar_on = false;
    let _ = app.geometry();
    assert!(
        app.panels
            .act_rows()
            .iter()
            .any(|row| row.run_id.as_deref() == Some("r1"))
    );
}

#[test]
fn p10c_jump_reaches_unwoken_mail_even_before_the_background_read() {
    let (mut app, _) = app_with_real_tabs(1);
    let worker = app.call(
        "agent.start",
        json!({
            "name":"mailer","kind":"shell","argv":["/bin/sh","-c","sleep 30"],
            "placement":"split","focus":false
        }),
    );
    let pane = worker["pane"].as_str().unwrap();
    app.call("agent.report", json!({"agent":"mailer","state":"working"}));
    app.call(
        "agent.mail_send",
        json!({"to":"mailer","body":"Synthetic task message"}),
    );
    assert_ne!(app.focused, pane);
    app.open_bell();
    assert_eq!(app.attention_count(), 1);
    app.modifiers = if cfg!(target_os = "macos") {
        winit::keyboard::ModifiersState::SUPER
    } else {
        winit::keyboard::ModifiersState::CONTROL | winit::keyboard::ModifiersState::SHIFT
    };
    app.bell_key(&WinitKey::Character("j".into()));
    assert_eq!(app.focused, pane);
}

#[test]
fn p10c_a_working_inbox_recipient_can_become_idle_without_losing_its_mail() {
    let (mut app, _) = app_with_real_tabs(1);
    app.overlay = Overlay::Bell;
    app.panels.bell = vec![json!({
        "agent":"worker","state":"working","pane":"p1","session":"s1","run_id":"r1",
        "mail":{"unread_count":1,"unwoken_count":1}
    })];
    app.refresh_open_bell_mail(&json!([{
        "agent":"worker","state":"idle","pane":"p1","session":"s1","run_id":"r1",
        "mail":{"unread_count":1,"unwoken_count":1}
    }]));
    assert_eq!(app.inbox_entries().len(), 1);
    assert_eq!(app.attention_count(), 1);
    assert!(app.accessible_inbox().label.contains("1 need you"));
}

#[test]
fn agent_highlight_is_never_a_tab_action_on_any_key() {
    use crate::app::accessibility::NavigationTarget;
    let (mut app, _) = app_with_real_tabs(2);
    app.viewport_size = (1000, 600);
    app.panels.focus = Some(PanelFocus::Sidebar);
    let last = app.panels.navigator_len() - 1;
    app.panels.sidebar_sel = last;
    let select = |app: &mut App| {
        app.panels.activity = super::panels::parse_activity(&json!({"activity":{"agents":[
            {"agent":"lead","session":"s1","run_id":"r1","state":"working","pane":"p1"}
        ]}}));
        app.panels.agent_keyboard = Some(super::panels::AgentSelection::new(
            &app.panels.activity.agents[0],
        ));
    };
    // The actions chord opens the agent's menu.
    select(&mut app);
    app.modifiers = winit::keyboard::ModifiersState::SUPER;
    app.palette_actions_key =
        keyboard::key_chord(&WinitKey::Character("k".into()), app.modifiers).unwrap();
    let k = WinitKey::Character("k".into());
    assert!(app.open_sidebar_row_actions(&k));
    let menu = app.panels.workspace_menu.as_ref().unwrap();
    assert_eq!(menu.target, NavigationTarget::Agent("agent:lead".into()));
    app.finish_workspace_menu(None);
    // Gone agent: the chord is consumed and no menu opens.
    app.panels.activity.agents[0].run_id = Some("reused".into());
    assert!(app.open_sidebar_row_actions(&k));
    assert!(app.panels.workspace_menu.is_none());
    app.modifiers = winit::keyboard::ModifiersState::empty();
    // Every other key leaves the tab selection and the tabs alone.
    let tabs = app.panels.navigator_len();
    for named in [
        NamedKey::ArrowLeft,
        NamedKey::ArrowRight,
        NamedKey::Delete,
        NamedKey::Space,
        NamedKey::F2,
        NamedKey::ContextMenu,
        NamedKey::Enter,
    ] {
        select(&mut app);
        app.panels.workspace_menu = None;
        let focused = app.focused.clone();
        app.panel_key(&WinitKey::Named(named));
        assert_eq!(app.panels.sidebar_sel, last, "{named:?}");
        assert_eq!(app.focused, focused, "{named:?}");
        assert_eq!(app.panels.navigator_len(), tabs, "{named:?}");
        if let Some(menu) = &app.panels.workspace_menu {
            assert!(
                matches!(menu.target, NavigationTarget::Agent(_)),
                "{named:?}"
            );
        }
        app.finish_workspace_menu(None);
    }
    // A movement key with the agent gone returns to the tab selection.
    select(&mut app);
    app.panels.activity.agents[0].run_id = Some("reused".into());
    app.panel_key(&WinitKey::Named(NamedKey::ArrowUp));
    assert!(app.panels.agent_keyboard.is_none());
}
