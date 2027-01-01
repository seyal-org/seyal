//! F14 compatibility checks of the window layer without a window: committed IME text reaches the
//! focused terminal exactly once and the accessibility tree names every control and exposes state
//! as text. Rendering and a real screen reader are not exercised here (see docs/compat.md).
use super::*;

/// A private directory (inside the test runner's private root when there is one) removed on drop.
struct Scratch(std::path::PathBuf);

impl Scratch {
    fn new(tag: &str) -> Self {
        let base = std::env::var_os("SEYAL_STATE_DIR")
            .map_or_else(std::env::temp_dir, std::path::PathBuf::from);
        let d = base.join(format!("f14-{}-{tag}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        Self(d)
    }

    fn file(&self) -> std::path::PathBuf {
        self.0.join("bytes")
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = crate::test_support::remove_own(&self.0);
    }
}

#[test]
fn ime_commit_sends_each_committed_text_once_in_order_and_preedit_never_reaches_the_program() {
    let rt = Runtime::new();
    let scratch = Scratch::new("ime");
    let file = scratch.file();
    let script = format!("stty raw -echo; echo ready; exec cat > {}", file.display());
    let sid = rt
        .call("session.create", json!({"argv": ["/bin/sh", "-c", script]}))
        .unwrap()["session"]
        .as_str()
        .unwrap()
        .to_string();
    rt.call(
        "session.wait",
        json!({"session": sid, "contains": "ready", "timeout_ms": 20000}),
    )
    .unwrap();
    let mut app = App::with_runtime(None, rt.clone());
    app.views = vec![PaneView {
        pane: "p1".into(),
        session: sid.clone(),
        rect: [0.0, 0.0, 1.0, 1.0],
        floating: false,
    }];
    app.focused = "p1".into();
    let commits = [
        "\u{306b}\u{307b}\u{3093}",
        "\u{1f600}",
        "e\u{301}",
        "\u{ac00}",
        "ok",
    ];
    for c in commits {
        // A composition in progress is shown, never sent; the commit clears it.
        app.preedit = "\u{306b}".into();
        app.ime_commit(c.to_string());
        assert!(app.preedit.is_empty());
    }
    let want = commits.concat();
    let end = Instant::now() + Duration::from_secs(20);
    while std::fs::read(&file).map_or(0, |b| b.len()) < want.len() {
        assert!(Instant::now() < end, "committed text did not arrive");
        std::thread::sleep(Duration::from_millis(10));
    }
    // A key press after the last commit proves nothing further was queued before it.
    rt.call("session.send_text", json!({"session": sid, "text": "|"}))
        .unwrap();
    let end = Instant::now() + Duration::from_secs(20);
    while !std::fs::read(&file).unwrap_or_default().ends_with(b"|") {
        assert!(Instant::now() < end);
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(
        String::from_utf8(std::fs::read(&file).unwrap()).unwrap(),
        format!("{want}|")
    );
}

fn name_of(node: &accesskit::Node) -> String {
    node.label()
        .or_else(|| node.value())
        .map(str::to_owned)
        .unwrap_or_default()
}

#[test]
fn every_interactive_accessibility_node_has_a_role_and_a_text_name_and_state_is_text() {
    let screen = Screen {
        cols: 4,
        rows: vec![vec![Cell {
            text: "test".into(),
            ..Default::default()
        }]],
        ..Default::default()
    };
    let panes = [
        AccessiblePane {
            id: "pane-1".into(),
            screen: Arc::new(screen.clone()),
            header: [10.0, 20.0, 350.0, 42.0],
            pop_out: None,
            zoomed: true,
            title: "Shell".into(),
            tab: "Terminal".into(),
            process_description: Some("Process claude · Working (agent report)".into()),
            pager: None,
            place_menu: false,
        },
        AccessiblePane {
            id: "pane-2".into(),
            screen: Arc::new(screen),
            header: [400.0, 20.0, 350.0, 42.0],
            pop_out: None,
            zoomed: false,
            title: "Shell".into(),
            tab: "Terminal".into(),
            process_description: None,
            pager: None,
            place_menu: false,
        },
    ];
    let actions = [
        json!({"name": "pane.split", "description": "Split the pane"}),
        json!({"name": "tab.new", "description": "New tab"}),
    ];
    let panel = panels::AccessiblePanel {
        id: 900,
        label: "Sessions".into(),
        rows: vec![
            (901, "build: blocked".into(), true),
            (902, "tests: done".into(), false),
        ],
    };
    for overlay in [
        AccessibleOverlay::None,
        AccessibleOverlay::Palette {
            query: "sp",
            actions: &actions,
            selected: 1,
            choosing: None,
        },
        AccessibleOverlay::Attention {
            approval_text: "Allow the agent to run `rm -r build`?",
            controls: &[],
            focus: super::request_layout::Target::Deny,
            question: false,
            focused: true,
        },
    ] {
        let mut ids = AccessibilityIds::default();
        let chord = |command| {
            let (mods, key) = keys::chord_of_command(true, command)?;
            Some(keys::chord_labels(true, mods, key).join(""))
        };
        let update = accessibility_tree_with_keys(
            &mut ids,
            &panes,
            "pane-2",
            1.0,
            overlay,
            "build blocked",
            AccessibleLists {
                panels: std::slice::from_ref(&panel),
                tabs: &[],
            },
            &chord,
        );
        let mut seen_ids = HashSet::new();
        for (id, node) in &update.nodes {
            assert!(seen_ids.insert(*id), "duplicate node id {id:?}");
            match node.role() {
                Role::Button
                | Role::Pane
                | Role::Window
                | Role::ListBox
                | Role::ListBoxOption
                | Role::ListItem
                | Role::List
                | Role::TextInput
                | Role::AlertDialog => {
                    assert!(
                        !name_of(node).trim().is_empty(),
                        "{:?} node {id:?} has no name",
                        node.role()
                    );
                }
                _ => {}
            }
            if node.role() == Role::Button && node.supports_action(accesskit::Action::Click) {
                let background_header = chrome::PaneControl::ALL.into_iter().find(|control| {
                    id.0 == ids.panes["pane-1"]
                        + accessibility::PANE_CONTROL_ID_OFFSET
                        + *control as u64
                });
                if let Some(control) = background_header {
                    let key = chord(control.command()).expect("the header command is bound");
                    let instruction = format!("Focus this pane first, then press {key}.");
                    assert_eq!(node.keyboard_shortcut(), None);
                    assert_eq!(node.description(), Some(instruction.as_str()));
                } else {
                    assert!(
                        node.keyboard_shortcut().is_some(),
                        "pointer control {} has no keyboard equivalent",
                        name_of(node)
                    );
                }
            }
        }
        // The zoom state is carried in words (the control's name), never only by colour.
        let labels: Vec<String> = update.nodes.iter().map(|(_, n)| name_of(n)).collect();
        assert!(labels.iter().any(|l| l == "Restore split view"));
        assert!(labels.iter().any(|l| l == "Expand pane"));
        // Agent state and selection reach a reader as text and as the selected flag.
        assert!(labels.iter().any(|l| l == "build: blocked"));
        let selected: Vec<_> = update
            .nodes
            .iter()
            .filter(|(_, n)| n.role() == Role::ListItem)
            .map(|(_, n)| n.is_selected())
            .collect();
        assert_eq!(selected, [Some(true), Some(false)]);
        // Announcements are a polite live region.
        let status = update
            .nodes
            .iter()
            .find(|(_, n)| n.role() == Role::Status)
            .unwrap();
        assert_eq!(status.1.live(), Some(accesskit::Live::Polite));
        assert_eq!(status.1.value(), Some("build blocked"));
    }
}

#[test]
fn option_and_alt_keys_from_the_window_reach_the_program_as_typed_or_escape_prefixed() {
    use winit::keyboard::{Key as WinitKey, ModifiersState};
    let rt = Runtime::new();
    let scratch = Scratch::new("alt");
    let file = scratch.file();
    let script = format!("stty raw -echo; echo ready; exec cat > {}", file.display());
    let sid = rt
        .call("session.create", json!({"argv": ["/bin/sh", "-c", script]}))
        .unwrap()["session"]
        .as_str()
        .unwrap()
        .to_string();
    rt.call(
        "session.wait",
        json!({"session": sid, "contains": "ready", "timeout_ms": 20000}),
    )
    .unwrap();
    let mut app = App::with_runtime(None, rt.clone());
    // (logical key with the effect of Option, key without modifiers, shift, text, bytes)
    let mac = cfg!(target_os = "macos");
    let mut cases: Vec<(&str, &str, bool, &str, &str)> = vec![
        // A Mac with option-as-alt off: the composed symbol, as typed.
        ("\u{222b}", "b", false, "\u{222b}", "\u{222b}"),
        ("\u{131}", "b", true, "\u{131}", "\u{131}"),
        // Alt on other systems: ESC and the character, a shifted symbol as typed.
        ("f", "f", false, "f", "\u{1b}f"),
        ("!", "1", true, "!", if mac { "!" } else { "\u{1b}!" }),
        ("A", "a", true, "A", "\u{1b}A"),
    ];
    if mac {
        // German layout: Option composes ASCII too, typed as it is.
        cases.push(("@", "l", false, "@", "@"));
    }
    let mut want = String::new();
    for (logical, base, shift, text, bytes) in cases {
        app.modifiers = if shift {
            ModifiersState::ALT | ModifiersState::SHIFT
        } else {
            ModifiersState::ALT
        };
        let key = input::pressed_key(
            &WinitKey::Character(logical.into()),
            &WinitKey::Character(base.into()),
            app.modifiers,
        );
        let press = key_press(&key, app.modifiers, Some(text.into())).unwrap();
        app.send_to(&sid, &press);
        want.push_str(bytes);
    }
    if mac {
        assert_eq!(
            rt.call("settings.get", json!({"key": "term.option_as_alt"}))
                .unwrap()["value"],
            false
        );
        rt.call(
            "settings.set",
            json!({"key": "term.option_as_alt", "value": true}),
        )
        .unwrap();
        app.settings();
        assert!(app.option_as_alt);
        #[cfg(target_os = "macos")]
        {
            assert!(app.terminal_uses_option_as_alt());
            app.set_overlay(Overlay::Palette);
            assert!(!app.terminal_uses_option_as_alt());
            app.overlay = Overlay::None;
            assert!(app.terminal_uses_option_as_alt());
        }
        // Events after the native window removes Option composition: keycap and Shift-only text.
        for (base, shift, text, bytes) in [
            ("b", false, "b", "\x1bb"),
            ("1", true, "!", "\x1b!"),
            ("ä", true, "Ä", "\x1bÄ"),
        ] {
            app.modifiers = ModifiersState::ALT;
            if shift {
                app.modifiers |= ModifiersState::SHIFT;
            }
            let key = WinitKey::Character(base.into());
            let press = key_press(&key, app.modifiers, Some(text.into())).unwrap();
            app.send_to(&sid, &press);
            want.push_str(bytes);
        }
        rt.call("settings.reset", json!({"key": "term.option_as_alt"}))
            .unwrap();
        app.settings();
        assert!(!app.option_as_alt);
    }
    rt.call("session.send_text", json!({"session": sid, "text": "|"}))
        .unwrap();
    let end = Instant::now() + Duration::from_secs(20);
    while !std::fs::read(&file).unwrap_or_default().ends_with(b"|") {
        assert!(Instant::now() < end, "keys did not arrive");
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(
        String::from_utf8(std::fs::read(&file).unwrap()).unwrap(),
        format!("{want}|")
    );
}
