---
title: Usage and budgets
description: See the tokens and cost your agents report, and set a token budget.
---

Seyal keeps a local ledger of the usage figures agents report. It stays on your machine: nothing is sent anywhere. (**Not in release 2026.12.16**)

Every figure is labelled `reported` (the agent said so), `estimated` (the reporter says it is a guess) or `unknown`. Seyal never fills a gap: usage an agent does not report shows as unknown and is never added into a total that looks complete.

```sh
seyal --ctl usage.summary '{"by":"agent"}'
seyal --ctl usage.export
```

The [agent support matrix](https://github.com/seyal-org/seyal/blob/main/docs/agent-matrix.md) records which lifecycle and integration paths were exercised per kind. Usage still requires a report that includes usage figures. (**Not in release 2026.12.16**)

## Set a budget

There is no budget until you set one.

```sh
seyal --ctl usage.budget.set '{"level":"day","tokens":2000000,"enforce":"ask"}'
seyal --ctl usage.budget.check '{}'
```

Levels are `run`, `team` and `day` (UTC). Enforcement is `warn`, `ask` or `stop`. A stop refuses the next start and says why; it never ends work that is already running. The budget is checked before `agent.task`, `agent.handover` and `agent.delegate` start new work, for the sender's root agent (team) and the day: `warn` starts the work and adds a `budget` note to the reply, `ask` makes a request for a person and starts nothing until it is approved and the same call is repeated, `stop` refuses the call. A budget only counts what agents report, so it cannot limit usage an agent does not report. The settings are `budget.<level>_tokens` and `budget.<level>_enforce` in the [config reference](/configure/config-reference/).
