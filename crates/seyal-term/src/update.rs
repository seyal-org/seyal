//! Tells the user when a newer release exists (issue #139). Seyal has no telemetry: the check is a
//! single plain GET of the public release document, only when the user asks or has turned the
//! automatic check on. The request carries no identifier, only a generic User-Agent. Nothing the
//! server sends is shown except a version that parsed as a supported release version, so a hostile or broken
//! response cannot put text on screen.

use std::fmt;
use std::io::Read as _;
use std::time::Duration;

use serde_json::{Value, json};

use super::{App, UserEvent};

/// The action name the palette runs. It is handled here in Term, because Core has no
/// release check of its own (its one download is `agent.manifest_load` with a url). The reply is
/// the same shape a Core action gives (`text`, `newer`, or `error`).
pub(super) const ACTION: &str = "update.latest";

/// Where the latest release is read from unless `update.release_source` says otherwise.
pub(super) const DEFAULT_SOURCE: &str =
    "https://api.github.com/repos/seyal-org/seyal/releases/latest";
/// The most of the answer that is read; the release document is a few kilobytes.
const BODY_LIMIT: u64 = 256 * 1024;
const TIMEOUT: Duration = Duration::from_secs(10);

/// A release version: alpha calendar dates and beta/stable SemVer releases.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Version {
    Date { year: u16, month: u8, day: u8 },
    SemVer(semver::Version),
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Date { year, month, day } => write!(f, "{year:04}.{month:02}.{day:02}"),
            Self::SemVer(version) => write!(f, "{version}"),
        }
    }
}

impl Version {
    /// Accept alpha date tags, stable SemVer tags and beta.N prereleases.
    pub(super) fn parse(text: &str) -> Option<Self> {
        let text = text.strip_prefix('v').unwrap_or(text);
        let mut parts = text.split('.');
        let (year, month, day) = (parts.next()?, parts.next()?, parts.next()?);
        if parts.next().is_none()
            && year.len() == 4
            && month.len() == 2
            && day.len() == 2
            && text.bytes().all(|b| b.is_ascii_digit() || b == b'.')
        {
            let version = Self::Date {
                year: year.parse().ok()?,
                month: month.parse().ok()?,
                day: day.parse().ok()?,
            };
            let Self::Date { year, month, day } = version else {
                unreachable!()
            };
            let days = match month {
                1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
                4 | 6 | 9 | 11 => 30,
                2 if year.is_multiple_of(4)
                    && (!year.is_multiple_of(100) || year.is_multiple_of(400)) =>
                {
                    29
                }
                2 => 28,
                _ => return None,
            };
            return (day >= 1 && day <= days).then_some(Self::Date { year, month, day });
        }

        let version = semver::Version::parse(text).ok()?;
        if !version.build.is_empty()
            || (!version.pre.is_empty()
                && !version
                    .pre
                    .as_str()
                    .strip_prefix("beta.")
                    .is_some_and(|number| {
                        !number.is_empty()
                            && number.bytes().all(|byte| byte.is_ascii_digit())
                            && (number == "0" || !number.starts_with('0'))
                    }))
        {
            return None;
        }
        Some(Self::SemVer(version))
    }

    /// The UTC calendar date of a Unix time (days since 1970-01-01, civil-from-days).
    fn from_unix(seconds: u64) -> Option<Self> {
        let days = i64::try_from(seconds / 86_400).ok()? + 719_468;
        let era = days.div_euclid(146_097);
        let day_of_era = days.rem_euclid(146_097);
        let year_of_era =
            (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
        let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
        let shifted_month = (5 * day_of_year + 2) / 153;
        let day = day_of_year - (153 * shifted_month + 2) / 5 + 1;
        let month = if shifted_month < 10 {
            shifted_month + 3
        } else {
            shifted_month - 9
        };
        let year = year_of_era + era * 400 + i64::from(month <= 2);
        Some(Self::Date {
            year: u16::try_from(year).ok()?,
            month: u8::try_from(month).ok()?,
            day: u8::try_from(day).ok()?,
        })
    }

    /// Today's date in UTC, or None when the clock is unusable.
    fn today() -> Option<Self> {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .ok()?;
        Self::from_unix(now.as_secs())
    }

    /// The release this binary was built as. A development build has none.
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
    /// The answer was not a release document with a valid release tag.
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
            // The system's TLS and trust store: no bundled crypto or root list.
            .tls_config(
                ureq::tls::TlsConfig::builder()
                    .provider(ureq::tls::TlsProvider::NativeTls)
                    .root_certs(ureq::tls::RootCerts::PlatformVerifier)
                    .build(),
            )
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
        self.running
            .as_ref()
            .is_some_and(|running| self.latest.cmp(running).is_gt())
    }

    /// The line to show: the upgrade offer, or that nothing newer exists.
    pub(super) fn text(&self) -> String {
        match self.running.as_ref() {
            Some(running) if self.latest.cmp(running).is_gt() => format!(
                "Seyal {} is available (you have {running}) · download: https://github.com/seyal-org/seyal/releases",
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

/// Whether the automatic check has not run today. An unreadable or future date counts as not run,
/// so a bad stored value never switches the check off for good.
pub(super) fn due(last_check: &str, today: &Version) -> bool {
    Version::parse(last_check).as_ref() != Some(today)
}

/// The reply of a finished check, in the shape the window and `--ctl` read.
pub(super) fn reply(result: Result<Notice, Error>, automatic: bool) -> Value {
    let mut value = match result {
        Ok(notice) => json!({"newer": notice.newer(), "text": notice.text()}),
        Err(error) => {
            json!({"error": {"code": "update_check_failed", "message": error.to_string()}})
        }
    };
    value["automatic"] = json!(automatic);
    value
}

/// `seyal-term --ctl update.latest ['{"source":"https://…"}']`: the same check from a script or an
/// agent. Core has no release check, so Term answers this one itself. Returns the
/// printed reply and whether the check succeeded (the exit status).
pub(super) fn ctl(fetch: &dyn Fetch, params: Option<&str>) -> (Value, bool) {
    let parsed: Result<Value, _> = params.map_or(Ok(json!({})), serde_json::from_str);
    let invalid = |message: &str| {
        let error = json!({"code": "invalid_params", "message": message});
        (json!({"error": error}), false)
    };
    let source = match &parsed {
        Ok(Value::Object(params)) => match params.get("source") {
            None => DEFAULT_SOURCE.to_owned(),
            Some(Value::String(source)) => source.clone(),
            Some(_) => return invalid("source must be a string"),
        },
        _ => return invalid("params must be a JSON object"),
    };
    let value = reply(check(fetch, &source, Version::running()), false);
    let ok = value.get("error").is_none();
    (value, ok)
}

impl App {
    /// Starts a check off the UI thread; the answer arrives as `ActionComplete`.
    pub(super) fn start_update_check(&mut self) {
        self.begin_update_check(false);
    }

    /// On start: if the user turned `update.auto_check` on and it has not run today, check once.
    /// The day is recorded first, so a slow or failing check is not retried on every start. It
    /// only ever shows the banner for a newer release; nothing else is said.
    pub(super) fn start_automatic_update_check(&mut self) {
        if self.proxy.is_none() || self.snapshot_mode {
            return;
        }
        let setting =
            |app: &Self, key: &str| app.call("settings.get", json!({"key": key}))["value"].clone();
        if setting(self, "update.auto_check") != true {
            return;
        }
        let Some(today) = Version::today() else {
            return;
        };
        if !due(
            setting(self, "update.last_check_status")
                .as_str()
                .unwrap_or(""),
            &today,
        ) {
            return;
        }
        self.call(
            "settings.set",
            json!({"key": "update.last_check_status", "value": today.to_string()}),
        );
        self.begin_update_check(true);
    }

    fn begin_update_check(&mut self, automatic: bool) {
        let Some(source) = self.update_source() else {
            // Not knowing the configured source, do not ask another one.
            if !automatic {
                self.failed(
                    "Couldn\u{2019}t check for updates",
                    "The service is busy. Try again in a moment",
                );
            }
            return;
        };
        let Some(proxy) = self.proxy.clone() else {
            let value = reply(check(&Http, &source, Version::running()), automatic);
            self.after_action(ACTION, &value);
            return;
        };
        if !automatic {
            self.confirm("Checking for updates…");
        }
        let spawned = std::thread::Builder::new()
            .name("update-check".into())
            .spawn(move || {
                let value = reply(check(&Http, &source, Version::running()), automatic);
                let _ = proxy.send_event(UserEvent::ActionComplete(ACTION.to_owned(), value));
            });
        if spawned.is_err() && !automatic {
            self.failed(
                "Couldn\u{2019}t check for updates",
                "The check could not start",
            );
        }
    }

    /// `update.release_source`, or the documented default; `None` if it could not be read.
    fn update_source(&self) -> Option<String> {
        let reply = self.read_answer("settings.get", json!({"key": "update.release_source"}))?;
        Some(
            reply["value"]
                .as_str()
                .filter(|source| !source.is_empty())
                .unwrap_or(DEFAULT_SOURCE)
                .to_owned(),
        )
    }

    /// Shows a finished check: a newer release stays on the banner line, anything else is a toast.
    pub(super) fn update_checked(&mut self, value: &Value) {
        // A failed check proves nothing about an offer already shown, so it leaves it.
        if value["newer"] == true {
            self.update_notice = value["text"].as_str().map(str::to_owned);
        } else if value.get("error").is_none() {
            self.update_notice = None;
        }
        if value["automatic"] == true {
            return;
        }
        match (value["text"].as_str(), value["error"]["message"].as_str()) {
            (Some(text), _) => self.confirm(text),
            (None, Some(message)) => self.failed("Couldn\u{2019}t check for updates", message),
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
    fn versions_parse_with_or_without_the_v_and_order_by_release() {
        assert_eq!(v("v2026.12.16"), v("2026.12.16"));
        assert!(v("2026.12.16") > v("2026.12.15"));
        assert!(v("2027.01.01") > v("2026.12.31"));
        assert!(v("2026.02.28") < v("2026.10.01"));
        assert_eq!(v("v2026.01.05").to_string(), "2026.01.05");
        assert!(v("0.1.0-beta.2") > v("0.1.0-beta.1"));
        assert!(v("0.1.0") > v("0.1.0-beta.2"));
        assert!(v("0.2.0") > v("0.1.0"));
        assert!(v("0.1.0-beta.1") > v("2026.12.21"));
        assert_eq!(
            v("26.12.16"),
            Version::SemVer(semver::Version::new(26, 12, 16))
        );
        assert_eq!(
            v("2026.2.3"),
            Version::SemVer(semver::Version::new(2026, 2, 3))
        );
    }

    #[test]
    fn only_real_calendar_dates_are_versions() {
        for bad in [
            "",
            "v",
            "2026.12",
            "2026.12.16.1",
            "2026.13.01",
            "2026.00.10",
            "2026.12.00",
            "2026.12.32",
            "2026.04.31",
            "2025.02.29",
            "latest",
            "v2026.12.16-rc1",
            "0.1.0-rc.1",
            "0.1.0-beta.01",
            "0.1.0+build.1",
            "0.1.0-rc.1",
            "0.1.0-beta.01",
            "0.1.0+build.1",
            "0.1.0-rc.1",
            "0.1.0-beta.01",
            "0.1.0+build.1",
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
    fn a_newer_release_points_to_downloads_for_all_install_methods() {
        let fake =
            Fake::answering(r#"{"tag_name":"v2026.12.20","html_url":"https://example.test"}"#);
        let notice = check(&fake, DEFAULT_SOURCE, Some(v("2026.12.16"))).unwrap();
        assert!(notice.newer());
        assert_eq!(
            notice.text(),
            "Seyal 2026.12.20 is available (you have 2026.12.16) · download: https://github.com/seyal-org/seyal/releases"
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
    fn unix_time_maps_to_the_utc_calendar_date() {
        let date = |seconds| Version::from_unix(seconds).map(|v| v.to_string());
        assert_eq!(date(0).as_deref(), Some("1970.01.01"));
        assert_eq!(date(86_399).as_deref(), Some("1970.01.01"));
        assert_eq!(date(86_400).as_deref(), Some("1970.01.02"));
        assert_eq!(date(951_782_400).as_deref(), Some("2000.02.29"));
        assert_eq!(date(1_798_675_200).as_deref(), Some("2026.12.31"));
        assert_eq!(date(1_798_675_199).as_deref(), Some("2026.12.30"));
    }

    #[test]
    fn the_automatic_check_is_due_once_a_day_and_survives_a_bad_stored_date() {
        let today = v("2026.12.16");
        assert!(due("", &today));
        assert!(due("garbage", &today));
        assert!(due("2026.12.15", &today));
        assert!(
            due("2027.01.01", &today),
            "a date in the future is not 'ran today'"
        );
        assert!(!due("2026.12.16", &today));
    }

    #[test]
    fn ctl_answers_with_the_same_reply_and_an_exit_status() {
        let fake = Fake::answering(r#"{"tag_name":"v2026.12.20"}"#);
        let (value, ok) = ctl(&fake, None);
        assert!(ok);
        assert!(value["text"].is_string());
        assert_eq!(*fake.1.borrow(), [DEFAULT_SOURCE]);

        let (_, ok) = ctl(&fake, Some(r#"{"source":"https://example.test/latest"}"#));
        assert!(ok);
        assert_eq!(fake.1.borrow()[1], "https://example.test/latest");

        let (value, ok) = ctl(&fake, Some(r#"{"source":"http://example.test"}"#));
        assert!(!ok);
        assert_eq!(value["error"]["code"], "update_check_failed");
        let (value, ok) = ctl(&fake, Some("not json"));
        assert!(!ok);
        assert_eq!(value["error"]["code"], "invalid_params");
        for bad in ["[]", "7", r#"{"source":5}"#, r#"{"source":null}"#] {
            let (value, ok) = ctl(&fake, Some(bad));
            assert!(!ok, "{bad}");
            assert_eq!(value["error"]["code"], "invalid_params", "{bad}");
        }
        assert_eq!(
            fake.1.borrow().len(),
            2,
            "a bad address or params asks nothing"
        );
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
