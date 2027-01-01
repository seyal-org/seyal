//! Prepare and launch a private workflow child without holding shared locks.
use super::{fill::Shell, run::Dispatch, target::Invocation};
use crate::{runtime::Runtime, sync::LockExt};
use seyal_browser::launch::{AfterFork, after_fork};
use std::{
    io::{self, Write},
    process::{Child, Command, Stdio},
};

pub(super) fn spawn(
    rt: &Runtime,
    invocation: &Invocation,
    dispatch: &Dispatch,
) -> io::Result<Child> {
    // This system shell can only wait on a private pipe until its group is recorded and
    // dispatch is authorized. Then it replaces itself with the selected shell in that group.
    let mut cmd = Command::new("/bin/sh");
    cmd.args([
        "-c",
        "IFS= read -r release || exit 1; exec \"$@\"",
        "seyal-workflow",
    ])
    .arg(&invocation.program);
    match invocation.shell {
        Shell::Bash => cmd.args(["--noprofile", "--norc"]),
        Shell::Zsh => cmd.arg("-f"),
        Shell::Fish => cmd.arg("--no-config"),
    };
    cmd.env_clear();
    for name in [
        "PATH", "HOME", "USER", "LOGNAME", "LANG", "LC_ALL", "TMPDIR",
    ] {
        if let Some(value) = std::env::var_os(name) {
            cmd.env(name, value);
        }
    }
    cmd.arg("-c")
        .arg(&dispatch.prepared.command)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    for (name, secret) in &dispatch.prepared.environment {
        cmd.env(name, secret.expose_for_environment());
    }
    let steps = vec![AfterFork::Directory(
        invocation.directory.try_clone()?.into(),
    )];
    #[cfg(test)]
    let steps = {
        let mut steps = steps;
        if let Some(gate) = rt.workflows.test_exec_gate.locked().take() {
            steps.push(AfterFork::Hold(gate.into()));
        }
        steps
    };
    after_fork(&mut cmd, steps);
    crate::childenv::own_group(&mut cmd);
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
