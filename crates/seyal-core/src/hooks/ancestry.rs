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
    inspect(std::process::id(), &guards.collect::<Vec<_>>()).unwrap_or(true)
}

fn inspect(start: u32, guards: &[&SharedServer]) -> Option<bool> {
    let mut pid = start;
    let mut chain = Vec::new();
    for _ in 0..32 {
        if pid == 1 {
            return chain
                .into_iter()
                .all(|(pid, parent, identity)| {
                    process::start_identity(pid) == Some(identity)
                        && process::parent(pid) == Some(parent)
                })
                .then_some(false);
        }
        let identity = process::start_identity(pid)?;
        let parent = process::parent(pid)?;
        let executable = process::executable_name(pid)?;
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
        if parent == 0 || parent == pid || chain.iter().any(|&(seen, _, _)| seen == parent) {
            return None;
        }
        chain.push((pid, parent, identity));
        pid = parent;
    }
    None
}
