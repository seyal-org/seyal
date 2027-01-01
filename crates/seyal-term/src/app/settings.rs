use super::appearance::NativeAppearance;
use super::hints::HINT_KEYS;
use super::panel_ctl::PANEL_KEYS;
use super::reread::what;
use super::*;

#[cfg(target_os = "macos")]
fn read_option_as_alt(backend: &Backend) -> backend::CallResult {
    backend.call("settings.get", json!({"key": "term.option_as_alt"}))
}

impl App {
    #[cfg(target_os = "macos")]
    pub(super) fn refresh_option_as_alt(&mut self) {
        let now = Instant::now();
        self.option_as_alt_retry = Some(now);
        self.poll_option_as_alt(now, false, read_option_as_alt);
        self.sync_option_as_alt();
    }

    #[cfg(target_os = "macos")]
    pub(super) fn sync_option_as_alt_setting(&mut self, restarted: bool) {
        self.poll_option_as_alt(Instant::now(), restarted, read_option_as_alt);
        self.sync_option_as_alt();
    }

    #[cfg(target_os = "macos")]
    fn poll_option_as_alt(
        &mut self,
        now: Instant,
        restarted: bool,
        read: impl FnOnce(&Backend) -> backend::CallResult,
    ) {
        if restarted {
            // A replacement service may predate the setting and the optional key parameter.
            self.option_as_alt = false;
            self.option_as_alt_retry = Some(now);
        }
        if self.option_as_alt_retry.is_none_or(|due| due > now) {
            return;
        }
        self.option_as_alt_retry = None;
        match read(&self.rt) {
            Ok(value) => {
                if let Some(enabled) = value["value"].as_bool() {
                    self.option_as_alt = enabled;
                }
            }
            Err(error) if super::reread::unanswered(&error.code) => {
                // The window's connection can be busy with another request. An idle window
                // retries on the normal event-loop deadline, without continuously polling.
                self.option_as_alt_retry = Some(now + Duration::from_secs(1));
            }
            Err(error) if error.code == "not_found" => self.option_as_alt = false,
            Err(_) => {}
        }
    }

    #[cfg(target_os = "macos")]
    pub(super) fn terminal_uses_option_as_alt(&mut self) -> bool {
        // A closing pop-up no longer takes keys, though it is still being drawn.
        let closing = matches!(self.popover_transition, Some((_, false)));
        self.option_as_alt
            && (closing || !self.surface_has_keys())
            // The comment box stays the typing target while a pop-up over it closes.
            && !self.composer_focused()
            && self.panels.focus.is_none()
            && !self.copy_mode
            && !self.window_mode
    }

    pub(super) fn option_as_alt_for_current_key(&self) -> bool {
        if !self.option_as_alt {
            return false;
        }
        #[cfg(target_os = "macos")]
        if let Some(window) = &self.window {
            use winit::platform::macos::{OptionAsAlt, WindowExtMacOS};
            return window.option_as_alt() == OptionAsAlt::Both;
        }
        // Test and snapshot input reaches the same routing without an OS window.
        true
    }

    #[cfg(target_os = "macos")]
    pub(super) fn sync_option_as_alt(&mut self) {
        use winit::platform::macos::{OptionAsAlt, WindowExtMacOS};

        let Some(window) = self.window.clone() else {
            return;
        };
        let mode = if self.terminal_uses_option_as_alt() {
            OptionAsAlt::Both
        } else {
            OptionAsAlt::None
        };
        if window.option_as_alt() != mode {
            window.set_option_as_alt(mode);
        }
    }
}

/// The settings `settings` reads itself, besides the panels' and the hints'.
const SETTING_KEYS: &[&str] = &[
    "ui.zoom_base_font",
    "ui.status_item",
    "ui.process_icons",
    "ui.toasts",
    "ui.font",
    "term.animations",
    "term.reduced_motion",
    "term.cursor_blink",
    "term.cursor_style",
    "term.focus_follows_pointer",
    "term.font_style",
    "term.font_ligatures",
    "term.line_height",
];

/// One complete reading of what `settings` applies.
struct SettingsRead {
    values: HashMap<&'static str, Value>,
    font: Value,
}

impl App {
    /// Applies the settings the window shows, all of them or none: if any read does not answer,
    /// what is applied stays and everything is read again shortly.
    pub(super) fn settings(&mut self) {
        // Without the `ui` section nothing changes until `theme_sync` asks again.
        let Some(ui) = self.read_ui_settings() else {
            return;
        };
        let Some(read) = self.read_settings() else {
            self.reread_failed(what::SETTINGS);
            // A window that has no cell size yet is still laid out, with the defaults.
            if self.cell == (1.0, 1.0)
                && let Some(window) = self.window.clone()
            {
                self.resize(window.inner_size(), window.scale_factor() as f32);
            }
            return;
        };
        self.reread_answered(what::SETTINGS | what::PANELS);
        if !self.theme_sync.settings_read {
            self.reread_failed(what::SETTINGS);
        }
        let value = |key: &str| read.values.get(key).unwrap_or(&Value::Null);
        #[cfg(target_os = "macos")]
        {
            self.refresh_option_as_alt();
            self.status_item = value("ui.status_item").as_bool().unwrap_or(true);
        }
        self.appearance = Appearance::from_settings(&ui);
        process_manifest::install(value("ui.process_icons").as_str().unwrap_or(""));
        // New markers or launchers can change every answer.
        self.tile_context = Default::default();
        self.retile_panels();
        self.apply_panel_settings(&read.values);
        self.apply_hint_settings(&read.values);
        let animations = value("term.animations").as_bool().unwrap_or(true);
        let reduced_motion = value("term.reduced_motion").as_bool().unwrap_or(false);
        // One answer for the font: your setting, else your terminal config (Ghostty), else defaults.
        let font = &read.font;
        let font_size = font["size"].as_f64().unwrap_or(14.0).clamp(6.0, 72.0) as f32;
        self.zoom_base = self.zoom_base_for(value("ui.zoom_base_font"), font_size);
        let cursor_blink = value("term.cursor_blink").as_bool().unwrap_or(true);
        let cursor_style = value("term.cursor_style")
            .as_str()
            .unwrap_or("block")
            .to_owned();
        self.animations = animations;
        self.reduced_motion = reduced_motion;
        self.focus_follows_pointer = value("term.focus_follows_pointer")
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
        let font_italic = *value("term.font_style") == "italic";
        let font_ligatures = value("term.font_ligatures").as_bool().unwrap_or(false);
        let line_height = value("term.line_height")
            .as_f64()
            .unwrap_or(100.0)
            .clamp(80.0, 200.0) as f32
            / 100.0;
        let ui_font = value("ui.font").as_str().unwrap_or("system").to_owned();
        let font_changed = self.ui_font != ui_font
            || self.font_size != font_size
            || self.font_family != font_family
            || self.font_fallback != font_fallback
            || self.font_italic != font_italic
            || self.font_ligatures != font_ligatures
            || self.line_height != line_height;
        self.font_size = font_size;
        self.font_family = font_family;
        self.ui_font = ui_font;
        self.font_fallback = font_fallback;
        self.font_italic = font_italic;
        self.font_ligatures = font_ligatures;
        self.line_height = line_height;

        // Core decides the colours. This window reports the operating system appearance.
        // Core applies a Light or Dark pin to the app theme; terminal colour overrides keep
        // following the operating system. The native window follows the pin.
        self.sync_native_appearance();
        // The cursor shape and blink reach every terminal with the theme (a program's own
        // DECSCUSR still wins while it is active).
        let cursor_style = match cursor_style.as_str() {
            "bar" => CursorStyle::Bar,
            "underline" => CursorStyle::Underline,
            _ => CursorStyle::Block,
        };
        let cursor_changed =
            self.cursor_style != cursor_style || self.cursor_blink_setting != cursor_blink;
        self.cursor_style = cursor_style;
        self.cursor_blink_setting = cursor_blink;
        self.cursor_visible = true;
        self.last_cursor_blink = Instant::now();
        self.resolve_terminal_theme(cursor_changed);
        self.toast_mode = super::notices::Mode::parse(value("ui.toasts").as_str());
        self.force_dirty = true;
        let zoom_changed = (self.device_scale * self.ui_zoom() - self.scale).abs() > 1e-4;
        if (font_changed || zoom_changed || self.cell == (1.0, 1.0))
            && let Some(window) = self.window.clone()
        {
            self.resize(window.inner_size(), window.scale_factor() as f32);
        }
    }
    /// Every read `settings` applies, or `None` unless all of them answered.
    fn read_settings(&self) -> Option<SettingsRead> {
        let keys: Vec<_> = [SETTING_KEYS, PANEL_KEYS, HINT_KEYS].concat();
        Some(SettingsRead {
            values: self.read_values(&keys)?,
            font: self.read_answer("font.resolve", json!({}))?,
        })
    }

    pub(super) fn chrome_colors(&self) -> ChromeColors {
        self.appearance.colors(self.os_dark, self.os_high_contrast)
    }

    /// Light or Dark pins the native window. System clears the pin so the window follows the
    /// operating system again, and remembers that appearance for the next pin.
    fn sync_native_appearance(&mut self) {
        let Some(window) = self.window.clone() else {
            return;
        };
        let follows = self.appearance.follows_system();
        // While System and the window is not pinned, its theme is the operating system.
        // A Light or Dark pin makes the window theme the pin, and on macOS it also stops
        // ThemeChanged, so the desktop is asked off the UI thread. Linux never reports a
        // live operating-system theme, so System asks the desktop there too.
        if os_theme_comes_from_window(follows, self.native_theme_applied, window.theme()) {
            if let Some(theme) = window.theme() {
                self.os_dark = theme == winit::window::Theme::Dark;
            }
        } else {
            self.poll_os_appearance();
        }
        let want = native_window_theme(self.appearance.native_appearance(), self.os_dark);
        // X11 treats `set_theme(None)` as Dark, so a first System launch leaves native
        // chrome alone there. After a pin, System applies the current OS side.
        let skip_untouched_system = follows
            && self.native_theme_applied.is_none()
            && !Appearance::system_resets_native_theme();
        if skip_untouched_system {
            return;
        }
        if self.native_theme_applied != Some(want) {
            window.set_theme(want);
            self.native_theme_applied = Some(want);
        }
        if want.is_none()
            && let Some(theme) = window.theme()
        {
            self.os_dark = theme == winit::window::Theme::Dark;
        }
    }

    /// Asks the desktop for its appearance when the window cannot report a live value.
    /// The probe runs off the UI thread and is bounded, so a hung child cannot stall input.
    pub(super) fn poll_os_appearance(&mut self) {
        if self.window.is_none() || self.os_probe_pending {
            return;
        }
        let follows = self.appearance.follows_system();
        let window_theme = self.window.as_ref().and_then(|window| window.theme());
        if os_theme_comes_from_window(follows, self.native_theme_applied, window_theme) {
            return;
        }
        if self
            .last_os_probe
            .is_some_and(|at| at.elapsed() < OS_APPEARANCE_POLL)
        {
            return;
        }
        let Some(proxy) = self.proxy.clone() else {
            return;
        };
        self.os_probe_pending = true;
        std::thread::spawn(move || {
            let dark = probe_os_dark();
            let _ = proxy.send_event(UserEvent::OsAppearance(dark));
        });
    }

    /// When the next desktop appearance poll should wake an idle window.
    pub(super) fn os_appearance_poll_due(&self) -> Option<Instant> {
        if self.window.is_none() || self.os_probe_pending {
            return None;
        }
        let follows = self.appearance.follows_system();
        let window_theme = self.window.as_ref().and_then(|window| window.theme());
        if os_theme_comes_from_window(follows, self.native_theme_applied, window_theme) {
            return None;
        }
        Some(
            self.last_os_probe
                .map(|at| at + OS_APPEARANCE_POLL)
                .unwrap_or_else(Instant::now),
        )
    }

    /// Applies a desktop appearance probe. A changed value reloads settings so terminal
    /// colour overrides keep following the operating system while appearance is pinned.
    pub(super) fn apply_os_appearance(&mut self, dark: Option<bool>) {
        self.os_probe_pending = false;
        self.last_os_probe = Some(Instant::now());
        let Some(dark) = dark else {
            return;
        };
        if self.os_dark == dark {
            return;
        }
        self.os_dark = dark;
        self.settings();
        if self.settings_sheet.is_some() {
            self.settings_reload();
        }
        self.force_dirty = true;
        self.sync();
    }

    /// What stays on the status line while it is true: a restarted service, a theme or config
    /// problem, a degraded runtime (most urgent first).
    pub(super) fn lasting_condition(&self) -> Option<&str> {
        self.restart_banner()
            .or(self.service_notice.as_deref())
            .or(self.theme_notice.as_deref())
            .or(self.config_notice.as_deref())
            .or_else(|| self.health.text())
    }

    /// Shows the first config problem on the status line (the rest are in `config check`), and
    /// clears it once the file is fixed. Reading the same problem again changes nothing.
    pub(super) fn config_note(&mut self) {
        let Some(issues) = self.read_answer("config.issues", json!({})) else {
            self.reread_failed(what::CONFIG);
            return;
        };
        self.reread_answered(what::CONFIG);
        let Some(list) = issues["issues"].as_array().filter(|l| !l.is_empty()) else {
            self.config_notice = None;
            self.force_dirty = true;
            return;
        };
        let (notice, spoken) = config_issue_text(&list[0], list.len());
        if self.config_notice.as_ref() != Some(&notice) {
            self.announce(spoken);
        }
        self.config_notice = Some(notice);
        self.force_dirty = true;
    }
    /// Most panes that animate at once. More panes in a signal state still show it, standing
    /// still, so the cost of motion does not grow with the number of panes.
    pub(super) const SIGNAL_MOTION_PANES: u8 = 4;

    /// `wanted` if this pane may animate in the frame being composed, else none. Marks the
    /// frame as animating so the event loop schedules frames while it lasts.
    pub(super) fn signal_motion(&self, signals: PaneSignals, wanted: Motion) -> Motion {
        if signals != PaneSignals::Full || !self.motion_allowed() || self.signal_budget.get() == 0 {
            return Motion::None;
        }
        self.signal_budget.set(self.signal_budget.get() - 1);
        self.signal_animating.set(true);
        wanted
    }

    /// Seconds on the looping clock the shader reads (period 20 s holds whole signal cycles).
    /// Zero while no frames are due (for example an unfocused window), so a redraw caused by
    /// something else does not make the light jump to a new phase.
    pub(super) fn signal_clock(&self) -> f32 {
        if self.signal_frames_due() {
            self.clock_epoch.elapsed().as_secs_f32() % 20.0
        } else {
            0.0
        }
    }

    /// Whether to keep drawing frames for signal motion: only for a visible, focused window.
    pub(super) fn signal_frames_due(&self) -> bool {
        self.signal_animating.get()
            && self.motion_allowed()
            && self.window_focused
            && !self.window_occluded
    }

    pub(super) fn motion_allowed(&self) -> bool {
        self.animations && !self.reduced_motion && !self.os_reduced_motion && !self.os_high_contrast
    }
}

/// How often Term asks the desktop while the window cannot report a live OS theme.
const OS_APPEARANCE_POLL: Duration = Duration::from_secs(2);
/// A hung desktop probe must not stall the worker that refreshes appearance.
const OS_PROBE_TIMEOUT: Duration = Duration::from_secs(2);
/// Desktop appearance answers are a short token; extra output is discarded.
const OS_PROBE_CAP: usize = 4096;

/// True when the window theme is a live report of the operating system.
fn os_theme_comes_from_window(
    follows_system: bool,
    native_theme_applied: Option<Option<winit::window::Theme>>,
    window_theme: Option<winit::window::Theme>,
) -> bool {
    follows_system
        && Appearance::system_resets_native_theme()
        && !matches!(native_theme_applied, Some(Some(_)))
        && window_theme.is_some()
}

/// Desktop appearance when the window cannot report it. `None` means the probe
/// could not tell, so the last known value stays.
fn probe_os_dark() -> Option<bool> {
    #[cfg(target_os = "macos")]
    {
        // Light mode has no such key, and the command then fails.
        run_bounded_command("defaults", &["read", "-g", "AppleInterfaceStyle"]).map(|output| {
            output.status.success() && String::from_utf8_lossy(&output.stdout).trim() == "Dark"
        })
    }
    #[cfg(target_os = "linux")]
    {
        run_bounded_command(
            "gsettings",
            &["get", "org.gnome.desktop.interface", "color-scheme"],
        )
        .filter(|output| output.status.success())
        .map(|output| String::from_utf8_lossy(&output.stdout).contains("dark"))
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    {
        None
    }
}

/// Runs a short desktop query and gives up after [`OS_PROBE_TIMEOUT`].
fn run_bounded_command(program: &str, args: &[&str]) -> Option<std::process::Output> {
    run_bounded_command_for(program, args, OS_PROBE_TIMEOUT)
}

fn run_bounded_command_for(
    program: &str,
    args: &[&str],
    timeout: Duration,
) -> Option<std::process::Output> {
    let mut child = std::process::Command::new(program)
        .args(args)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
        .ok()?;
    let stdout = child.stdout.take();
    let reader = std::thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(out) = stdout {
            let _ = std::io::Read::read_to_end(
                &mut std::io::Read::take(out, (OS_PROBE_CAP as u64) + 1),
                &mut buf,
            );
        }
        buf
    });
    let deadline = Instant::now() + timeout;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                let mut stdout = reader.join().unwrap_or_default();
                stdout.truncate(OS_PROBE_CAP);
                return Some(std::process::Output {
                    status,
                    stdout,
                    stderr: Vec::new(),
                });
            }
            Ok(None) if Instant::now() >= deadline => {
                let _ = child.kill();
                let _ = child.wait();
                let _ = reader.join();
                return None;
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(10)),
            Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                let _ = reader.join();
                return None;
            }
        }
    }
}

/// Map Appearance onto winit's window theme. macOS `None` restores the system
/// appearance. Other platforms never receive `None`: X11 writes Dark for that value.
fn native_window_theme(
    appearance: NativeAppearance,
    os_dark: bool,
) -> Option<winit::window::Theme> {
    match appearance {
        NativeAppearance::Light => Some(winit::window::Theme::Light),
        NativeAppearance::Dark => Some(winit::window::Theme::Dark),
        NativeAppearance::System if Appearance::system_resets_native_theme() => {
            let _ = os_dark;
            None
        }
        NativeAppearance::System => Some(if os_dark {
            winit::window::Theme::Dark
        } else {
            winit::window::Theme::Light
        }),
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

/// The status line for the first config issue, and the full text for the screen reader. The
/// field is named once; the list of allowed values is cut so the line reads whole.
pub(super) fn config_issue_text(first: &Value, count: usize) -> (String, String) {
    let field = first["field"].as_str().filter(|f| !f.is_empty());
    let full = first["message"].as_str().unwrap_or("");
    let short = full.split(" [").next().unwrap_or(full);
    // "x must be one of" without its list reads as cut off.
    let short = match short.strip_suffix(" must be one of") {
        Some(name) => format!("{name} is not an allowed value"),
        None => short.to_owned(),
    };
    let short = short.as_str();
    let said = match field {
        Some(f) if !short.starts_with(f) => format!("{f}: {short}"),
        _ => short.to_owned(),
    };
    // The banner is one line of about sixty characters.
    let said: String = if said.chars().count() > 56 {
        said.chars().take(55).chain(['\u{2026}']).collect()
    } else {
        said
    };
    let more = match count {
        1 => String::new(),
        n => format!(" (+{} more)", n - 1),
    };
    let line = first["line"]
        .as_u64()
        .map(|l| format!(" line {l}"))
        .unwrap_or_default();
    let spoken_full = match field {
        Some(f) if !full.starts_with(f) => format!("{f}: {full}"),
        _ => full.to_owned(),
    };
    (
        crate::app::text_safe::clean(&format!("Config issue,{line}: {said}{more}")),
        crate::app::text_safe::clean(&format!(
            "Config issue,{line}: {spoken_full}. Run seyal-term --ctl config check for all {count}."
        )),
    )
}

#[cfg(test)]
mod native_theme_tests {
    use super::*;
    use winit::window::Theme;

    #[test]
    fn native_window_theme_pins_light_and_dark_and_system_follows_the_platform() {
        assert_eq!(
            native_window_theme(NativeAppearance::Light, true),
            Some(Theme::Light)
        );
        assert_eq!(
            native_window_theme(NativeAppearance::Dark, false),
            Some(Theme::Dark)
        );
        if Appearance::system_resets_native_theme() {
            assert_eq!(native_window_theme(NativeAppearance::System, true), None);
            assert_eq!(native_window_theme(NativeAppearance::System, false), None);
        } else {
            assert_eq!(
                native_window_theme(NativeAppearance::System, true),
                Some(Theme::Dark)
            );
            assert_eq!(
                native_window_theme(NativeAppearance::System, false),
                Some(Theme::Light)
            );
        }
    }

    #[test]
    fn os_appearance_probe_reads_the_desktop_when_the_window_cannot() {
        if cfg!(target_os = "macos") {
            assert!(probe_os_dark().is_some());
        } else if !cfg!(target_os = "linux") {
            assert_eq!(probe_os_dark(), None);
        }
    }

    #[test]
    fn a_light_or_dark_pin_asks_the_desktop_because_the_window_theme_is_the_pin() {
        assert!(!os_theme_comes_from_window(
            false,
            Some(Some(Theme::Light)),
            Some(Theme::Light)
        ));
        assert!(!os_theme_comes_from_window(
            false,
            Some(Some(Theme::Dark)),
            Some(Theme::Dark)
        ));
        if Appearance::system_resets_native_theme() {
            assert!(os_theme_comes_from_window(true, None, Some(Theme::Dark)));
            assert!(os_theme_comes_from_window(
                true,
                Some(None),
                Some(Theme::Light)
            ));
            assert!(!os_theme_comes_from_window(
                true,
                Some(Some(Theme::Light)),
                Some(Theme::Light)
            ));
        } else {
            assert!(!os_theme_comes_from_window(true, None, None));
            assert!(!os_theme_comes_from_window(
                true,
                Some(Some(Theme::Dark)),
                Some(Theme::Dark)
            ));
        }
    }

    #[test]
    fn desktop_probe_gives_up_when_the_command_does_not_finish() {
        assert!(
            run_bounded_command_for("/bin/sleep", &["5"], Duration::from_millis(50)).is_none(),
            "a hung probe must return so appearance can keep the last known value"
        );
    }

    #[test]
    fn desktop_probe_caps_stdout() {
        let output = run_bounded_command_for(
            "/usr/bin/head",
            &["-c", "10000", "/dev/zero"],
            OS_PROBE_TIMEOUT,
        )
        .expect("head can write a bounded probe payload");
        assert!(
            output.stdout.len() <= OS_PROBE_CAP,
            "probe stdout is capped at {OS_PROBE_CAP} bytes, got {}",
            output.stdout.len()
        );
    }
}

#[cfg(all(test, target_os = "macos", feature = "embedded"))]
mod option_as_alt_tests {
    use super::*;

    #[test]
    fn option_as_alt_retries_after_a_busy_service_restart() {
        let mut app = App::with_runtime(None, Runtime::new());
        app.option_as_alt = true;
        let now = Instant::now();
        app.poll_option_as_alt(now, true, |_| {
            Err(seyal_protocol::ErrorBody::new("busy", "fixture busy"))
        });
        assert!(!app.option_as_alt);
        let retry = app.option_as_alt_retry.unwrap();
        assert!(retry > now);
        app.poll_option_as_alt(now, false, |_| panic!("retry ran before its deadline"));
        app.poll_option_as_alt(retry, false, |_| Ok(json!({"value": true})));
        assert!(app.option_as_alt);
        assert!(app.option_as_alt_retry.is_none());
        app.poll_option_as_alt(retry, true, |_| {
            Err(seyal_protocol::ErrorBody::new("not_found", "older service"))
        });
        assert!(!app.option_as_alt);
        assert!(app.option_as_alt_retry.is_none());
    }
}
