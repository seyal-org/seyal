//! Themes in core (ACT-022, ACT-035): importing the colour files other terminals write, naming
//! and saving them, previewing and reverting, and choosing light or dark from the appearance a
//! client reports. A client draws; core decides what the colours are and checks them.

use crate::sync::LockExt;
use std::{collections::BTreeMap, io::Read, path::PathBuf, sync::Arc};

use serde::Deserialize;
use serde_json::{Value, json};

use crate::{
    engine::{
        api::{Rgb, Theme},
        vt,
    },
    runtime::{CallResult, Runtime, err, params},
};

const MAX_INPUT: usize = 64 * 1024;
const MAX_SAVED: usize = 32;

fn hex(v: &str) -> Option<Rgb> {
    let v = v.trim().trim_matches(['"', '\'']);
    let v = v
        .strip_prefix('#')
        .or_else(|| v.strip_prefix("0x"))
        .unwrap_or(v);
    if !v.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    let n = |s: &str| u8::from_str_radix(s, 16).ok();
    match v.len() {
        6 => Some(Rgb(n(&v[0..2])?, n(&v[2..4])?, n(&v[4..6])?)),
        3 => {
            let d = |i: usize| n(&format!("{0}{0}", &v[i..i + 1]));
            Some(Rgb(d(0)?, d(1)?, d(2)?))
        }
        _ => None,
    }
}

const NAMES: [&str; 8] = [
    "black", "red", "green", "yellow", "blue", "magenta", "cyan", "white",
];

/// Colours read from a file before gaps are filled.
#[derive(Default)]
struct Raw {
    fg: Option<Rgb>,
    bg: Option<Rgb>,
    cursor: Option<Rgb>,
    ansi: [Option<Rgb>; 16],
    indexed: BTreeMap<u8, Rgb>,
    generate: Option<bool>,
    harmonious: Option<bool>,
    unreadable: Vec<String>,
}

impl Raw {
    fn has_colours(&self) -> bool {
        self.fg.is_some()
            || self.bg.is_some()
            || self.cursor.is_some()
            || self.ansi.iter().any(Option::is_some)
            || !self.indexed.is_empty()
            || self.generate == Some(true)
    }

    fn overlay(self, mut theme: Theme) -> Theme {
        theme.foreground = self.fg.unwrap_or(theme.foreground);
        theme.background = self.bg.unwrap_or(theme.background);
        theme.cursor = self.cursor.unwrap_or(theme.foreground);
        for (value, slot) in self.ansi.into_iter().zip(&mut theme.ansi) {
            if let Some(value) = value {
                *slot = value;
            }
        }
        theme.accent = theme.ansi[4];
        theme.palette.indexed.extend(self.indexed);
        if let Some(value) = self.generate {
            theme.palette.generate = value;
        }
        if let Some(value) = self.harmonious {
            theme.palette.harmonious = value;
        }
        theme
    }
}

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

/// Apply a layer of `name = value` colour configuration.
fn equals_conf(t: &str, r: &mut Raw) {
    for line in t
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
    {
        let Some((k, v)) = line.split_once('=') else {
            continue;
        };
        let (k, v) = (k.trim(), v.trim().trim_matches('"'));
        match k {
            "foreground" | "background" | "cursor-color" => {
                let value = if v.is_empty() {
                    None
                } else if let Some(value) = vt::parse_color(v).or_else(|| hex(v)) {
                    Some(value)
                } else {
                    r.unreadable
                        .push(format!("{k}: {v:?} is not an RGB colour"));
                    continue;
                };
                match k {
                    "foreground" => r.fg = value,
                    "background" => r.bg = value,
                    _ => r.cursor = value,
                }
            }
            "palette" if v.is_empty() => {
                r.ansi.fill(None);
                r.indexed.clear();
            }
            "palette" => {
                let entry = vt::parse_palette_entry(v).or_else(|| {
                    let (index, rgb) = v.split_once('=')?;
                    Some((index.trim().parse().ok()?, hex(rgb)?))
                });
                match entry {
                    Some((i @ 0..=15, rgb)) => r.ansi[usize::from(i)] = Some(rgb),
                    Some((i, rgb)) => {
                        r.indexed.insert(i, rgb);
                    }
                    None => r.unreadable.push(format!(
                        "palette: {v:?} must be an index from 0 to 255 and an RGB colour"
                    )),
                }
            }
            "palette-generate" | "palette-harmonious" => {
                let value = match v {
                    "true" => true,
                    "false" | "" => false,
                    _ => {
                        r.unreadable.push(format!("{k}: expected true or false"));
                        continue;
                    }
                };
                if k == "palette-generate" {
                    r.generate = Some(value);
                } else {
                    r.harmonious = Some(value);
                }
            }
            _ => {}
        }
    }
}

/// Terminal-config colour layers from lowest to highest priority.
pub(crate) fn follow_config(base: Theme, config: &str, named: Option<&str>) -> Option<Theme> {
    let mut raw = Raw::default();
    if let Some(named) = named {
        equals_conf(named, &mut raw);
    }
    equals_conf(config, &mut raw);
    raw.has_colours().then(|| raw.overlay(base))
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
    theme: Option<Value>,
    appearance: Option<String>,
}

impl Runtime {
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
            "dark" => Ok(Theme::seyal_dark()),
            "light" => Ok(Theme::seyal_light()),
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
                    if !name_ok(&name) || matches!(name.as_str(), "dark" | "light") {
                        return Err(err(
                            "invalid_params",
                            "name is 1..40 of [a-zA-Z0-9_-] and not a built-in",
                        ));
                    }
                    let dir = self.themes_dir().ok_or_else(|| {
                        err("invalid_state", "this runtime has no state directory")
                    })?;
                    let existing = self.saved_themes();
                    if existing.len() >= MAX_SAVED && !existing.contains(&name) {
                        return Err(err("busy", format!("at most {MAX_SAVED} saved themes")));
                    }
                    std::fs::create_dir_all(&dir).map_err(|e| err("io", e.to_string()))?;
                    let path = dir.join(format!("{name}.json"));
                    crate::private::write_durable(
                        &path,
                        &serde_json::to_vec_pretty(&theme).unwrap_or_default(),
                    )
                    .map_err(|e| err("io", e.to_string()))?;
                    self.emit("theme.saved", json!({"name": name}));
                    saved = json!({"name": name, "path": path.to_string_lossy()});
                }
                Ok(
                    json!({"theme": theme, "format": format, "warnings": warnings, "mapping": mapping, "saved": saved}),
                )
            }
            "theme.list" => {
                let saved = self.saved_themes();
                Ok(json!({"builtin": ["dark", "light"], "saved": saved,
                    "preview": self.st.preview.locked().clone()}))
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
                if !matches!(name.as_str(), "auto" | "shell") {
                    self.theme_named(&name)?;
                }
                let (key, other, value) =
                    if matches!(name.as_str(), "auto" | "dark" | "light" | "shell") {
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
                self.call("settings.set", json!({"key": key, "value": value}))?;
                if key == "term.theme" {
                    self.call("settings.reset", json!({"key": other}))?;
                }
                *self.st.preview.locked() = None;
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
                    json!({"theme": theme, "source": source, "mode": self.setting_str("term.theme_mode")})
                })
            }
            other => Err(err("unknown_method", format!("no action {other}"))),
        }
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

    /// The colours in force and where they come from: the preview, (in auto mode) the saved theme
    /// for the reported appearance, an explicit theme file, else `term.theme`: a built-in, the
    /// theme followed from the user's terminal config or the system (`auto`), or none (`shell`).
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
            return Ok((Some(self.theme_named(&self.setting_str(key))?), "saved"));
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
            "auto" => {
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
