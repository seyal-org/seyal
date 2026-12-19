//! Following the theme the user already chose (`term.theme = "terminal_config"`): the terminal config they
//! already use (its `theme = light:X,dark:Y`, its theme files and colour lines), else the
//! operating system's light or dark appearance. Reading is bounded and read-only; a missing or
//! unreadable file just means there is nothing to follow.

use std::path::{Path, PathBuf};

use crate::engine::api::Theme;

pub(crate) mod colors;
pub(crate) use colors::follow_config;

const MAX_FILE: u64 = 256 * 1024;

/// Where the colours came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    /// The terminal config's theme or colour lines.
    Config,
    /// Our own light or dark theme, chosen by the system appearance.
    System,
}

/// Font settings read from terminal config.
#[derive(Clone, Debug, Default)]
pub struct FontSettings {
    /// Every `font-family` line in order (the first is primary, the rest are fallbacks).
    pub families: Vec<String>,
    pub family: Option<String>,
    pub size: Option<f32>,
    pub adjust_cell_height: Option<f32>,
    pub font_thicken: Option<bool>,
}

fn home() -> Option<PathBuf> {
    std::env::var_os("HOME").map(PathBuf::from)
}

fn config_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Some(x) = std::env::var_os("XDG_CONFIG_HOME") {
        dirs.push(PathBuf::from(x).join("ghostty"));
    }
    if let Some(h) = home() {
        dirs.push(h.join(".config/ghostty"));
        dirs.push(h.join("Library/Application Support/com.mitchellh.ghostty"));
    }
    dirs
}

fn read_bounded(p: &Path) -> Option<String> {
    let meta = std::fs::metadata(p).ok()?;
    if !meta.is_file() || meta.len() > MAX_FILE {
        return None;
    }
    std::fs::read_to_string(p).ok()
}

fn read_config() -> Option<String> {
    config_dirs().into_iter().find_map(|d| {
        read_bounded(&d.join("config")).or_else(|| read_bounded(&d.join("config.ghostty")))
    })
}

fn read_theme(name: &str) -> Option<String> {
    if Path::new(name).is_absolute() {
        return read_bounded(Path::new(name));
    }
    // A name is a file name in a themes directory, never a path out of it.
    if name.is_empty() || name.contains(['/', '\\']) || name.starts_with('.') {
        return None;
    }
    let mut dirs: Vec<PathBuf> = config_dirs()
        .into_iter()
        .map(|d| d.join("themes"))
        .collect();
    if let Some(r) = std::env::var_os("GHOSTTY_RESOURCES_DIR") {
        dirs.push(PathBuf::from(r).join("themes"));
    }
    dirs.push("/Applications/Ghostty.app/Contents/Resources/ghostty/themes".into());
    dirs.push("/usr/share/ghostty/themes".into());
    dirs.iter().find_map(|d| read_bounded(&d.join(name)))
}

/// The last answer of the appearance probe. Asking the system means starting a process, which
/// must not happen with a runtime lock held (creating a session is done under the layout gate),
/// so session creation reads this value; the runtime refreshes it from its supervisor thread and
/// primes it at start.
static DARK: std::sync::Mutex<Option<bool>> = std::sync::Mutex::new(None);

/// Whether the system appearance is dark (macOS, then GNOME; dark when it cannot tell): the
/// answer of the last probe, probing only if there has been none yet.
pub fn system_is_dark() -> bool {
    let cached = *DARK.lock().unwrap_or_else(|e| e.into_inner());
    cached.unwrap_or_else(refresh_system_is_dark)
}

/// Asks the system now (starts a process) and remembers the answer.
pub fn refresh_system_is_dark() -> bool {
    let dark = probe_system_is_dark();
    *DARK.lock().unwrap_or_else(|e| e.into_inner()) = Some(dark);
    dark
}

fn probe_system_is_dark() -> bool {
    use std::time::Duration;
    // Bounded: a hung probe must not stall the supervisor thread that refreshes this.
    let timeout = Duration::from_secs(2);
    if cfg!(target_os = "macos") {
        // Light mode has no such key, and the command then fails.
        return crate::childenv::run_bounded(
            &["defaults", "read", "-g", "AppleInterfaceStyle"],
            None,
            timeout,
            4096,
        )
        .is_some_and(|r| !r.timed_out && r.out.trim() == "Dark");
    }
    crate::childenv::run_bounded(
        &[
            "gsettings",
            "get",
            "org.gnome.desktop.interface",
            "color-scheme",
        ],
        None,
        timeout,
        4096,
    )
    .map(|r| r.timed_out || r.out.contains("dark"))
    .unwrap_or(true)
}

fn pairs(text: &str) -> impl Iterator<Item = (&str, &str)> {
    text.lines().filter_map(|line| {
        let line = line.trim();
        if line.starts_with('#') {
            return None;
        }
        let (k, v) = line.split_once('=')?;
        Some((k.trim(), v.trim().trim_matches('"')))
    })
}

/// The user's terminal-config font settings, if a config exists.
pub fn ghostty_font_settings() -> FontSettings {
    read_config()
        .map(|c| read_font_settings(&c))
        .unwrap_or_default()
}

/// Extract font settings from config.
pub fn read_font_settings(config: &str) -> FontSettings {
    let mut settings = FontSettings {
        families: Vec::new(),
        family: None,
        size: None,
        adjust_cell_height: None,
        font_thicken: None,
    };
    for (k, v) in pairs(config) {
        match k {
            "font-family" => {
                // An empty value resets the list; repeated lines add fallbacks.
                let v = v.trim().trim_matches('"');
                if v.is_empty() {
                    settings.families.clear();
                } else {
                    settings.families.push(v.to_string());
                }
                settings.family = settings.families.first().cloned();
            }
            "font-size" => settings.size = v.parse().ok(),
            "adjust-cell-height" => settings.adjust_cell_height = v.parse().ok(),
            "font-thicken" => {
                settings.font_thicken = match v.to_lowercase().as_str() {
                    "true" | "yes" | "1" => Some(true),
                    "false" | "no" | "0" => Some(false),
                    _ => None,
                };
            }
            _ => {}
        }
    }
    settings
}

/// A terminal config, its named theme and its own colour lines, over our light or dark default.
/// `None` when the config sets no colours at all (nothing to follow).
pub fn resolve(
    config: &str,
    dark: bool,
    theme_file: &dyn Fn(&str) -> Option<String>,
) -> Option<Theme> {
    let base = if dark {
        Theme::seyal_dark()
    } else {
        Theme::seyal_light()
    };
    // The named theme first, so the config's own lines override it.
    let wanted = if dark { "dark" } else { "light" };
    let named = pairs(config)
        .filter(|(key, _)| *key == "theme")
        .last()
        .and_then(|(_, value)| {
            value
                .split(',')
                .find_map(|part| match part.split_once(':') {
                    Some((mode, name)) => (mode.trim() == wanted).then_some(name.trim()),
                    None => Some(part.trim()),
                })
        })
        .and_then(theme_file);
    follow_config(base, config, named.as_deref())
}

/// The theme to follow now. `dark` is the appearance a client reports; without one the system
/// is asked. The answer is reused for a couple of seconds, so starting many sessions does not
/// ask the system (a process) and read the config each time.
pub fn detect(dark: Option<bool>) -> (Theme, Source, bool) {
    use std::{
        sync::Mutex,
        time::{Duration, Instant},
    };
    type Cached = (Instant, Option<bool>, (Theme, Source, bool));
    static CACHE: Mutex<Option<Cached>> = Mutex::new(None);
    if let Ok(g) = CACHE.lock()
        && let Some((at, key, v)) = g.as_ref()
        && *key == dark
        && at.elapsed() < Duration::from_secs(2)
    {
        return v.clone();
    }
    let v = detect_now(dark);
    if let Ok(mut g) = CACHE.lock() {
        *g = Some((Instant::now(), dark, v.clone()));
    }
    v
}

fn detect_now(dark: Option<bool>) -> (Theme, Source, bool) {
    let dark = dark.unwrap_or_else(system_is_dark);
    if let Some(t) = read_config().and_then(|c| resolve(&c, dark, &read_theme)) {
        return (t, Source::Config, dark);
    }
    let t = if dark {
        Theme::seyal_dark()
    } else {
        Theme::seyal_light()
    };
    (t, Source::System, dark)
}

/// Font settings from the user's terminal config (Ghostty).
pub fn detect_fonts() -> FontSettings {
    read_config()
        .map(|c| read_font_settings(&c))
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::api::Rgb;

    #[test]
    fn a_named_light_theme_wins_and_config_lines_override_it() {
        let files = |n: &str| {
            (n == "Paper").then(|| {
                "background = #fafafa\nforeground = 222222\n\
                 palette = 4=#0000ff\npalette = 255=#223344\npalette-generate = true"
                    .to_owned()
            })
        };
        let cfg = "theme = light:Paper,dark:Night\nforeground = #111111\n\
                   palette = 0xff=#123456\ncursor-color = #c9c4ff";
        let t = resolve(cfg, false, &files).unwrap();
        assert_eq!(t.background, Rgb(0xfa, 0xfa, 0xfa));
        assert_eq!(t.foreground, Rgb(0x11, 0x11, 0x11));
        assert_eq!(t.ansi[4], Rgb(0, 0, 255));
        assert_eq!(t.palette.indexed[&255], Rgb(0x12, 0x34, 0x56));
        assert!(t.palette.generate);
        assert_eq!(t.cursor, Theme::seyal_dark().cursor);
        // The dark half names a theme that is not there: only the config's own line applies.
        let d = resolve(cfg, true, &files).unwrap();
        assert_eq!(d.background, Theme::seyal_dark().background);
        assert_eq!(d.foreground, Rgb(0x11, 0x11, 0x11));
    }

    #[test]
    fn nothing_to_follow_is_none_and_bad_names_are_refused() {
        assert_eq!(resolve("font-size = 14\n", false, &|_| None), None);
        assert_eq!(resolve("background = nothex\n", true, &|_| None), None);
        assert!(read_theme("../../etc/passwd").is_none());
        assert!(read_theme(".hidden").is_none());
    }
}
