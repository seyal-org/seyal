//! Launching, driving over `--ctl`, and stopping the Seyal bench window. Everything about the
//! private environment lives here: a fresh HOME, no inherited `SEYAL_*` or `XDG_*` variables, a
//! plain `/bin/sh` with no rc files, a fixed ASCII fixture, and a trace file the window writes.

use std::{
    fs,
    os::unix::fs::DirBuilderExt,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};

use serde_json::Value;

use crate::{seyal_trace, state};

/// Fixed settings for the bench window: no cursor blink, so the watched cell is quiet.
const CONFIG: &str = "[term]\ncursor_blink = false\n";

/// The environment of the bench window and its service: the caller's variables except
/// `SEYAL_*` and `XDG_*`, with every state path moved under `run_dir`.
pub(crate) fn private_env(run_dir: &Path, inherited: &[(String, String)]) -> Vec<(String, String)> {
    let mut env: Vec<(String, String)> = inherited
        .iter()
        .filter(|(k, _)| !k.starts_with("SEYAL_") && !k.starts_with("XDG_") && k != "ENV")
        .cloned()
        .collect();
    env.retain(|(k, _)| !matches!(k.as_str(), "HOME" | "SHELL"));
    let path = |p: &str| run_dir.join(p).to_string_lossy().into_owned();
    env.extend([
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

/// A running bench window.
pub(crate) struct Bench {
    pub(crate) child: Child,
    pub(crate) seyal: PathBuf,
    pub(crate) run_dir: PathBuf,
    env: Vec<(String, String)>,
}

impl Bench {
    /// Creates the private directory (mode 0700), writes the fixed config and starts the window.
    pub(crate) fn launch(home: &Path, seyal: &Path) -> std::io::Result<Bench> {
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
        Ok(Bench {
            child,
            seyal: seyal.to_path_buf(),
            run_dir,
            env,
        })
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

    /// Ends the window and its service and removes the private directory.
    pub(crate) fn shutdown(mut self) -> std::io::Result<()> {
        stop_processes(&self.seyal, &self.run_dir, Some(&mut self.child))
    }
}

/// The last non-empty line of a screen text (the prompt line before anything is typed).
pub(crate) fn last_line(text: &str) -> Option<&str> {
    text.lines().rfind(|l| !l.trim().is_empty())
}

/// Stops a bench window by handle or by recorded pid, then its service, then removes `run_dir`.
fn stop_processes(seyal: &Path, run_dir: &Path, child: Option<&mut Child>) -> std::io::Result<()> {
    if let Some(child) = child {
        let _ = child.kill();
        let _ = child.wait();
    }
    let inherited: Vec<(String, String)> = std::env::vars().collect();
    let env = private_env(run_dir, &inherited);
    let _ = Command::new(seyal)
        .env_clear()
        .envs(env.iter().map(|(k, v)| (k, v)))
        .arg("--stop-all")
        .stdin(Stdio::null())
        .output();
    match fs::remove_dir_all(run_dir) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

/// `stop`: ends a bench window recorded by an earlier `run` (for example one that crashed).
/// Returns a line describing what was done.
pub(crate) fn stop_recorded(home: &Path) -> std::io::Result<String> {
    let Some(recorded) = state::read(home)? else {
        return Ok("no bench window is recorded; nothing to stop".to_string());
    };
    let name = Path::new(&recorded.seyal)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let comm = Command::new("ps")
        .args(["-o", "comm=", "-p", &recorded.pid.to_string()])
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .unwrap_or_default();
    // Only a process that still is the recorded binary is signalled: a recycled pid is not ours.
    let killed = !name.is_empty() && comm.ends_with(&name);
    if killed {
        let _ = Command::new("kill")
            .args(["-TERM", &recorded.pid.to_string()])
            .status();
        std::thread::sleep(Duration::from_millis(300));
        let _ = Command::new("kill")
            .args(["-KILL", &recorded.pid.to_string()])
            .output();
    }
    stop_processes(Path::new(&recorded.seyal), &recorded.run_dir, None)?;
    state::clear(home)?;
    Ok(format!(
        "bench window {} (pid {}), its service and {} removed",
        if killed {
            "stopped"
        } else {
            "was already gone"
        },
        recorded.pid,
        recorded.run_dir.display()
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
    fn private_env_drops_inherited_state_and_points_everything_into_the_run_dir() {
        let inherited = pairs(&[
            ("PATH", "/usr/bin"),
            ("HOME", "/Users/someone"),
            ("SHELL", "/bin/zsh"),
            ("ENV", "/rc"),
            ("SEYAL_CONFIG", "/x"),
            ("SEYAL_SOCKET", "/live.sock"),
            ("XDG_CONFIG_HOME", "/y"),
        ]);
        let env = private_env(Path::new("/r"), &inherited);
        let get = |k: &str| env.iter().find(|(n, _)| n == k).map(|(_, v)| v.as_str());
        assert_eq!(get("PATH"), Some("/usr/bin"));
        assert_eq!(get("HOME"), Some("/r/h"));
        assert_eq!(get("SHELL"), Some("/bin/sh"));
        assert_eq!(get("SEYAL_SOCKET"), Some("/r/core.sock"));
        assert_eq!(get("SEYAL_STATE_DIR"), Some("/r/st"));
        assert_eq!(get("SEYAL_CONFIG"), None);
        assert_eq!(get("XDG_CONFIG_HOME"), None);
        assert_eq!(get("ENV"), None);
        assert_eq!(env.iter().filter(|(k, _)| k == "HOME").count(), 1);
        assert!(
            !env.iter()
                .any(|(_, v)| v.contains("someone") || v.contains("live.sock"))
        );
    }

    #[test]
    fn the_prompt_is_the_last_non_empty_line() {
        assert_eq!(last_line("a\n\nsh-3.2$ \n   \n"), Some("sh-3.2$ "));
        assert_eq!(last_line("\n \n"), None);
    }

    #[test]
    fn the_fixed_config_turns_the_blink_off() {
        assert!(CONFIG.contains("cursor_blink = false"));
    }
}
