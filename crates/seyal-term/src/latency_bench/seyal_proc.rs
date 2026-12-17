//! Launching, driving over `--ctl`, and stopping the Seyal bench window. Everything about the
//! private environment lives here: a fresh HOME, no inherited `SEYAL_*` or `XDG_*` variables, a
//! plain `/bin/sh` with no rc files, a fixed ASCII fixture, and a trace file the window writes.

use std::{
    fs,
    io::Read,
    os::unix::fs::DirBuilderExt,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};

use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::{seyal_trace, state};

/// Fixed settings for the bench window: no cursor blink, so the watched cell is quiet.
const CONFIG: &str = "[term]\ncursor_blink = false\n";

/// The only PATH any process started by the helper sees.
const SAFE_PATH: &str = "/usr/bin:/bin:/usr/sbin:/sbin";
/// System tools are always run by absolute path, never looked up through a caller-chosen PATH.
pub(crate) const PS: &str = "/bin/ps";
const KILL: &str = "/bin/kill";
/// The few variables inherited from the caller (everything else is dropped).
const INHERITED: [&str; 7] = [
    "TMPDIR", "LANG", "LC_ALL", "LC_CTYPE", "TERM", "USER", "LOGNAME",
];

/// The environment of the bench window and its service: an allow-list of inherited variables, a
/// fixed PATH, and every state path under `run_dir`.
pub(crate) fn private_env(run_dir: &Path, inherited: &[(String, String)]) -> Vec<(String, String)> {
    let mut env: Vec<(String, String)> = inherited
        .iter()
        .filter(|(k, _)| INHERITED.contains(&k.as_str()))
        .cloned()
        .collect();
    let path = |p: &str| run_dir.join(p).to_string_lossy().into_owned();
    env.extend([
        ("PATH".into(), SAFE_PATH.into()),
        ("HOME".into(), path("h")),
        ("SHELL".into(), "/bin/sh".into()),
        (
            "XDG_RUNTIME_DIR".into(),
            run_dir.to_string_lossy().into_owned(),
        ),
        ("XDG_STATE_HOME".into(), path("st")),
        ("SEYAL_STATE_DIR".into(), path("st")),
        ("SEYAL_SOCKET".into(), path("core.sock")),
    ]);
    env
}

pub(crate) fn trace_path(run_dir: &Path) -> PathBuf {
    run_dir.join("trace.jsonl")
}

/// Lower-case hex SHA-256 of a file.
pub(crate) fn sha256_file(path: &Path) -> std::io::Result<String> {
    let mut file = fs::File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 64 * 1024];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect())
}

/// The output-load program: a fixed line forever, started by absolute path.
pub(crate) const FLOOD_PROGRAM: &str = "/usr/bin/yes";
const FLOOD_ARGV: [&str; 2] = [FLOOD_PROGRAM, "seyal-latency-bench output load"];

/// The pane streaming output while keys are timed.
pub(crate) struct Flood {
    session: String,
}

/// The focused pane of the active tab of the active workspace in a `layout.get` reply.
pub(crate) fn typing_pane(layout: &Value) -> Option<String> {
    let model = &layout["model"];
    let workspace =
        model["workspaces"].get(usize::try_from(model["active_workspace"].as_u64()?).ok()?)?;
    let tab = workspace["tabs"].get(usize::try_from(workspace["active_tab"].as_u64()?).ok()?)?;
    tab["focus"].as_str().map(str::to_string)
}

/// The output counter of `session` in a `session.list` reply.
pub(crate) fn generation_of(list: &Value, session: &str) -> Option<u64> {
    list.as_array()?
        .iter()
        .find(|s| s["session"].as_str() == Some(session))?["generation"]
        .as_u64()
}

/// A running bench window.
pub(crate) struct Bench {
    pub(crate) child: Child,
    pub(crate) seyal: PathBuf,
    /// SHA-256 of the binary at launch (checked again before it is run for `--ctl`).
    pub(crate) sha256: String,
    pub(crate) run_dir: PathBuf,
    env: Vec<(String, String)>,
    finished: bool,
}

impl Bench {
    /// Creates the private directory (mode 0700), writes the fixed config and starts the window,
    /// provided the binary's SHA-256 is `expected_sha256`. `seyal` must already be canonical.
    pub(crate) fn launch(
        home: &Path,
        seyal: &Path,
        expected_sha256: &str,
    ) -> std::io::Result<Bench> {
        let sha256 = sha256_file(seyal)?;
        if !sha256.eq_ignore_ascii_case(expected_sha256) {
            return Err(std::io::Error::other(format!(
                "refusing to launch {}: its SHA-256 is {sha256}, not the expected {expected_sha256}",
                seyal.display()
            )));
        }
        let run_dir = state::root(home).join("run");
        let mut dirs = fs::DirBuilder::new();
        dirs.recursive(true).mode(0o700);
        // The run directory is this helper's own fixed subdirectory; a leftover from a crashed
        // run (no state file refers to it) is replaced.
        if run_dir.exists() {
            fs::remove_dir_all(&run_dir)?;
        }
        dirs.create(run_dir.join("h/.config/seyal"))?;
        dirs.create(run_dir.join("st"))?;
        fs::write(run_dir.join("h/.config/seyal/config.toml"), CONFIG)?;
        let inherited: Vec<(String, String)> = std::env::vars().collect();
        let mut env = private_env(&run_dir, &inherited);
        env.push((
            "SEYAL_PERF_TRACE".into(),
            trace_path(&run_dir).to_string_lossy().into_owned(),
        ));
        let stderr = fs::File::create(run_dir.join("stderr.txt"))?;
        let child = Command::new(seyal)
            .env_clear()
            .envs(env.iter().map(|(k, v)| (k, v)))
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(stderr)
            .spawn()?;
        let bench = Bench {
            child,
            seyal: seyal.to_path_buf(),
            sha256,
            run_dir,
            env,
            finished: false,
        };
        // The file could have been swapped between the check and the exec: look again now.
        if sha256_file(seyal)? != bench.sha256 {
            return Err(std::io::Error::other(
                "the Seyal binary changed while it was being launched",
            ));
        }
        Ok(bench)
    }

    pub(crate) fn pid(&self) -> i32 {
        i32::try_from(self.child.id()).unwrap_or(0)
    }

    /// Whether the window process is still running.
    pub(crate) fn alive(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }

    /// The trace the window has written so far.
    pub(crate) fn trace(&self) -> seyal_trace::TraceSummary {
        seyal_trace::parse(&fs::read_to_string(trace_path(&self.run_dir)).unwrap_or_default())
    }

    /// Waits for the window to draw its first shell content.
    pub(crate) fn wait_for_content(&mut self, limit: Duration) -> std::io::Result<()> {
        let end = Instant::now() + limit;
        while Instant::now() < end {
            if !self.alive() {
                return Err(std::io::Error::other(
                    "the Seyal window exited during start-up",
                ));
            }
            if self.trace().marks_us.contains_key("first_shell_content") {
                return Ok(());
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        Err(std::io::Error::other(
            "no first_shell_content within the start-up limit",
        ))
    }

    /// Calls a Seyal action through `seyal-term --ctl` in the bench environment.
    pub(crate) fn ctl(&self, action: &str, params: &Value) -> std::io::Result<Value> {
        let out = Command::new(&self.seyal)
            .env_clear()
            .envs(self.env.iter().map(|(k, v)| (k, v)))
            .args(["--ctl", action, &params.to_string()])
            .stdin(Stdio::null())
            .output()?;
        if !out.status.success() {
            return Err(std::io::Error::other(format!(
                "{action} failed: {}",
                String::from_utf8_lossy(&out.stderr).trim()
            )));
        }
        serde_json::from_slice(&out.stdout)
            .map_err(|e| std::io::Error::other(format!("{action} gave unreadable output: {e}")))
    }

    /// The id of the window's first session.
    pub(crate) fn first_session(&self) -> std::io::Result<String> {
        self.ctl("session.list", &Value::Object(Default::default()))?
            .as_array()
            .and_then(|all| all.first())
            .and_then(|s| s.get("session"))
            .and_then(Value::as_str)
            .map(str::to_string)
            .ok_or_else(|| std::io::Error::other("the window has no session"))
    }

    /// The visible screen text of a session.
    pub(crate) fn screen_text(&self, session: &str) -> std::io::Result<String> {
        self.ctl("session.read", &serde_json::json!({ "session": session }))?
            .get("text")
            .and_then(Value::as_str)
            .map(str::to_string)
            .ok_or_else(|| std::io::Error::other("session.read had no text"))
    }

    /// Opens the output-load pane beside the typing pane and returns focus to the typing pane.
    /// The pane runs `FLOOD_PROGRAM` by argv, so nothing is typed into the shell being timed.
    /// Closing the window and service kills it (a session's child is killed when it is dropped).
    pub(crate) fn start_flood(&self) -> std::io::Result<Flood> {
        let empty = Value::Object(Default::default());
        let typing = typing_pane(&self.ctl("layout.get", &empty)?)
            .ok_or_else(|| std::io::Error::other("layout.get names no focused typing pane"))?;
        let made = self.ctl(
            "pane.new",
            &serde_json::json!({ "argv": FLOOD_ARGV, "dir": "right" }),
        )?;
        let Some(session) = made.get("session").and_then(Value::as_str) else {
            return Err(std::io::Error::other("pane.new named no session"));
        };
        // The new pane takes focus; every key must still go to the typing pane.
        self.ctl("pane.focus", &serde_json::json!({ "pane": typing }))?;
        let now = typing_pane(&self.ctl("layout.get", &empty)?);
        if now.as_deref() != Some(typing.as_str()) {
            return Err(std::io::Error::other(
                "the typing pane did not get focus back after the output-load pane opened",
            ));
        }
        Ok(Flood {
            session: session.to_string(),
        })
    }

    /// The flood session's output counter (it grows with every chunk the program writes).
    pub(crate) fn flood_generation(&self, flood: &Flood) -> std::io::Result<u64> {
        let list = self.ctl("session.list", &Value::Object(Default::default()))?;
        generation_of(&list, &flood.session)
            .ok_or_else(|| std::io::Error::other("the output-load session is gone"))
    }

    /// Whether the flood's output advances within `limit`.
    pub(crate) fn flood_running(&self, flood: &Flood, limit: Duration) -> bool {
        let end = Instant::now() + limit;
        let Ok(before) = self.flood_generation(flood) else {
            return false;
        };
        while Instant::now() < end {
            std::thread::sleep(Duration::from_millis(100));
            if self
                .flood_generation(flood)
                .is_ok_and(|after| after > before)
            {
                return true;
            }
        }
        false
    }

    /// Ends the window and its service and removes the private directory.
    pub(crate) fn shutdown(mut self) -> std::io::Result<()> {
        self.finished = true;
        stop_processes(
            &self.seyal,
            Some(&self.sha256),
            &self.run_dir,
            Some(&mut self.child),
        )
    }
}

impl Drop for Bench {
    /// A panic or early return still ends the window. (A signal that kills the helper does not
    /// run this; `stop` cleans up after it.)
    fn drop(&mut self) {
        if !self.finished {
            let _ = stop_processes(
                &self.seyal,
                Some(&self.sha256),
                &self.run_dir,
                Some(&mut self.child),
            );
        }
    }
}

/// The last non-empty line of a screen text (the prompt line before anything is typed).
pub(crate) fn last_line(text: &str) -> Option<&str> {
    text.lines().rfind(|l| !l.trim().is_empty())
}

/// Stops a bench window by handle or by recorded pid, then its service, then removes `run_dir`.
/// The service is stopped by running `seyal` only when its hash is still `expected_sha256`.
fn stop_processes(
    seyal: &Path,
    expected_sha256: Option<&str>,
    run_dir: &Path,
    child: Option<&mut Child>,
) -> std::io::Result<()> {
    if let Some(child) = child {
        let _ = child.kill();
        let _ = child.wait();
    }
    if expected_sha256.is_some_and(|want| sha256_file(seyal).is_ok_and(|have| have == want)) {
        let inherited: Vec<(String, String)> = std::env::vars().collect();
        let env = private_env(run_dir, &inherited);
        let _ = Command::new(seyal)
            .env_clear()
            .envs(env.iter().map(|(k, v)| (k, v)))
            .arg("--stop-all")
            .stdin(Stdio::null())
            .output();
    }
    match fs::remove_dir_all(run_dir) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

/// `stop`: ends a bench window recorded by an earlier `run` (for example one that crashed).
/// The directory removed is always `<home>/.seyal-latency-bench/run`, never a path read from the
/// state file, and the recorded binary is run only if its hash is unchanged.
pub(crate) fn stop_recorded(home: &Path) -> std::io::Result<String> {
    let Some(recorded) = state::read(home)? else {
        return Ok("no bench window is recorded; nothing to stop".to_string());
    };
    let run_dir = state::run_dir(home);
    let name = Path::new(&recorded.seyal)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let comm = Command::new(PS)
        .args(["-o", "comm=", "-p", &recorded.pid.to_string()])
        .env_clear()
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .unwrap_or_default();
    // Only a process that still is the recorded binary is signalled: a recycled pid is not ours.
    let killed = !name.is_empty() && comm.ends_with(&name);
    if killed {
        let pid = recorded.pid.to_string();
        let _ = Command::new(KILL)
            .args(["-TERM", &pid])
            .env_clear()
            .status();
        std::thread::sleep(Duration::from_millis(300));
        let _ = Command::new(KILL)
            .args(["-KILL", &pid])
            .env_clear()
            .output();
    }
    let binary_ok = sha256_file(Path::new(&recorded.seyal)).is_ok_and(|h| h == recorded.sha256);
    stop_processes(
        Path::new(&recorded.seyal),
        binary_ok.then_some(recorded.sha256.as_str()),
        &run_dir,
        None,
    )?;
    state::clear(home)?;
    Ok(format!(
        "bench window {} (pid {}); service {}; {} removed",
        if killed {
            "stopped"
        } else {
            "was already gone"
        },
        recorded.pid,
        if binary_ok {
            "stopped"
        } else {
            "not contacted (the recorded binary changed or is gone)"
        },
        run_dir.display()
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pairs(list: &[(&str, &str)]) -> Vec<(String, String)> {
        list.iter()
            .map(|(k, v)| ((*k).into(), (*v).into()))
            .collect()
    }

    #[test]
    fn private_env_is_an_allow_list_with_a_fixed_path() {
        let inherited = pairs(&[
            ("PATH", "/evil/bin"),
            ("HOME", "/Users/someone"),
            ("SHELL", "/bin/zsh"),
            ("ENV", "/rc"),
            ("DYLD_INSERT_LIBRARIES", "/x.dylib"),
            ("SSH_AUTH_SOCK", "/agent"),
            ("SEYAL_CONFIG", "/x"),
            ("XDG_CONFIG_HOME", "/y"),
            ("LANG", "en_US.UTF-8"),
            ("TERM", "xterm"),
        ]);
        let env = private_env(Path::new("/r"), &inherited);
        let get = |k: &str| env.iter().find(|(n, _)| n == k).map(|(_, v)| v.as_str());
        assert_eq!(get("PATH"), Some(SAFE_PATH));
        assert_eq!(get("HOME"), Some("/r/h"));
        assert_eq!(get("SHELL"), Some("/bin/sh"));
        assert_eq!(get("SEYAL_SOCKET"), Some("/r/core.sock"));
        assert_eq!(get("SEYAL_STATE_DIR"), Some("/r/st"));
        assert_eq!(get("LANG"), Some("en_US.UTF-8"));
        for dropped in [
            "ENV",
            "DYLD_INSERT_LIBRARIES",
            "SSH_AUTH_SOCK",
            "SEYAL_CONFIG",
            "XDG_CONFIG_HOME",
        ] {
            assert_eq!(get(dropped), None, "{dropped}");
        }
        for single in ["PATH", "HOME", "SHELL"] {
            assert_eq!(env.iter().filter(|(k, _)| k == single).count(), 1);
        }
        assert!(
            !env.iter()
                .any(|(_, v)| v.contains("someone") || v.contains("evil"))
        );
    }

    #[test]
    fn hashing_matches_a_known_digest_and_a_changed_file_differs() {
        let dir = std::env::temp_dir().join(format!("latbench-hash-{}", std::process::id()));
        fs::create_dir_all(&dir).expect("dir");
        let file = dir.join("bin");
        fs::write(&file, b"abc").expect("write");
        let digest = sha256_file(&file).expect("hash");
        assert_eq!(
            digest,
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        fs::write(&file, b"abd").expect("write");
        assert_ne!(sha256_file(&file).expect("hash"), digest);
        let _ = fs::remove_file(&file);
        let _ = fs::remove_dir(&dir);
    }

    #[test]
    fn launch_refuses_a_binary_with_the_wrong_hash_before_starting_anything() {
        let dir = std::env::temp_dir().join(format!("latbench-launch-{}", std::process::id()));
        fs::create_dir_all(&dir).expect("dir");
        let file = dir.join("fake-seyal");
        fs::write(&file, b"#!/bin/sh\nexit 0\n").expect("write");
        let wrong = "0".repeat(64);
        let error = Bench::launch(&dir, &file, &wrong)
            .err()
            .expect("must refuse");
        assert!(error.to_string().contains("refusing to launch"));
        assert!(!state::root(&dir).join("run").exists());
        let _ = fs::remove_file(&file);
        let _ = fs::remove_dir(&dir);
    }

    #[test]
    fn the_prompt_is_the_last_non_empty_line() {
        assert_eq!(last_line("a\n\nsh-3.2$ \n   \n"), Some("sh-3.2$ "));
        assert_eq!(last_line("\n \n"), None);
    }

    #[test]
    fn the_typing_pane_is_the_focus_of_the_active_tab() {
        let layout = serde_json::json!({"model": {"active_workspace": 1, "workspaces": [
            {"active_tab": 0, "tabs": [{"focus": "p9"}]},
            {"active_tab": 1, "tabs": [{"focus": "p1"}, {"focus": "p2"}]}]}});
        assert_eq!(typing_pane(&layout).as_deref(), Some("p2"));
        assert_eq!(typing_pane(&serde_json::json!({"model": {}})), None);
        let unfocused = serde_json::json!({"model": {"active_workspace": 0,
            "workspaces": [{"active_tab": 0, "tabs": [{"focus": null}]}]}});
        assert_eq!(typing_pane(&unfocused), None);
    }

    #[test]
    fn the_flood_generation_is_read_by_session_id() {
        let list = serde_json::json!([
            {"session": "s1", "generation": 4}, {"session": "s2", "generation": 90}]);
        assert_eq!(generation_of(&list, "s2"), Some(90));
        assert_eq!(generation_of(&list, "s3"), None);
        assert_eq!(generation_of(&serde_json::json!({}), "s1"), None);
    }

    #[test]
    fn the_flood_is_started_by_argv_with_an_absolute_program() {
        assert!(FLOOD_PROGRAM.starts_with('/'));
        assert_eq!(FLOOD_ARGV[0], FLOOD_PROGRAM);
    }

    #[test]
    fn the_fixed_config_turns_the_blink_off() {
        assert!(CONFIG.contains("cursor_blink = false"));
    }
}
