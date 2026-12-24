# Usage and cost ledger (first slice)

Roadmap B7, requirements TW-009 to TW-012 ([agent-teams](design/agent-teams.md)). Per machine only: no network, no sync, no telemetry.

## What it is

A self-contained module, `crates/seyal-core/src/usage/`, with its own file `usage.json` in the state directory. The file is schema-versioned (`store_schema` 1), written atomically and synced, tolerant of fields it does not know (kept and written back), and refused when it is from a newer build (left untouched; records are kept in memory and reported `persisted:false`). Nothing else reads it. To remove the feature, delete the module, the `Runtime.usage` field and the dispatch arm; the file stays.

`usage.*` is owned by the Teamwork pack in `packs/owners.rs`, so the pack gate refuses every usage action with `disabled` while that pack is off. Teamwork is not on hooks yet; when it is, this module moves under it.

## Record

`ts_ms`, `agent` (profile id), `session`, `run`, `team`, `provider`, `model`, `input_tokens`, `output_tokens`, `cache_read_tokens`, `cache_write_tokens`, `cost` + `currency` (stored as millionths), and `source_label`:

- `reported`: the agent or its adapter said so.
- `estimated`: the caller says it is an estimate. Core never estimates.
- `unknown`: no figures; the record only says usage happened.

An `unknown` record carries no numbers, and a `reported` or `estimated` record needs at least one. A missing figure stays absent, never zero. Core reads no transcript and invents nothing: only `usage.record` writes the ledger.

`event_id` makes a replay count once (last 5000 ids). `cumulative:true` treats the figures as running totals for the run or session (needs one of them) and stores the increase over the last snapshot of the same agent, source and model; a lower figure means the source restarted and counts whole.

## Actions

| Action | Scope | Does |
|---|---|---|
| `usage.record` | control | Add one record. |
| `usage.summary` | read | Totals by `day` (UTC), `agent`, `model`, `run` or `team`. Reported and estimated stay apart; unknown records and partial records are counted and `complete:false`. At most 50 groups a page. |
| `usage.export` | read | The ledger as JSON, 100 records a page, paths and secrets redacted, unknown fields left out. |
| `usage.budget.set` / `usage.budget.get` | control / read | Token budgets and enforcement per level. |
| `usage.budget.check` | read | `ok`, `warn`, `ask` or `stop` for a start, with reasons. Rust code calls `Runtime::usage_budget_check(run, team)`. |

## Budgets

Settings `budget.run_tokens`, `budget.team_tokens`, `budget.day_tokens` (0 is no budget, the default) and `budget.<level>_enforce` (`warn` default, `ask`, `stop`). A limit counts input plus output tokens of reported and estimated records for that run, team or UTC day. Unknown records and records without token figures are not counted: the check lists them under `not_enforceable` ("usage the agent does not report cannot be enforced").

At a limit: `warn` reports it, `ask` tells the caller to ask first, `stop` says the next start is refused (`refuses_next_start`). A stop never kills or cancels running work. `agent.task`, `agent.handover` and `agent.delegate` consult the check before they start new work: warn adds a `budget` note to the reply, ask raises an approval request and waits for a person's yes on the same call, stop refuses with the reason (team is the sender's root agent, run is the thread a follow-up continues). Crossing a limit raises the `usage.budget` event once (`level`, `id`, `limit`, `used`, `enforce`).

## Not done in this slice

- No agent start path calls the check yet; the helper exists for `agent.task` and the Teamwork pack.
- No hook or adapter carries usage numbers today (hook profiles map state fields only), so nothing feeds `usage.record` automatically. Adapters call it.
- No cost budgets, no per-record retention beyond 5000 records (`dropped_records` counts the rest), no UI.
