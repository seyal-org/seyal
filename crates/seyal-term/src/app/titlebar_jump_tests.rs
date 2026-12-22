//! The title-bar "Jump to anything" field gives way to the tabs (#522).

use super::ui_tests::app_with_tabs;
use super::*;

/// Lays the active workspace out with these tab titles, the tab at `active` focused.
fn set_tab_titles(app: &mut App, titles: &[&str], active: usize) {
    let tabs: Vec<Value> = titles
        .iter()
        .enumerate()
        .map(|(i, name)| {
            json!({"id":format!("t{i}"),"name":name,"name_is_custom":true,
                "root":{"pane":format!("p{i}")}})
        })
        .collect();
    app.last_layout = json!({"model":{"active_workspace":0,"workspaces":[{"id":"w1","name":"Work","tabs":tabs}],"panes":[]}});
    app.tab = format!("t{active}");
}

/// Every tab lies inside the strip's view: none is clipped or scrolled out of sight.
fn every_tab_in_view(bar: &Toolbar) -> bool {
    bar.strip().is_some_and(|strip| {
        strip
            .spans
            .iter()
            .all(|&(start, width)| start >= -0.5 && start + width <= strip.view[2] + 0.5)
    })
}

#[test]
fn the_jump_field_never_clips_a_tab_and_ignores_scroll_titles_and_focus() {
    const LONG: &str = "a-very-long-project-tab-title-that-uses-a-wide-capsule";
    for count in [1, 2, 3, 12] {
        for width in (600..=1000).step_by(5) {
            let width = width as f32;
            let mut app = app_with_tabs(count);
            let shown = Toolbar::new(&app, width);
            let with = Toolbar::build(&app, width, true);
            let without = Toolbar::build(&app, width, false);
            if shown.has_jump() {
                // Acceptance 1: with the field shown, every tab is fully visible.
                assert!(
                    every_tab_in_view(&shown),
                    "the field clips a tab: {count} tabs at {width} pt"
                );
            } else if with.has_jump() {
                // It hid for a reason: with it, a tab is clipped or the new-tab button is lost.
                assert!(
                    !every_tab_in_view(&with)
                        || (with.control_rect(&Tool::NewTab).is_none()
                            && without.control_rect(&Tool::NewTab).is_some()),
                    "the field hid though everything fits: {count} tabs at {width} pt"
                );
                // And hiding it gives the tabs at least as much room.
                let view = |bar: &Toolbar| bar.strip().map_or(0.0, |strip| strip.view[2]);
                assert!(view(&without) >= view(&with), "{count} tabs at {width} pt");
            }
            // Acceptance 2: the same at every scroll position of the strip.
            let steps = with.strip().map_or(0.0, |strip| strip.max_offset()).ceil() as usize;
            for step in (0..=steps).step_by(7).chain([steps]) {
                app.tab_strip
                    .go_to(step as f32, std::time::Instant::now(), false);
                assert_eq!(
                    Toolbar::new(&app, width).has_jump(),
                    shown.has_jump(),
                    "scroll offset {step} changed it: {count} tabs at {width} pt"
                );
            }
            // Acceptance 3: titles changing as a pane prints, and focus moving between tabs,
            // keep the same layout.
            for (active, long) in [(0, None), (count - 1, Some(0)), (0, Some(count - 1))] {
                let titles: Vec<&str> = (0..count)
                    .map(|i| if Some(i) == long { LONG } else { "zsh" })
                    .collect();
                set_tab_titles(&mut app, &titles, active);
                assert_eq!(
                    Toolbar::new(&app, width).has_jump(),
                    shown.has_jump(),
                    "titles or focus changed it: {count} tabs at {width} pt"
                );
            }
        }
    }
}
