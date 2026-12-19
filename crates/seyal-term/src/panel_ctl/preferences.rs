use serde_json::{Value, json};

/// Discoverable aliases for the same typed settings used by every client.
pub(super) fn appearance_palette_entries(
    portable_settings: bool,
    portable_themes: bool,
) -> impl Iterator<Item = Value> {
    [
        ("Sidebar: Tabs Only", "ui.sidebar_mode", json!("tabs")),
        (
            "Sidebar: Tabs and Panes",
            "ui.sidebar_mode",
            json!("panes"),
        ),
        (
            "Sidebar: Workspaces and Tabs",
            "ui.sidebar_mode",
            json!("workspaces"),
        ),
        ("Tabs: In the Sidebar", "ui.tabs", json!("sidebar")),
        ("Tabs: In the Title Bar", "ui.tabs", json!("titlebar")),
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
        ("Pane Signals: Quiet", "ui.pane_signals", json!("quiet")),
        ("Pane Signals: Full", "ui.pane_signals", json!("full")),
        ("Pane Signals: Classic", "ui.pane_signals", json!("classic")),
    ]
    .into_iter()
    .map(move |(name, key, value)| {
        let run = if key == "term.theme" {
            let mut params = json!({"name":value});
            if portable_themes {
                params["config"] = json!(true);
            }
            json!({"action":"theme.apply","params":params})
        } else {
            json!({"action":"settings.set","params":appearance_setting_params(key, value, portable_settings)})
        };
        json!({
            "name":name,
            "description": match key {
                "ui.appearance" | "ui.light_palette" | "ui.dark_palette" => {
                    format!("Settings · window theme · {key}")
                }
                _ => format!("Settings · {key}"),
            },
            "params":"{}",
            "run":run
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
