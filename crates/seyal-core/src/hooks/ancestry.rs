//! Reject hook reports from a shared server that may have inherited a different pane's token.

use crate::{
    agents::manifest::{Manifest, SharedServer},
    platform::process,
};

pub(crate) fn suppress(kind: &str, installed: Option<&str>) -> bool {
    let installed = match installed
        .map(serde_json::from_str::<SharedServer>)
        .transpose()
    {
        Ok(value) => value,
        Err(_) => return true,
    };
    let builtin = Manifest::builtin();
    let stock = builtin
        .kinds
        .get(kind)
        .and_then(|kind| kind.hooks.as_ref())
        .and_then(|hooks| hooks.shared_server.as_ref());
    if installed.is_none() && stock.is_none() {
        return false;
    }
    let guards = installed.iter().chain(stock);
    let start = std::process::id();
    let shell = i32::try_from(start)
        .ok()
        .and_then(process::session_of)
        .and_then(|pid| u32::try_from(pid).ok());
    inspect(start, |pid| shell == Some(pid), &guards.collect::<Vec<_>>()).unwrap_or(true)
}

fn inspect(
    start: u32,
    at_boundary: impl Fn(u32) -> bool,
    guards: &[&SharedServer],
) -> Option<bool> {
    inspect_with(
        start,
        at_boundary,
        foreign_owner,
        |pid| {
            let identity = process::start_identity(pid)?;
            let parent = process::parent(pid)?;
            let executable = process::executable_name(pid)?;
            Some((parent, identity, shared_server(pid, &executable, guards)?))
        },
        unchanged,
    )
}

/// A pane token can be inherited by tool processes. Reject a report from an inner agent
/// before any hook receipt or state can be applied to the outer pane.
pub(crate) fn pane_hook_allowed(
    manifest: &Manifest,
    kind: &str,
    peer: crate::runtime::state::SocketPeer,
    shell: u32,
) -> bool {
    if process::start_identity(peer.pid) != Some(peer.start) {
        return false;
    }
    let service = std::process::id();
    let guards = manifest
        .kinds
        .get(kind)
        .and_then(|kind| kind.hooks.as_ref())
        .and_then(|hooks| hooks.shared_server.as_ref());
    let mut agent_seen = None;
    inspect_with(
        peer.pid,
        |pid| pid == shell || pid == service,
        foreign_owner,
        |pid| {
            if pid == service {
                return None;
            }
            let identity = process::start_identity(pid)?;
            let parent = process::parent(pid)?;
            let executable = process::executable_name(pid)?;
            let guard = guards.as_slice();
            let shared = shared_server(pid, &executable, guard)?;
            let found = crate::agents::identify::kind_of(
                manifest,
                &executable,
                || process::argv(pid),
                None,
            );
            let nested = found.is_some_and(|found| {
                // A package launcher can be the only identifiable process. If it wraps an
                // already identified process of that kind, it is part of the same invocation.
                if found.via == crate::agents::identify::Via::Package
                    && agent_seen.as_deref() == Some(found.kind.as_str())
                {
                    false
                } else {
                    agent_seen.replace(found.kind).is_some()
                }
            });
            Some((parent, identity, shared || nested))
        },
        unchanged,
    ) == Some(false)
}

fn foreign_owner(pid: u32) -> bool {
    process::owner_uid(pid).is_some_and(|uid| uid != crate::platform::sys::euid())
}

fn unchanged(pid: u32, parent: u32, identity: (u64, u64)) -> bool {
    process::start_identity(pid) == Some(identity) && process::parent(pid) == Some(parent)
}

fn shared_server(pid: u32, executable: &str, guards: &[&SharedServer]) -> Option<bool> {
    for guard in guards.iter().filter(|guard| guard.executable == executable) {
        let args = process::argv(pid)?;
        if guard
            .argv
            .iter()
            .all(|marker| args.iter().skip(1).any(|arg| arg == marker))
        {
            return Some(true);
        }
    }
    Some(false)
}

fn inspect_with(
    start: u32,
    at_boundary: impl Fn(u32) -> bool,
    foreign_owner: impl Fn(u32) -> bool,
    mut read: impl FnMut(u32) -> Option<(u32, (u64, u64), bool)>,
    unchanged: impl Fn(u32, u32, (u64, u64)) -> bool,
) -> Option<bool> {
    let mut pid = start;
    let mut chain = Vec::new();
    let stable = |chain: &[(u32, u32, (u64, u64))]| {
        chain
            .iter()
            .all(|&(pid, parent, identity)| unchanged(pid, parent, identity))
            .then_some(false)
    };
    for _ in 0..32 {
        if pid == 1 {
            return stable(&chain);
        }
        let Some((parent, identity, shared)) = read(pid) else {
            return if at_boundary(pid) || (pid != start && foreign_owner(pid)) {
                stable(&chain)
            } else {
                None
            };
        };
        if shared {
            return Some(true);
        }
        if at_boundary(pid) {
            chain.push((pid, parent, identity));
            return stable(&chain);
        }
        if parent == 0 || parent == pid || chain.iter().any(|&(seen, _, _)| seen == parent) {
            return None;
        }
        chain.push((pid, parent, identity));
        pid = parent;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(any(target_os = "macos", target_os = "linux"))]
    #[test]
    fn the_kernel_reports_the_current_process_owner() {
        assert_eq!(
            process::owner_uid(std::process::id()),
            Some(crate::platform::sys::euid())
        );
    }

    #[test]
    fn pane_shell_or_unreadable_foreign_ancestor_ends_the_hook_walk() {
        let read = |pid| (pid == 3).then_some((2, (7, 9), false));
        assert_eq!(
            inspect_with(3, |pid| pid == 2, |_| false, read, |_, _, _| true),
            Some(false)
        );
        assert_eq!(
            inspect_with(3, |_| false, |pid| pid == 2, read, |_, _, _| true),
            Some(false)
        );
        assert_eq!(
            inspect_with(3, |_| false, |_| false, read, |_, _, _| true),
            None
        );
        assert_eq!(
            inspect_with(3, |_| false, |pid| pid == 2, read, |_, _, _| false),
            None
        );
    }
}
