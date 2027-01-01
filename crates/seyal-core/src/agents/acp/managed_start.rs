//! Provisional ACP process ownership before the provider session is ready.

use std::sync::{Arc, Mutex};

use super::{Driver, Registry, Runtime};

pub(crate) struct Starting {
    pub(crate) name: String,
    pub(crate) session: String,
    pub(crate) connection_id: String,
    pub(crate) driver: Arc<Driver>,
    pub(crate) control: Arc<Mutex<()>>,
    pub(crate) revoked: bool,
}

impl Runtime {
    pub(crate) fn acp_session_tracked(&self, name: &str, session: &str) -> bool {
        let registry = self.acp.lock().unwrap_or_else(|p| p.into_inner());
        registry
            .starting
            .values()
            .any(|entry| entry.name == name && entry.session == session)
            || registry
                .by_run
                .values()
                .any(|entry| entry.name == name && entry.session == session)
    }

    pub(crate) fn abort_acp_start(
        &self,
        run_id: &str,
        session: &str,
        connection_id: &str,
        driver: &Driver,
    ) -> Result<(), super::Error> {
        let control =
            {
                let registry = self.acp.lock().unwrap_or_else(|p| p.into_inner());
                let Some(entry) = registry.starting.get(run_id).filter(|entry| {
                    entry.session == session && entry.connection_id == connection_id
                }) else {
                    return Ok(());
                };
                if entry.revoked {
                    return Ok(());
                }
                entry.control.clone()
            };
        let _control = control.lock().unwrap_or_else(|p| p.into_inner());
        let still_owned = self
            .acp
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .starting
            .get(run_id)
            .is_some_and(|entry| {
                entry.session == session && entry.connection_id == connection_id && !entry.revoked
            });
        if !still_owned {
            return Ok(());
        }
        if let Err(error) = driver.stop_and_confirm() {
            if let Some(entry) = self
                .acp
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .starting
                .get_mut(run_id)
                .filter(|entry| entry.session == session && entry.connection_id == connection_id)
            {
                entry.revoked = true;
            }
            return Err(error);
        }
        let removed = {
            let mut registry = self.acp.lock().unwrap_or_else(|p| p.into_inner());
            if registry.starting.get(run_id).is_some_and(|entry| {
                entry.session == session && entry.connection_id == connection_id
            }) {
                registry.starting.remove(run_id);
                true
            } else {
                false
            }
        };
        if removed {
            self.agent_session_ended(session);
        }
        Ok(())
    }
}

pub(super) fn starting_matches(
    registry: &Registry,
    run_id: &str,
    session: &str,
    connection_id: &str,
) -> bool {
    registry.starting.get(run_id).is_some_and(|entry| {
        entry.session == session && entry.connection_id == connection_id && !entry.revoked
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agents::acp::Profile;
    use std::{collections::HashMap, time::Duration};

    #[test]
    fn failed_group_stop_keeps_the_exact_revocation_debt() {
        let dir = std::env::temp_dir().join(format!(
            "seyal-acp-stop-{}",
            crate::private::random_hex(8).unwrap()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let pid_file = dir.join("descendant.pid");
        let script = format!("sleep 60 & echo $! > {}; exit 0", pid_file.display());
        let profile = Profile {
            command: vec!["/bin/sh".into(), "-c".into(), script],
            takeover: None,
            meta: HashMap::new(),
            permissions: vec![],
            edit: None,
        };
        let driver = Arc::new(Driver::spawn(&profile, "/", &HashMap::new(), &[]).unwrap());
        let deadline = std::time::Instant::now() + Duration::from_secs(2);
        let descendant = loop {
            if let Ok(text) = std::fs::read_to_string(&pid_file)
                && let Ok(pid) = text.trim().parse::<i32>()
                && !driver.process_is_running().unwrap()
            {
                break pid;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "fixture leader did not exit"
            );
            std::thread::sleep(Duration::from_millis(5));
        };
        assert!(crate::platform::sys::group_exists(
            driver.process_id() as i32
        ));

        let runtime = crate::runtime::Runtime::new();
        let run_id = "run-starting-stop-proof".to_owned();
        let session = "acp-starting-stop-proof".to_owned();
        let name = "starting_stop_proof".to_owned();
        runtime.acp.lock().unwrap().starting.insert(
            run_id,
            Starting {
                name: name.clone(),
                session: session.clone(),
                connection_id: "connection-stop-proof".into(),
                driver,
                control: Arc::new(Mutex::new(())),
                revoked: false,
            },
        );
        runtime.note_owned_for("already-revoked", "agent", &name, Some(session.clone()));
        let tokens = runtime.tokens();
        assert_eq!(
            tokens.owned["already-revoked"],
            vec![("agent", name, Some(session))],
            "uncertain group stop must remain tracked for retry"
        );

        crate::platform::sys::signal(descendant, rustix::process::Signal::KILL).unwrap();
        let _ = crate::test_support::remove_own(&dir);
    }
}
