//! Opening links that terminal output names (SEC-F19-02). Output is untrusted: an OSC 8 link can
//! label itself `https://docs...` and point at `file:///.../run.command`. So there is one
//! validated opener:
//! - `http`/`https` links open in the default browser (scheme allowlist, no control characters).
//! - `file` links open supported documents in the default app and reveal other ordinary files
//!   and folders. Executables, scripts, bundles and special filesystem objects are refused.
//! - Every helper process runs under a deadline.
//!
//! Core has its own opener (`remote/modes.rs`, used for forwarded ports); the GUI is a client that
//! must not reach into Core's internals, so it carries this small one with the same rule
//! (scheme allowlist, no shell, a deadline).

use std::{
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{Duration, Instant},
};

const MAX_LINK: usize = 4096;
/// How long an opener may run before it is killed.
const OPENER_DEADLINE: Duration = Duration::from_secs(10);

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Link {
    Web,
    File,
    Refused,
}

fn clean(url: &str) -> bool {
    !url.is_empty()
        && url.len() <= MAX_LINK
        && !url.chars().any(|c| c.is_control() || c.is_whitespace())
}

/// What a link is, by its scheme only.
pub(super) fn classify(url: &str) -> Link {
    if !clean(url) {
        return Link::Refused;
    }
    let lower = url.to_ascii_lowercase();
    // A browser skips every run of `/` and `\` after `http(s):` (so `https:///a@evil.com/` goes to
    // evil.com) and treats a `\` in the authority as the end of it: such a link is not one whose
    // host this program can state, so it is refused outright.
    let host_follows = |scheme: &str| {
        lower.strip_prefix(scheme).is_some_and(|rest| {
            !rest.starts_with(['/', '\\'])
                && !rest
                    .split(['/', '?', '#'])
                    .next()
                    .unwrap_or("")
                    .contains('\\')
                && !rest.is_empty()
        })
    };
    if host_follows("https://") || host_follows("http://") {
        Link::Web
    } else if lower.starts_with("file://") {
        Link::File
    } else {
        Link::Refused
    }
}

/// A link that may be opened in the browser.
pub(super) fn is_web(url: &str) -> bool {
    classify(url) == Link::Web
}

/// The local path a `file://` link names: no host (or `localhost`), absolute, percent-decoded.
pub(super) fn file_path(url: &str) -> Result<PathBuf, &'static str> {
    if classify(url) != Link::File {
        return Err("not a file link");
    }
    // A `#L12` fragment or `?query` is a location in the file, not part of its name.
    let rest = &url["file://".len()..];
    let rest = &rest[..rest.find(['#', '?']).unwrap_or(rest.len())];
    let (host, path) = rest.split_at(rest.find('/').unwrap_or(rest.len()));
    if !(host.is_empty() || host.eq_ignore_ascii_case("localhost")) {
        return Err("file link names another host");
    }
    let mut bytes = Vec::with_capacity(path.len());
    let raw = path.as_bytes();
    let mut i = 0;
    while i < raw.len() {
        if raw[i] == b'%' {
            let hex = path.get(i + 1..i + 3).ok_or("bad escape in file link")?;
            bytes.push(u8::from_str_radix(hex, 16).map_err(|_| "bad escape in file link")?);
            i += 3;
        } else {
            bytes.push(raw[i]);
            i += 1;
        }
    }
    let path = String::from_utf8(bytes).map_err(|_| "file link is not text")?;
    if !path.starts_with('/') || path.contains('\0') {
        return Err("file link has no absolute path");
    }
    let mut found = PathBuf::from(&path);
    // `file.rs:12` or `file.rs:12:3`: use the file when only the whole text does not exist.
    if !found.exists() {
        let mut bare = path.as_str();
        for _ in 0..2 {
            match bare.rsplit_once(':') {
                Some((head, n)) if !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()) => {
                    bare = head
                }
                _ => break,
            }
        }
        if bare != path && Path::new(bare).exists() {
            found = PathBuf::from(bare);
        }
    }
    Ok(found)
}

const UNSAFE_FILE: &str = "refused: the target is a program, script or bundle";

/// Checks the spelling of the link and the resolved target for restricted types.
fn risky_file_name(path: &Path) -> bool {
    const RISKY: &[&str] = &[
        "app",
        "bundle",
        "framework",
        "command",
        "tool",
        "workflow",
        "action",
        "sh",
        "bash",
        "zsh",
        "csh",
        "ksh",
        "fish",
        "pl",
        "py",
        "rb",
        "php",
        "js",
        "jar",
        "scpt",
        "applescript",
        "osascript",
        "pkg",
        "mpkg",
        "dmg",
        "terminal",
        "desktop",
        "bin",
        "run",
        "appimage",
        "exe",
        "bat",
        "cmd",
        "com",
        "scr",
        "ps1",
        "vbs",
        "lnk",
        "url",
        "webloc",
        "inetloc",
        "fileloc",
        "prefpane",
        "saver",
        "service",
        "plugin",
        "kext",
        "xpc",
        "mobileconfig",
        "msi",
        "wsf",
        "deb",
        "rpm",
        "apk",
        "jnlp",
        "definition",
        "docm",
        "xlsm",
        "hta",
        "reg",
        "cpl",
    ];
    let ext_risky = path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| RISKY.contains(&e.to_ascii_lowercase().as_str()));
    let bundle_part = path.components().any(|c| {
        Path::new(c.as_os_str())
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| {
                ["app", "bundle", "framework"]
                    .iter()
                    .any(|ext| e.eq_ignore_ascii_case(ext))
            })
    });
    ext_risky || bundle_part
}

fn executable(meta: &std::fs::Metadata) -> bool {
    use std::os::unix::fs::PermissionsExt;
    meta.is_file() && meta.permissions().mode() & 0o111 != 0
}

/// Refuses to reveal programs, scripts and bundles, including through a symlink.
pub(super) fn refuse_reveal(path: &Path) -> Option<&'static str> {
    let real = path.canonicalize().ok();
    let target = real.as_deref().unwrap_or(path);
    (risky_file_name(path)
        || risky_file_name(target)
        || target.metadata().is_ok_and(|meta| executable(&meta)))
    .then_some(UNSAFE_FILE)
}

/// What to run to open a web link: `(program, args)`; the same plan whatever the platform
/// answers is decided by `macos`/`windows`, so a test can read it without running anything.
fn web_plan(url: &str, macos: bool, windows: bool) -> Result<(&'static str, Vec<String>), String> {
    if !is_web(url) {
        return Err("only http and https links open".into());
    }
    Ok(if macos {
        ("open", vec![url.to_owned()])
    } else if windows {
        (
            "rundll32",
            vec!["url.dll,FileProtocolHandler".into(), url.to_owned()],
        )
    } else {
        ("xdg-open", vec![url.to_owned()])
    })
}

/// File types that this gesture may hand to a default document viewer or editor.
fn document_type(path: &Path) -> bool {
    const DOCUMENTS: &[&str] = &[
        "txt", "md", "rst", "pdf", "png", "jpg", "jpeg", "gif", "webp", "svg", "json", "toml",
        "yaml", "yml", "csv", "log", "rs", "c", "h", "cpp", "hpp", "go", "java", "swift",
    ];
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| {
            DOCUMENTS
                .iter()
                .any(|allowed| ext.eq_ignore_ascii_case(allowed))
        })
}

fn open_file_plan(
    path: &Path,
    macos: bool,
) -> Result<(&'static str, Vec<String>, &'static str), &'static str> {
    if risky_file_name(path) {
        return Err(UNSAFE_FILE);
    }
    let real = path.canonicalize().map_err(|error| match error.kind() {
        std::io::ErrorKind::NotFound => "the file does not exist",
        _ => "the file is unavailable",
    })?;
    let target = real.to_str().ok_or("the resolved file path is not text")?;
    let meta = real.metadata().map_err(|_| "the file is unavailable")?;
    if risky_file_name(&real) || executable(&meta) {
        return Err(UNSAFE_FILE);
    }
    if meta.is_file() && document_type(path) && document_type(&real) {
        let program = if macos { "open" } else { "xdg-open" };
        return Ok((program, vec![target.to_owned()], "Opened"));
    }
    if meta.is_file() || meta.is_dir() {
        return reveal_plan(&real, macos)
            .map(|(tool, args)| (tool, args, "Revealed"))
            .ok_or("no file manager on this platform");
    }
    Err("refused: the target is not a regular file or folder")
}

/// What to run to show a file in the file manager (never to open it).
fn reveal_plan(path: &Path, macos: bool) -> Option<(&'static str, Vec<String>)> {
    if macos {
        Some(("open", vec!["-R".into(), path.display().to_string()]))
    } else {
        // The directory only: a file manager shows it, nothing runs the file.
        let dir = if path.is_dir() { path } else { path.parent()? };
        Some(("xdg-open", vec![dir.display().to_string()]))
    }
}

/// Starts a helper and kills it if it is still running after the deadline.
fn run_limited(program: &str, args: &[String]) -> Result<(), String> {
    let mut child = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("{program}: {e}"))?;
    std::thread::spawn(move || {
        let start = Instant::now();
        while start.elapsed() < OPENER_DEADLINE {
            if child.try_wait().is_ok_and(|s| s.is_some()) {
                return;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        let _ = child.kill();
        let _ = child.wait();
    });
    Ok(())
}

/// Opens a web link. Anything that is not an http(s) link is refused.
pub(super) fn open_web(url: &str) -> Result<(), String> {
    if cfg!(not(unix)) {
        return Err("no opener on this platform".into());
    }
    let (program, args) = web_plan(url, cfg!(target_os = "macos"), false)?;
    run_limited(program, &args)
}

/// The Core answer to a press on terminal text. An unavailable link gives feedback only if the
/// press becomes a click, just as a supported link only opens when there was no pane drag.
pub(super) enum Click {
    Target(String),
    Unavailable(String),
}

impl Click {
    pub(super) fn from_reply(answer: &serde_json::Value) -> Option<Self> {
        if answer["valid"] == true {
            answer["url"].as_str().map(|url| Self::Target(url.into()))
        } else {
            answer["reason"]
                .as_str()
                .map(|reason| Self::Unavailable(reason.into()))
        }
    }
}

/// What a link or reveal did, for the person: `done` is a confirmation, otherwise it is a refusal
/// or a failure. The kind is carried, not guessed from the words.
pub(super) struct Outcome {
    pub text: String,
    pub done: bool,
}

impl Outcome {
    fn done(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            done: true,
        }
    }

    fn failed(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            done: false,
        }
    }
}

/// Reveals an existing configured local workspace directory.
pub(super) fn reveal_directory(path: &Path) -> Outcome {
    if !path.is_absolute() || !path.is_dir() {
        return Outcome::failed("Workspace directory is unavailable");
    }
    if let Some(reason) = refuse_reveal(path) {
        return Outcome::failed(reason);
    }
    match reveal_plan(path, cfg!(target_os = "macos")).map(|(tool, args)| run_limited(tool, &args))
    {
        Some(Ok(())) => Outcome::done("Revealed workspace directory"),
        Some(Err(error)) => {
            Outcome::failed(format!("Could not reveal workspace directory: {error}"))
        }
        None => Outcome::failed("No file manager on this platform"),
    }
}

/// Activate a web link or a local file link and report the outcome for the person.
pub(super) fn activate(url: &str) -> Outcome {
    match classify(url) {
        Link::Web => match open_web(url) {
            Ok(()) => Outcome::done("Opened link"),
            Err(e) => Outcome::failed(format!("Link not opened: {e}")),
        },
        Link::File => {
            let path = match file_path(url) {
                Ok(p) => p,
                Err(e) => return Outcome::failed(format!("Link not opened: {e}")),
            };
            let (program, args, verb) = match open_file_plan(&path, cfg!(target_os = "macos")) {
                Ok(plan) => plan,
                Err(reason) if reason.starts_with("refused") => {
                    return Outcome::failed(format!(
                        "{reason}: {}",
                        shorten(&path.display().to_string(), 80)
                    ));
                }
                Err(reason) => return Outcome::failed(format!("Link not opened: {reason}")),
            };
            match run_limited(program, &args) {
                Ok(()) => Outcome::done(format!(
                    "{verb} {}",
                    shorten(&path.display().to_string(), 80)
                )),
                Err(e) => Outcome::failed(format!("Link not opened: {e}")),
            }
        }
        Link::Refused => {
            Outcome::failed("Link not opened: only http, https and file links are known")
        }
    }
}

/// Whether the address a click would open is the one the hover banner showed. No banner shown
/// (`None`) is a mismatch: a link that appeared under the pointer after the last probe was never
/// shown to the person.
pub(super) fn click_matches_hover(shown: Option<&str>, clicked: &str) -> bool {
    shown.is_some_and(|s| s == clicked)
}

/// Text for the person kept to `max` characters (an ellipsis marks what was cut, never
/// silently); anything that is not printable ASCII is shown as its code point.
pub(super) fn shorten(text: &str, max: usize) -> String {
    let flat: String = text
        .chars()
        .map(|c| super::approval::escape(c).unwrap_or_else(|| c.to_string()))
        .collect();
    if flat.chars().count() <= max {
        flat
    } else {
        let head: String = flat.chars().take(max.saturating_sub(1)).collect();
        format!("{head}…")
    }
}

/// Where a link really goes, for a banner of about 60 characters. The host is the part that
/// matters, so it is parsed the way a browser does (the authority ends at `/`, `\`, `?` or `#`;
/// anything before an `@` is credentials, not the host), always shown, and when it is too long its
/// END is kept (the registrable name is last). Only the path is cut. Anything that is not
/// printable ASCII is shown as its code point, so a look-alike or reordering character is marked.
pub(super) fn link_target(url: &str) -> String {
    const BUDGET: usize = 60;
    let esc = |t: &str| -> String {
        t.chars()
            .map(|c| super::approval::escape(c).unwrap_or_else(|| c.to_string()))
            .collect()
    };
    let Some((scheme, rest)) = url.split_once("://") else {
        return shorten(url, BUDGET);
    };
    // Like a browser, skip any run of `/` and `\` after the scheme before the authority.
    // (Only for web schemes: a `file:///path` keeps its slash.)
    if !matches!(scheme.to_ascii_lowercase().as_str(), "http" | "https") {
        return shorten(url, BUDGET);
    }
    let rest = rest.trim_start_matches(['/', '\\']);
    let end = rest.find(['/', '\\', '?', '#']).unwrap_or(rest.len());
    let (authority, tail) = rest.split_at(end);
    let (credentials, hostport) = match authority.rfind('@') {
        Some(i) => (true, &authority[i + 1..]),
        None => (false, authority),
    };
    let mut host = esc(hostport);
    let room = BUDGET.saturating_sub(scheme.len() + 3);
    if host.chars().count() > room {
        let keep: String = host
            .chars()
            .rev()
            .take(room.saturating_sub(1))
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect();
        host = format!("…{keep}");
    }
    let left = BUDGET.saturating_sub(scheme.len() + 3 + host.chars().count());
    let path = if left > 1 {
        shorten(tail, left)
    } else {
        String::new()
    };
    format!(
        "{}{}://{host}{path}",
        if credentials {
            "[user info ignored] "
        } else {
            ""
        },
        esc(scheme)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refused_and_missing_links_keep_feedback_without_an_activation_target() {
        for reason in ["scheme is not allowed", "the file does not exist"] {
            let answer =
                serde_json::json!({"valid": false, "url": "file:///tmp/example", "reason": reason});
            assert!(matches!(
                Click::from_reply(&answer),
                Some(Click::Unavailable(message)) if message == reason
            ));
        }
        assert!(Click::from_reply(&serde_json::json!({"url": null})).is_none());
        assert!(matches!(
            Click::from_reply(&serde_json::json!({"valid": true, "url": "https://example.test"})),
            Some(Click::Target(url)) if url == "https://example.test"
        ));
    }

    #[test]
    fn only_web_and_file_links_are_known() {
        assert_eq!(classify("https://example.invalid/a"), Link::Web);
        assert_eq!(classify("HTTP://example.invalid"), Link::Web);
        assert_eq!(classify("file:///tmp/output"), Link::File);
        for bad in [
            "javascript:alert(1)",
            "ssh://host",
            "x-apple.systempreferences:",
            "https://",
            "https://example.invalid/\nopen",
            "https://example.invalid/ x",
            "",
        ] {
            assert_eq!(classify(bad), Link::Refused, "{bad:?}");
        }
        assert!(is_web("https://example.invalid") && !is_web("file:///tmp/x"));
        // Plans only: nothing is spawned by a test.
        assert!(web_plan("file:///tmp/x.command", true, false).is_err());
        assert!(web_plan("javascript:alert(1)", false, false).is_err());
    }

    #[test]
    fn links_whose_host_a_browser_reads_differently_are_refused() {
        // A browser skips every run of `/` and `\` after `https:` and goes to evil.com.
        for bad in [
            "https:///docs.good.com%2F1234@evil.com/x",
            "https://\\docs.good.com%2F1234@evil.com/x",
            "https:////docs.good.com@evil.com/",
            "https:/\\/docs.good.com@evil.com/",
            "http://\\evil.com/",
            "https://good.com\\@evil.com/",
        ] {
            assert_eq!(classify(bad), Link::Refused, "{bad}");
            assert!(!is_web(bad));
        }
        // Defence in depth: the banner states what a browser would navigate to.
        let t = link_target("https:///docs.good.com%2F123456789012345678901234567890@evil.com/x");
        assert!(t.contains("evil.com"), "{t}");
        let t = link_target("https://\\good.com/x");
        assert!(t.contains("good.com"), "{t}");
        assert_eq!(classify("https://example.com/a?b=1\\2"), Link::Web);
    }

    #[test]
    fn a_file_link_drops_a_fragment_and_a_line_suffix() {
        assert_eq!(
            file_path("file:///tmp/a.txt#L12").unwrap(),
            PathBuf::from("/tmp/a.txt")
        );
        let dir = std::env::temp_dir().join(format!("seyal-fl-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("a.rs");
        std::fs::write(&f, "x").unwrap();
        let url = format!("file://{}:12:3", f.display());
        assert_eq!(file_path(&url).unwrap(), f);
    }

    #[test]
    fn a_file_link_names_a_local_absolute_path() {
        assert_eq!(
            file_path("file:///tmp/a%20b").unwrap(),
            PathBuf::from("/tmp/a b")
        );
        assert_eq!(
            file_path("file://localhost/tmp/a").unwrap(),
            PathBuf::from("/tmp/a")
        );
        assert!(file_path("file://evil.example/tmp/a").is_err());
        assert!(file_path("file://tmp/a").is_err());
        assert!(file_path("file:///tmp/%zz").is_err());
        assert!(file_path("file:///tmp/%00x").is_err());
        assert!(file_path("https://example.invalid").is_err());
    }

    #[test]
    fn programs_scripts_and_bundles_are_never_revealed() {
        for p in [
            "/x/run.command",
            "/x/Thing.app",
            "/x/Thing.app/Contents/MacOS/thing",
            "/x/RUN.COMMAND",
            "/x/install.pkg",
            "/x/a.sh",
        ] {
            assert!(refuse_reveal(Path::new(p)).is_some(), "{p}");
        }
        assert!(refuse_reveal(Path::new("/x/notes.txt")).is_none());
        // The executable bit alone is enough.
        let dir = std::env::temp_dir().join(format!("seyal-links-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("plain");
        std::fs::write(&f, "x").unwrap();
        assert!(refuse_reveal(&f).is_none());
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&f, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert!(refuse_reveal(&f).is_some());
    }

    #[test]
    fn only_supported_regular_documents_use_the_default_app() {
        let dir = std::env::temp_dir().join("link-open-policy");
        std::fs::create_dir_all(&dir).unwrap();
        let rust = dir.join("lib.rs");
        let unknown = dir.join("example.data");
        for file in [&rust, &unknown] {
            std::fs::write(file, "fixture").unwrap();
        }
        assert_eq!(open_file_plan(&rust, true).unwrap().2, "Opened");
        assert_eq!(open_file_plan(&unknown, true).unwrap().2, "Revealed");
        let executable_doc = dir.join("executable.txt");
        std::fs::write(&executable_doc, "fixture").unwrap();
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&executable_doc, std::fs::Permissions::from_mode(0o755)).unwrap();
        let executable_alias = dir.join("source.txt");
        std::os::unix::fs::symlink(&executable_doc, &executable_alias).unwrap();
        assert_eq!(open_file_plan(&executable_alias, true), Err(UNSAFE_FILE));
        let alias = dir.join("notes.txt");
        std::os::unix::fs::symlink(&unknown, &alias).unwrap();
        assert_eq!(open_file_plan(&alias, true).unwrap().2, "Revealed");
        let bundle = dir.join("fixture.bundle");
        std::fs::create_dir(&bundle).unwrap();
        assert!(open_file_plan(&bundle, true).is_err());
        let socket = dir.join("fixture.txt");
        let _socket = std::os::unix::net::UnixListener::bind(&socket).unwrap();
        assert!(open_file_plan(&socket, true).is_err());
    }

    #[test]
    fn activating_a_risky_file_link_runs_nothing_and_says_so() {
        let msg = activate("file:///Applications/Calculator.app");
        assert!(msg.text.starts_with("refused") && !msg.done, "{}", msg.text);
        let msg = activate("file:///tmp/x/run.command");
        assert!(msg.text.starts_with("refused") && !msg.done, "{}", msg.text);
        assert!(activate("ssh://h").text.starts_with("Link not opened"));
    }

    #[test]
    fn shown_targets_are_bounded_and_flat() {
        assert_eq!(shorten("abc", 10), "abc");
        assert_eq!(shorten("a\nb", 10), "a<U+000A>b");
        let long = "x".repeat(300);
        let s = shorten(&long, 80);
        assert_eq!(s.chars().count(), 80);
        assert!(s.ends_with('…'));
    }

    #[test]
    fn a_click_is_checked_against_the_address_the_banner_showed() {
        let on = |s: &str| click_matches_hover(Some(s), "https://a.example/x");
        assert!(on("https://a.example/x"));
        assert!(!on("https://evil.example/x"));
        assert!(!click_matches_hover(Some("https://a.example/x"), ""));
        // No banner was ever shown: a link that appeared under the pointer is not opened.
        assert!(!click_matches_hover(None, "https://a.example/x"));
    }

    #[test]
    fn the_opener_plan_is_open_for_web_and_reveal_only_for_files() {
        let (p, a) = web_plan("https://example.invalid/x", true, false).unwrap();
        assert_eq!(
            (p, a.as_slice()),
            ("open", ["https://example.invalid/x".to_string()].as_slice())
        );
        let (p, _) = web_plan("https://example.invalid/x", false, false).unwrap();
        assert_eq!(p, "xdg-open");
        // macOS reveals with -R (selects the file in Finder, runs nothing).
        let (p, a) = reveal_plan(Path::new("/tmp/a b/c.txt"), true).unwrap();
        assert_eq!(
            (p, a),
            ("open", vec!["-R".to_string(), "/tmp/a b/c.txt".to_string()])
        );
        // Linux opens the parent directory only, never the file.
        let (p, a) = reveal_plan(Path::new("/tmp/a b/c.txt"), false).unwrap();
        assert_eq!((p, a), ("xdg-open", vec!["/tmp/a b".to_string()]));
    }

    #[test]
    fn a_link_to_a_program_through_a_harmless_name_is_refused_too() {
        let dir = std::env::temp_dir().join(format!("seyal-links-real-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let real = dir.join("real.command");
        std::fs::write(&real, "x").unwrap();
        let link = dir.join("notes.txt");
        let _ = std::os::unix::fs::symlink(&real, &link);
        assert!(refuse_reveal(&link).is_some());
        for ext in ["msi", "deb", "rpm", "hta", "jnlp", "docm"] {
            assert!(
                refuse_reveal(Path::new(&format!("/x/f.{ext}"))).is_some(),
                "{ext}"
            );
        }
    }

    #[test]
    fn the_hover_target_always_shows_the_real_host() {
        // Credentials in front of the host are not the host.
        let t = link_target(
            "https://docs.good.com%2Fsetup%2F1234567890123456789012345678901234567890@evil.com/login",
        );
        assert!(t.starts_with("[user info ignored] https://evil.com"), "{t}");
        assert!(t.contains("evil.com"));
        // A backslash ends the authority, as in a browser.
        let t = link_target("https://good.com\\@evil.com/x");
        assert!(t.starts_with("https://good.com"), "{t}");
        // A long host keeps its END, the part that decides who it is.
        let host = format!("{}.evil.com", "a".repeat(120));
        let t = link_target(&format!("https://{host}/p"));
        assert!(
            t.contains("evil.com") && t.contains('…') && t.chars().count() <= 70,
            "{t}"
        );
        // Plain links show host and a cut path, within the budget.
        let t = link_target(&format!("https://example.com/{}", "x".repeat(300)));
        assert!(
            t.starts_with("https://example.com/xxx") && t.chars().count() <= 62,
            "{t}"
        );
        // Reordering, zero-width and look-alike characters are marked, in the host and the path.
        let t = link_target("https://exa\u{200B}mple.com/\u{202E}fdp.exe");
        assert!(
            t.contains("<U+200B>") && t.contains("<U+202E>") && t.is_ascii(),
            "{t}"
        );
        let t = link_target("https://\u{430}pple.com/");
        assert!(t.contains("<U+0430>pple.com"), "{t}");
        // A file link keeps its leading slash (no authority is parsed for it).
        assert_eq!(
            link_target("file:///Users/a/b.txt"),
            "file:///Users/a/b.txt"
        );
        // Not a URL: still bounded and escaped.
        assert!(link_target(&"q".repeat(500)).chars().count() <= 60);
    }
}
