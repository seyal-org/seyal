//! Action specs: the usage and cost ledger and its token budgets (`usage/`).

use super::super::ActionSpec;

pub(super) const SPECS: &[ActionSpec] = &[
    ActionSpec {
        name: "usage.record",
        description: "Record one usage figure an agent adapter or hook reported. source_label says how it is known: reported, estimated or unknown (an unknown carries no numbers; nothing is invented). event_id makes a replay count once; cumulative:true treats the numbers as totals so far for that agent session",
        scope: "control",
        params: "{agent, source_label:reported|estimated|unknown, session?:string, run?:string, team?:string, provider?:string, model?:string, input_tokens?:integer, output_tokens?:integer, cache_read_tokens?:integer, cache_write_tokens?:integer, cost?:number, currency?:string, event_id?:string, cumulative?:boolean, ts_ms?:integer}",
    },
    ActionSpec {
        name: "usage.summary",
        description: "Usage totals grouped by the `by` key; reported and estimated figures stay apart and unknown records are counted, never summed in",
        scope: "read",
        params: "{by?:day|agent|model|run|team, limit?, offset?}",
    },
    ActionSpec {
        name: "usage.export",
        description: "The ledger as JSON for this machine, with file paths and private values redacted",
        scope: "read",
        params: "{limit?, offset?}",
    },
    ActionSpec {
        name: "usage.budget.get",
        description: "The token budget of each level and its enforcement (warn, ask or stop); none is set by default",
        scope: "read",
        params: "{}",
    },
    ActionSpec {
        name: "usage.budget.set",
        description: "Set the token budget (0 clears it) and/or enforcement for a level. A stop refuses the next new task; it never ends work already under way",
        scope: "control",
        params: "{level:run|team|day, tokens?:integer, enforce?:warn|ask|stop}",
    },
    ActionSpec {
        name: "usage.budget.check",
        description: "Whether new work may begin now under the budgets: ok, warn, ask or stop, with the reasons and any usage the limit cannot see",
        scope: "read",
        params: "{run?:string, team?:string}",
    },
];
