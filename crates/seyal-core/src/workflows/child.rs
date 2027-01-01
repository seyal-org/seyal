//! Prepare and launch a private workflow child without holding shared locks.
use super::{fill::Shell, run::Dispatch, target::Invocation};
use crate::{runtime::Runtime, sync::LockExt};
use std::{
    io::{self, Write},
    os::unix::process::CommandExt,
    process::{Child, Command, Stdio},
};

pub(super) fn spawn(
    rt: &Runtime,
    invocation: &Invocation,
    dispatch: &Dispatch,
) -> io::Result<Child> {
    let mut cmd = Command::new(&invocation.program);
    let gate = match invocation.shell {
        Shell::Bash => {
            cmd.args(["--noprofile", "--norc"]);
            "builtin read -r __seyal_dispatch || exit; unset __seyal_dispatch;"
        }
        Shell::Zsh => {
            cmd.arg("-f");
            "builtin read -r __seyal_dispatch || exit; unset __seyal_dispatch;"
        }
        Shell::Fish => {
            cmd.arg("--no-config");
            "builtin read || exit;"
        }
    };
    cmd.env_clear();
    for name in [
        "PATH", "HOME", "USER", "LOGNAME", "LANG", "LC_ALL", "TMPDIR",
    ] {
        if let Some(value) = std::env::var_os(name) {
            cmd.env(name, value);
        }
    }
    // The executable can take arbitrarily long to start. Keep the step itself behind a gate
    // until the worker has published the child and checked Stop and the grant again.
    cmd.arg("-c")
        .arg(format!("{gate} {}", dispatch.prepared.command))
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    for (name, secret) in &dispatch.prepared.environment {
        cmd.env(name, secret.expose_for_environment());
    }
    let directory = invocation.directory.try_clone()?;
    // SAFETY: pre_exec runs in the forked child. This closure only invokes the
    // async-signal-safe fchdir with a live descriptor owned by the closure.
    unsafe {
        cmd.pre_exec(move || rustix::process::fchdir(&directory).map_err(Into::into));
    }
    crate::childenv::own_group(&mut cmd);
    #[cfg(test)]
    if let Some(gate) = rt.workflows.test_exec_gate.locked().take() {
        // SAFETY: the post-fork checkpoint uses only async-signal-safe descriptor operations.
        unsafe {
            cmd.pre_exec(move || {
                rustix::io::write(&gate, &[1])?;
                let mut release = [0];
                rustix::io::read(&gate, &mut release)?;
                Ok(())
            });
        }
    }
    let _starting = rt.starting.begin();
    let child = cmd.spawn()?;
    rt.workflows.children.locked().insert(child.id() as i32);
    Ok(child)
}

/// A single byte into an empty private pipe, then EOF for the command. The lock protects only
/// this release, with no filesystem lookup, launch or wait under it.
pub(super) fn release(child: &mut Child) -> io::Result<()> {
    child
        .stdin
        .take()
        .ok_or_else(|| io::Error::other("workflow release pipe is missing"))?
        .write_all(b"\n")
}
