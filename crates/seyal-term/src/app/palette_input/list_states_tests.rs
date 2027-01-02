//! P20 K1.1: one table of the lists a person can open. Each row says what the list draws when it
//! is empty, loading, failed or has nothing that matches, and the dimmed row of a choice that
//! cannot be used; the second table presses the same keys on each surface.
use super::*;
use crate::app::gpu::UiScene;
use crate::app::ui_tests::app_with_real_tabs;
use winit::keyboard::{Key, ModifiersState, NamedKey};

/// Everything the open palette draws, as words.
fn words(app: &App) -> String {
    let mut scene = UiScene::default();
    crate::app::popover::draw_overlay(app, &mut scene, 1280.0, 720.0);
    scene
        .texts()
        .iter()
        .map(|t| t.text.clone())
        .collect::<Vec<_>>()
        .join(" | ")
}

fn closed(state: &str) -> App {
    let (mut app, _) = app_with_real_tabs(1);
    app.snapshot_mode = true;
    app.animations = false;
    crate::app::pick::recently_closed::scenes::apply(&mut app, &json!({"state": state})).unwrap();
    app
}

fn layouts(names: &[&str]) -> App {
    let (mut app, _) = app_with_real_tabs(1);
    app.snapshot_mode = true;
    app.animations = false;
    let tab = app.tab.clone();
    for name in names {
        app.call("layout.template.save", json!({"name": name, "tab": tab}));
    }
    app.set_overlay(Overlay::Palette);
    app.query = "open saved layout".into();
    app.refilter_now();
    let at = app
        .filtered
        .iter()
        .position(|r| r["name"] == "layout.template.load")
        .expect("Open Saved Layout is listed");
    app.run_palette_entry(at);
    app.settle_palette();
    assert!(app.pick.is_some(), "the layouts are listed in place");
    app
}

fn commands() -> App {
    let (mut app, _) = app_with_real_tabs(1);
    app.snapshot_mode = true;
    app.animations = false;
    app.set_overlay(Overlay::Palette);
    app.refilter_now();
    app
}

/// (list, state, how to reach it, what it says)
#[allow(clippy::type_complexity)]
fn states() -> Vec<(&'static str, &'static str, fn() -> App, &'static str)> {
    // Lists that are not in the palette are read as words: (list, state, the words it says).
    // See `other_lists`.
    vec![
        (
            "recently closed",
            "loading",
            || closed("loading"),
            "Loading Recently Closed",
        ),
        (
            "recently closed",
            "empty",
            || closed("empty"),
            "No recently closed tabs or panes",
        ),
        (
            "recently closed",
            "failed",
            || closed("failed"),
            "Couldn\u{2019}t load Recently Closed",
        ),
        (
            "recently closed",
            "no match",
            || {
                let mut app = closed("ready");
                app.pick_text("zzzz");
                app
            },
            "No closed items match",
        ),
        // A closed item that cannot come back is drawn dimmed, with its reason.
        (
            "recently closed",
            "dimmed",
            || closed("ready"),
            "The saved host was removed.",
        ),
        (
            "saved layouts",
            "empty",
            || layouts(&[]),
            "No saved layouts yet",
        ),
        (
            "saved layouts",
            "no match",
            || {
                let mut app = layouts(&["review"]);
                app.pick_text("zzzz");
                app
            },
            "No saved layouts match",
        ),
        (
            "commands",
            "no match",
            || {
                let mut app = commands();
                app.query = "zzzzqqqq".into();
                app.refilter_now();
                app
            },
            "No commands match",
        ),
    ]
}

#[test]
fn p20_every_list_says_what_it_is_in_each_of_its_states() {
    for (list, state, reach, said) in states() {
        let app = reach();
        let drawn = words(&app);
        assert!(
            drawn.contains(said),
            "{list} ({state}) should say {said:?}: {drawn}"
        );
    }
    // The dimmed row cannot be chosen.
    let app = closed("ready");
    let dimmed = app
        .filtered
        .iter()
        .find(|row| row["title"] == "legacy-db")
        .expect("the row is listed");
    assert_eq!(dimmed["available"], false);
}

fn press(app: &mut App, key: Key) {
    app.pick_key(&key, false);
}

fn cmd_k(app: &mut App) {
    app.palette_actions_key = "cmd+k".into();
    app.modifiers = ModifiersState::SUPER;
    app.pick_key(&Key::Character("k".into()), false);
    app.modifiers = ModifiersState::empty();
}

/// The keys of a list with a row that has actions: arrows move, typing filters, Cmd-K opens the
/// row's list, Esc goes back, and Esc again closes.
#[test]
fn p20_the_same_keys_work_on_every_list() {
    for (surface, mut app, typed, row) in [
        (
            "saved layouts",
            layouts(&["review", "deploy"]),
            "depl",
            "deploy",
        ),
        ("recently closed", closed("ready"), "orders", "orders-db"),
    ] {
        let rows = app.filtered.len();
        assert!(rows >= 2, "{surface}");
        press(&mut app, Key::Named(NamedKey::ArrowDown));
        assert_eq!(app.selected, 1, "{surface}: Down moves");
        press(&mut app, Key::Named(NamedKey::ArrowUp));
        assert_eq!(app.selected, 0, "{surface}: Up moves back");
        app.pick_text(typed);
        assert_eq!(app.filtered.len(), 1, "{surface}: typing filters");
        assert_eq!(app.filtered[0]["title"], row, "{surface}");
        cmd_k(&mut app);
        assert!(
            app.pick.as_ref().is_some_and(|p| p.menu.is_some()),
            "{surface}: Cmd-K lists the row's actions"
        );
        press(&mut app, Key::Named(NamedKey::Escape));
        assert!(
            app.pick.as_ref().is_some_and(|p| p.menu.is_none()),
            "{surface}: Esc goes back to the list"
        );
        assert_eq!(app.overlay, Overlay::Palette, "{surface}");
    }
    // The command list: arrows move, typing filters, Esc closes.
    let mut app = commands();
    let before = app.selected;
    app.palette_list_key(&Key::Named(NamedKey::ArrowDown), false);
    assert_ne!(app.selected, before, "commands: Down moves");
    app.palette_list_key(&Key::Named(NamedKey::Escape), false);
    assert_eq!(app.overlay, Overlay::None, "commands: Esc closes");
}

/// The lists outside the palette, and what each says when it has nothing to show.
#[test]
fn p20_the_lists_outside_the_palette_say_what_they_are_in_each_state() {
    use crate::app::cx::kube_page::tests::for_tests::pods_words;
    use crate::app::cx::view::tests::empty_hosts_words;
    use crate::app::panels::tests::empty_right_panel_words;
    let said = |words: Vec<String>, want: &str| {
        assert!(
            words.iter().any(|w| w.contains(want)),
            "should say {want:?}: {words:?}"
        );
    };
    said(empty_hosts_words(), "No saved hosts");
    said(pods_words(false), "There are no pods in namespace");
    said(pods_words(true), "No pod has a problem in namespace");
    said(
        empty_right_panel_words("changes-no-repository"),
        "No repository",
    );
    said(empty_right_panel_words("changes"), "No changes");
    said(empty_right_panel_words("files"), "No folder");
    said(empty_right_panel_words("activity"), "No agent activity");
}
