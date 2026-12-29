use super::*;
use std::sync::mpsc;
use winit::dpi::PhysicalPosition;
use winit::event::{MouseScrollDelta, TouchPhase};

fn live_screen_text(app: &App, session: &str) -> String {
    app.rt
        .screen(session)
        .map(|(screen, _)| {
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

fn drain_input_lane(app: &App) {
    // The headless window fixture has no event-loop proxy, so terminal_input calls the
    // backend synchronously and there is no lane to drain.
    let Some(input_dispatch) = app.input_dispatch.as_ref() else {
        return;
    };
    let (drained, done) = mpsc::channel();
    assert!(input_dispatch.submit(move |_| {
        drained.send(()).expect("drain receiver");
    }));
    done.recv_timeout(Duration::from_secs(10))
        .expect("input lane did not drain");
}

fn wait_for_live_screen(app: &mut App, session: &str, expected: &str) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline {
        app.force_dirty = true;
        app.sync();
        if live_screen_text(app, session) == expected {
            return;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    assert_eq!(live_screen_text(app, session), expected);
}

fn settled_live_screen(app: &mut App, session: &str) -> String {
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut previous = String::new();
    let mut steady = 0;
    while Instant::now() < deadline {
        app.force_dirty = true;
        app.sync();
        let current = live_screen_text(app, session);
        steady = if current.contains("300") && current == previous {
            steady + 1
        } else {
            0
        };
        previous = current.clone();
        if steady >= 4 {
            return current;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    panic!("live screen did not settle:\n{previous}");
}

#[test]
fn modal_overlays_consume_the_wheel_and_drop_a_stale_pane_fraction() {
    for overlay in [Overlay::Palette, Overlay::Bell, Overlay::Quit] {
        let sock = super::ui_tests::serve_for_window_tests(Runtime::new());
        let mut app = super::ui_tests::window_on(&sock);
        let session = app.views[0].session.clone();
        let content = app.geometry().view(&app.views[0]).content;
        let point = [content[0] + 6.0, content[1] + 6.0];
        app.cursor_moved(PhysicalPosition::new(
            f64::from(point[0] * app.scale),
            f64::from(point[1] * app.scale),
        ));
        app.call(
            "session.send_text",
            json!({"session":session,"text":"seq 1 300\r"}),
        );
        let bottom = settled_live_screen(&mut app, &session);

        // Positive control: a non-modal wheel must change the authoritative viewport.
        app.wheel(MouseScrollDelta::LineDelta(0.0, 10.0));
        drain_input_lane(&app);
        let changed_deadline = Instant::now() + Duration::from_secs(10);
        while Instant::now() < changed_deadline {
            app.force_dirty = true;
            app.sync();
            if live_screen_text(&app, &session) != bottom {
                break;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        assert_ne!(live_screen_text(&app, &session), bottom);
        app.wheel(MouseScrollDelta::LineDelta(0.0, -200.0));
        drain_input_lane(&app);
        wait_for_live_screen(&mut app, &session, bottom.as_str());

        // A modal consumes the complete turn and clears the partial gesture.
        app.wheel_phased(
            MouseScrollDelta::PixelDelta(PhysicalPosition::new(0.0, f64::from(app.cell.1) / 2.0)),
            TouchPhase::Moved,
        );
        app.overlay = overlay;
        app.wheel(MouseScrollDelta::LineDelta(0.0, 10.0));
        drain_input_lane(&app);
        wait_for_live_screen(&mut app, &session, bottom.as_str());

        app.overlay = Overlay::None;
        app.wheel_phased(
            MouseScrollDelta::PixelDelta(PhysicalPosition::new(0.0, f64::from(app.cell.1) / 2.0)),
            TouchPhase::Moved,
        );
        drain_input_lane(&app);
        wait_for_live_screen(&mut app, &session, bottom.as_str());
    }
}
