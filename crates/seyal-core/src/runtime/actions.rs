//! The action registry: `ActionSpec` and the concatenated `ACTIONS` table.

#[derive(Clone, Copy)]
pub struct ActionSpec {
    pub name: &'static str,
    pub description: &'static str,
    /// Permission scope a client needs; enforced at the boundary.
    pub scope: &'static str,
    /// Human/agent readable parameter summary.
    pub params: &'static str,
}

/// Built-in actions, declared beside their implementations.
pub static ACTIONS: std::sync::LazyLock<Vec<ActionSpec>> = std::sync::LazyLock::new(|| {
    super::specs::base()
        .chain(crate::runtime::state::SPECS)
        .chain(crate::runtime::edit_history::SPECS)
        .chain(crate::workflows::actions::SPECS)
        .chain(crate::jobs::SPECS)
        .chain(crate::remote::hosts::SPECS)
        .chain(crate::runtime::scripting::SPECS)
        .chain(crate::runtime::families::specs())
        .chain([
            &super::layout_call::chooser::SPEC,
            &super::layout_call::show_agent::SPEC,
            &super::layout_call::REPORT_GRID_SPEC,
        ])
        .chain(crate::layout_api::SPECS)
        .chain(crate::panel_api::SPECS)
        .chain(crate::activity::SPECS)
        .chain(crate::timeline::SPECS)
        .chain(crate::termnav::SPECS)
        .chain(crate::termnav::command_results::SPECS)
        .chain(crate::keyactions::SPECS)
        .chain(crate::running::SPECS)
        .chain(crate::screen_sync::SPECS)
        .chain(crate::browser::SPECS)
        .chain(crate::bulk::SPECS)
        .chain(crate::packs::list::SPECS)
        .chain(crate::device_policy::SPECS)
        .chain(crate::kube::SPECS)
        .copied()
        .collect()
});

/// Name -> position in [`ACTIONS`], built once: a call finds its action without scanning the
/// ~520 entries (the gate, validation and policy lookups all did, several times per call).
static INDEX: std::sync::LazyLock<std::collections::HashMap<&'static str, usize>> =
    std::sync::LazyLock::new(|| {
        let mut m = std::collections::HashMap::with_capacity(ACTIONS.len());
        for (i, a) in ACTIONS.iter().enumerate() {
            // First entry wins, as the scans it replaces did.
            m.entry(a.name).or_insert(i);
        }
        m
    });

/// The built-in action called `name`.
pub fn spec_of(name: &str) -> Option<&'static ActionSpec> {
    INDEX.get(name).map(|&i| &ACTIONS[i])
}
