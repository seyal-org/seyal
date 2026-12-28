//! Focused hand-off review interactions.

use super::*;
use winit::event::{MouseScrollDelta, TouchPhase};

#[test]
fn wheel_scrolls_the_handoff_review_when_pointer_is_over_its_body() {
    let (mut app, _) = super::ui_tests::app_with_real_tabs(0);
    app.viewport_size = (1280, 720);
    app.confirm = Some(confirm::Confirm {
        title: "Review hand-off".into(),
        subject: String::new(),
        detail: String::new(),
        agents: None,
        action: "agent.handover".into(),
        params: serde_json::json!({}),
        label: "Hand Off".into(),
        focus: 0,
        remember: None,
        dont_ask: false,
        confirm_value: None,
        rich: Some(confirm::Rich {
            lead: "Review the exact hand-off".into(),
            rows: vec![],
            note: None,
            typed: None,
            review: Some(confirm::ReviewBody {
                sections: vec![("Brief".into(), "A long reviewed brief. ".repeat(200))],
                scroll: 0,
            }),
        }),
    });
    app.overlay = Overlay::Confirm;
    let layout = app.confirm_layout().unwrap();
    app.pointer = (
        f64::from((layout.review_body[0] + layout.review_body[2] / 2.0) * app.scale),
        f64::from((layout.review_body[1] + layout.review_body[3] / 2.0) * app.scale),
    );
    app.wheel_phased(MouseScrollDelta::LineDelta(0.0, -3.0), TouchPhase::Moved);
    assert!(
        app.confirm
            .as_ref()
            .unwrap()
            .rich
            .as_ref()
            .unwrap()
            .review
            .as_ref()
            .unwrap()
            .scroll
            > 0
    );
}
