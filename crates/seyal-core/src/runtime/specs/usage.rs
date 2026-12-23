//! Action specs: the usage and cost ledger and its token budgets (`usage/`).

use super::super::ActionSpec;

pub(super) const SPECS: &[ActionSpec] = &[
    ActionSpec {
        name: "usage.record",
        description: "Record one usage figure an agent adapter or hook reported. source_label says how it is known: reported, estimated or unknown (an unknown carries no numbers; nothing is invented). event_id makes a replay count once; cumulative:true treats the numbers as running totals for the run or session",
        scope: "control",
        params: "{agent, source_label:reported|estimated|unknown, session?:string, run?:string, team?:string, provider?:string, model?:string, input_tokens?:integer, output_tokens?:integer, cache_read_tokens?:integer, cache_write_tokens?:integer, cost?:number, currency?:string, event_id?:string, cumulative?:boolean, ts_ms?:integer}",
    },
    ActionSpec {
        name: "usage.summary",
        description: "Usage totals grouped by day, agent, model, run or team; reported and estimated figures stay apart and unknown records are counted, never summed in",
        scope: "read",
        params: "{by?:day|agent|model|run|team, limit?, offset?}",
    },
    ActionSpec {
        name: "usage.export",
        description: "The ledger as JSON for this machine, with paths and secrets redacted",
        scope: "read",
        params: "{limit?, offset?}",
    },
    ActionSpec {
        name: "usage.budget.get",
        description: "The token budgets per run, team and day and their enforcement (warn, ask or stop); none is set by default",
        scope: "read",
        params: "{}",
    },
    ActionSpec {
        name: "usage.budget.set",
        description: "Set the token budget (0 clears it) and/or enforcement for a level. A stop refuses the next start; it never ends running work",
        scope: "control",
        params: "{level:run|team|day, tokens?:integer, enforce?:warn|ask|stop}",
    },
    ActionSpec {
        name: "usage.budget.check",
        description: "Whether a task may start now under the budgets: ok, warn, ask or stop, with the reasons and any usage the limit cannot see",
        scope: "read",
        params: "{run?:string, team?:string}",
    },
];
