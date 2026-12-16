//! Tells the user when a newer release exists (issue #139). Seyal has no telemetry: the check is a
//! single plain GET of the public release document, only when the user asks or has turned the
//! automatic check on. The request carries no identifier, only a generic User-Agent. Nothing the
//! server sends is shown except a version that parsed as a calendar date, so a hostile or broken
//! response cannot put text on screen.

use std::fmt;
use std::io::Read as _;
use std::time::Duration;

use serde_json::{Value, json};

use super::{App, UserEvent};

/// The action name the palette runs. It is handled here in Term, because Core makes no network
/// calls; the reply is the same shape a Core action gives (`text`, `newer`, or `error`).
pub(super) const ACTION: &str = "update.latest";

/// Where the latest release is read from unless `update.release_source` says otherwise.
pub(super) const DEFAULT_SOURCE: &str =
    "https://api.github.com/repos/seyal-org/seyal/releases/latest";
/// The install command the notice points to: Homebrew stays the installer.
pub(super) const UPGRADE_COMMAND: &str = "brew upgrade --cask seyal";
/// The most of the answer that is read; the release document is a few kilobytes.
const BODY_LIMIT: u64 = 256 * 1024;
const TIMEOUT: Duration = Duration::from_secs(10);

/// A release version: the UTC calendar date of its tag (`vYYYY.MM.DD`). Dates order correctly.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct Version {
    year: u16,
    month: u8,
    day: u8,
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:04}.{:02}.{:02}", self.year, self.month, self.day)
    }
}

impl Version {
    /// `v2026.12.16` or `2026.12.16`; anything that is not a real calendar date is refused.
    pub(super) fn parse(text: &str) -> Option<Self> {
        let text = text.strip_prefix('v').unwrap_or(text);
        let mut parts = text.split('.');
        let (year, month, day) = (parts.next()?, parts.next()?, parts.next()?);
        if parts.next().is_some()
            || year.len() != 4
            || month.len() != 2
            || day.len() != 2
            || !text.bytes().all(|b| b.is_ascii_digit() || b == b'.')
        {
            return None;
        }
        let version = Self {
            year: year.parse().ok()?,
            month: month.parse().ok()?,
            day: day.parse().ok()?,
        };
        let days = match version.month {
            1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
            4 | 6 | 9 | 11 => 30,
            2 if version.year.is_multiple_of(4)
                && (!version.year.is_multiple_of(100) || version.year.is_multiple_of(400)) =>
            {
                29
            }
            2 => 28,
            _ => return None,
        };
        (version.day >= 1 && version.day <= days).then_some(version)
    }

    /// The release this binary was built as, from `SEYAL_RELEASE` at build time. A development
    /// build has none, and then no comparison is made.
    pub(super) fn running() -> Option<Self> {
        option_env!("SEYAL_RELEASE").and_then(Self::parse)
    }
}

/// Why a check gave no answer. Each is a short, bounded line for the user.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Error {
    /// No connection, a refused one, or a TLS failure.
    Network,
    Timeout,
    /// The server answered with a status other than success (rate limit, not found).
    Status(u16),
    TooLarge,
    /// The answer was not a release document with a valid date tag.
    Malformed,
    /// `update.release_source` is not an https address.
    BadSource,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Network => f.write_str("could not reach the release server"),
            Self::Timeout => f.write_str("the release server did not answer in time"),
            Self::Status(code) => write!(f, "the release server answered {code}"),
            Self::TooLarge => f.write_str("the release answer was too large"),
            Self::Malformed => f.write_str("the release answer was not understood"),
            Self::BadSource => f.write_str("update.release_source must be an https address"),
        }
    }
}

/// One GET that returns the body, so tests need no network.
pub(super) trait Fetch {
    fn get(&self, url: &str) -> Result<String, Error>;
}

/// The real client: bounded in time and size, no cookies, no identifiers beyond the User-Agent.
pub(super) struct Http;

impl Fetch for Http {
    fn get(&self, url: &str) -> Result<String, Error> {
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .timeout_global(Some(TIMEOUT))
            .http_status_as_error(false)
            .https_only(true)
            .build()
            .into();
        let mut response = agent
            .get(url)
            .header("User-Agent", "seyal-update-check")
            .header("Accept", "application/vnd.github+json")
            .call()
            .map_err(|error| match error {
                ureq::Error::Timeout(_) => Error::Timeout,
                _ => Error::Network,
            })?;
        let status = response.status().as_u16();
        if !(200..300).contains(&status) {
            return Err(Error::Status(status));
        }
        let mut body = String::new();
        response
            .body_mut()
            .as_reader()
            .take(BODY_LIMIT + 1)
            .read_to_string(&mut body)
            .map_err(|_| Error::Malformed)?;
        if body.len() as u64 > BODY_LIMIT {
            return Err(Error::TooLarge);
        }
        Ok(body)
    }
}

/// What a check found.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Notice {
    pub latest: Version,
    /// None for a development build, which knows no release of its own.
    pub running: Option<Version>,
}

impl Notice {
    /// A newer release exists. A build newer than the latest release, or one with no release
    /// version, is never told to upgrade.
    pub(super) fn newer(&self) -> bool {
        self.running.is_some_and(|running| self.latest > running)
    }

    /// The line to show: the upgrade offer, or that nothing newer exists.
    pub(super) fn text(&self) -> String {
        match self.running {
            Some(running) if self.latest > running => format!(
                "Seyal {} is available (you have {running}) · run: {UPGRADE_COMMAND}",
                self.latest
            ),
            Some(running) => format!("Seyal {running} is up to date"),
            None => format!(
                "The latest release is {} · this build has no release version",
                self.latest
            ),
        }
    }
}

/// Ask `source` for the latest release and compare it with `running`.
pub(super) fn check(
    fetch: &dyn Fetch,
    source: &str,
    running: Option<Version>,
) -> Result<Notice, Error> {
    if !source.starts_with("https://") {
        return Err(Error::BadSource);
    }
    let body = fetch.get(source)?;
    let document: Value = serde_json::from_str(&body).map_err(|_| Error::Malformed)?;
    let latest = document["tag_name"]
        .as_str()
        .and_then(Version::parse)
        .ok_or(Error::Malformed)?;
    Ok(Notice { latest, running })
}

/// The reply of a finished check, in the shape the window and `--ctl` read.
pub(super) fn reply(result: Result<Notice, Error>) -> Value {
    match result {
        Ok(notice) => json!({"newer": notice.newer(), "text": notice.text()}),
        Err(error) => {
            json!({"error": {"code": "update_check_failed", "message": error.to_string()}})
        }
    }
}

impl App {
    /// Starts a check off the UI thread; the answer arrives as `ActionComplete`.
    pub(super) fn start_update_check(&mut self) {
        let source = self.update_source();
        let Some(proxy) = self.proxy.clone() else {
            let value = reply(check(&Http, &source, Version::running()));
            self.after_action(ACTION, &value);
            return;
        };
        self.toast("Checking for updates…");
        let spawned = std::thread::Builder::new()
            .name("update-check".into())
            .spawn(move || {
                let value = reply(check(&Http, &source, Version::running()));
                let _ = proxy.send_event(UserEvent::ActionComplete(ACTION.to_owned(), value));
            });
        if spawned.is_err() {
            self.toast("Could not start the update check");
        }
    }

    /// `update.release_source`, or the documented default.
    fn update_source(&self) -> String {
        self.call("settings.get", json!({"key": "update.release_source"}))["value"]
            .as_str()
            .filter(|source| !source.is_empty())
            .unwrap_or(DEFAULT_SOURCE)
            .to_owned()
    }

    /// Shows a finished check: a newer release stays on the banner line, anything else is a toast.
    pub(super) fn update_checked(&mut self, value: &Value) {
        // A failed check proves nothing about an offer already shown, so it leaves it.
        if value["newer"] == true {
            self.update_notice = value["text"].as_str().map(str::to_owned);
        } else if value.get("error").is_none() {
            self.update_notice = None;
        }
        match (value["text"].as_str(), value["error"]["message"].as_str()) {
            (Some(text), _) => self.toast(text),
            (None, Some(message)) => self.toast(format!("Update check failed: {message}")),
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    struct Fake(Result<String, Error>, RefCell<Vec<String>>);

    impl Fake {
        fn answering(body: &str) -> Self {
            Self(Ok(body.to_owned()), RefCell::default())
        }
        fn failing(error: Error) -> Self {
            Self(Err(error), RefCell::default())
        }
    }

    impl Fetch for Fake {
        fn get(&self, url: &str) -> Result<String, Error> {
            self.1.borrow_mut().push(url.to_owned());
            match &self.0 {
                Ok(body) => Ok(body.clone()),
                Err(Error::Network) => Err(Error::Network),
                Err(Error::Timeout) => Err(Error::Timeout),
                Err(Error::Status(code)) => Err(Error::Status(*code)),
                Err(Error::TooLarge) => Err(Error::TooLarge),
                Err(Error::Malformed) => Err(Error::Malformed),
                Err(Error::BadSource) => Err(Error::BadSource),
            }
        }
    }

    fn v(text: &str) -> Version {
        Version::parse(text).expect("a valid version")
    }

    #[test]
    fn versions_parse_with_or_without_the_v_and_order_by_date() {
        assert_eq!(v("v2026.12.16"), v("2026.12.16"));
        assert!(v("2026.12.16") > v("2026.12.15"));
        assert!(v("2027.01.01") > v("2026.12.31"));
        assert!(v("2026.02.28") < v("2026.10.01"));
        assert_eq!(v("v2026.01.05").to_string(), "2026.01.05");
    }

    #[test]
    fn only_real_calendar_dates_are_versions() {
        for bad in [
            "",
            "v",
            "2026.12",
            "2026.12.16.1",
            "26.12.16",
            "2026.2.3",
            "2026.13.01",
            "2026.00.10",
            "2026.12.00",
            "2026.12.32",
            "2026.04.31",
            "2025.02.29",
            "latest",
            "v2026.12.16-rc1",
            "2026.12.1a",
            " 2026.12.16",
            "v v2026.12.16",
            "+026.12.16",
        ] {
            assert_eq!(Version::parse(bad), None, "{bad:?}");
        }
        assert!(Version::parse("2024.02.29").is_some(), "a leap day");
        assert!(
            Version::parse("2000.02.29").is_some(),
            "a 400-year leap day"
        );
        assert_eq!(Version::parse("2100.02.29"), None, "not a leap year");
    }

    #[test]
    fn a_newer_release_names_both_versions_and_the_brew_command() {
        let fake =
            Fake::answering(r#"{"tag_name":"v2026.12.20","html_url":"https://example.test"}"#);
        let notice = check(&fake, DEFAULT_SOURCE, Some(v("2026.12.16"))).unwrap();
        assert!(notice.newer());
        assert_eq!(
            notice.text(),
            "Seyal 2026.12.20 is available (you have 2026.12.16) · run: brew upgrade --cask seyal"
        );
        assert_eq!(*fake.1.borrow(), [DEFAULT_SOURCE]);
    }

    #[test]
    fn the_same_or_an_older_release_is_not_an_upgrade() {
        let fake = Fake::answering(r#"{"tag_name":"v2026.12.15"}"#);
        for running in ["2026.12.15", "2026.12.16"] {
            let notice = check(&fake, DEFAULT_SOURCE, Some(v(running))).unwrap();
            assert!(!notice.newer(), "{running}");
            assert_eq!(notice.text(), format!("Seyal {running} is up to date"));
        }
    }

    #[test]
    fn a_build_without_a_release_version_is_never_told_to_upgrade() {
        let fake = Fake::answering(r#"{"tag_name":"v2026.12.15"}"#);
        let notice = check(&fake, DEFAULT_SOURCE, None).unwrap();
        assert!(!notice.newer());
        assert!(notice.text().contains("no release version"));
    }

    #[test]
    fn the_request_failures_are_returned_not_swallowed() {
        for error in [
            Error::Network,
            Error::Timeout,
            Error::Status(403),
            Error::Status(429),
        ] {
            let expected = error.to_string();
            let fake = Fake::failing(error);
            let got = check(&fake, DEFAULT_SOURCE, None).unwrap_err();
            assert_eq!(got.to_string(), expected);
        }
    }

    #[test]
    fn a_malformed_answer_is_refused_and_never_shown() {
        for body in [
            "",
            "not json",
            "[]",
            "{}",
            r#"{"tag_name":7}"#,
            r#"{"tag_name":"nightly"}"#,
            r#"{"tag_name":"v2026.13.40"}"#,
            r#"{"tag_name":"v2026.12.16\u001b[2J"}"#,
        ] {
            let fake = Fake::answering(body);
            assert_eq!(
                check(&fake, DEFAULT_SOURCE, None).unwrap_err(),
                Error::Malformed,
                "{body:?}"
            );
        }
    }

    #[test]
    fn only_an_https_source_is_contacted() {
        let fake = Fake::answering(r#"{"tag_name":"v2026.12.16"}"#);
        for source in ["http://example.test/r", "file:///etc/hosts", "ftp://x", ""] {
            assert_eq!(check(&fake, source, None).unwrap_err(), Error::BadSource);
        }
        assert!(fake.1.borrow().is_empty(), "nothing was requested");
    }

    #[test]
    fn the_running_version_comes_from_the_build() {
        // CI and development builds set no SEYAL_RELEASE, so there is nothing to compare.
        assert_eq!(
            Version::running(),
            option_env!("SEYAL_RELEASE").and_then(Version::parse)
        );
    }
}
