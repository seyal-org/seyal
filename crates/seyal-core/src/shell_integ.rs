//! Shell integration: makes the user's login shell report prompts, command status and its
//! directory (OSC 133 and OSC 7), which the engine already reads (`engine::marks`).
//!
//! Scripts are embedded in the binary and written to a private (0700) directory under the state
//! dir with a version stamp. They only print marks; the prompt text is never changed. Applied to
//! the login shell only (a session started with an explicit program is left alone), and only for
//! zsh, bash and fish.

use std::{
    ffi::OsString,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    sync::Mutex,
};

/// Bump when a script changes; the directory name and the stamp carry it.
pub const VERSION: u32 = 5;
const LEGACY_VERSION: &str = "v3";

const STAMP: &str = ".version";

/// (path under the version directory, contents)
const FILES: &[(&str, &str)] = &[
    ("zsh/.zshenv", include_str!("shell/zshenv.zsh")),
    ("zsh/.zprofile", include_str!("shell/zprofile.zsh")),
    ("zsh/.zshrc", include_str!("shell/zshrc.zsh")),
    (
        "zsh/seyal-integration.zsh",
        include_str!("shell/integration.zsh"),
    ),
    (
        "bash/seyal-integration.bash",
        include_str!("shell/integration.bash"),
    ),
    (
        "fish/vendor_conf.d/seyal-integration.fish",
        include_str!("shell/integration.fish"),
    ),
];

/// How to start the login shell with integration.
#[derive(Debug, PartialEq, Eq)]
pub struct Plan {
    /// Empty: the usual login shell. Otherwise the program and arguments to run instead.
    pub argv: Vec<String>,
    pub env: Vec<(String, String)>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Kind {
    Zsh,
    Bash,
    Fish,
}

fn kind_of(shell: &str) -> Option<Kind> {
    let name = Path::new(shell).file_name()?.to_str()?;
    let name = name.trim_start_matches('-');
    match name {
        "zsh" => Some(Kind::Zsh),
        "bash" => Some(Kind::Bash),
        "fish" => Some(Kind::Fish),
        _ => None,
    }
}

static INSTALL: Mutex<()> = Mutex::new(());

fn uid() -> u32 {
    crate::platform::sys::uid()
}

fn stamp_text() -> String {
    let mut h = 0xcbf29ce484222325u64;
    for (name, body) in FILES {
        for b in name.bytes().chain(body.bytes()) {
            h = (h ^ u64::from(b)).wrapping_mul(0x100000001b3);
        }
    }
    format!("{VERSION} {h:016x}\n")
}

/// Writes the scripts under `<base>/shell-integration/v<VERSION>` unless the stamp already
/// matches. Returns that directory.
pub fn install(base: &Path) -> std::io::Result<PathBuf> {
    let _g = INSTALL.lock().unwrap_or_else(|e| e.into_inner());
    let root = base.join("shell-integration");
    crate::private::create_dir(&root)?;
    crate::private::tighten_dir(&root)?;
    if !crate::platform::private_dir_ok(&root) {
        return Err(std::io::Error::other(
            "shell integration directory is not private",
        ));
    }
    let dir = root.join(format!("v{VERSION}"));
    crate::private::create_dir(&dir)?;
    crate::private::tighten_dir(&dir)?;
    let want = stamp_text();
    let stamp = dir.join(STAMP);
    if std::fs::read_to_string(&stamp).is_ok_and(|s| s == want) {
        return Ok(dir);
    }
    for (name, body) in FILES {
        let path = dir.join(name);
        if let Some(parent) = path.parent() {
            crate::private::create_dir(parent)?;
            crate::private::tighten_dir(parent)?;
        }
        crate::private::write(&path, body.as_bytes())?;
    }
    crate::private::write(&stamp, want.as_bytes())?;
    Ok(dir)
}

/// The base directory for the scripts when the runtime has no state directory.
pub fn fallback_base() -> PathBuf {
    std::env::temp_dir().join(format!("{}-shell-{}", seyal_client::channel::DIR, uid()))
}

fn install_for_plan(base: &Path) -> std::io::Result<(PathBuf, bool)> {
    match install(base) {
        Ok(dir) => Ok((dir, true)),
        Err(error) => {
            let root = base.join("shell-integration");
            let legacy = root.join(LEGACY_VERSION);
            if crate::platform::private_dir_ok(&root)
                && crate::platform::private_dir_ok(&legacy)
                && legacy.join(STAMP).is_file()
            {
                return Ok((legacy, false));
            }
            let fallback = fallback_base();
            if fallback == base {
                return Err(error);
            }
            install(&fallback).map(|dir| (dir, true))
        }
    }
}

/// Answers of the bash version probe, by path: a bash does not change under a running daemon.
static BASH_OK: Mutex<Option<std::collections::HashMap<String, bool>>> = Mutex::new(None);

/// Most distinct shell paths whose answer is remembered; beyond it a new path is not probed.
const BASH_CACHE_MAX: usize = 64;

/// A shell path the runtime will start for the version question: absolute, a regular executable
/// file, owned by this user or root, writable by no one else. Anything else is never executed
/// here (the session still starts as it did; it just gets no shell integration).
fn trusted_for_probe(shell: &str) -> bool {
    use std::os::unix::fs::MetadataExt;
    let p = Path::new(shell);
    let Ok(m) = std::fs::metadata(p) else {
        return false;
    };
    let me = crate::platform::sys::euid();
    p.is_absolute()
        && m.is_file()
        && m.mode() & 0o111 != 0
        && m.mode() & 0o022 == 0
        && (m.uid() == me || m.uid() == 0)
}

/// Whether `shell` (a bash) is 3.2 or newer. The first question per path starts the shell, so the
/// runtime asks it ahead of time (`prewarm`) and never with a lock held. An untrusted path, or
/// one met after the cache is full, is not probed and counts as "no".
fn bash_at_least_3_2(shell: &str) -> bool {
    let cached = BASH_OK
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .as_ref()
        .and_then(|m| m.get(shell).copied());
    if let Some(ok) = cached {
        return ok;
    }
    let full = BASH_OK
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .as_ref()
        .is_some_and(|m| m.len() >= BASH_CACHE_MAX);
    if full || !trusted_for_probe(shell) {
        return false;
    }
    // Older than 3.2 is not worth supporting: PROMPT_COMMAND arrays and `printf -v` are missing.
    let mut probe = crate::childenv::command(shell);
    probe.args(["-c", "echo ${BASH_VERSINFO[0]}.${BASH_VERSINFO[1]}"]);
    let ok = crate::childenv::run_output(probe, crate::childenv::PS_TIMEOUT, 4096)
        .ok()
        .filter(|o| o.success() && o.complete)
        .and_then(|o| String::from_utf8(o.stdout).ok())
        .and_then(|v| {
            let (a, b) = v.trim().split_once('.')?;
            Some((a.parse::<u32>().ok()?, b.parse::<u32>().ok()?))
        })
        .is_some_and(|v| v >= (3, 2));
    BASH_OK
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get_or_insert_with(Default::default)
        .insert(shell.to_string(), ok);
    ok
}

/// Asks the version question for `shell` now, if it is a bash, so a later `plan` for it starts no
/// process. Call with no lock held.
pub(crate) fn prewarm(shell: &str) {
    if kind_of(shell) == Some(Kind::Bash) {
        let _ = bash_at_least_3_2(shell);
    }
}

/// The plan for starting `shell` (a path) with integration, or None when it is not a supported
/// shell. `user` looks up a variable the way the child would see it (spawn env, then ours).
pub fn plan(
    base: &Path,
    shell: &str,
    user: &dyn Fn(&str) -> Option<OsString>,
) -> std::io::Result<Option<Plan>> {
    let Some(kind) = kind_of(shell) else {
        return Ok(None);
    };
    if kind == Kind::Bash && !bash_at_least_3_2(shell) {
        return Ok(None);
    }
    let (dir, command_reports) = install_for_plan(base)?;
    let s = |p: PathBuf| p.to_string_lossy().into_owned();
    let mut env = vec![("SEYAL_SHELL_INTEGRATION".to_string(), "1".to_string())];
    let mut argv = Vec::new();
    match kind {
        Kind::Zsh => {
            env.push(("ZDOTDIR".into(), s(dir.join("zsh"))));
            env.push((
                "SEYAL_USER_ZDOTDIR".into(),
                user("ZDOTDIR")
                    .map(|v| v.to_string_lossy().into_owned())
                    .unwrap_or_default(),
            ));
        }
        Kind::Bash => {
            argv = vec![
                shell.to_string(),
                "--rcfile".into(),
                s(dir.join("bash/seyal-integration.bash")),
                "-i".into(),
            ];
        }
        Kind::Fish => {
            // fish reads `<entry>/fish/vendor_conf.d`, so the entry is the version directory.
            let mine = s(dir.clone());
            let (rest, unset) = match user("XDG_DATA_DIRS") {
                Some(v) if !v.is_empty() => (v.to_string_lossy().into_owned(), false),
                _ => ("/usr/local/share:/usr/share".to_string(), true),
            };
            env.push(("XDG_DATA_DIRS".into(), format!("{mine}:{rest}")));
            env.push(("SEYAL_FISH_DATA_DIR".into(), mine));
            if unset {
                env.push(("SEYAL_FISH_XDG_UNSET".into(), "1".into()));
            }
        }
    }
    if command_reports {
        env.push((crate::pty::COMMAND_REPORT_OPT_IN.into(), "1".into()));
    }
    Ok(Some(Plan { argv, env }))
}

/// Whether the file is group/other accessible (used by tests).
pub fn mode_of(p: &Path) -> u32 {
    std::fs::metadata(p)
        .map(|m| m.permissions().mode() & 0o777)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn install_is_private_stamped_and_idempotent() {
        let base = crate::test_support::root().join(format!("seyal-si-{}", std::process::id()));
        let _ = crate::test_support::remove_own(&base);
        let dir = install(&base).unwrap();
        assert_eq!(mode_of(&dir) & 0o077, 0);
        assert_eq!(mode_of(&dir.join("zsh/.zshrc")), 0o600);
        assert!(
            std::fs::read_to_string(dir.join(STAMP))
                .unwrap()
                .starts_with(&format!("{VERSION} "))
        );
        // A damaged script is repaired when the stamp is gone, left alone when it matches.
        std::fs::write(dir.join("zsh/.zshrc"), "broken").unwrap();
        install(&base).unwrap();
        assert_eq!(
            std::fs::read_to_string(dir.join("zsh/.zshrc")).unwrap(),
            "broken"
        );
        std::fs::remove_file(dir.join(STAMP)).unwrap();
        install(&base).unwrap();
        assert_ne!(
            std::fs::read_to_string(dir.join("zsh/.zshrc")).unwrap(),
            "broken"
        );
        let _ = crate::test_support::remove_own(&base);
    }

    #[test]
    fn blocked_install_uses_private_legacy_marks_without_enrolling() {
        let base =
            crate::test_support::root().join(format!("seyal-si-legacy-{}", std::process::id()));
        let _ = crate::test_support::remove_own(&base);
        let root = base.join("shell-integration");
        let legacy = root.join(LEGACY_VERSION);
        crate::private::create_dir(&legacy).unwrap();
        std::fs::write(legacy.join(STAMP), "3 fixture").unwrap();
        std::fs::write(root.join(format!("v{VERSION}")), "blocks installation").unwrap();

        let plan = plan(&base, "/bin/zsh", &|_| None).unwrap().unwrap();
        assert!(plan.argv.is_empty());
        assert!(
            plan.env.iter().any(|(name, value)| {
                name == "ZDOTDIR" && Path::new(value) == legacy.join("zsh")
            })
        );
        assert!(
            !plan
                .env
                .iter()
                .any(|(name, _)| name == "SEYAL_COMMAND_REPORTS")
        );
        let _ = crate::test_support::remove_own(&base);
    }

    #[test]
    fn only_zsh_bash_fish_get_a_plan() {
        let base = crate::test_support::root().join(format!("seyal-si2-{}", std::process::id()));
        let none = |_: &str| None;
        assert!(plan(&base, "/bin/sh", &none).unwrap().is_none());
        assert!(plan(&base, "/usr/bin/nu", &none).unwrap().is_none());
        let z = plan(&base, "/bin/zsh", &none).unwrap().unwrap();
        assert!(z.argv.is_empty());
        assert!(z.env.iter().any(|(k, _)| k == "ZDOTDIR"));
        let _ = crate::test_support::remove_own(&base);
    }

    #[test]
    fn fish_gets_a_vendor_dir_that_removes_itself_again() {
        // fish itself is not needed to plan; the script does the undoing when fish loads it.
        let base = crate::test_support::root().join(format!("seyal-si3-{}", std::process::id()));
        let none = |_: &str| None;
        let p = plan(&base, "/usr/bin/fish", &none).unwrap().unwrap();
        let get = |k: &str| p.env.iter().find(|(n, _)| n == k).map(|(_, v)| v.clone());
        let mine = get("SEYAL_FISH_DATA_DIR").unwrap();
        assert!(
            get("XDG_DATA_DIRS")
                .unwrap()
                .starts_with(&format!("{mine}:"))
        );
        assert!(
            get("SEYAL_FISH_XDG_UNSET").is_some(),
            "the user had none to restore"
        );
        assert!(
            Path::new(&mine)
                .join("fish/vendor_conf.d/seyal-integration.fish")
                .is_file()
        );
        let _ = crate::test_support::remove_own(&base);
    }

    /// A fake `bash` that records that it ran and answers the version question.
    fn fake_bash(dir: &std::path::Path, mode: u32) -> std::path::PathBuf {
        use std::os::unix::fs::PermissionsExt;
        std::fs::create_dir_all(dir).unwrap();
        let sh = dir.join("bash");
        let marker = dir.join("ran");
        std::fs::write(
            &sh,
            format!("#!/bin/sh\ntouch '{}'\necho 5.2\n", marker.display()),
        )
        .unwrap();
        std::fs::set_permissions(&sh, std::fs::Permissions::from_mode(mode)).unwrap();
        sh
    }

    #[test]
    fn a_trusted_bash_is_probed_once_and_an_untrusted_one_is_never_executed() {
        let base = crate::test_support::root().join(format!("sy-f07-bash-{}", std::process::id()));
        let _ = crate::test_support::remove_own(&base);
        // Trusted: ours, executable, not writable by others. Probed once, then cached.
        let good = fake_bash(&base.join("good"), 0o755);
        prewarm(good.to_str().unwrap());
        assert!(base.join("good/ran").exists(), "a trusted bash is asked");
        std::fs::remove_file(base.join("good/ran")).unwrap();
        prewarm(good.to_str().unwrap());
        assert!(
            !base.join("good/ran").exists(),
            "the answer is cached: no second run"
        );
        assert!(bash_at_least_3_2(good.to_str().unwrap()));
        // Untrusted: world-writable, or not executable, or not absolute: never executed.
        let writable = fake_bash(&base.join("writable"), 0o777);
        let plain = fake_bash(&base.join("plain"), 0o644);
        for p in [&writable, &plain] {
            prewarm(p.to_str().unwrap());
            assert!(
                !p.parent().unwrap().join("ran").exists(),
                "{} was executed",
                p.display()
            );
            assert!(!bash_at_least_3_2(p.to_str().unwrap()));
        }
        prewarm("bash");
        let _ = crate::test_support::remove_own(&base);
    }

    #[test]
    fn the_bash_cache_is_bounded() {
        use std::os::unix::fs::PermissionsExt;
        let base =
            crate::test_support::root().join(format!("sy-f07-bashcap-{}", std::process::id()));
        let _ = crate::test_support::remove_own(&base);
        std::fs::create_dir_all(&base).unwrap();
        let mut answered = 0;
        for i in 0..(BASH_CACHE_MAX + 10) {
            let d = base.join(format!("d{i}"));
            std::fs::create_dir_all(&d).unwrap();
            let sh = d.join("bash");
            std::fs::write(&sh, "#!/bin/sh\necho 5.2\n").unwrap();
            std::fs::set_permissions(&sh, std::fs::Permissions::from_mode(0o755)).unwrap();
            prewarm(sh.to_str().unwrap());
            answered += 1;
        }
        assert!(answered > BASH_CACHE_MAX);
        let kept = BASH_OK
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
            .map_or(0, |m| m.len());
        assert!(kept <= BASH_CACHE_MAX, "the cache holds {kept}");
        let _ = crate::test_support::remove_own(&base);
    }
}
