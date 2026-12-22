use super::compose::animation_progress;
use super::*;

#[test]
fn multifocus_copy_targets_only_selected_visible_panes() {
    let views = vec![
        PaneView {
            pane: "p1".into(),
            session: "s1".into(),
            rect: [0.0, 0.0, 0.5, 1.0],
            floating: false,
        },
        PaneView {
            pane: "p2".into(),
            session: "s2".into(),
            rect: [0.5, 0.0, 0.5, 1.0],
            floating: false,
        },
    ];
    let layout = json!({"model":{"panes":[{"id":"p2","selected":true}]}});
    assert_eq!(multifocus_copy_sessions(&layout, &views, "p1"), vec!["s2"]);
    assert_eq!(
        multifocus_copy_sessions(&json!({}), &views, "p1"),
        vec!["s1"]
    );
}

#[test]
fn click_selection_supports_word_line_and_shift_extend() {
    assert_eq!(selection_unit(1), "Cell");
    assert_eq!(selection_unit(2), "Word");
    assert_eq!(selection_unit(3), "Line");
}

#[test]
fn pane_search_keeps_only_panes() {
    let results = pane_search_results(
        json!({"results":[{"kind":"pane","title":"build","pane":"p1","tab_name":"dev","workspace_name":"repo"},{"kind":"agent","agent":"builder"}]}),
    );
    assert_eq!(results.len(), 1);
    assert_eq!(results[0]["title"], "build");
}

#[test]
fn window_mode_consumes_management_keys_and_pointer_focus_respects_overlays() {
    assert_eq!(
        window_mode_action(&WinitKey::Character("h".into())),
        Some("focus.left")
    );
    assert_eq!(
        window_mode_action(&WinitKey::Named(NamedKey::Escape)),
        Some("exit")
    );
    assert_eq!(window_mode_action(&WinitKey::Character("x".into())), None);
    assert!(should_focus_follows_pointer(
        true,
        Overlay::None,
        false,
        false
    ));
    assert!(!should_focus_follows_pointer(
        true,
        Overlay::Palette,
        false,
        false
    ));
    assert!(!should_focus_follows_pointer(
        true,
        Overlay::None,
        true,
        false
    ));
    assert!(!should_focus_follows_pointer(
        false,
        Overlay::None,
        false,
        false
    ));
}

#[test]
fn custom_key_sequence_timeout_is_bounded() {
    let now = Instant::now();
    assert!(!key_sequence_expired(now, now + Duration::from_millis(899)));
    assert!(key_sequence_expired(now, now + Duration::from_millis(900)));
}

#[test]
fn custom_key_sequences_have_prefix_exact_and_cancelable_states() {
    let bindings =
        vec![json!({"default":false,"chord":"ctrl+k ctrl+c","action":"pane.balance","params":{}})];
    assert!(matches!(
        key_sequence_step(&bindings, "ctrl+k"),
        KeySequenceStep::Prefix(_)
    ));
    assert!(matches!(
        key_sequence_step(&bindings, "ctrl+k ctrl+c"),
        KeySequenceStep::Exact(_)
    ));
    assert!(matches!(
        key_sequence_step(&bindings, "ctrl+k ctrl+x"),
        KeySequenceStep::None
    ));
}

#[test]
fn custom_key_chords_match_core_normalization_order() {
    assert_eq!(
        key_chord(
            &WinitKey::Character("T".into()),
            ModifiersState::CONTROL | ModifiersState::SHIFT
        )
        .as_deref(),
        Some("ctrl+shift+t")
    );
    assert_eq!(
        key_chord(
            &WinitKey::Named(NamedKey::ArrowLeft),
            ModifiersState::empty()
        )
        .as_deref(),
        Some("left")
    );
}

#[test]
fn keymap_inspection_exposes_effective_bindings_and_conflicts() {
    let rt = Runtime::new();
    let bindings = rt.call("keys.list", json!({})).unwrap();
    let conflicts = rt.call("keys.conflicts", json!({})).unwrap();
    assert!(
        bindings["bindings"]
            .as_array()
            .is_some_and(|v| !v.is_empty())
    );
    assert!(conflicts["conflicts"].as_array().is_some());
}

pub(super) fn serve_for_window_tests(rt: Arc<Runtime>) -> std::path::PathBuf {
    static SERVICES: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let dir = crate::test_support::root().join(format!(
        "win{}-{}",
        std::process::id(),
        SERVICES.fetch_add(1, Ordering::Relaxed)
    ));
    let sock = dir.join("s.sock");
    let s = sock.clone();
    std::thread::spawn(move || seyal_core::server::serve_with(rt, &s, &[]).unwrap());
    for _ in 0..300 {
        if sock.exists() {
            return sock;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("service did not start");
}

pub(super) fn screen_text_of(app: &App) -> String {
    app.screen
        .as_ref()
        .map(|screen| {
            screen
                .rows
                .iter()
                .map(|row| {
                    row.iter()
                        .map(|cell| cell.text.as_str())
                        .collect::<String>()
                })
                .collect::<Vec<_>>()
                .join("\n")
        })
        .unwrap_or_default()
}

pub(super) fn window_on(sock: &std::path::Path) -> App {
    static WINDOWS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let n = WINDOWS.fetch_add(1, Ordering::Relaxed);
    let remote =
        backend::Remote::connect(sock.to_owned(), || {}, || {}).named(format!("window-test-{n}"));
    let mut app = App::with_backend(None, Backend::Remote(Arc::new(remote)));
    app.viewport_size = (800, 480);
    app.cell = (8.0, 16.0);
    app.setup_layout();
    app
}

pub(super) fn render_until(app: &mut App, marker: &str) {
    let end = Instant::now() + Duration::from_secs(10);
    while Instant::now() < end {
        app.force_dirty = true;
        app.sync();
        if screen_text_of(app).contains(marker) {
            return;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    panic!("window never showed {marker}:\n{}", screen_text_of(app));
}

#[test]
fn window_renders_a_remote_screen_and_a_new_window_sees_the_same_shells() {
    let service = Runtime::new();
    let sock = serve_for_window_tests(service.clone());
    // First window: creates the layout in the service and shows a shell's output.
    let mut first = window_on(&sock);
    let session = first
        .views
        .first()
        .map(|view| view.session.clone())
        .expect("the window made a first pane");
    first
        .rt
        .call(
            "session.type_text",
            json!({"session":session,"text":"echo remote-$((6*7))\n"}),
        )
        .unwrap();
    render_until(&mut first, "remote-42");
    // The window is only a client: dropping it leaves the shell running in the service.
    drop(first);
    assert!(service.session(&session).is_some());
    service
        .call(
            "session.type_text",
            json!({"session":session,"text":"echo while-away\n"}),
        )
        .unwrap();
    // A second window finds the same pane (no new shell), with the scrollback.
    let mut second = window_on(&sock);
    assert_eq!(second.views.len(), 1);
    assert_eq!(second.views[0].session, session);
    render_until(&mut second, "while-away");
    assert!(screen_text_of(&second).contains("remote-42"));
    assert_eq!(
        service
            .call("session.list", json!({}))
            .unwrap()
            .as_array()
            .unwrap()
            .len(),
        1
    );
}

#[test]
fn window_sizes_the_terminal_through_the_service_and_one_window_owns_it() {
    let service = Runtime::new();
    let sock = serve_for_window_tests(service.clone());
    // The size of the service's terminal, once it has settled on `want`.
    let settles_at = |session: &str, want: (u16, u16)| {
        let end = Instant::now() + Duration::from_secs(5);
        loop {
            let screen = service.session(session).unwrap().snapshot().screen;
            let size = (screen.cols, screen.rows.len() as u16);
            if size == want || Instant::now() > end {
                return size;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    };
    let mut first = window_on(&sock);
    let session = first.views[0].session.clone();
    render_until(&mut first, "");
    let owned = first
        .pane_sizes
        .values()
        .next()
        .copied()
        .expect("pane sized");
    assert_eq!(settles_at(&session, owned), owned);
    // A second window does not fight over the size: the owner keeps it.
    let mut second = window_on(&sock);
    second.viewport_size = (400, 240);
    render_until(&mut second, "");
    let smaller = second
        .pane_sizes
        .values()
        .next()
        .copied()
        .expect("pane sized");
    assert_ne!(smaller, owned);
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(
        settles_at(&session, owned),
        owned,
        "the owner's size stands"
    );
    // It can take over, as it does when it gains focus.
    second.take_over_sizing();
    render_until(&mut second, "");
    assert_eq!(settles_at(&session, smaller), smaller);
}

#[test]
fn logical_hit_testing_matches_padded_card_at_two_scales() {
    let rect = [0.5, 0.0, 0.5, 1.0];
    for scale in [1.0, 1.5, 2.0] {
        let cell = ((8.5_f32 * scale).ceil(), (17.0_f32 * scale).ceil());
        let geometry = Geometry::new(
            ((1080.0 * scale) as u32, (675.0 * scale) as u32),
            scale,
            cell,
        );
        let pane = geometry.pane(rect);
        let header_y = scene::GRID_TOP + 16.0;
        // The card starts half the gap past the seam.
        let left = 540.0 + Appearance::default().metrics.pane_gap * 0.5;
        assert!(contains(pane.card, [left + 1.0, header_y]));
        assert!(!contains(pane.card, [left - 1.0, header_y]));
        assert_eq!(
            geometry.terminal_cell(
                &pane,
                [
                    pane.content[0] + cell.0 / scale + 1.0,
                    pane.content[1] + 1.0
                ]
            ),
            (1, 0)
        );
        assert_eq!((pane.content[0] * scale).fract(), 0.0);
        assert_eq!((pane.content[1] * scale).fract(), 0.0);
    }
}

#[test]
fn divider_hit_testing_detects_vertical_and_horizontal_seams() {
    let geometry = Geometry::new((1080, 675), 1.0, (8.0, 18.0));
    let mut views = vec![
        PaneView {
            pane: "one".into(),
            session: "s1".into(),
            rect: [0.0, 0.0, 0.5, 1.0],
            floating: false,
        },
        PaneView {
            pane: "two".into(),
            session: "s2".into(),
            rect: [0.5, 0.0, 0.5, 1.0],
            floating: false,
        },
    ];
    assert_eq!(
        geometry.divider_at(&views, [540.0, 300.0]).unwrap().axis,
        DividerAxis::Vertical
    );
    assert!(geometry.divider_at(&views, [548.0, 300.0]).is_none());
    views[0].rect = [0.0, 0.0, 1.0, 0.5];
    views[1].rect = [0.0, 0.5, 1.0, 0.5];
    let [_, top, _, height] = geometry.workspace;
    assert_eq!(
        geometry
            .divider_at(&views, [540.0, top + height / 2.0 - 0.5])
            .unwrap()
            .axis,
        DividerAxis::Horizontal
    );
}

#[test]
fn approvals_require_explicit_focus_and_half_second_visibility() {
    let now = Instant::now();
    assert!(!approval_key_enabled(
        false,
        Some(now - Duration::from_secs(2)),
        now
    ));
    assert!(!approval_key_enabled(
        true,
        Some(now - Duration::from_millis(499)),
        now
    ));
    assert!(approval_key_enabled(
        true,
        Some(now - Duration::from_millis(500)),
        now
    ));
    assert!(!approval_key_enabled(true, None, now));
}

#[test]
fn palette_filters_action_name_and_description_case_insensitively() {
    let item = json!({"name":"pane.split","description":"Create a new pane"});
    assert!(action_matches(&item, "new pane"));
    assert!(action_matches(&item, "PANE.SPLIT"));
    assert!(!action_matches(&item, "workspace"));
}

#[test]
fn animation_timeline_is_eased_and_bounded() {
    let start = Instant::now();
    assert_eq!(
        animation_progress(start, start, Duration::from_millis(150)),
        0.0
    );
    let halfway = animation_progress(
        start,
        start + Duration::from_millis(75),
        Duration::from_millis(150),
    );
    assert!((halfway - 0.5).abs() < 0.001);
    assert_eq!(
        animation_progress(
            start,
            start + Duration::from_millis(200),
            Duration::from_millis(150)
        ),
        1.0
    );
}

#[test]
fn param_fields_parse_optional_hints_and_values() {
    let fields = parse_param_fields("{pane, dir:right|down, argv?:[string]}");
    assert_eq!(fields.len(), 3);
    assert_eq!(fields[1].hint.as_deref(), Some("right|down"));
    assert!(fields[2].optional);
    let nested = parse_param_fields("{manifest:{name,version,hooks:[{event,argv}]}}");
    assert_eq!(nested.len(), 1);
    assert_eq!(nested[0].name, "manifest");
    assert_eq!(parse_param_value("12", Some("u16")), json!(12));
    assert_eq!(
        parse_param_value("a b", Some("[string]")),
        json!(["a", "b"])
    );
}

#[test]
fn runtime_palette_split_smoke_asserts_layout() {
    let rt = Runtime::new();
    let listed = rt.call("actions.list", json!({})).unwrap();
    assert!(
        listed
            .as_array()
            .unwrap()
            .iter()
            .any(|a| a["name"] == "pane.split")
    );
    let ws = rt
        .call("workspace.create", json!({"name":"Smoke"}))
        .unwrap()["workspace"]
        .as_str()
        .unwrap()
        .to_owned();
    let _ = rt
        .call(
            "tab.create",
            json!({"workspace":ws,"name":"Shell","argv":["/bin/sh","-c","exit 0"]}),
        )
        .unwrap();
    let layout = rt.call("layout.get", json!({})).unwrap();
    let pane = layout["model"]["panes"][0]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    rt.call(
        "pane.split",
        json!({"pane":pane,"dir":"right","argv":["/bin/sh","-c","exit 0"]}),
    )
    .unwrap();
    let layout = rt.call("layout.get", json!({})).unwrap();
    let model = &layout["model"];
    assert_eq!(model["panes"].as_array().unwrap().len(), 2);
    let ws = model["workspaces"][model["active_workspace"].as_u64().unwrap() as usize].clone();
    let active = &ws["tabs"][ws["active_tab"].as_u64().unwrap() as usize];
    assert_eq!(
        layout["rects"][active["id"].as_str().unwrap()]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    let previous = model["panes"][0]["session"].as_str().unwrap().to_owned();
    rt.call(
        "pane.restore",
        json!({"pane":model["panes"][0]["id"],"argv":["/bin/sh","-c","exit 0"]}),
    )
    .unwrap();
    let sessions = rt.call("session.list", json!({})).unwrap();
    assert!(
        !sessions
            .as_array()
            .unwrap()
            .iter()
            .any(|s| s["session"] == previous)
    );
}

#[test]
fn restoring_persisted_panes_allocates_fresh_distinct_sessions() {
    let seed = Runtime::new();
    let workspace = seed
        .call("workspace.create", json!({"name":"Restore"}))
        .unwrap()["workspace"]
        .as_str()
        .unwrap()
        .to_owned();
    seed.call(
        "tab.create",
        json!({"workspace":workspace,"argv":["/bin/sh","-c","exit 0"]}),
    )
    .unwrap();
    let first = seed.call("layout.get", json!({})).unwrap();
    let pane = first["model"]["panes"][0]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    seed.call(
        "pane.split",
        json!({"pane":pane,"dir":"right","argv":["/bin/sh","-c","exit 0"]}),
    )
    .unwrap();
    let layout = seed.call("layout.get", json!({})).unwrap();
    let model = layout["model"].clone();
    let path =
        crate::test_support::root().join(format!("seyal-term-restore-{}.json", std::process::id()));
    std::fs::write(&path, serde_json::to_vec(&model).unwrap()).unwrap();
    drop(seed);
    let restored = Runtime::with_state(Some(path.clone()));
    for pane in model["panes"].as_array().unwrap().iter().rev() {
        restored
            .call(
                "pane.restore",
                json!({"pane":pane["id"],"argv":["/bin/sh","-c","exit 0"]}),
            )
            .unwrap();
    }
    let current = restored.call("layout.get", json!({})).unwrap()["model"].clone();
    assert_ne!(current["panes"][0]["session"], model["panes"][0]["session"]);
    assert_ne!(current["panes"][1]["session"], model["panes"][1]["session"]);
    assert_ne!(
        current["panes"][0]["session"],
        current["panes"][1]["session"]
    );
    let _ = std::fs::remove_file(path);
}

#[test]
fn links_are_scheme_limited() {
    use super::links::{Link, classify};
    assert_eq!(classify("https://example.invalid/a"), Link::Web);
    assert_eq!(classify("file:///tmp/output"), Link::File);
    assert_eq!(classify("javascript:alert(1)"), Link::Refused);
    assert_eq!(classify("https://example.invalid/\nopen"), Link::Refused);
}

#[test]
fn hint_opening_requires_a_web_url_hint() {
    assert!(hint_can_open(
        &json!({"kind":"url","text":"https://example.invalid"})
    ));
    assert!(!hint_can_open(&json!({"kind":"path","text":"/tmp/file"})));
    assert!(!hint_can_open(
        &json!({"kind":"url","text":"file:///tmp/file"})
    ));
    assert!(!hint_can_open(
        &json!({"kind":"url","text":"javascript:alert(1)"})
    ));
}

#[test]
fn pane_drop_preview_distinguishes_center_and_edges() {
    assert_eq!(drop_edge(0.5, 0.5), "center");
    assert_eq!(drop_edge(0.05, 0.5), "left");
    assert_eq!(drop_edge(0.95, 0.5), "right");
    assert_eq!(drop_edge(0.5, 0.05), "top");
    assert_eq!(drop_edge(0.5, 0.95), "bottom");
}

#[test]
fn a_failed_action_call_becomes_a_notice_instead_of_a_crash() {
    let mut app = App::with_runtime(None, Runtime::new());
    app.action("no.such.action", json!({}));
    let notice = app
        .notices
        .recent()
        .next()
        .expect("a notice is kept")
        .clone();
    assert!(!notice.text.is_empty());
    // The headline is Core's words; the error code is behind the details.
    assert!(notice.detail.is_some_and(|d| d.contains("code")));
    // `call` degrades to an error value and the window carries on.
    assert!(app.call("no.such.action", json!({}))["error"].is_string());
    assert!(app.call("layout.get", json!({}))["model"].is_object());
}

#[test]
fn routine_action_success_shows_no_toast_but_failure_does() {
    let mut app = App::with_runtime(None, Runtime::new());
    app.note_action_result("pane.close", &json!({"closed": true}));
    assert_eq!(app.notices.recent().count(), 0);
    app.note_action_result(
        "pane.close",
        &json!({"error":{"code":"x","message":"nope"}}),
    );
    let notice = app
        .notices
        .recent()
        .next()
        .expect("failure is kept")
        .text
        .clone();
    assert!(notice.contains("ope"), "{notice}");
}

#[test]
fn popovers_do_not_print_escape_hints() {
    let mut app = App::with_runtime(None, Runtime::new());
    for overlay in [Overlay::Palette, Overlay::Sessions] {
        app.overlay = overlay;
        let mut scene = UiScene::default();
        popover::draw_overlay(&app, &mut scene, 900.0, 600.0);
        for text in scene.texts() {
            assert!(
                !text.text.contains("Esc"),
                "literal Esc hint in popover: {}",
                text.text
            );
        }
    }
}

pub(super) fn app_with_tabs(count: usize) -> App {
    let mut app = App::with_runtime(None, Runtime::new());
    let tabs: Vec<Value> = (0..count)
        .map(|i| json!({"id":format!("t{i}"),"name":"Terminal","root":{"pane":format!("p{i}")}}))
        .collect();
    app.last_layout = json!({"model":{"active_workspace":0,"workspaces":[{"id":"w1","name":"Work","tabs":tabs}],"panes":[]}});
    app.tab = "t0".into();
    // Most tests drive the tabs in the title bar; the sidebar placement says so explicitly.
    app.panels.tabs_titlebar = true;
    app
}

#[test]
fn the_title_bar_is_54_points_and_the_grid_starts_right_under_it() {
    // The design system's title bar (`docs/design/design-system.md` §3).
    assert_eq!(scene::TITLE_HEIGHT, 54.0);
    let mut app = app_with_tabs(2);
    app.panels.tabs_titlebar = false;
    let toolbar = Toolbar::new(&app, 1200.0);
    // Controls live in the bar: nothing opens a workspace list from it.
    assert!(
        !(0..1200).any(|x| matches!(toolbar.hit([x as f32, 27.0]), Some(Tool::Sessions))),
        "the workspace dropdown is gone"
    );
    let geometry = app.geometry();
    // No row of tabs under the title bar: the grid starts right below it.
    assert_eq!(geometry.workspace[1], scene::TITLE_HEIGHT);
    assert_eq!(geometry.left_panel.unwrap()[1], scene::TITLE_HEIGHT);
    // With the tabs in the sidebar the bar has none; in the title bar they are capsules in it.
    assert!(toolbar.tab_slots().is_empty());
    let titlebar = app_with_tabs(2);
    assert_eq!(Toolbar::new(&titlebar, 1200.0).tab_slots().len(), 2);
    for (rect, _) in Toolbar::new(&titlebar, 1200.0).tab_slots() {
        assert!(rect[1] >= 0.0 && rect[1] + rect[3] <= scene::TITLE_HEIGHT);
    }
}

#[test]
fn the_active_tab_has_a_close_button_and_inactive_ones_only_on_hover() {
    let app = app_with_tabs(3);
    let toolbar = Toolbar::new(&app, 1200.0);
    let slots = toolbar.tab_slots();
    assert_eq!(slots.len(), 3);
    let right_edge = |rect: Rect| [rect[0] + rect[2] - 15.0, rect[1] + rect[3] / 2.0];
    assert!(matches!(
        toolbar.hit(right_edge(slots[0].0)),
        Some(Tool::TabClose(id)) if id == "t0"
    ));
    assert!(matches!(
        toolbar.hit(right_edge(slots[1].0)),
        Some(Tool::Tab(id)) if id == "t1"
    ));
    // The new-tab button follows the last tab.
    let last = slots[2].0;
    assert!(matches!(
        toolbar.hit([last[0] + last[2] + 16.0, last[1] + last[3] / 2.0]),
        Some(Tool::NewTab)
    ));
}

#[test]
fn many_tabs_keep_a_minimum_width_and_overflow_into_a_list() {
    let app = app_with_tabs(40);
    let toolbar = Toolbar::new(&app, 900.0);
    let slots = toolbar.tab_slots();
    assert!(slots.len() < 40 && !slots.is_empty());
    // Every capsule holds its minimum along the strip; only an edge one is cut where it shows.
    let strip = toolbar.strip().expect("a strip");
    assert_eq!(strip.spans.len(), 40);
    assert!(
        strip
            .spans
            .iter()
            .all(|(_, w)| *w >= tabstrip::TAB_MIN_WIDTH - 0.01)
    );
    assert!(strip.max_offset() > 0.0, "the strip scrolls");
    // The "+" and "\u{22ef}" buttons follow the tray, outside it.
    let tray = toolbar.tray().expect("a tray");
    let more = toolbar.sessions_button().expect("the overflow button");
    assert!(more[0] >= tray[0] + tray[2], "outside the tray");
    let centre = |r: Rect| [r[0] + r[2] / 2.0, r[1] + r[3] / 2.0];
    assert!(matches!(toolbar.hit(centre(more)), Some(Tool::Sessions)));
    let add = (0..900)
        .map(|x| [x as f32, 27.0])
        .find(|p| matches!(toolbar.hit(*p), Some(Tool::NewTab)))
        .expect("the new-tab button");
    assert!(add[0] >= tray[0] + tray[2] && add[0] < more[0]);
}

#[test]
fn seven_tabs_fit_at_1180_in_content_sized_capsules_without_overflow() {
    let mut app = app_with_tabs(7);
    let names = [
        "dev",
        "agent",
        "a-much-longer-tab-name",
        "logs",
        "bench",
        "web",
        "deploy",
    ];
    let tabs: Vec<Value> = names
        .iter()
        .enumerate()
        .map(|(i, n)| {
            json!({"id":format!("t{i}"),"name":n,"name_is_custom":true,
                "root":{"pane":format!("p{i}")}})
        })
        .collect();
    app.last_layout = json!({"model":{"active_workspace":0,"workspaces":[{"id":"w1","name":"Work","tabs":tabs}],"panes":[]}});
    app.tab = "t2".into();
    let toolbar = Toolbar::new(&app, 1180.0);
    let slots = toolbar.tab_slots();
    assert_eq!(slots.len(), 7, "all seven fit");
    assert!(toolbar.sessions_button().is_none(), "no overflow button");
    let widths: Vec<f32> = slots.iter().map(|(r, _)| r[2]).collect();
    assert!(
        widths.iter().any(|w| (w - widths[0]).abs() > 1.0),
        "capsules follow their content, not one equal width: {widths:?}"
    );
    // The active capsule keeps room for its close button, and none is narrower than its minimum.
    assert!(widths[2] >= tabstrip::TAB_MIN_ACTIVE - 0.01);
    assert!(widths.iter().all(|w| *w >= tabstrip::TAB_MIN_WIDTH - 0.01));
}

#[test]
fn the_title_bar_has_the_jump_field_in_either_tab_placement() {
    for titlebar in [true, false] {
        let mut app = app_with_tabs(3);
        app.panels.tabs_titlebar = titlebar;
        let width = 1180.0;
        let mut scene = UiScene::default();
        let toolbar = Toolbar::new(&app, width);
        assert!(toolbar.has_jump(), "titlebar={titlebar}");
        toolbar.draw(&mut scene, &app, width, app.chrome_colors());
        assert!(
            scene.texts().iter().any(|t| t.text == "Jump to anything"),
            "titlebar={titlebar}"
        );
    }
}

#[test]
fn a_remembered_choice_skips_the_close_strip_for_a_running_pane() {
    let (mut app, tabs) = app_with_real_tabs(2);
    let pane = pane_of_tab(&app, &tabs[1]).expect("a pane");
    // Asked by default.
    app.open_confirm("pane.close", json!({"pane":pane}));
    assert!(app.strip.is_some() && app.confirm.is_none());
    app.strip = None;
    // After "Don't ask again" the same close runs without a card.
    app.call("settings.set", json!({"key":"confirm.pane","value":false}));
    app.open_confirm("pane.close", json!({"pane":pane}));
    assert!(app.confirm.is_none());
    app.refresh_layout();
    assert!(
        pane_of_tab(&app, &tabs[1]).is_none(),
        "the pane was not closed"
    );
}

#[test]
fn closing_the_last_pane_closes_the_tab_and_the_last_tab_closes_the_window() {
    let (mut app, tabs) = app_with_real_tabs(2);
    let first = pane_of_tab(&app, &tabs[0]).expect("a pane");
    app.action("pane.close", json!({"pane":first,"confirm":true}));
    assert!(!app.close_window, "another tab remains");
    let ids: Vec<_> = active_workspace_tabs(&app.last_layout)
        .iter()
        .map(|t| t["id"].clone())
        .collect();
    assert!(!ids.contains(&json!(tabs[0])), "the emptied tab is gone");
    let last = pane_of_tab(&app, &tabs[1]).expect("a pane");
    app.action("pane.close", json!({"pane":last,"confirm":true}));
    assert!(app.close_window, "the last tab closes the window");
}

/// Types `exit` in the pane's shell and waits until the service has closed the pane.
fn exit_shell_in(app: &mut App, pane: &str) -> String {
    let layout = app.call("layout.get", json!({}));
    let session = layout["model"]["panes"]
        .as_array()
        .and_then(|all| all.iter().find(|p| p["id"] == pane))
        .and_then(|p| p["session"].as_str())
        .expect("the pane's session")
        .to_owned();
    std::thread::sleep(Duration::from_millis(500));
    app.call(
        "session.send_text",
        json!({"session":session,"text":"exit\n"}),
    );
    let end = Instant::now() + Duration::from_secs(10);
    loop {
        let layout = app.call("layout.get", json!({}));
        let live = layout["model"]["panes"]
            .as_array()
            .is_some_and(|all| all.iter().any(|p| p["id"] == pane));
        if !live {
            return session;
        }
        assert!(Instant::now() < end, "the exited shell's pane never closed");
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[test]
fn typing_exit_closes_the_pane_then_its_tab_then_the_window() {
    let mut app = App::with_runtime(None, Runtime::new());
    app.call(
        "settings.set",
        json!({"key":"shell.program","value":"/bin/sh"}),
    );
    let ws = app.call("workspace.create", json!({"name":"W"}))["workspace"]
        .as_str()
        .expect("workspace id")
        .to_owned();
    let tabs: Vec<String> = (0..2)
        .map(|_| {
            app.call("tab.create", json!({"workspace":ws}))["tab"]
                .as_str()
                .expect("tab id")
                .to_owned()
        })
        .collect();
    app.refresh_layout();
    let first = pane_of_tab(&app, &tabs[0]).expect("a pane");
    let gone = exit_shell_in(&mut app, &first);
    app.apply_events(json!([{"seq":1,"kind":"session.closed","data":{"session":gone}}]));
    let ids: Vec<_> = active_workspace_tabs(&app.last_layout)
        .iter()
        .map(|t| t["id"].clone())
        .collect();
    assert!(!ids.contains(&json!(tabs[0])), "the emptied tab is gone");
    assert!(!app.close_window, "another tab remains");
    let last = pane_of_tab(&app, &tabs[1]).expect("a pane");
    let gone = exit_shell_in(&mut app, &last);
    app.apply_events(json!([{"seq":2,"kind":"session.closed","data":{"session":gone}}]));
    assert!(app.close_window, "the last tab's exit closes the window");
}

#[test]
fn a_closed_session_without_a_pane_here_never_closes_the_window() {
    // An empty or not yet loaded layout, and an unrelated session ending (a headless run).
    let mut app = App::with_runtime(None, Runtime::new());
    app.last_layout =
        json!({"model":{"workspaces":[{"tabs":[{"id":"t","root":null}]}],"panes":[]}});
    app.apply_events(json!([{"seq":1,"kind":"session.closed","data":{"session":"s9"}}]));
    app.apply_events(json!([{"seq":2,"kind":"session.closed"}]));
    assert!(!app.close_window);
}

#[test]
fn empty_tabs_are_only_reaped_when_another_tab_remains() {
    let layout = json!({"model":{"workspaces":[
        {"tabs":[{"id":"t1","root":null},{"id":"t2","root":{"pane":"p"}}]},
        {"tabs":[{"id":"t3","root":null}]}
    ]}});
    assert_eq!(commands::empty_tabs_with_siblings(&layout), vec!["t1"]);
    assert!(!commands::layout_is_empty(&layout));
    let empty = json!({"model":{"workspaces":[{"tabs":[{"id":"t3","root":null}]}]}});
    assert!(commands::layout_is_empty(&empty));
}

/// A runtime with one workspace and `count` tabs, each with one idle pane.
pub(super) fn app_with_real_tabs(count: usize) -> (App, Vec<String>) {
    let mut app = App::with_runtime(None, Runtime::new());
    let ws = app.call("workspace.create", json!({"name":"W"}))["workspace"]
        .as_str()
        .expect("workspace id")
        .to_owned();
    let tabs = (0..count)
        .map(|i| {
            app.call(
                "tab.create",
                json!({"workspace":ws,"name":format!("t{i}"),"argv":["/bin/sh","-c","sleep 30"]}),
            )["tab"]
                .as_str()
                .expect("tab id")
                .to_owned()
        })
        .collect();
    app.refresh_layout();
    (app, tabs)
}

/// The tab's focused pane (its only one, for a tab that is not split).
pub(super) fn pane_of_tab(app: &App, tab: &str) -> Option<String> {
    let tab = active_workspace_tabs(&app.last_layout)
        .iter()
        .find(|t| t["id"] == tab)?
        .clone();
    let mut panes = Vec::new();
    tabstrip::collect(&tab["root"], &mut panes);
    tab["focus"]
        .as_str()
        .filter(|focus| panes.iter().any(|p| p == focus))
        .map(str::to_owned)
        .or_else(|| panes.first().cloned())
}

/// Splits every tab's pane in two, so each tab has panes to list under it.
pub(super) fn split_tabs(app: &mut App, tabs: &[String]) {
    for tab in tabs {
        let pane = pane_of_tab(app, tab).expect("a pane");
        app.call(
            "pane.split",
            json!({"pane":pane,"dir":"right","argv":["/bin/sh","-c","sleep 30"]}),
        );
        app.refresh_layout();
    }
    app.refresh_panels();
}

#[test]
fn new_workspaces_get_available_default_names_and_start_with_a_terminal() {
    let (mut app, _) = app_with_real_tabs(1);
    app.snapshot_mode = true;
    app.new_workspace();
    assert!(app.overlay == Overlay::None);
    // Core generated an adjective-noun name; no prompt asked for one.
    let first = app.active_workspace_name();
    assert!(first.contains('-') && first != "Workspace", "{first}");
    assert_eq!(active_workspace_tabs(&app.last_layout).len(), 1);
    app.start_palette_action("workspace.create".into(), &json!({}), true);
    let second = app.active_workspace_name();
    assert!(second.contains('-') && second != first, "{first} {second}");
    assert_eq!(active_workspace_tabs(&app.last_layout).len(), 1);
    assert!(app.pending_action.is_none());
    // Create with a typed filter keeps the typed name.
    app.run_workspace_target(workspaces::Target::Create("deploy".into()));
    app.refresh_layout();
    assert_eq!(app.active_workspace_name(), "deploy");
    assert_eq!(active_workspace_tabs(&app.last_layout).len(), 1);
}

#[test]
fn sidebar_lists_the_active_workspaces_tabs_and_reveals_a_pane_directly() {
    let (mut app, tabs) = app_with_real_tabs(2);
    app.viewport_size = (1200, 720);
    split_tabs(&mut app, &tabs);
    let first = app.workspace.clone();
    let second = app.call("workspace.create", json!({"name":"W"}))["workspace"]
        .as_str()
        .unwrap()
        .to_owned();
    app.call(
        "tab.create",
        json!({"workspace":second, "argv":["/bin/sh","-i"]}),
    );
    app.action("workspace.activate", json!({"workspace":second}));
    assert_eq!(
        app.panels.navigator_len(),
        1,
        "one single-pane tab, no pane rows: the other workspace's tabs are not listed"
    );
    app.action("workspace.activate", json!({"workspace":first}));
    let tab_rows = |app: &App| -> Vec<usize> {
        (0..app.panels.navigator_len())
            .filter(|i| matches!(app.panels.navigator[*i], panels::NavigatorRow::Tab(_)))
            .collect()
    };
    assert_eq!(tab_rows(&app).len(), 2);
    assert_eq!(
        app.panels.navigator_len(),
        4,
        "two tabs, and the panes of the active one only"
    );
    let inactive_tab = tabs.iter().find(|t| **t != app.tab).unwrap().clone();
    let inactive_row = (0..app.panels.navigator_len())
        .find(|i| matches!(&app.panels.navigator[*i], panels::NavigatorRow::Tab(t) if t.id == inactive_tab))
        .unwrap();

    app.panels.focus = Some(panels::PanelFocus::Sidebar);
    assert!(app.panel_key(&WinitKey::Named(NamedKey::Home)));
    assert_eq!(app.panels.sidebar_sel, 0);
    for _ in 0..inactive_row {
        assert!(app.panel_key(&WinitKey::Named(NamedKey::ArrowDown)));
    }
    assert!(app.panel_key(&WinitKey::Named(NamedKey::ArrowRight)));
    assert_eq!(app.panels.navigator_len(), 6, "its panes are listed now");
    assert!(app.panel_key(&WinitKey::Named(NamedKey::ArrowDown)));
    let panels::NavigatorRow::Pane(selected) = &app.panels.navigator[app.panels.sidebar_sel] else {
        panic!("a pane row is selected");
    };
    let pane = selected.id.clone();
    app.action("pane.title", json!({"pane":pane,"title":"Build log"}));
    assert!(matches!(
        &app.panels.navigator[app.panels.sidebar_sel],
        panels::NavigatorRow::Pane(row) if row.title == "Build log"
    ));

    let rect = app.geometry().left_panel.unwrap();
    let target = app
        .panels
        .sidebar_view(rect)
        .rows
        .iter()
        .find(|(_, i)| *i == inactive_row)
        .unwrap()
        .0;
    app.pointer = (f64::from(target[0] + 60.0), f64::from(target[1] + 4.0));
    assert!(app.panel_click_at_pointer());
    assert_eq!(app.workspace, first);
    assert_eq!(app.tab, inactive_tab);
    assert_eq!(Some(app.focused.clone()), pane_of_tab(&app, &inactive_tab));

    // The header's + opens a new tab in the same workspace.
    let add = app.panels.sidebar_view(rect).add;
    app.pointer = (f64::from(add[0] + 4.0), f64::from(add[1] + 4.0));
    assert!(app.panel_click_at_pointer());
    app.refresh_layout();
    assert_eq!(app.workspace, first);
    assert_eq!(active_workspace_tabs(&app.last_layout).len(), 3);
}

#[test]
fn workspace_context_menu_targets_an_inactive_workspace_with_the_same_name() {
    let (mut app, _) = app_with_real_tabs(1);
    app.animations = false;
    app.viewport_size = (1200, 720);
    let active = app.workspace.clone();
    let inactive = app.call("workspace.create", json!({"name":"W"}))["workspace"]
        .as_str()
        .unwrap()
        .to_owned();
    app.refresh_layout();

    // The workspace menu is on the rows of the title-bar dropdown.
    let open = |app: &mut App| {
        app.toggle_workspaces();
        assert!(app.overlay == Overlay::Workspaces);
        let [_, _, w, h] = app.geometry().viewport;
        let dropdown = workspaces::Dropdown::new(app, w, h);
        let target = workspaces::Target::Workspace(inactive.clone());
        let (row, _, _) = dropdown.rows.iter().find(|(_, t, _)| *t == target).unwrap();
        app.pointer = (f64::from(row[0] + 2.0), f64::from(row[1] + 2.0));
        app.open_workspace_row_menu();
        assert!(app.overlay == Overlay::WorkspaceMenu);
    };

    open(&mut app);
    app.menu_lens = true;
    app.workspace_menu_key(&WinitKey::Named(NamedKey::Enter));
    assert_eq!(app.param_values["workspace"], inactive);
    app.query = "2026".into();
    app.accept_param_field();
    app.refresh_layout();
    assert_eq!(app.active_workspace_name(), "W");

    open(&mut app);
    let close = app
        .panels
        .workspace_menu
        .as_ref()
        .unwrap()
        .actions
        .iter()
        .position(|action| *action == panels::SidebarMenuAction::CloseWorkspace)
        .unwrap();
    // Up from the first item wraps to the last, which is Close Workspace.
    assert_eq!(
        close,
        app.panels.workspace_menu.as_ref().unwrap().actions.len() - 1
    );
    app.workspace_menu_key(&WinitKey::Named(NamedKey::ArrowUp));
    app.workspace_menu_key(&WinitKey::Named(NamedKey::Enter));
    let card = app.confirm.as_ref().unwrap();
    assert_eq!(card.subject, "2026");
    assert_eq!(
        card.accepted_params(),
        json!({"workspace":inactive,"confirm":true})
    );
    app.close_confirm(false);
    open(&mut app);
    let menu = app.panels.workspace_menu.as_ref().unwrap();
    let [_, _, w, h] = app.geometry().viewport;
    let choice = menu
        .actions
        .iter()
        .position(|action| *action == panels::SidebarMenuAction::CloseWorkspace)
        .unwrap();
    let delete = panels::workspace_menu_layout(menu.anchor, w, h, menu).items[choice];
    app.pointer = (f64::from(delete[0] + 2.0), f64::from(delete[1] + 2.0));
    app.left_press();
    assert!(app.overlay == Overlay::Confirm);
    app.close_confirm(true);
    app.refresh_layout();
    assert_eq!(app.workspace, active);
    assert_eq!(
        app.last_layout["model"]["workspaces"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
}

#[test]
fn pane_context_menu_renames_the_clicked_pane_without_switching_workspaces() {
    let (mut app, tabs) = app_with_real_tabs(2);
    app.viewport_size = (1200, 720);
    split_tabs(&mut app, &tabs);
    app.action("tab.activate", json!({"tab":tabs[0]}));
    app.action(
        "workspace.collapse",
        json!({"workspace":app.workspace, "tab":tabs[1], "collapsed":false}),
    );
    let focused = app.focused.clone();
    let target = pane_of_tab(&app, &tabs[1]).unwrap();
    let geometry = app.geometry().left_panel.unwrap();
    let layout = app.panels.sidebar_view(geometry);
    let (rect, _) = layout.rows.iter().find(|(_, index)| {
        matches!(&app.panels.navigator[*index], panels::NavigatorRow::Pane(p) if p.id == target)
    }).unwrap();
    app.pointer = (f64::from(rect[0] + 4.0), f64::from(rect[1] + 4.0));
    app.set_overlay(Overlay::Keymap);
    app.open_workspace_row_menu();
    assert!(app.overlay == Overlay::Keymap);
    app.animations = false;
    app.set_overlay(Overlay::None);
    app.open_workspace_row_menu();
    assert!(app.overlay == Overlay::WorkspaceMenu);
    assert_eq!(
        app.panels.workspace_menu.as_ref().unwrap().actions,
        [panels::SidebarMenuAction::RenamePane]
    );
    // A menu opened with the pointer shows no lens: the first key shows it, the next acts.
    assert!(!app.menu_lens);
    app.workspace_menu_key(&WinitKey::Named(NamedKey::Enter));
    assert!(app.overlay == Overlay::WorkspaceMenu && app.menu_lens);
    app.workspace_menu_key(&WinitKey::Named(NamedKey::Enter));
    assert_eq!(app.sidebar_rename_labels(), ("Rename Pane", "Pane name"));
    app.workspace_rename_text("Build logs");
    app.workspace_rename_key(&WinitKey::Named(NamedKey::Enter));
    app.refresh_layout();
    assert!(app.panels.navigator.iter().any(|row|
        matches!(row, panels::NavigatorRow::Pane(p) if p.id == target && p.title == "Build logs")));
    assert_eq!(app.focused, focused);
    assert_eq!(app.tab, tabs[0]);

    let long_title = "x".repeat(180);
    app.action("pane.title", json!({"pane":target,"title":long_title}));
    app.rename_pane_at(&target);
    assert_eq!(app.query, long_title);
    app.workspace_rename_key(&WinitKey::Named(NamedKey::End));
    app.workspace_rename_text("!");
    app.finish_workspace_rename(true);
    app.refresh_layout();
    assert!(
        app.last_layout["model"]["panes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|pane| pane["id"] == target && pane["title_override"] == format!("{long_title}!"))
    );
}

#[test]
fn workspace_context_menu_includes_id_and_only_a_configured_directory() {
    use panels::SidebarMenuAction::*;
    let (mut app, _) = app_with_real_tabs(1);
    app.viewport_size = (1200, 720);
    app.sidebar_menu_for_target(accessibility::NavigationTarget::Workspace(
        app.workspace.clone(),
    ));
    assert_eq!(
        app.panels.workspace_menu.as_ref().unwrap().actions,
        [
            RenameWorkspace,
            CopyWorkspaceId,
            Color(0),
            Color(1),
            Color(2),
            Color(3),
            Color(4),
            Color(5),
            CustomColor,
            CloseWorkspace,
        ]
    );
    app.finish_workspace_menu(None);

    let directory = std::fs::canonicalize(crate::test_support::root()).unwrap();
    let created = app.call(
        "workspace.create",
        json!({"name":"Configured","cwd":directory}),
    );
    app.refresh_layout();
    app.sidebar_menu_for_target(accessibility::NavigationTarget::Workspace(
        created["workspace"].as_str().unwrap().into(),
    ));
    assert_eq!(
        app.panels.workspace_menu.as_ref().unwrap().actions,
        [
            RenameWorkspace,
            RevealDirectory,
            CopyWorkspaceId,
            Color(0),
            Color(1),
            Color(2),
            Color(3),
            Color(4),
            Color(5),
            CustomColor,
            CloseWorkspace,
        ]
    );
}

#[test]
fn workspace_palette_dismisses_before_closing_without_a_confirmation() {
    let (mut app, _) = app_with_real_tabs(1);
    app.call("workspace.create", json!({"name":"Other"}));
    app.call(
        "settings.set",
        json!({"key":"confirm.workspace","value":false}),
    );
    app.set_overlay(Overlay::Palette);
    app.start_palette_action("workspace.close".into(), &json!({}), true);
    assert!(app.overlay == Overlay::None);
    app.refresh_layout();
    assert_eq!(app.active_workspace_name(), "Other");
}

#[test]
fn rename_dialog_buttons_cancel_or_commit_the_current_name() {
    let (mut app, _) = app_with_real_tabs(1);
    app.viewport_size = (800, 550);
    let layout = super::popover::WorkspaceRenameLayout::new(800.0, 550.0);
    let click = |app: &mut App, rect: Rect| {
        app.pointer = (f64::from(rect[0] + 5.0), f64::from(rect[1] + 5.0));
        app.left_press();
    };
    app.rename_workspace_prompt();
    // The dialog is what shows when the name is not edited in place.
    app.inline_rename = None;
    assert!(app.renaming_sidebar_item());
    assert_eq!(app.query, "W");
    app.workspace_rename_text("Draft");
    assert_eq!(app.query, "Draft", "typing replaces the selected name");
    app.workspace_rename_key(&WinitKey::Named(NamedKey::Home));
    app.workspace_rename_key(&WinitKey::Named(NamedKey::Delete));
    app.workspace_rename_text("é");
    assert_eq!(app.query, "éraft");
    app.workspace_rename_text(&"é".repeat(128));
    assert!(app.query.len() <= 128 && app.query.ends_with("raft"));
    assert!(
        super::popover::WorkspaceRenameLayout::new(800.0, 150.0)
            .buttons
            .iter()
            .all(|r| r[3] > 0.0)
    );
    click(&mut app, layout.buttons[0]);
    app.refresh_layout();
    assert_eq!(app.active_workspace_name(), "W");

    app.rename_workspace_prompt();
    // The dialog is what shows when the name is not edited in place.
    app.inline_rename = None;
    app.workspace_rename_key(&WinitKey::Named(NamedKey::Backspace));
    click(&mut app, layout.buttons[1]);
    assert!(
        app.renaming_sidebar_item(),
        "blank names cannot be submitted"
    );
    app.workspace_rename_text("Renamed");
    click(&mut app, layout.buttons[1]);
    app.refresh_layout();
    assert!(!app.renaming_sidebar_item());
    assert_eq!(app.active_workspace_name(), "Renamed");
}

#[path = "ui_tests/requests.rs"]
mod requests;

/// The control rectangles of a pane header that has something drawn in them.
fn drawn_controls(app: &App, view: &PaneView) -> usize {
    let colors = app.chrome_colors();
    let header = app.geometry().pane(view.rect).header;
    let mut scene = gpu::UiScene::default();
    chrome::header(
        &mut scene,
        app,
        view,
        header,
        chrome::HeaderText {
            title: "shell",
            ..Default::default()
        },
        colors,
    );
    let shapes = scene.shapes();
    chrome::header_buttons(header, false)
        .filter(|([x, y, w, h], _)| {
            shapes.iter().any(|s| {
                s.rect[0] >= *x - 1.0
                    && s.rect[1] >= *y - 1.0
                    && s.rect[0] + s.rect[2] <= x + w + 1.0
                    && s.rect[1] + s.rect[3] <= y + h + 1.0
            })
        })
        .count()
}

#[test]
fn header_controls_are_drawn_only_on_the_focused_and_the_hovered_pane() {
    let mut app = app_with_tabs(1);
    app.views = vec![
        PaneView {
            pane: "p0".into(),
            session: "s0".into(),
            rect: [0.0, 0.0, 0.5, 1.0],
            floating: false,
        },
        PaneView {
            pane: "p1".into(),
            session: "s1".into(),
            rect: [0.5, 0.0, 0.5, 1.0],
            floating: false,
        },
    ];
    app.viewport_size = (1200, 720);
    app.scale = 1.0;
    app.focused = "p0".into();
    // Without motion the controls are there or not; the fade has its own test.
    app.reduced_motion = true;
    // The pointer is over the title bar: only the focused pane shows its controls.
    app.pointer = (600.0, 10.0);
    assert_eq!(drawn_controls(&app, &app.views[0].clone()), 4);
    assert_eq!(drawn_controls(&app, &app.views[1].clone()), 0);
    // Hovering the other pane shows its controls too; the focused one keeps them.
    let second = app.geometry().pane(app.views[1].rect).card;
    app.pointer = (
        f64::from(second[0] + second[2] * 0.5),
        f64::from(second[1] + second[3] * 0.5),
    );
    assert_eq!(drawn_controls(&app, &app.views[1].clone()), 4);
    assert_eq!(drawn_controls(&app, &app.views[0].clone()), 4);
    // Hidden or not, every pane keeps its four hit targets.
    for view in &app.views {
        let header = app.geometry().pane(view.rect).header;
        assert_eq!(chrome::header_buttons(header, false).count(), 4);
    }
}

fn tile_row(process: &str, cwd: &str, argv: &str) -> panels::PaneRow {
    panels::PaneRow {
        pane: "p1".into(),
        tab: "t1".into(),
        workspace: "w1".into(),
        title: "t".into(),
        folder: "f".into(),
        cwd: Some(cwd.into()),
        repo: None,
        project: None,
        branch: None,
        focused: true,
        agent: None,
        process: Some(process.into()),
        argv: panels::Argv(argv.split_whitespace().map(str::to_owned).collect()),
        tile: None,
        status: None,
        status_source: None,
        wait: None,
        host: None,
        saved_host: None,
        identity: Default::default(),
        attention: Default::default(),
    }
}

#[test]
fn a_shell_takes_its_tile_from_the_folder_and_a_launcher_from_what_it_runs() {
    let dir = crate::test_support::unique_dir("retile");
    std::fs::create_dir_all(dir.join(".git")).unwrap();
    std::fs::write(dir.join("Cargo.toml"), "").unwrap();
    let cwd = dir.to_str().unwrap();
    let mut app = App::with_runtime(None, Runtime::new());
    app.appearance.process_icons_context = true;
    let mut rows = vec![
        tile_row("-zsh", cwd, ""),
        tile_row("ssh", cwd, "ssh host"),
        tile_row("uv", cwd, "uv run --token *** pytest"),
        tile_row("zsh", "relative/path", ""),
        tile_row("htop", cwd, "htop"),
    ];
    assert!(app.retile(&mut rows));
    let tiles: Vec<_> = rows.iter().map(|row| row.tile.as_deref()).collect();
    assert_eq!(
        tiles,
        [
            Some(":build"),
            Some("ssh"),
            Some("pytest"),
            Some("zsh"),
            Some("htop")
        ],
        "only a shell at its prompt follows its folder"
    );
    assert!(!app.retile(&mut rows), "a second pass changes nothing");
    // The setting turns it off; the subtitle's process is Core's word either way.
    app.appearance.process_icons_context = false;
    app.retile(&mut rows);
    assert_eq!(rows[0].tile.as_deref(), Some("zsh"));
    assert_eq!(rows[0].process.as_deref(), Some("-zsh"));
    crate::test_support::remove_own(&dir).unwrap();
}

#[test]
fn a_command_line_stays_out_of_debug_prints() {
    let mut app = App::with_runtime(None, Runtime::new());
    let mut rows = vec![tile_row(
        "uv",
        "/nonexistent-seyal-dir",
        "uv run --token *** secret-tool --password=***",
    )];
    app.retile(&mut rows);
    assert_eq!(rows[0].tile.as_deref(), Some("secret-tool"));
    let debug = format!("{:?}", rows[0]);
    assert!(
        !debug.contains("--token") && !debug.contains("--password"),
        "{debug}"
    );
}

#[test]
fn a_pane_menu_offers_clear_only_for_an_outcome_the_pane_shows() {
    use panels::SidebarMenuAction::*;
    let (mut app, _tabs) = app_with_real_tabs(1);
    app.viewport_size = (1200, 720);
    app.animations = false;
    let shell = |code: u8| {
        format!(
            "printf '\\033]133;A\\007\\033]133;C\\007\\033]133;D;{code}\\007\\033]133;A\\007'; read -r _"
        )
    };
    let ws = app.workspace.clone();
    let tab = app.call(
        "tab.create",
        json!({"workspace":ws,"argv":["/bin/sh","-c",shell(0)]}),
    );
    let worked = tab["pane"].as_str().unwrap().to_owned();
    app.call(
        "pane.split",
        json!({"pane":worked,"dir":"right","argv":["/bin/sh","-c",shell(2)]}),
    );
    app.action(
        "workspace.collapse",
        json!({"workspace":ws, "tab":tab["tab"], "collapsed":false}),
    );
    app.refresh_layout();
    app.refresh_panels();
    let failed = app
        .panels
        .rows
        .iter()
        .find(|r| r.tab == tab["tab"].as_str().unwrap() && r.pane != worked)
        .map(|r| r.pane.clone())
        .expect("the split pane");
    let deadline = Instant::now() + Duration::from_secs(10);
    let keyed = |app: &App, pane: &str| {
        app.panels
            .pane_metadata(pane)
            .is_some_and(|r| r.attention.key.is_some())
    };
    while !(keyed(&app, &worked) && keyed(&app, &failed)) {
        assert!(Instant::now() < deadline, "no keyed outcomes");
        std::thread::sleep(Duration::from_millis(50));
        app.refresh_layout();
        app.refresh_panels();
    }
    let open = |app: &mut App, pane: &str| {
        app.sidebar_menu_for_target(accessibility::NavigationTarget::Pane(pane.to_owned()));
        let actions = app.panels.workspace_menu.as_ref().unwrap().actions.clone();
        app.finish_workspace_menu(None);
        actions
    };
    // Core keys the success, but the pane shows nothing for it: nothing to clear.
    assert_eq!(open(&mut app, &worked), [RenamePane]);
    // "Failed (exit 2)" is in the header: it can be cleared.
    assert_eq!(
        open(&mut app, &failed),
        [RenamePane, ClearStatus, SnoozeStatus]
    );
}

#[test]
fn a_pane_menu_clears_snoozes_and_restores_a_finished_status() {
    use panels::SidebarMenuAction::*;
    let (mut app, tabs) = app_with_real_tabs(1);
    app.viewport_size = (1200, 720);
    app.animations = false;
    let started = app.call(
        "agent.start",
        json!({"name":"menu-fin","kind":"shell","argv":["/bin/sh","-c","sleep 30"],"placement":"split"}),
    );
    let pane = started["pane"].as_str().unwrap().to_owned();
    app.action(
        "workspace.collapse",
        json!({"workspace":app.workspace, "tab":tabs[0], "collapsed":false}),
    );
    app.call("agent.report", json!({"agent":"menu-fin","state":"done"}));
    let deadline = Instant::now() + Duration::from_secs(10);
    while app
        .panels
        .pane_metadata(&pane)
        .is_none_or(|r| r.attention.key.is_none())
    {
        assert!(Instant::now() < deadline, "no clearable status");
        std::thread::sleep(Duration::from_millis(50));
        app.refresh_layout();
        app.refresh_panels();
    }
    let core = |app: &App| {
        app.call("panel.state", json!({"processes": false}))["rows"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["pane"] == pane.as_str())
            .unwrap()["attention"]["hidden"]
            .clone()
    };
    let open = |app: &mut App| {
        app.sidebar_menu_for_target(accessibility::NavigationTarget::Pane(pane.clone()));
        assert!(app.overlay == Overlay::WorkspaceMenu);
        app.panels.workspace_menu.as_ref().unwrap().actions.clone()
    };
    assert_eq!(open(&mut app), [RenamePane, ClearStatus, SnoozeStatus]);
    app.finish_workspace_menu(Some(1));
    assert!(core(&app).is_object(), "cleared in Core");
    assert_eq!(open(&mut app), [RenamePane, RestoreStatus]);
    app.finish_workspace_menu(Some(1));
    assert!(core(&app).is_null(), "shown again");
    assert_eq!(open(&mut app), [RenamePane, ClearStatus, SnoozeStatus]);
    app.finish_workspace_menu(Some(2));
    assert!(core(&app)["until_ms"].as_u64().is_some(), "snoozed");
}
