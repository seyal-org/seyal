//! Themes in core (ACT-022, ACT-035): importing the colour files other terminals write, naming
//! and saving them, previewing and reverting, and choosing light or dark from the appearance a
//! client reports. A client draws; core decides what the colours are and checks them.

mod save_new;

use crate::sync::LockExt;
use std::{io::Read, path::PathBuf, sync::Arc};

use serde::Deserialize;
use serde_json::{Value, json};

use crate::{
    engine::api::{Rgb, Theme},
    runtime::{CallResult, Runtime, err, params},
    system_theme::colors::{Raw, equals_conf, hex},
};

const MAX_INPUT: usize = 64 * 1024;
const MAX_SAVED: usize = 32;

const NAMES: [&str; 8] = [
    "black", "red", "green", "yellow", "blue", "magenta", "cyan", "white",
];

fn color(raw: &mut Raw, what: &str, v: &str) -> Option<Rgb> {
    let c = hex(v);
    if c.is_none() {
        raw.unreadable
            .push(format!("{what}: {v:?} is not a #rrggbb colour"));
    }
    c
}

/// `name value` per line.
fn space_conf(t: &str) -> Raw {
    let mut r = Raw::default();
    for line in t
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
    {
        let Some((k, v)) = line.split_once(char::is_whitespace) else {
            continue;
        };
        let v = v.trim();
        match k {
            "foreground" => r.fg = color(&mut r, k, v),
            "background" => r.bg = color(&mut r, k, v),
            "cursor" => r.cursor = color(&mut r, k, v),
            _ => {
                if let Some(i) = k
                    .strip_prefix("color")
                    .and_then(|n| n.parse::<usize>().ok())
                    && i < 16
                {
                    r.ansi[i] = color(&mut r, k, v);
                }
            }
        }
    }
    r
}

/// Sections such as `[colors.normal]` with one named colour per line.
fn toml_sections(t: &str) -> Raw {
    let mut r = Raw::default();
    let mut section = String::new();
    for line in t
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
    {
        if let Some(s) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            section = s.trim().to_string();
            continue;
        }
        let Some((k, v)) = line.split_once('=') else {
            continue;
        };
        let (k, v) = (k.trim(), v.trim());
        match (section.as_str(), k) {
            ("colors.primary", "foreground") => r.fg = color(&mut r, k, v),
            ("colors.primary", "background") => r.bg = color(&mut r, k, v),
            ("colors.cursor", "cursor") => r.cursor = color(&mut r, k, v),
            ("colors.normal", name) => {
                if let Some(i) = NAMES.iter().position(|n| *n == name) {
                    r.ansi[i] = color(&mut r, name, v);
                }
            }
            ("colors.bright", name) => {
                if let Some(i) = NAMES.iter().position(|n| *n == name) {
                    r.ansi[8 + i] = color(&mut r, name, v);
                }
            }
            _ => {}
        }
    }
    r
}

/// `[colors]` with `ansi = [..8..]` and `brights = [..8..]`.
fn toml_lists(t: &str) -> Raw {
    let mut r = Raw::default();
    let mut in_colors = false;
    for line in t
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
    {
        if line.starts_with('[') {
            in_colors = line == "[colors]";
            continue;
        }
        if !in_colors {
            continue;
        }
        let Some((k, v)) = line.split_once('=') else {
            continue;
        };
        let (k, v) = (k.trim(), v.trim());
        match k {
            "foreground" => r.fg = color(&mut r, k, v),
            "background" => r.bg = color(&mut r, k, v),
            "cursor_bg" => r.cursor = color(&mut r, k, v),
            "ansi" | "brights" => {
                let base = if k == "ansi" { 0 } else { 8 };
                let items: Vec<&str> = v
                    .trim_start_matches('[')
                    .trim_end_matches(']')
                    .split(',')
                    .map(str::trim)
                    .filter(|x| !x.is_empty())
                    .collect();
                for (i, c) in items.iter().enumerate().take(8) {
                    r.ansi[base + i] = color(&mut r, k, c);
                }
                if items.len() != 8 {
                    r.unreadable
                        .push(format!("{k}: expected 8 colours, found {}", items.len()));
                }
            }
            _ => {}
        }
    }
    r
}

/// An XML property list with `Ansi N Color` dictionaries of 0..1 components.
#[allow(
    clippy::expect_used,
    reason = "the pattern is a literal, compiled by every plist test"
)]
fn plist(t: &str) -> Raw {
    let mut r = Raw::default();
    let dict =
        regex::Regex::new(r"(?s)<key>([^<]+)</key>\s*<dict>(.*?)</dict>").expect("static pattern");
    let comp = |body: &str, name: &str| -> Option<u8> {
        let re = regex::Regex::new(&format!(
            r"<key>{name} Component</key>\s*<real>([-0-9.eE]+)</real>"
        ))
        .ok()?;
        let f: f64 = re.captures(body)?.get(1)?.as_str().parse().ok()?;
        (0.0..=1.0).contains(&f).then(|| (f * 255.0).round() as u8)
    };
    for cap in dict.captures_iter(t) {
        let (key, body) = (&cap[1], &cap[2]);
        let rgb = match (comp(body, "Red"), comp(body, "Green"), comp(body, "Blue")) {
            (Some(a), Some(b), Some(c)) => Some(Rgb(a, b, c)),
            _ => {
                r.unreadable
                    .push(format!("{key}: components are missing or outside 0..1"));
                None
            }
        };
        match key {
            "Foreground Color" => r.fg = rgb,
            "Background Color" => r.bg = rgb,
            "Cursor Color" => r.cursor = rgb,
            k => {
                if let Some(i) = k
                    .strip_prefix("Ansi ")
                    .and_then(|s| s.strip_suffix(" Color"))
                    .and_then(|n| n.parse::<usize>().ok())
                    && i < 16
                {
                    r.ansi[i] = rgb;
                }
            }
        }
    }
    r
}

/// Names the format of a colour file.
pub fn detect(t: &str) -> Option<&'static str> {
    if t.trim_start().starts_with('{') {
        return Some("json");
    }
    if t.contains("<plist") {
        return Some("plist");
    }
    if t.contains("[colors.") {
        return Some("toml-sections");
    }
    if t.contains("[colors]") {
        return Some("toml-lists");
    }
    let has = |f: fn(&str) -> bool| t.lines().map(str::trim).any(f);
    if has(|l| l.starts_with("palette") && l.contains('='))
        || has(|l| l.starts_with("cursor-color"))
    {
        return Some("equals-conf");
    }
    if has(|l| l.starts_with("color") && l.split_whitespace().count() == 2 && !l.contains('='))
        || has(|l| {
            (l.starts_with("foreground ") || l.starts_with("background ")) && !l.contains('=')
        })
    {
        return Some("space-conf");
    }
    if has(|l| (l.starts_with("foreground") || l.starts_with("background")) && l.contains('=')) {
        return Some("equals-conf");
    }
    None
}

/// A theme read from a file: the theme, the format, warnings and the colour mapping.
type Imported = (Theme, &'static str, Vec<String>, Vec<Value>);

/// Reads `text` as `format` (or detects it) into a theme, naming what could not be read and
/// what was filled in.
pub fn import(text: &str, format: Option<&str>) -> Result<Imported, String> {
    if text.len() > MAX_INPUT {
        return Err("theme text exceeds 64 KiB".into());
    }
    let detected = detect(text);
    let fmt = match (format, detected) {
        (None | Some("auto"), Some(d)) => d,
        (None | Some("auto"), None) => return Err("the colour format was not recognised".into()),
        (Some(f), _) => [
            "json",
            "plist",
            "toml-sections",
            "toml-lists",
            "equals-conf",
            "space-conf",
        ]
        .into_iter()
        .find(|k| *k == f)
        .ok_or_else(|| format!("unknown format {f}"))?,
    };
    if fmt == "json" {
        let t: Theme =
            serde_json::from_str(text).map_err(|e| format!("invalid theme json: {e}"))?;
        return Ok((t, "json", Vec::new(), Vec::new()));
    }
    let raw = match fmt {
        "plist" => plist(text),
        "toml-sections" => toml_sections(text),
        "toml-lists" => toml_lists(text),
        "equals-conf" => {
            let mut raw = Raw::default();
            equals_conf(text, &mut raw);
            raw
        }
        _ => space_conf(text),
    };
    if !raw.has_colours() {
        return Err("no colours were found in this file".into());
    }
    let mut warnings = raw.unreadable.clone();
    let mut fill = Vec::new();
    if raw.fg.is_none() {
        fill.push("foreground".into());
    }
    if raw.bg.is_none() {
        fill.push("background".into());
    }
    if raw.cursor.is_none() {
        warnings.push("cursor: not set, uses the foreground".into());
    }
    for (i, colour) in raw.ansi.iter().enumerate() {
        if colour.is_none() {
            fill.push(format!("ansi {i}"));
        }
    }
    if !fill.is_empty() {
        warnings.push(format!(
            "not in the file, kept from the built-in dark theme: {}",
            fill.join(", ")
        ));
    }
    let theme = raw.overlay(Theme::seyal_dark());
    let mut mapping = vec![
        json!({"slot": "foreground", "rgb": theme.foreground}),
        json!({"slot": "background", "rgb": theme.background}),
    ];
    mapping.extend(
        theme
            .palette
            .indexed
            .iter()
            .map(|(index, rgb)| json!({"slot": format!("palette {index}"), "rgb": rgb})),
    );
    Ok((theme, fmt, warnings, mapping))
}

fn name_ok(n: &str) -> bool {
    !n.is_empty()
        && n.len() <= 40
        && n.chars()
            .all(|c| c.is_ascii_alphanumeric() || "_-".contains(c))
}

#[derive(Deserialize, Default)]
struct A {
    text: Option<String>,
    format: Option<String>,
    name: Option<String>,
    #[serde(default)]
    save: bool,
    #[serde(default)]
    create_if_absent: bool,
    #[serde(default)]
    config: bool,
    theme: Option<Value>,
    appearance: Option<String>,
}

impl Runtime {
    /// The colours a new terminal would start with now, to hold each pane of `terminals` against.
    /// A theme that cannot be read gives only its error code: the message can name a file.
    pub(crate) fn theme_diagnostics(&self) -> serde_json::Value {
        let mut out = serde_json::json!({"system_dark": crate::system_theme::system_is_dark()});
        match self.effective_choice(None) {
            Ok((theme, source)) => {
                out["source"] = serde_json::json!(source);
                let hex = |Rgb(r, g, b): Rgb| format!("#{r:02x}{g:02x}{b:02x}");
                out["background"] = serde_json::json!(theme.as_ref().map(|t| hex(t.background)));
                out["foreground"] = serde_json::json!(theme.as_ref().map(|t| hex(t.foreground)));
            }
            Err(error) => out["error"] = serde_json::json!(error.code),
        }
        out
    }

    fn themes_dir(&self) -> Option<PathBuf> {
        self.st.dir.as_ref().map(|d| d.join("themes"))
    }

    fn saved_themes(&self) -> Vec<String> {
        let Some(d) = self.themes_dir() else {
            return Vec::new();
        };
        let mut v: Vec<String> = std::fs::read_dir(d)
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|e| {
                e.file_name()
                    .to_str()?
                    .strip_suffix(".json")
                    .map(String::from)
            })
            .filter(|n| name_ok(n))
            .collect();
        v.sort();
        v
    }

    /// A theme by name: built-in or saved.
    fn theme_named(&self, name: &str) -> Result<Theme, crate::proto::ErrorBody> {
        match name {
            "dark" | "graphite" => Ok(Theme::seyal_dark()),
            "light" | "porcelain" => Ok(Theme::seyal_light()),
            "sand" => Ok(Theme::seyal_sand()),
            "aurora" => Ok(Theme::seyal_aurora()),
            n if name_ok(n) => {
                let d = self
                    .themes_dir()
                    .ok_or_else(|| err("not_found", format!("no theme {n}")))?;
                let b = std::fs::read(d.join(format!("{n}.json")))
                    .map_err(|_| err("not_found", format!("no theme {n}")))?;
                serde_json::from_slice(&b)
                    .map_err(|e| err("invalid_state", format!("saved theme {n} is invalid: {e}")))
            }
            _ => Err(err(
                "invalid_params",
                "theme names are 1..40 of [a-zA-Z0-9_-]",
            )),
        }
    }

    pub(crate) fn theme_call(self: &Arc<Self>, method: &str, p: Value) -> CallResult {
        let a: A = params(p)?;
        match method {
            "theme.import" => {
                let text = a
                    .text
                    .ok_or_else(|| err("invalid_params", "missing text"))?;
                let (theme, format, warnings, mapping) =
                    import(&text, a.format.as_deref()).map_err(|e| err("invalid_params", e))?;
                let mut saved = Value::Null;
                if a.save {
                    let name = a
                        .name
                        .ok_or_else(|| err("invalid_params", "saving needs a name"))?;
                    if !name_ok(&name)
                        || matches!(
                            name.as_str(),
                            "dark" | "light" | "graphite" | "porcelain" | "sand" | "aurora"
                        )
                    {
                        return Err(err(
                            "invalid_params",
                            "name is 1..40 of [a-zA-Z0-9_-] and not a built-in",
                        ));
                    }
                    let dir = self.themes_dir().ok_or_else(|| {
                        err("invalid_state", "this runtime has no state directory")
                    })?;
                    let path = dir.join(format!("{name}.json"));
                    let contents = serde_json::to_vec_pretty(&theme).unwrap_or_default();
                    if a.create_if_absent {
                        self.create_theme(&dir, &path, &name, &contents)?;
                    } else {
                        let existing = self.saved_themes();
                        if existing.len() >= MAX_SAVED && !existing.contains(&name) {
                            return Err(err("busy", format!("at most {MAX_SAVED} saved themes")));
                        }
                        std::fs::create_dir_all(&dir).map_err(|e| err("io", e.to_string()))?;
                        crate::private::write_durable(&path, &contents)
                            .map_err(|e| err("io", e.to_string()))?;
                    }
                    self.emit("theme.saved", json!({"name": name}));
                    saved = json!({"name": name, "path": path.to_string_lossy()});
                }
                Ok(
                    json!({"theme": theme, "format": format, "warnings": warnings, "mapping": mapping, "saved": saved}),
                )
            }
            "theme.list" => {
                let saved = self.saved_themes();
                Ok(
                    json!({"builtin": ["dark", "light", "sand", "aurora"], "saved": saved,
                    "preview": self.st.preview.locked().clone()}),
                )
            }
            "theme.preview" => {
                let theme: Theme = match (a.name, a.theme) {
                    (Some(n), None) => self.theme_named(&n)?,
                    (None, Some(t)) => serde_json::from_value(t)
                        .map_err(|e| err("invalid_params", format!("invalid theme: {e}")))?,
                    _ => return Err(err("invalid_params", "give name or theme")),
                };
                *self.st.preview.locked() = Some(json!(theme));
                // Clients draw the preview; nothing is saved until theme.apply.
                self.emit("theme.preview", json!({"theme": theme}));
                Ok(json!({"previewing": true, "theme": theme}))
            }
            "theme.revert" => {
                let was = self.st.preview.locked().take().is_some();
                if was {
                    self.emit("theme.reverted", json!({}));
                }
                Ok(json!({"reverted": was, "theme": self.effective_theme(None)?}))
            }
            "theme.apply" => {
                let name = a
                    .name
                    .ok_or_else(|| err("invalid_params", "missing name"))?;
                if a.config {
                    return self.apply_portable_theme(&name);
                }
                // An explicit request for an older name means what it meant then (`dark` pins
                // the dark colours); only a stored older value follows the app theme.
                let name = explicit_name(&name).to_owned();
                if !matches!(name.as_str(), "terminal_config" | "shell" | "app") {
                    self.theme_named(&name)?;
                }
                let (key, other, value) = if TERM_THEMES.contains(&name.as_str()) {
                    ("term.theme", "term.theme_file", name.clone())
                } else {
                    let d = self.themes_dir().unwrap_or_default();
                    (
                        "term.theme_file",
                        "term.theme",
                        d.join(format!("{name}.json"))
                            .to_string_lossy()
                            .into_owned(),
                    )
                };
                let before = self.theme_settings();
                self.call("settings.set", json!({"key": key, "value": value}))?;
                if key == "term.theme" {
                    self.call("settings.reset", json!({"key": other}))?;
                    // A choice of term.theme is one theme for every appearance.
                    if self.setting_str("term.theme_mode") != "fixed" {
                        self.call(
                            "settings.set",
                            json!({"key": "term.theme_mode", "value": "fixed"}),
                        )?;
                    }
                }
                self.end_preview(before == self.theme_settings());
                Ok(json!({"applied": name, "theme": self.effective_theme(None)?}))
            }
            "theme.resolve" => {
                let ap = match a.appearance.as_deref() {
                    Some("dark") => Some(true),
                    Some("light") => Some(false),
                    None => None,
                    _ => return Err(err("invalid_params", "appearance is dark or light")),
                };
                Ok({
                    let (theme, source) = self.effective_choice(ap)?;
                    // Anything but the app theme (or a preview) is an override a person or
                    // agent chose on purpose; clients say so beside the theme choice.
                    let deliberate = !matches!(source, "app" | "preview");
                    json!({"theme": theme, "source": source, "override": deliberate,
                        "mode": self.setting_str("term.theme_mode")})
                })
            }
            other => Err(err("unknown_method", format!("no action {other}"))),
        }
    }

    /// What `theme.apply` writes.
    fn theme_settings(&self) -> [String; 3] {
        ["term.theme", "term.theme_file", "term.theme_mode"].map(|k| self.setting_str(k))
    }

    /// Drops the preview. When applying changed no setting (`same`), nothing else tells the clients
    /// that the stored colours are back.
    fn end_preview(&self, same: bool) {
        let was = self.st.preview.locked().take().is_some();
        if was && same {
            self.emit("theme.reverted", json!({}));
        }
    }

    fn apply_portable_theme(&self, name: &str) -> CallResult {
        let name = explicit_name(name);
        if !TERM_THEMES.contains(&name) {
            return Err(err(
                "invalid_params",
                format!("a TOML terminal theme is one of {}", TERM_THEMES.join(", ")),
            ));
        }
        let _gate = crate::userconfig_edit::gate();
        crate::runtime::refuse_if_handed_off(&self.settings.locked().store.frozen)?;
        self.edit_toml(
            "term",
            &[
                ("theme", Some(toml_edit::value(name))),
                ("theme_file", None),
                ("theme_mode", Some(toml_edit::value("fixed"))),
            ],
        )?;
        let before = self.theme_settings();
        let seq = {
            let mut settings = self.settings.locked();
            crate::runtime::refuse_if_handed_off(&settings.store.frozen)?;
            settings.values.insert("term.theme".into(), json!(name));
            settings.values.remove("term.theme_file");
            settings
                .values
                .insert("term.theme_mode".into(), json!("fixed"));
            settings.save()
        };
        let same = before == self.theme_settings();
        self.end_preview(same);
        self.acknowledge_settings(seq)?;
        if !same {
            self.emit("settings.changed", json!({"key":"term.theme", "value":name, "scope":"client", "keys":["term.theme","term.theme_file","term.theme_mode"]}));
        }
        Ok(json!({"applied": name, "theme": self.effective_theme(None)?}))
    }

    /// The colours in force, or None when no palette of ours applies (`shell`).
    pub(crate) fn effective_theme(
        &self,
        dark: Option<bool>,
    ) -> Result<Theme, crate::proto::ErrorBody> {
        Ok(self
            .effective_choice(dark)?
            .0
            .unwrap_or_else(Theme::seyal_dark))
    }

    /// The colours a terminal has before a client sends its own (`None`: `term.theme` is `shell`,
    /// or the chosen theme cannot be read).
    pub(crate) fn start_theme(&self) -> Option<Theme> {
        self.effective_choice(None)
            .ok()
            .and_then(|(theme, _)| theme)
    }

    /// The colours in force and where they come from: the preview, (in auto mode) the saved theme
    /// for the reported appearance, an explicit theme file, else `term.theme`: a built-in, the
    /// theme followed from the user's terminal config or the system (`auto`), the window theme
    /// (`app`, the default) or none (`shell`).
    pub(crate) fn effective_choice(
        &self,
        dark: Option<bool>,
    ) -> Result<(Option<Theme>, &'static str), crate::proto::ErrorBody> {
        if let Some(v) = self.st.preview.locked().clone()
            && let Ok(t) = serde_json::from_value::<Theme>(v)
        {
            return Ok((Some(t), "preview"));
        }
        if self.setting_str("term.theme_mode") == "auto"
            && let Some(dark) = dark
        {
            let key = if dark {
                "term.theme_dark"
            } else {
                "term.theme_light"
            };
            // The default names (`light`, `dark`) are the older follow mode: the app theme now
            // follows the appearance by itself, so only another name is an override.
            let name = self.setting_str(key);
            if !follows_app(&name) {
                return Ok((Some(self.theme_named(&name)?), "saved"));
            }
        }
        let file = self.setting_str("term.theme_file");
        if !file.is_empty() {
            let file = std::fs::File::open(&file)
                .map_err(|e| err("not_found", format!("theme file: {e}")))?;
            let mut text = String::new();
            file.take(MAX_INPUT as u64 + 1)
                .read_to_string(&mut text)
                .map_err(|e| err("invalid_state", format!("theme file: {e}")))?;
            let (t, _, _, _) = import(&text, None)
                .map_err(|e| err("invalid_state", format!("theme file: {e}")))?;
            return Ok((Some(t), "file"));
        }
        match self.setting_str("term.theme").as_str() {
            "shell" => Ok((None, "shell")),
            name if follows_app(name) => {
                // The window theme chosen for the appearance in force: `ui.appearance` when it
                // is light or dark, else the one a client reports, else the system's.
                let dark = match self.setting_str("ui.appearance").as_str() {
                    "light" => false,
                    "dark" => true,
                    _ => dark.unwrap_or_else(crate::system_theme::system_is_dark),
                };
                let palette = self.setting_str(if dark {
                    "ui.dark_palette"
                } else {
                    "ui.light_palette"
                });
                Ok((Some(self.theme_named(&palette)?), "app"))
            }
            "terminal_config" => {
                let (t, source, _) = crate::system_theme::detect(dark);
                Ok((
                    Some(t),
                    match source {
                        crate::system_theme::Source::Config => "terminal-config",
                        crate::system_theme::Source::System => "system",
                    },
                ))
            }
            name => Ok((Some(self.theme_named(name)?), "setting")),
        }
    }
}

/// The values `term.theme` accepts on purpose (besides the older ones `follows_app` reads).
pub(crate) const TERM_THEMES: &[&str] = &[
    "app",
    "terminal_config",
    "shell",
    "porcelain",
    "sand",
    "graphite",
    "aurora",
];

/// Whether a stored `term.theme` (or follow-mode theme name) means "use the app theme": `app`,
/// and `auto`, `dark` and `light`. Older Settings windows wrote those three as a separate
/// terminal-colours choice; one theme now colours the whole app, so a file or store an older
/// window wrote follows it. An override on purpose uses a name from `TERM_THEMES`.
pub(crate) fn follows_app(name: &str) -> bool {
    matches!(name, "app" | "auto" | "dark" | "light")
}

/// What an explicit request (`theme.apply`) for an older name asks for today.
fn explicit_name(name: &str) -> &str {
    match name {
        "auto" => "terminal_config",
        "dark" => "graphite",
        "light" => "porcelain",
        other => other,
    }
}
