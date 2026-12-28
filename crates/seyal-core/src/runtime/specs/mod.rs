//! The built-in action table, one file per area; `ACTIONS` concatenates them in order.

mod agents;
mod core;
mod layout;
mod runs;
mod ship;
mod tools;
mod usage;
mod work;

use super::ActionSpec;

pub(super) fn base() -> impl Iterator<Item = &'static ActionSpec> {
    core::SPECS
        .iter()
        .chain(layout::SPECS.iter())
        .chain(tools::SPECS.iter())
        .chain(agents::SPECS.iter())
        .chain(runs::SPECS.iter())
        .chain(ship::SPECS.iter())
        .chain(work::SPECS.iter())
        .chain(usage::SPECS.iter())
}
