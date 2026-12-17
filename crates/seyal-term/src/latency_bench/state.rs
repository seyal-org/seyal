//! The one small file that lets `stop` (and `check`) find a bench window started by `run`:
//! which process and which binary (and its hash). The run directory is derived, not stored.

use std::{
    fs, io,
    path::{Path, PathBuf},
};

use serde_json::{Value, json};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct State {
    pub(crate) pid: i32,
    pub(crate) seyal: String,
    pub(crate) sha256: String,
}

/// The helper's directory inside the account's own home.
pub(crate) fn root(home: &Path) -> PathBuf {
    home.join(".seyal-latency-bench")
}

/// The private run directory: always derived from the home, never read from the state file.
pub(crate) fn run_dir(home: &Path) -> PathBuf {
    root(home).join("run")
}

pub(crate) fn file(home: &Path) -> PathBuf {
    root(home).join("state.json")
}

pub(crate) fn write(home: &Path, state: &State) -> io::Result<()> {
    let value = json!({
        "pid": state.pid, "seyal": state.seyal,
        "sha256": state.sha256,
    });
    fs::write(file(home), value.to_string())
}

/// `Ok(None)` when no run is recorded; an unreadable or malformed file is an error, never ignored.
pub(crate) fn read(home: &Path) -> io::Result<Option<State>> {
    let text = match fs::read_to_string(file(home)) {
        Ok(text) => text,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    };
    let bad =
        |what: &str| io::Error::new(io::ErrorKind::InvalidData, format!("state file: {what}"));
    let v: Value = serde_json::from_str(&text).map_err(|_| bad("not JSON"))?;
    let text_of = |key: &str| v.get(key).and_then(Value::as_str).map(str::to_string);
    Ok(Some(State {
        pid: v
            .get("pid")
            .and_then(Value::as_i64)
            .and_then(|p| i32::try_from(p).ok())
            .filter(|p| *p > 1)
            .ok_or_else(|| bad("bad pid"))?,
        seyal: text_of("seyal").ok_or_else(|| bad("missing seyal"))?,
        sha256: text_of("sha256")
            .filter(|h| h.len() == 64 && h.bytes().all(|b| b.is_ascii_hexdigit()))
            .ok_or_else(|| bad("missing or malformed sha256"))?,
    }))
}

pub(crate) fn clear(home: &Path) -> io::Result<()> {
    match fs::remove_file(file(home)) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A unique directory under the test's own temporary root (removed file by file).
    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("latbench-{name}-{}", std::process::id()));
        fs::create_dir_all(root(&dir)).expect("scratch dir");
        dir
    }

    fn cleanup(home: &Path) {
        let _ = clear(home);
        let _ = fs::remove_dir(root(home));
        let _ = fs::remove_dir(home);
    }

    fn sample() -> State {
        State {
            pid: 4242,
            seyal: "/bin/seyal-term".into(),
            sha256: "ab".repeat(32),
        }
    }

    #[test]
    fn a_written_state_reads_back_and_clears() {
        let home = scratch("rw");
        assert_eq!(read(&home).expect("read"), None);
        write(&home, &sample()).expect("write");
        assert_eq!(read(&home).expect("read"), Some(sample()));
        clear(&home).expect("clear");
        assert_eq!(read(&home).expect("read"), None);
        clear(&home).expect("clearing twice is fine");
        cleanup(&home);
    }

    #[test]
    fn the_run_directory_ignores_whatever_the_state_file_says() {
        let home = scratch("derive");
        let text = format!(
            r#"{{"pid":50,"seyal":"s","sha256":"{}","run_dir":"/etc"}}"#,
            "ab".repeat(32)
        );
        fs::write(file(&home), text).expect("write");
        assert!(read(&home).expect("read").is_some());
        assert_eq!(run_dir(&home), root(&home).join("run"));
        cleanup(&home);
    }

    #[test]
    fn damaged_state_is_an_error_not_a_missing_run() {
        let home = scratch("bad");
        for text in [
            "nope",
            r#"{"pid":1,"seyal":"s"}"#,
            r#"{"pid":5}"#,
            r#"{"pid":50,"seyal":"s","sha256":"zz"}"#,
            r#"{"pid":50,"seyal":"s","run_dir":"/etc"}"#,
        ] {
            fs::write(file(&home), text).expect("write");
            assert!(read(&home).is_err(), "{text}");
        }
        cleanup(&home);
    }
}
