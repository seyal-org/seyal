//! Keeping every terminal in the colours Core chose.
//!
//! A call can fail for a moment: the service restarts, or another thread is using the window's
//! connection. That is no answer, so the settings and colours in force stay and the call is made
//! again soon; the panes must not fall back to a dark theme nobody chose (#667).

use super::*;

/// The first retry comes this long after a failure; the wait doubles up to `RETRY_MAX`.
const RETRY_FIRST: Duration = Duration::from_secs(1);
const RETRY_MAX: Duration = Duration::from_secs(32);
/// A failure this long after the last one starts again at `RETRY_FIRST`.
const RETRY_FORGET: Duration = Duration::from_secs(60);

#[derive(Default)]
pub(super) struct ThemeSync {
    /// The settings were read at least once, so there is something better than defaults to keep.
    pub(super) settings_read: bool,
    /// The last read of the settings got no answer.
    settings_stale: bool,
    /// The last `theme.resolve` gave no theme: the colours in force are the ones before it.
    unresolved: bool,
    /// Where Core said the colours come from.
    source: Option<String>,
    retry_at: Option<Instant>,
    failures: u32,
    last_failure: Option<Instant>,
}

impl ThemeSync {
    fn fail(&mut self, now: Instant) {
        if self
            .last_failure
            .is_some_and(|at| now.saturating_duration_since(at) > RETRY_FORGET)
        {
            self.failures = 0;
        }
        self.last_failure = Some(now);
        let wait = RETRY_FIRST * 2u32.pow(self.failures.min(5));
        self.failures = self.failures.saturating_add(1);
        let at = now + wait.min(RETRY_MAX);
        self.retry_at = Some(self.retry_at.map_or(at, |due| due.min(at)));
    }

    /// When an idle window has to wake for the next try.
    pub(super) fn due(&self) -> Option<Instant> {
        self.retry_at
    }
}

/// The service gave no answer, which says nothing about the settings themselves.
fn no_answer(error: &seyal_protocol::ErrorBody) -> bool {
    matches!(error.code.as_str(), "busy" | "unavailable")
}

impl App {
    /// The `ui` settings, or `None` when the service did not answer and the settings already in
    /// force are to be kept until the retry.
    pub(super) fn read_ui_settings(&mut self) -> Option<Value> {
        let result = self.rt.call("settings.list", json!({"section":"ui"}));
        if self.theme_sync.settings_read
            && let Err(error) = &result
            && no_answer(error)
        {
            self.theme_sync.settings_stale = true;
            self.theme_sync.fail(Instant::now());
            return None;
        }
        self.theme_sync.settings_read |= result.is_ok();
        self.theme_sync.settings_stale = false;
        Some(reply_value("settings.list", result))
    }

    /// Reads the terminal colours in force and gives them to every terminal shown if they (or
    /// the default cursor) changed. Without an answer the last colours stay.
    pub(super) fn resolve_terminal_theme(&mut self, cursor_changed: bool) {
        let appearance = if self.os_dark { "dark" } else { "light" };
        let resolved = self.call("theme.resolve", json!({"appearance": appearance}));
        let notice = resolved["error"]
            .as_str()
            .map(|error| format!("Theme: {}", crate::app::text_safe::clean(error)));
        // An idle window draws again when the banner appears or goes.
        self.force_dirty |= notice != self.theme_notice;
        self.theme_notice = notice;
        self.theme_sync.unresolved = resolved["error"].is_string();
        let (theme, shell_palette) = if self.theme_sync.unresolved {
            self.theme_sync.fail(Instant::now());
            (self.current_theme.clone(), self.shell_palette)
        } else {
            self.theme_sync.source = resolved["source"].as_str().map(str::to_owned);
            (
                serde_json::from_value::<Theme>(resolved["theme"].clone())
                    .unwrap_or_else(|_| Theme::seyal_dark()),
                resolved["source"] == "shell",
            )
        };
        if self.current_theme != theme || self.shell_palette != shell_palette || cursor_changed {
            self.current_theme = theme;
            self.shell_palette = shell_palette;
            self.themed_sessions.clear();
            let sessions: HashSet<_> = self.views.iter().map(|view| view.session.clone()).collect();
            for id in sessions {
                if self.set_session_theme(&id, (!shell_palette).then(|| self.current_theme.clone()))
                {
                    self.themed_sessions.insert(id);
                } else {
                    self.theme_sync.fail(Instant::now());
                }
            }
            self.force_dirty = true;
        }
    }

    /// A terminal did not get its colours: it is asked again soon, since an idle pane draws no
    /// frame by itself on which it would be.
    pub(super) fn session_theme_failed(&mut self, session: &str) {
        self.themed_sessions.remove(session);
        if self.views.iter().any(|view| view.session == session) {
            self.theme_sync.fail(Instant::now());
        }
    }

    /// Makes the call that failed again once its time has come.
    pub(super) fn theme_sync_tick(&mut self, now: Instant) {
        if self.theme_sync.retry_at.is_none_or(|due| due > now) {
            return;
        }
        self.theme_sync.retry_at = None;
        if self.theme_sync.settings_stale {
            self.settings();
        } else if self.theme_sync.unresolved {
            self.resolve_terminal_theme(false);
        }
        // The next frame gives the theme to every pane that has not got it.
        self.force_dirty |= self
            .views
            .iter()
            .any(|view| !self.themed_sessions.contains(&view.session));
    }

    /// The colours this window gives its terminals, for diagnostics.
    #[cfg(feature = "embedded")]
    pub(super) fn theme_report(&self) -> Value {
        let hex = |c: seyal_protocol::screen::Rgb| format!("#{:02x}{:02x}{:02x}", c.0, c.1, c.2);
        json!({
            "background": hex(self.current_theme.background),
            "foreground": hex(self.current_theme.foreground),
            "source": self.theme_sync.source,
            "system_dark": self.os_dark,
            "app_dark": self.appearance.resolved_dark(self.os_dark),
            "unresolved": self.theme_sync.unresolved || self.theme_sync.settings_stale,
        })
    }
}
