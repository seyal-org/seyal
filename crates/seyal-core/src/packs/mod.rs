//! Packs: the named groups of actions a person can switch off (docs/design, "core and packs").
//!
//! Core keeps terminals, layout, save and restore, settings, permissions, events and basic agent
//! control. A *pack* is a group of actions with its own store, background work and hooks. One
//! service and one binary: packs are modules and data, never crates, features or processes.
//!
//! ## Adding a pack
//! One row in [`PACKS`], its owner rules in [`owners`], a `packs.<id>` settings row (a consent
//! key, `settings/defs.rs`, `settings.rs`, `settings_meta.rs`) and a [`hooks::PackHooks`] impl
//! registered on the runtime. `tests/packs.rs` and the startup check name what is missing.
//! Ids are stable strings; nothing here assumes exactly six packs.
//!
//! ## Defaults
//! The six first-party packs are `on`. Any future pack that opens a network listener, talks to a
//! hosted service or needs an account must default to `off` (`default_state`): a listener or
//! telemetry needs the owner's explicit approval.
//!
//! ## Out of scope: caller identity
//! Who is calling (principal, device) stays a Core concern in `access`. Packs receive the caller
//! by reference (`hooks::PackHooks::action_scope`, the gate), so identity can be added to
//! `Caller` later without changing a hook signature. Hooks never assume the Unix socket
//! transport.
//!
//! Only a person turns a pack on or off: the `packs.<id>` keys are consent settings, written only
//! through `settings.set`.

#[cfg(test)]
mod agent_hooks_tests;
pub(crate) mod automation;
pub(crate) mod browser;
pub(crate) mod ctx;
mod gate;
pub(crate) mod hooks;
pub(crate) mod list;
pub mod owners;
pub(crate) mod plugins;
pub(crate) mod remote;
#[cfg(test)]
mod repair_tests;
pub(crate) mod review;
pub(crate) mod session_records;
pub(crate) mod slots;
pub(crate) mod store_files;
pub(crate) mod teamwork;

pub use gate::refusal_detail;
pub use owners::{Owner, owner_of};

/// Whether a pack is switched on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PackState {
    On,
    Off,
}

impl PackState {
    pub const fn as_str(self) -> &'static str {
        match self {
            PackState::On => "on",
            PackState::Off => "off",
        }
    }
}

/// One row of the pack table.
pub struct PackDef {
    /// Stable id: the `packs.<id>` setting, the owner of its actions, the `packs.list` row.
    pub id: &'static str,
    pub title: &'static str,
    pub description: &'static str,
    /// Other packs this one needs: it cannot be on while one of them is off.
    pub requires: &'static [&'static str],
    /// The value of `packs.<id>` on a fresh install.
    pub default_state: PackState,
}

/// Every pack. Adding one is a row here plus its owner rules and settings row.
pub static PACKS: &[PackDef] = &[
    PackDef {
        id: "review",
        title: "Review",
        description: "Work items, receipts, artifacts, verification, review comments, shipping, worktrees, checkpoints and git helpers",
        requires: &[],
        default_state: PackState::On,
    },
    PackDef {
        id: "remote",
        title: "Remote",
        description: "Saved hosts, remote execution and files, port forwards, compose and services",
        requires: &[],
        default_state: PackState::On,
    },
    PackDef {
        id: "plugins",
        title: "Plugins",
        description: "Plugins, the marketplace, skills, bridges, compatibility verbs, blocks and views, and every plugin-registered action",
        requires: &[],
        default_state: PackState::On,
    },
    PackDef {
        id: "teamwork",
        title: "Teamwork",
        description: "Agent-to-agent work: delegation, handover, results, mail, fan-out, dispatch, tasks, threads and context",
        requires: &[],
        default_state: PackState::On,
    },
    PackDef {
        id: "automation",
        title: "Automation",
        description: "Jobs, schedules, scripts, tapes, captures, background work, flows, isolation, tools and job secrets",
        requires: &[],
        default_state: PackState::On,
    },
    PackDef {
        id: "browser",
        title: "Browser",
        description: "The agent browser: open, read, click and fill pages in a private browser",
        requires: &[],
        default_state: PackState::On,
    },
];

/// The packs in `table` that are on and require `id`: they block turning `id` off.
pub(crate) fn dependants<'a>(
    table: &'a [PackDef],
    id: &str,
    is_on: impl Fn(&str) -> bool,
) -> Vec<&'a str> {
    table
        .iter()
        .filter(|p| p.requires.contains(&id) && is_on(p.id))
        .map(|p| p.id)
        .collect()
}

/// The pack called `id`.
pub fn pack(id: &str) -> Option<&'static PackDef> {
    PACKS.iter().find(|p| p.id == id)
}

/// The ids of the packs that are off in a `packs.list` reply.
pub fn off_ids(list: &serde_json::Value) -> Vec<String> {
    list["packs"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|p| p["state"] == "off")
        .filter_map(|p| p["id"].as_str().map(str::to_owned))
        .collect()
}

/// The settings key that switches pack `id`.
pub fn setting_key(id: &str) -> String {
    format!("packs.{id}")
}

/// Everything wrong with the pack table and the owner table against `names` (the registered
/// actions); empty when consistent. Run beside `policy::problems` at the first `Runtime::new`.
pub fn problems<'a>(names: impl IntoIterator<Item = &'a str> + Clone) -> Vec<String> {
    let mut out = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for p in PACKS {
        if !seen.insert(p.id) {
            out.push(format!("pack {}: listed twice", p.id));
        }
        if p.title.trim().is_empty() || p.description.trim().is_empty() {
            out.push(format!("pack {}: needs a title and a description", p.id));
        }
        for r in p.requires {
            if pack(r).is_none() || *r == p.id {
                out.push(format!(
                    "pack {}: requires {r}, which is not another pack",
                    p.id
                ));
            }
        }
    }
    out.extend(owners::problems(names));
    out
}

/// Panics when the pack and owner tables are inconsistent with the built-in registry.
pub(crate) fn assert_valid() {
    static PROBLEMS: std::sync::LazyLock<Vec<String>> =
        std::sync::LazyLock::new(|| problems(crate::runtime::ACTIONS.iter().map(|s| s.name)));
    assert!(
        PROBLEMS.is_empty(),
        "invalid pack tables:\n{}",
        PROBLEMS.join("\n")
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(id: &'static str, requires: &'static [&'static str]) -> PackDef {
        PackDef {
            id,
            title: "t",
            description: "d",
            requires,
            default_state: PackState::On,
        }
    }

    #[test]
    fn a_pack_with_an_enabled_dependant_cannot_be_turned_off_and_the_answer_names_it() {
        let table = [row("a", &[]), row("b", &["a"]), row("c", &["a"])];
        let on = |id: &str| id != "c";
        assert_eq!(dependants(&table, "a", on), vec!["b"]);
        assert!(dependants(&table, "b", on).is_empty());
    }

    #[test]
    fn the_real_table_is_consistent() {
        assert!(problems(crate::runtime::ACTIONS.iter().map(|s| s.name)).is_empty());
    }
}
