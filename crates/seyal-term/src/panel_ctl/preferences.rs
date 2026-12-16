use serde_json::{Value, json};

/// Discoverable aliases for the same typed settings used by every client.
pub(super) fn appearance_palette_entries(portable: bool) -> impl Iterator<Item = Value> {
    [
        (
            "Sidebar: Workspaces Only",
            "ui.sidebar_mode",
            json!("workspaces"),
        ),
        (
            "Sidebar: Workspaces and Tabs",
            "ui.sidebar_mode",
            json!("tabs"),
        ),
        (
            "Sidebar: Workspaces, Tabs and Panes",
            "ui.sidebar_mode",
            json!("panes"),
        ),
        ("Appearance: System", "ui.appearance", json!("system")),
        ("Appearance: Light", "ui.appearance", json!("light")),
        ("Appearance: Dark", "ui.appearance", json!("dark")),
        ("Palette: Light", "ui.light_palette", json!("light")),
        ("Palette: Sand", "ui.light_palette", json!("sand")),
        ("Palette: Graphite", "ui.dark_palette", json!("graphite")),
        ("Palette: Aurora", "ui.dark_palette", json!("aurora")),
        (
            "Terminal Theme: Follow System and Config",
            "term.theme",
            json!("auto"),
        ),
        ("Terminal Theme: Light", "term.theme", json!("light")),
        ("Terminal Theme: Dark", "term.theme", json!("dark")),
        (
            "Terminal Theme: Shell Defaults",
            "term.theme",
            json!("shell"),
        ),
        (
            "Pane Headers: Single Line",
            "ui.pane_header",
            json!("minimal"),
        ),
        (
            "Pane Headers: Two Lines",
            "ui.pane_header",
            json!("compact"),
        ),
        (
            "Pane Headers: Three Lines",
            "ui.pane_header",
            json!("detailed"),
        ),
        ("Show Pane Headers", "ui.show_pane_header", json!(true)),
        ("Hide Pane Headers", "ui.show_pane_header", json!(false)),
    ]
    .into_iter()
    .map(move |(name, key, value)| {
        json!({
            "name":name,
            "description": match key {
                "ui.appearance" | "ui.light_palette" | "ui.dark_palette" => {
                    format!("Settings · window theme · {key}")
                }
                _ => format!("Settings · {key}"),
            },
            "params":"{}",
            "run":{"action":"settings.set","params":appearance_setting_params(key, value, portable)}
        })
    })
}

pub(super) fn appearance_setting_params(key: &str, value: Value, portable: bool) -> Value {
    let mut params = json!({"key":key,"value":value});
    if portable {
        params["config"] = json!(true);
    }
    params
}
