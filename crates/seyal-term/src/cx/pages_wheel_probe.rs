//! The wheel table's row for a page list.

use super::*;

/// The wheel table's page row: 40 grants on Agent Access scrolled to the end, then Return.
/// The question it asked, and what the page drew.
pub(in crate::app::cx::pages) fn wheel_probe() -> (String, Vec<String>) {
    let later = now_ms() / 1000 + 3000;
    let many: Vec<Value> = (0..40)
        .map(|i| {
            json!({"token_id": format!("t{i}"), "label": format!("row-{i:02}"), "active": true,
                "hosts": ["h1"], "families": ["exec"], "protected": false, "expires": later,
                "remote": {"hosts": "listed", "kube_contexts": "none", "host_can": ["exec"],
                    "kube_can": [], "destination_can": [], "destinations": []}})
        })
        .collect();
    let mut app = app_with(stub().with("token.list", Value::Array(many)));
    page(&mut app, Page::Agents);
    let draw_now = |app: &App| {
        let mut scene = UiScene::default();
        draw(app, &mut scene, Page::Agents, AREA);
        scene
            .texts()
            .iter()
            .map(|t| t.text.clone())
            .collect::<Vec<_>>()
    };
    draw_now(&app);
    let down = winit::event::MouseScrollDelta::LineDelta(0.0, -1000.0);
    wheel(&mut app, Page::Agents, down);
    let shown = draw_now(&app);
    key(&mut app, Page::Agents, NamedKey::Enter);
    let asked = app.confirm.as_ref().map(|card| card.title.clone());
    (asked.unwrap_or_default(), shown)
}
