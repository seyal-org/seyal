use super::*;

impl App {
    pub(super) fn settings(&mut self) {
        self.appearance =
            Appearance::from_settings(&self.call("settings.list", json!({"section":"ui"})));
        self.read_panel_settings();
        let animations = self.call("settings.get", json!({"key":"term.animations"}))["value"]
            .as_bool()
            .unwrap_or(true);
        let reduced_motion =
            self.call("settings.get", json!({"key":"term.reduced_motion"}))["value"]
                .as_bool()
                .unwrap_or(false);
        // One answer for the font: your setting, else your terminal config (Ghostty), else defaults.
        let font = self.call("font.resolve", json!({}));
        let font_size = font["size"].as_f64().unwrap_or(14.0).clamp(6.0, 72.0) as f32;
        let cursor_blink = self.call("settings.get", json!({"key":"term.cursor_blink"}))["value"]
            .as_bool()
            .unwrap_or(true);
        let cursor_style = self.call("settings.get", json!({"key":"term.cursor_style"}))["value"]
            .as_str()
            .unwrap_or("block")
            .to_owned();
        self.animations = animations;
        self.reduced_motion = reduced_motion;
        self.focus_follows_pointer = self
            .call("settings.get", json!({"key":"term.focus_follows_pointer"}))["value"]
            .as_bool()
            .unwrap_or(false);
        let join = |v: &Value| {
            v.as_array()
                .map(|a| {
                    a.iter()
                        .filter_map(Value::as_str)
                        .collect::<Vec<_>>()
                        .join(",")
                })
                .unwrap_or_default()
        };
        let font_family = {
            let f = join(&font["families"]);
            if f.is_empty() {
                "monospace".to_owned()
            } else {
                f
            }
        };
        let font_fallback = join(&font["fallbacks"]);
        let font_italic =
            self.call("settings.get", json!({"key":"term.font_style"}))["value"] == "italic";
        let font_ligatures =
            self.call("settings.get", json!({"key":"term.font_ligatures"}))["value"]
                .as_bool()
                .unwrap_or(false);
        let line_height = self.call("settings.get", json!({"key":"term.line_height"}))["value"]
            .as_f64()
            .unwrap_or(100.0)
            .clamp(80.0, 200.0) as f32
            / 100.0;
        let font_changed = self.font_size != font_size
            || self.font_family != font_family
            || self.font_fallback != font_fallback
            || self.font_italic != font_italic
            || self.font_ligatures != font_ligatures
            || self.line_height != line_height;
        self.font_size = font_size;
        self.font_family = font_family;
        self.font_fallback = font_fallback;
        self.font_italic = font_italic;
        self.font_ligatures = font_ligatures;
        self.line_height = line_height;

        // Core decides the colours (the chosen theme, or what the terminal config or system
        // appearance says for `auto`); this window only reports which appearance it is in.
        let appearance = self
            .window
            .as_ref()
            .and_then(|w| w.theme())
            .map(|t| match t {
                winit::window::Theme::Dark => "dark",
                winit::window::Theme::Light => "light",
            });
        if let Some(appearance) = appearance {
            self.os_dark = appearance == "dark";
        }
        let resolved = self.call("theme.resolve", json!({"appearance": appearance}));
        if let Some(error) = resolved["error"].as_str() {
            self.result = Some((format!("Theme: {error}"), Instant::now()));
        }
        let shell_palette = resolved["source"] == "shell";
        let theme = serde_json::from_value::<Theme>(resolved["theme"].clone())
            .unwrap_or_else(|_| Theme::seyal_dark());
        if self.current_theme != theme || self.shell_palette != shell_palette {
            let sessions_theme = (!shell_palette).then_some(theme);
            self.current_theme = theme;
            self.shell_palette = shell_palette;
            self.themed_sessions.clear();
            let sessions: HashSet<_> = self.views.iter().map(|view| view.session.clone()).collect();
            for id in sessions {
                if self.set_session_theme(&id, sessions_theme) {
                    self.themed_sessions.insert(id);
                }
            }
        }
        self.force_dirty = true;
        self.cursor_blink_setting = cursor_blink;
        self.cursor_visible = true;
        self.last_cursor_blink = Instant::now();
        self.cursor_style = match cursor_style.as_str() {
            "bar" => CursorStyle::Bar,
            "underline" => CursorStyle::Underline,
            _ => CursorStyle::Block,
        };
        if (font_changed || self.cell == (1.0, 1.0))
            && let Some(window) = self.window.clone()
        {
            self.resize(window.inner_size(), window.scale_factor() as f32);
        }
    }
    pub(super) fn chrome_colors(&self) -> ChromeColors {
        self.appearance.colors(self.os_dark, self.os_high_contrast)
    }

    /// Shows the first config problem (a "config issue" note); the rest are in `config check`.
    pub(super) fn config_note(&mut self) {
        let issues = self.call("config.issues", json!({}));
        let Some(list) = issues["issues"].as_array().filter(|l| !l.is_empty()) else {
            return;
        };
        let first = &list[0];
        let field = first["field"].as_str().filter(|f| !f.is_empty());
        let more = match list.len() {
            1 => String::new(),
            n => format!(" (+{} more: seyal-term --ctl config check)", n - 1),
        };
        self.result = Some((
            format!(
                "Config issue, line {}: {}{}{more}",
                first["line"],
                field.map(|f| format!("{f}: ")).unwrap_or_default(),
                first["message"].as_str().unwrap_or("")
            ),
            Instant::now(),
        ));
    }
    pub(super) fn motion_allowed(&self) -> bool {
        self.animations && !self.reduced_motion && !self.os_reduced_motion && !self.os_high_contrast
    }
}

pub(super) fn os_reduce_motion() -> bool {
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("defaults")
            .args(["read", "-g", "AppleReduceMotion"])
            .output()
            .ok()
            .is_some_and(|output| {
                output.status.success() && String::from_utf8_lossy(&output.stdout).trim() == "1"
            })
    }
    #[cfg(target_os = "linux")]
    {
        std::process::Command::new("gsettings")
            .args(["get", "org.gnome.desktop.interface", "enable-animations"])
            .output()
            .ok()
            .is_some_and(|output| {
                output.status.success() && String::from_utf8_lossy(&output.stdout).trim() == "false"
            })
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    {
        false
    }
}
pub(super) fn os_increase_contrast() -> bool {
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("defaults")
            .args(["read", "-g", "AppleIncreaseContrast"])
            .output()
            .ok()
            .is_some_and(|output| {
                output.status.success() && String::from_utf8_lossy(&output.stdout).trim() == "1"
            })
    }
    #[cfg(not(target_os = "macos"))]
    {
        false
    }
}
