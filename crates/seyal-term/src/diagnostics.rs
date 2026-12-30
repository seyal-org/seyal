//! Local diagnostics for bug reports, in place of telemetry (docs/design/diagnostics.md).
//!
//! Nothing here leaves the machine: panics are kept in a small owner-only file in the state
//! directory, and `app.diagnostics` returns Core's redacted bundle with the client's view (build,
//! the GPU adapter each window rendered with, recent panics) for the user to read and attach.

use std::{
    io::Write,
    path::{Path, PathBuf},
    sync::Arc,
};

use serde_json::{Value, json};
use seyal_core::runtime::{ActionSpec, Runtime};
use seyal_protocol::ErrorBody;
use seyal_protocol::limits::{CONTROL_FRAME_BYTES, DIAGNOSTICS_INLINE_BYTES};

use super::windows::Windows;

/// Panics kept; older ones are dropped.
const MAX_RECORDS: usize = 20;
/// Longest panic message kept, in characters.
const MAX_MESSAGE: usize = 200;
const FILE: &str = "crashes.jsonl";
/// Windows listed in `app.diagnostics`.
const MAX_WINDOWS: usize = 8;
/// The client section's share of one control reply: what Core's inline bundle leaves, less room
/// for this report's fixed fields and the reply envelope.
const CLIENT_BYTES: usize = CONTROL_FRAME_BYTES - DIAGNOSTICS_INLINE_BYTES - 2048;
/// Internal events the window keeps for a bug report instead of showing them (queue full, focus
/// changed under a request): see [`note`].
const NOTES_FILE: &str = "client-notes.jsonl";
const MAX_NOTES: usize = 50;
/// Notes are written to disk in one batch this long after the first of them.
const NOTE_WRITE_EVERY: std::time::Duration = std::time::Duration::from_secs(1);

/// Where panics are recorded: beside the default runtime state (`SEYAL_STATE_DIR` redirects it,
/// as tests do). Named sessions share this one file, which is also where the user looks.
fn crash_file() -> PathBuf {
    Runtime::default_state_path()
        .parent()
        .map_or_else(|| PathBuf::from("."), Path::to_path_buf)
        .join(FILE)
}

/// Records every panic of this process (`role`: window, service, ctl...) before the previous
/// hook runs. Claim the profile only when a panic needs a record.
pub(super) fn record_panics(role: &'static str) {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let message = info
            .payload()
            .downcast_ref::<&str>()
            .map(|s| (*s).to_owned())
            .or_else(|| info.payload().downcast_ref::<String>().cloned())
            .unwrap_or_default();
        let location = info
            .location()
            .map(|l| format!("{}:{}", l.file(), l.line()));
        let thread = std::thread::current().name().map(str::to_owned);
        if seyal_core::redact::panic_literals_loaded()
            && Runtime::claim_default_state_channel().is_ok()
        {
            let entry = record(role, location.as_deref(), thread.as_deref(), &message);
            let _ = append(&crash_file(), &entry, MAX_RECORDS);
        }
        previous(info);
    }));
}

struct Notes {
    ring: std::collections::VecDeque<Value>,
}

static NOTES: std::sync::Mutex<Notes> = std::sync::Mutex::new(Notes {
    ring: std::collections::VecDeque::new(),
});
/// A write is already waiting to happen: later notes join it.
static WRITE_PENDING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Records an internal event of the window that a person cannot act on (a full queue, a focus
/// change that overtook a request). It is kept, bounded, for `app.diagnostics`; it is never
/// shown. The same kind again in a row is one entry with a count, so a storm cannot flood it.
/// The caller only touches memory: the file is written by a short-lived thread at most once a
/// second, covering every note since the last write, whatever its kind.
pub(super) fn note(kind: &'static str, detail: &str) {
    let at_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64);
    {
        let mut guard = NOTES.lock().unwrap_or_else(|e| e.into_inner());
        let notes = &mut *guard;
        if let Some(last) = notes.ring.back_mut().filter(|n| n["kind"] == kind) {
            let count = last["count"].as_u64().unwrap_or(1).saturating_add(1);
            last["count"] = json!(count);
            last["at_ms"] = json!(at_ms);
        } else {
            let detail: String = detail.chars().take(MAX_MESSAGE).collect();
            notes.ring.push_back(json!({
                "at_ms": at_ms,
                "kind": kind,
                "detail": detail,
                "count": 1,
            }));
            while notes.ring.len() > MAX_NOTES {
                notes.ring.pop_front();
            }
        }
    }
    // Tests never touch the user's state directory.
    if !cfg!(test)
        && !WRITE_PENDING.swap(true, std::sync::atomic::Ordering::AcqRel)
        && std::thread::Builder::new()
            .name("client-notes".into())
            .spawn(|| {
                std::thread::sleep(NOTE_WRITE_EVERY);
                WRITE_PENDING.store(false, std::sync::atomic::Ordering::Release);
                let snapshot: Vec<Value> = NOTES
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .ring
                    .iter()
                    .cloned()
                    .collect();
                let all: Vec<&Value> = snapshot.iter().collect();
                if Runtime::claim_default_state_channel().is_ok() {
                    let _ = write_all(&notes_file(), &all);
                }
            })
            .is_err()
    {
        WRITE_PENDING.store(false, std::sync::atomic::Ordering::Release);
    }
}

fn notes_file() -> PathBuf {
    crash_file().with_file_name(NOTES_FILE)
}

/// Replaces the notes file with `entries` (write-then-rename, owner-only).
fn write_all(path: &Path, entries: &[&Value]) -> std::io::Result<()> {
    use std::os::unix::fs::OpenOptionsExt;
    let tmp = path.with_extension("jsonl.tmp");
    let _ = std::fs::remove_file(&tmp);
    let mut f = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&tmp)?;
    for entry in entries {
        writeln!(f, "{entry}")?;
    }
    f.sync_all()?;
    std::fs::rename(&tmp, path)
}

/// The notes kept in this process, oldest first (tests read what a code path reported).
#[cfg(test)]
pub(super) fn recent_notes() -> Vec<Value> {
    let notes = NOTES.lock().unwrap_or_else(|e| e.into_inner());
    notes.ring.iter().cloned().collect()
}

/// One panic as a record: masked secrets, home shortened to `~`, message bounded.
fn record(role: &str, location: Option<&str>, thread: Option<&str>, message: &str) -> Value {
    let clean = |s: &str| shorten_home(&seyal_core::redact::scrub_panic_text(s));
    let message: String = clean(message).chars().take(MAX_MESSAGE).collect();
    let at_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64);
    json!({
        "at_ms": at_ms,
        "version": env!("CARGO_PKG_VERSION"),
        "role": role,
        "thread": thread.map(clean),
        "location": location.map(clean),
        "message": message,
    })
}

fn shorten_home(text: &str) -> String {
    match std::env::var("HOME") {
        Ok(home) if home.len() > 1 => text.replace(&home, "~"),
        _ => text.to_owned(),
    }
}

/// Appends `entry`, keeping the newest `max` lines. Write-then-rename, owner-only, so a crash
/// while writing leaves the old file or the new one.
fn append(path: &Path, entry: &Value, max: usize) -> std::io::Result<()> {
    use std::os::unix::fs::OpenOptionsExt;
    let old = std::fs::read_to_string(path).unwrap_or_default();
    let mut lines: Vec<&str> = old.lines().filter(|l| !l.trim().is_empty()).collect();
    let new = entry.to_string();
    lines.push(&new);
    let keep = &lines[lines.len().saturating_sub(max)..];
    let tmp = path.with_extension("jsonl.tmp");
    let _ = std::fs::remove_file(&tmp);
    let mut f = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&tmp)?;
    for line in keep {
        writeln!(f, "{line}")?;
    }
    f.sync_all()?;
    std::fs::rename(&tmp, path)
}

/// The recorded panics, oldest first; unreadable lines are skipped.
fn read_records(path: &Path) -> Vec<Value> {
    std::fs::read_to_string(path)
        .unwrap_or_default()
        .lines()
        .filter_map(|l| serde_json::from_str(l).ok())
        .collect()
}

fn redact_json_strings(rt: &Runtime, value: Value) -> Value {
    match value {
        Value::String(s) => json!(rt.redact_text(&s)),
        Value::Array(items) => Value::Array(
            items
                .into_iter()
                .map(|item| redact_json_strings(rt, item))
                .collect(),
        ),
        Value::Object(items) => Value::Object(
            items
                .into_iter()
                .map(|(key, value)| (rt.redact_text(&key), redact_json_strings(rt, value)))
                .collect(),
        ),
        other => other,
    }
}

/// The adapter a window renders with, as the window reports it to the service.
pub(super) fn gpu_json(info: &wgpu::AdapterInfo, hardware: bool) -> Value {
    json!({
        "name": info.name,
        "backend": format!("{:?}", info.backend),
        "device_type": format!("{:?}", info.device_type),
        "driver": info.driver,
        "driver_info": info.driver_info,
        "hardware": hardware,
    })
}

/// Keeps only the known adapter fields, as bounded strings: a report is untrusted input.
pub(super) fn sanitize_gpu(gpu: &Value) -> Option<Value> {
    let o = gpu.as_object()?;
    let mut out = serde_json::Map::new();
    for key in ["name", "backend", "device_type", "driver", "driver_info"] {
        if let Some(s) = o.get(key).and_then(Value::as_str) {
            out.insert(key.into(), json!(s.chars().take(128).collect::<String>()));
        }
    }
    if let Some(h) = o.get("hardware").and_then(Value::as_bool) {
        out.insert("hardware".into(), json!(h));
    }
    (!out.is_empty()).then_some(Value::Object(out))
}

/// Keeps only the known colour facts of a window's report, bounded: it is untrusted input.
pub(super) fn sanitize_theme(theme: &Value) -> Option<Value> {
    let o = theme.as_object()?;
    let mut out = serde_json::Map::new();
    for key in ["background", "foreground", "source"] {
        if let Some(s) = o.get(key).and_then(Value::as_str) {
            out.insert(key.into(), json!(s.chars().take(32).collect::<String>()));
        }
    }
    for key in ["system_dark", "app_dark", "unresolved"] {
        if let Some(b) = o.get(key).and_then(Value::as_bool) {
            out.insert(key.into(), json!(b));
        }
    }
    (!out.is_empty()).then_some(Value::Object(out))
}

/// Holds the client section (windows and crash records, already masked) under [`CLIENT_BYTES`]:
/// every text cut to [`MAX_MESSAGE`] characters and ended with `…`, at most [`MAX_WINDOWS`]
/// windows, then the oldest records and the last windows dropped. Returns how many windows and
/// records were left out and how many texts were cut, for the report's `_truncated` marks.
fn fit_client(
    windows: &mut Value,
    crashes: &mut Value,
    notes: &mut Value,
) -> (usize, usize, usize, usize) {
    fn clip(v: &mut Value) -> usize {
        match v {
            Value::String(s) if s.chars().count() > MAX_MESSAGE => {
                *s = s.chars().take(MAX_MESSAGE).chain(['…']).collect();
                1
            }
            Value::Array(a) => a.iter_mut().map(clip).sum(),
            Value::Object(o) => o.values_mut().map(clip).sum(),
            _ => 0,
        }
    }
    let texts_cut = clip(windows) + clip(crashes) + clip(notes);
    let (w, c) = (
        windows
            .as_array_mut()
            .map(std::mem::take)
            .unwrap_or_default(),
        crashes
            .as_array_mut()
            .map(std::mem::take)
            .unwrap_or_default(),
    );
    let n = notes.as_array_mut().map(std::mem::take).unwrap_or_default();
    let (mut w, mut c, mut n) = (
        std::collections::VecDeque::from(w),
        std::collections::VecDeque::from(c),
        std::collections::VecDeque::from(n),
    );
    let mut windows_cut = w.len().saturating_sub(MAX_WINDOWS);
    w.truncate(MAX_WINDOWS);
    let mut crashes_cut = 0;
    let mut notes_cut = 0;
    let size = |q: &std::collections::VecDeque<Value>| {
        q.iter().map(|v| v.to_string().len() + 1).sum::<usize>()
    };
    let mut total = size(&w) + size(&c) + size(&n);
    while total > CLIENT_BYTES {
        // Internal notes go first, then the oldest panics, then the last windows.
        let gone = if let Some(old) = n.pop_front() {
            notes_cut += 1;
            old
        } else if let Some(old) = c.pop_front() {
            crashes_cut += 1;
            old
        } else if let Some(last) = w.pop_back() {
            windows_cut += 1;
            last
        } else {
            break;
        };
        total -= gone.to_string().len() + 1;
    }
    *windows = json!(Vec::from(w));
    *crashes = json!(Vec::from(c));
    *notes = json!(Vec::from(n));
    (windows_cut, crashes_cut, notes_cut, texts_cut)
}

/// Registers `app.diagnostics` on the service's runtime.
pub(super) fn install(rt: &Arc<Runtime>, windows: Arc<Windows>) -> Result<(), ErrorBody> {
    install_at(rt, windows, crash_file())
}

fn install_at(
    rt: &Arc<Runtime>,
    windows: Arc<Windows>,
    crash_path: PathBuf,
) -> Result<(), ErrorBody> {
    let weak = Arc::downgrade(rt);
    rt.register_untargeted_action(
        ActionSpec {
            name: "app.diagnostics",
            description: "Diagnostics for a bug report, never sent anywhere: Core's redacted diagnostics.bundle plus this build, each attached window's GPU adapter and terminal colours, recently recorded panics and client_notes (internal window events such as a full queue, kept instead of shown). Read it before sharing",
            scope: "admin",
            params: "{}",
        },
        move |_| {
            let rt = weak.upgrade().ok_or_else(|| ErrorBody {
                code: "unavailable".into(),
                message: "service is stopping".into(),
            })?;
            let core = rt.call("diagnostics.bundle", json!({}))?;
            let mut gpus = redact_json_strings(&rt, json!(windows.diagnostics()));
            let gpus_empty = gpus.as_array().is_none_or(Vec::is_empty);
            let mut crashes = redact_json_strings(&rt, json!(read_records(&crash_path)));
            let mut notes = redact_json_strings(
                &rt,
                json!(read_records(&crash_path.with_file_name(NOTES_FILE))),
            );
            let (windows_cut, crashes_cut, notes_cut, texts_cut) =
                fit_client(&mut gpus, &mut crashes, &mut notes);
            let mut report = json!({
                "schema": "seyal.app-diagnostics/1",
                "client": {
                    "version": env!("CARGO_PKG_VERSION"),
                    "platform": std::env::consts::OS,
                    "arch": std::env::consts::ARCH,
                    "windows": gpus,
                    "gpu_note": if gpus_empty { "no window is attached: open one for its GPU adapter" } else { "the adapter each attached window renders with" },
                },
                "crashes": crashes,
                "client_notes": notes,
                "core": core,
                "privacy": "local only; built-in and configured secrets masked and home shortened best effort; review before sharing",
            });
            if windows_cut > 0 {
                report["client"]["windows_truncated"] = json!(windows_cut);
            }
            if crashes_cut > 0 {
                report["crashes_truncated"] = json!(crashes_cut);
            }
            if notes_cut > 0 {
                report["client_notes_truncated"] = json!(notes_cut);
            }
            if texts_cut > 0 {
                report["text_values_truncated"] = json!(texts_cut);
            }
            Ok(report)
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let dir = crate::test_support::root().join(format!("diag-{}-{name}", std::process::id()));
        let _ = crate::test_support::remove_own(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir.join(FILE)
    }

    #[test]
    fn records_mask_configured_secrets_and_bound_the_message() {
        let long = format!("token=abc123secret {}", "x".repeat(500));
        let r = record("window", Some("src/a.rs:1"), Some("main"), &long);
        let m = r["message"].as_str().unwrap();
        assert!(!m.contains("abc123secret"), "{m}");
        assert!(m.chars().count() <= MAX_MESSAGE);
        assert_eq!(r["role"], "window");
        assert_eq!(r["location"], "src/a.rs:1");
    }

    #[test]
    fn diagnostics_export_masks_configured_crash_and_gpu_values() {
        let path = temp("export");
        let rt = Runtime::with_state(Some(path.with_file_name("layout.json")));
        rt.call(
            "privacy.config",
            json!({"redact": ["CUSTOM_EXPORT_MARKER"]}),
        )
        .unwrap();
        // An older row can predate the current masking rules.
        let entry = json!({
            "role": "legacy-test",
            "message": "legacy-message CUSTOM_EXPORT_MARKER",
        });
        append(&path, &entry, MAX_RECORDS).unwrap();
        let windows = Arc::new(Windows::default());
        windows.report(
            "synthetic",
            PathBuf::from("/tmp/synthetic.sock"),
            false,
            None,
            Some(json!({"name": "GPU-CUSTOM_EXPORT_MARKER", "driver_info": "driver CUSTOM_EXPORT_MARKER"})),
            Some(json!({"source": "CUSTOM_EXPORT_MARKER"})),
        );
        install_at(&rt, windows, path.clone()).unwrap();
        let exported = rt.call("app.diagnostics", json!({})).unwrap();
        assert_eq!(exported["crashes"][0]["role"], "legacy-test");
        assert_eq!(exported["crashes"][0]["message"], "legacy-message ***");
        assert_eq!(exported["client"]["windows"][0]["id"], "synthetic");
        assert_eq!(exported["client"]["windows"][0]["gpu"]["name"], "GPU-***");
        assert!(
            !exported.to_string().contains("CUSTOM_EXPORT_MARKER"),
            "{exported}"
        );
        let _ = crate::test_support::remove_own(path.parent().unwrap());
    }

    #[test]
    fn panic_hook_subprocess_masks_stderr_and_persisted_record() {
        const MARKER: &str = "PANIC-HOOK-CUSTOM-MARKER-82f1";
        const CHILD: &str = "SEYAL_DIAGNOSTICS_PANIC_CHILD";
        let test_name =
            "app::diagnostics::tests::panic_hook_subprocess_masks_stderr_and_persisted_record";
        if let Ok(mode) = std::env::var(CHILD) {
            if mode != "omit" {
                let state = std::env::var_os("SEYAL_STATE_DIR").unwrap();
                let state = PathBuf::from(state);
                let config = if mode == "invalid" {
                    "[".to_owned()
                } else {
                    json!([MARKER]).to_string()
                };
                std::fs::write(state.join("privacy.json"), config).unwrap();
                let _runtime = Runtime::with_state(Some(state.join("layout.json")));
                assert_eq!(
                    seyal_core::redact::panic_literals_loaded(),
                    mode != "invalid"
                );
            }
            seyal_core::redact::install_panic_hook();
            record_panics("subprocess-test");
            panic!("diagnostic payload {MARKER}");
        }
        let run_child = |mode: &str, path: &Path| {
            std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", test_name, "--nocapture"])
                .env(CHILD, mode)
                .env("SEYAL_STATE_DIR", path.parent().unwrap())
                .output()
                .unwrap()
        };
        let path = temp("panic-loaded");
        let out = run_child("loaded", &path);
        assert!(
            !out.status.success(),
            "child panic test unexpectedly passed"
        );
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(
            !stderr.contains(MARKER),
            "raw marker reached stderr: {stderr}"
        );
        assert!(
            stderr.contains("***"),
            "redacted panic missing from stderr: {stderr}"
        );
        let records = read_records(&path);
        assert_eq!(records.len(), 1, "{records:?}");
        assert!(!records[0].to_string().contains(MARKER), "{records:?}");
        assert!(records[0]["message"].as_str().unwrap().contains("***"));
        let _ = crate::test_support::remove_own(path.parent().unwrap());
        for mode in ["omit", "invalid"] {
            let path = temp(mode);
            let omitted = run_child(mode, &path);
            let omitted_stderr = String::from_utf8_lossy(&omitted.stderr);
            assert!(!omitted.status.success());
            assert!(!omitted_stderr.contains(MARKER), "{omitted_stderr}");
            assert!(
                omitted_stderr.contains("payload and backtrace omitted"),
                "{omitted_stderr}"
            );
            assert!(!path.exists(), "unqualified panic persisted a row");
            let _ = crate::test_support::remove_own(path.parent().unwrap());
        }
    }

    #[test]
    fn only_the_newest_records_are_kept_in_a_private_file() {
        use std::os::unix::fs::PermissionsExt;
        let path = temp("keep");
        for i in 0..5 {
            append(&path, &json!({"n": i}), 3).unwrap();
        }
        let kept: Vec<i64> = read_records(&path)
            .iter()
            .map(|r| r["n"].as_i64().unwrap())
            .collect();
        assert_eq!(kept, [2, 3, 4]);
        let mode = std::fs::metadata(&path).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
        let _ = crate::test_support::remove_own(path.parent().unwrap());
    }

    #[test]
    fn a_torn_line_is_skipped() {
        let path = temp("torn");
        std::fs::write(&path, "{\"n\":1}\n{\"n\":").unwrap();
        assert_eq!(read_records(&path).len(), 1);
        let _ = crate::test_support::remove_own(path.parent().unwrap());
    }

    /// #539: Core's worst case (every setting changed to a long escape-heavy value, 40 agents)
    /// with 20 windows and a full crash file of escaped and multibyte text, in every field, fits
    /// one control reply; the newest records are kept.
    #[test]
    fn a_full_report_fits_one_control_reply() {
        use seyal_protocol::{Response, encode_frame};
        let path = temp("worst");
        let rt = Runtime::with_state(Some(path.with_file_name("layout.json")));
        let heavy = "\u{1}".repeat(seyal_protocol::limits::SETTING_TEXT_BYTES);
        for r in rt
            .call("settings.list", json!({}))
            .unwrap()
            .as_array()
            .unwrap()
        {
            let (t, d) = (&r["type"], &r["default"]);
            let v = if t == "bool" {
                json!(!d.as_bool().unwrap())
            } else if let Some([a, b]) = t["int"].as_array().map(Vec::as_slice) {
                if d == b { a.clone() } else { b.clone() }
            } else if let Some(c) = t["choice"].as_array() {
                c.iter().find(|v| *v != d).cloned().unwrap_or(json!(null))
            } else {
                json!(heavy)
            };
            // Consent settings and formatted text refuse some values; they stay as they are.
            let _ = rt.call("settings.set", json!({"key": r["key"], "value": v}));
        }
        for i in 0..40 {
            let argv = ["sh", "-c", "sleep 30"];
            rt.call(
                "agent.start",
                json!({"name": format!("a{i}"), "kind": "fake", "argv": argv}),
            )
            .unwrap();
        }
        // An older file's rows are not bounded by `record`: every field is long.
        let long = "\u{1}€\"".repeat(400);
        for i in 0..MAX_RECORDS {
            let row =
                json!({"n": i, "role": long, "thread": long, "location": long, "message": long});
            append(&path, &row, MAX_RECORDS).unwrap();
        }
        let windows = Arc::new(Windows::default());
        for i in 0..20 {
            let gpu = json!({"name": "\u{1}".repeat(128), "driver_info": "€".repeat(128)});
            windows.report(
                &format!("w{i}"),
                PathBuf::from("/tmp/w.sock"),
                false,
                None,
                Some(gpu),
                sanitize_theme(&json!({"background": "#".repeat(500), "path": "x"})),
            );
        }
        install_at(&rt, windows, path.clone()).unwrap();
        let end = std::time::Instant::now() + std::time::Duration::from_secs(30);
        let explained = |i| {
            rt.call("agent.explain", json!({"agent": format!("a{i}")}))
                .is_ok()
        };
        while !(0..40).all(explained) {
            assert!(
                std::time::Instant::now() < end,
                "the agents were never detected"
            );
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        let exported = rt.call("app.diagnostics", json!({})).unwrap();
        let bytes = exported.to_string().len();
        assert!(
            exported["crashes_truncated"].as_u64().unwrap() > 0,
            "{bytes}"
        );
        assert!(exported["text_values_truncated"].as_u64().unwrap() > 0);
        let kept = exported["crashes"][0]["message"].as_str().unwrap();
        assert!(kept.ends_with('…') && kept.chars().count() == MAX_MESSAGE + 1);
        assert_eq!(
            exported["client"]["windows_truncated"],
            20 - MAX_WINDOWS as u64
        );
        let crashes = exported["crashes"].as_array().unwrap();
        assert_eq!(
            crashes.last().unwrap()["n"],
            MAX_RECORDS - 1,
            "the newest record is kept"
        );
        let reply = Response::success(u64::MAX, exported);
        assert!(
            encode_frame(&reply, CONTROL_FRAME_BYTES).is_ok(),
            "{bytes} bytes"
        );
        rt.shutdown(std::time::Duration::from_secs(5));
        let _ = crate::test_support::remove_own(path.parent().unwrap());
    }

    #[test]
    fn client_notes_are_cut_oldest_first_before_anything_else_to_fit_the_budget() {
        let big = "x".repeat(MAX_MESSAGE);
        let mut windows = json!([{"name": "gpu"}]);
        let mut crashes = json!([{"n": 1, "message": "boom"}]);
        let mut notes = json!(
            (0..CLIENT_BYTES / 150)
                .map(|n| json!({"n": n, "kind": "k", "detail": big}))
                .collect::<Vec<_>>()
        );
        let (windows_cut, crashes_cut, notes_cut, _) =
            fit_client(&mut windows, &mut crashes, &mut notes);
        assert!(notes_cut > 0);
        assert_eq!((windows_cut, crashes_cut), (0, 0), "notes go first");
        let kept = notes.as_array().unwrap();
        assert_eq!(
            kept.last().unwrap()["n"],
            CLIENT_BYTES / 150 - 1,
            "newest kept"
        );
        let total: usize = kept.iter().map(|v| v.to_string().len() + 1).sum();
        assert!(total <= CLIENT_BYTES);
    }

    #[test]
    fn reported_adapters_keep_only_known_bounded_fields() {
        let g = sanitize_gpu(&json!({
            "name": "n".repeat(300), "backend": "Metal", "hardware": true, "extra": "dropped",
        }))
        .unwrap();
        assert_eq!(g["name"].as_str().unwrap().len(), 128);
        assert_eq!(g["hardware"], true);
        assert!(g.get("extra").is_none());
        assert!(sanitize_gpu(&json!("not an object")).is_none());
    }
}
