//! Keep the Mac awake: `power.keep_awake` and `power.status`.
//!
//! On macOS the hold is the system `caffeinate -i -w <service pid>`: it prevents idle sleep and
//! releases itself if the service dies, so a crash never leaves the Mac awake. At most one child
//! exists; turning it off, a clean shutdown and dropping the state all kill and reap it. The hold
//! is never persisted: it is off at every start. Elsewhere the action fails `unsupported` and
//! `power.status` reports `supported: false`.

use std::{
    path::PathBuf,
    process::{Child, Command, Stdio},
    sync::{Arc, Mutex},
};

use serde_json::{Value, json};

use crate::runtime::{ActionSpec, CallResult, Runtime, err};
use crate::sync::LockExt;

/// The system program, an absolute path: no `PATH` lookup.
#[cfg(target_os = "macos")]
const CAFFEINATE: &str = "/usr/bin/caffeinate";

pub(crate) const SPECS: &[ActionSpec] = &[
    ActionSpec {
        name: "power.keep_awake",
        description: "Keep the Mac awake (macOS only): on:true holds off idle sleep while Seyal's service runs, on:false releases it, omitted toggles. Off at every start; not saved",
        scope: "control",
        params: "{on?: bool}",
    },
    ActionSpec {
        name: "power.status",
        description: "Whether Keep Mac awake is on, and whether this platform supports it",
        scope: "read",
        params: "{}",
    },
];

/// Why the hold could not change.
#[derive(Debug)]
pub(crate) enum HoldError {
    Unsupported,
    Spawn(std::io::Error),
}

/// The one hold: the program to run (`None` where unsupported) and the running child.
pub(crate) struct KeepAwake {
    program: Option<PathBuf>,
    child: Mutex<Option<Child>>,
    /// The state last announced as a `power.keep_awake` event.
    reported: Mutex<bool>,
}

impl Default for KeepAwake {
    fn default() -> Self {
        #[cfg(target_os = "macos")]
        let program = Some(PathBuf::from(CAFFEINATE));
        #[cfg(not(target_os = "macos"))]
        let program = None;
        KeepAwake {
            program,
            child: Mutex::new(None),
            reported: Mutex::new(false),
        }
    }
}

impl KeepAwake {
    pub(crate) fn supported(&self) -> bool {
        self.program.is_some()
    }

    /// Whether the hold is on. A child that exited by itself is reaped and counts as off.
    pub(crate) fn is_on(&self) -> bool {
        Self::live(&mut self.child.locked())
    }

    fn live(slot: &mut Option<Child>) -> bool {
        let running = match slot {
            Some(c) => matches!(c.try_wait(), Ok(None)),
            None => return false,
        };
        if !running {
            // Exited (or cannot be asked): reap it so no zombie stays.
            Self::release(slot);
        }
        running
    }

    /// Turns the hold on or off (`None` toggles); returns whether it changed.
    pub(crate) fn set(&self, on: Option<bool>) -> Result<bool, HoldError> {
        let Some(program) = &self.program else {
            return Err(HoldError::Unsupported);
        };
        let mut slot = self.child.locked();
        let was = Self::live(&mut slot);
        let want = on.unwrap_or(!was);
        if want == was {
            return Ok(false);
        }
        if want {
            let child = Command::new(program)
                .args(["-i", "-w", &std::process::id().to_string()])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .map_err(HoldError::Spawn)?;
            *slot = Some(child);
        } else {
            Self::release(&mut slot);
        }
        Ok(true)
    }

    /// The new state when it differs from the one last announced (a toggle, or a child that
    /// exited by itself and was noticed), else `None`.
    pub(crate) fn changed(&self) -> Option<bool> {
        let on = self.is_on();
        let mut last = self.reported.locked();
        (*last != on).then(|| {
            *last = on;
            on
        })
    }

    /// Ends the hold (clean shutdown); safe to repeat.
    pub(crate) fn stop(&self) {
        Self::release(&mut self.child.locked());
    }

    fn release(slot: &mut Option<Child>) {
        if let Some(mut c) = slot.take() {
            let _ = c.kill();
            let _ = c.wait();
        }
    }
}

impl Drop for KeepAwake {
    fn drop(&mut self) {
        self.stop();
    }
}

pub(crate) fn handles(m: &str) -> bool {
    SPECS.iter().any(|s| s.name == m)
}

pub(crate) fn call(rt: &Arc<Runtime>, m: &str, p: Value) -> Option<CallResult> {
    handles(m).then(|| {
        let r = dispatch(&rt.more.power, m, &p);
        // Announce a change (also a child found to have exited by itself) so a window need not poll.
        if let Some(on) = rt.more.power.changed() {
            rt.emit("power.keep_awake", json!({"on": on}));
        }
        r
    })
}

fn dispatch(k: &KeepAwake, m: &str, p: &Value) -> CallResult {
    match m {
        "power.keep_awake" => {
            let on = match p.get("on") {
                None | Some(Value::Null) => None,
                Some(Value::Bool(b)) => Some(*b),
                Some(_) => return Err(err("invalid_params", "on must be true or false")),
            };
            let changed = k.set(on).map_err(|e| match e {
                HoldError::Unsupported => err(
                    "unsupported",
                    "Keep Mac awake is not supported on this platform",
                ),
                HoldError::Spawn(e) => {
                    err("spawn_failed", format!("cannot start the sleep hold: {e}"))
                }
            })?;
            Ok(json!({"on": k.is_on(), "supported": true, "changed": changed}))
        }
        "power.status" => Ok(json!({"on": k.is_on(), "supported": k.supported()})),
        _ => Err(err("unknown_method", format!("no action {m}"))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    /// A hold that runs `program` instead of the system one, or none (`None`: unsupported).
    impl KeepAwake {
        fn with_program(program: Option<PathBuf>) -> KeepAwake {
            KeepAwake {
                program,
                child: Mutex::new(None),
                reported: Mutex::new(false),
            }
        }
    }

    /// A private directory holding stand-in programs; removed on drop.
    struct Stand(PathBuf);
    impl Stand {
        fn new(name: &str) -> Stand {
            let d = crate::test_support::unique_dir(name);
            Stand(d)
        }
        /// An executable script that ignores its arguments and runs `body`.
        fn script(&self, name: &str, body: &str) -> PathBuf {
            use std::os::unix::fs::PermissionsExt;
            let p = self.0.join(name);
            std::fs::write(&p, format!("#!/bin/sh\n{body}\n")).unwrap();
            std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
            p
        }
    }
    impl Drop for Stand {
        fn drop(&mut self) {
            let _ = crate::test_support::remove_own(&self.0);
        }
    }

    fn pid(k: &KeepAwake) -> Option<u32> {
        k.child.locked().as_ref().map(Child::id)
    }

    /// Whether `pid` still exists, as a zombie or not (`ps` lists a zombie).
    fn alive(pid: u32) -> bool {
        Command::new("ps")
            .args(["-p", &pid.to_string()])
            .stdout(Stdio::null())
            .status()
            .map(|s| s.success())
            .unwrap_or(false)
    }

    #[test]
    fn on_off_and_toggle_hold_at_most_one_child() {
        let d = Stand::new("sy-power-toggle");
        let k = KeepAwake::with_program(Some(d.script("hold", "exec sleep 60")));
        assert!(!k.is_on());
        let on = dispatch(&k, "power.keep_awake", &json!({"on": true})).unwrap();
        assert_eq!(on, json!({"on": true, "supported": true, "changed": true}));
        let first = pid(&k);
        assert!(first.is_some());
        let again = dispatch(&k, "power.keep_awake", &json!({"on": true})).unwrap();
        assert_eq!(again["changed"], false);
        assert_eq!(pid(&k), first, "idempotent: no second child");
        let off = dispatch(&k, "power.keep_awake", &json!({"on": false})).unwrap();
        assert_eq!(
            off,
            json!({"on": false, "supported": true, "changed": true})
        );
        assert!(pid(&k).is_none());
        let off2 = dispatch(&k, "power.keep_awake", &json!({"on": false})).unwrap();
        assert_eq!(off2["changed"], false);
        // `on` omitted toggles.
        assert_eq!(
            dispatch(&k, "power.keep_awake", &json!({})).unwrap()["on"],
            true
        );
        assert_eq!(
            dispatch(&k, "power.status", &json!({})).unwrap()["on"],
            true
        );
        assert_eq!(
            dispatch(&k, "power.keep_awake", &json!({})).unwrap()["on"],
            false
        );
    }

    #[test]
    fn a_child_that_exits_by_itself_is_seen_as_off() {
        let d = Stand::new("sy-power-exit");
        let k = KeepAwake::with_program(Some(d.script("quick", "exit 0")));
        k.set(Some(true)).unwrap();
        let end = Instant::now() + Duration::from_secs(10);
        while k.is_on() {
            assert!(Instant::now() < end, "the stand-in never exited");
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(
            dispatch(&k, "power.status", &json!({})).unwrap()["on"],
            false
        );
        assert!(pid(&k).is_none(), "the exited child was reaped");
        // Turning it on again starts a fresh child.
        assert!(k.set(Some(true)).unwrap());
    }

    #[test]
    fn stop_and_drop_kill_and_reap_the_child() {
        let d = Stand::new("sy-power-stop");
        let k = KeepAwake::with_program(Some(d.script("hold", "exec sleep 60")));
        k.set(Some(true)).unwrap();
        let id = pid(&k).unwrap();
        assert!(alive(id));
        k.stop();
        assert!(!k.is_on());
        assert!(!alive(id), "stop kills and reaps the child");
        k.set(Some(true)).unwrap();
        let id = pid(&k).unwrap();
        drop(k);
        assert!(!alive(id), "drop kills and reaps the child");
    }

    #[test]
    fn an_unsupported_platform_fails_typed_and_reports_status() {
        let k = KeepAwake::with_program(None);
        let e = dispatch(&k, "power.keep_awake", &json!({"on": true})).unwrap_err();
        assert_eq!(e.code, "unsupported");
        assert!(e.message.contains("not supported on this platform"));
        let s = dispatch(&k, "power.status", &json!({})).unwrap();
        assert_eq!(s, json!({"on": false, "supported": false}));
    }

    #[test]
    fn a_missing_program_is_a_failure_not_a_panic() {
        let k = KeepAwake::with_program(Some(PathBuf::from("/nonexistent/caffeinate")));
        let e = dispatch(&k, "power.keep_awake", &json!({"on": true})).unwrap_err();
        assert_eq!(e.code, "spawn_failed");
        assert!(!k.is_on());
    }

    #[test]
    fn a_change_is_announced_once_including_a_child_that_exits_by_itself() {
        let d = Stand::new("sy-power-event");
        let k = KeepAwake::with_program(Some(d.script("quick", "exit 0")));
        assert_eq!(k.changed(), None);
        k.set(Some(true)).unwrap();
        // The stand-in may already have exited: either way the first report is on or off once.
        let first = k.changed();
        let end = Instant::now() + Duration::from_secs(10);
        while k.is_on() {
            assert!(Instant::now() < end);
            std::thread::sleep(Duration::from_millis(10));
        }
        let last = k.changed();
        assert!(matches!(
            (first, last),
            (Some(true), Some(false)) | (None, None)
        ));
        assert_eq!(k.changed(), None, "announced once");
    }

    #[test]
    fn a_bad_on_is_rejected() {
        let k = KeepAwake::with_program(None);
        let e = dispatch(&k, "power.keep_awake", &json!({"on": "yes"})).unwrap_err();
        assert_eq!(e.code, "invalid_params");
    }

    #[cfg(not(target_os = "macos"))]
    #[test]
    fn the_default_hold_is_unsupported_off_macos() {
        assert!(!KeepAwake::default().supported());
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn the_default_hold_uses_the_system_program_on_macos() {
        let k = KeepAwake::default();
        assert!(k.supported());
        assert_eq!(k.program.as_deref(), Some(std::path::Path::new(CAFFEINATE)));
    }

    /// A clean shutdown ends the hold (the real system program, so macOS only).
    #[cfg(target_os = "macos")]
    #[test]
    fn a_clean_shutdown_ends_the_hold() {
        let rt = Runtime::new();
        let on = rt.call("power.keep_awake", json!({"on": true})).unwrap();
        assert_eq!(on["on"], true);
        let id = pid(&rt.more.power).unwrap();
        assert!(alive(id));
        rt.shutdown(Duration::from_secs(5));
        assert!(!alive(id), "shutdown kills and reaps the child");
        assert!(!rt.more.power.is_on());
    }
}
