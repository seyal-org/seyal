# Frozen formats registry

**Status:** proposal. The input to the compatibility baseline (roadmap item A3, [leadership-roadmap.md](leadership-roadmap.md)). Reservations are explained in [core-packs.md](core-packs.md) section 12. Today-statements were checked by reading the repository on 2026-12-23; "planned" means designed only and not in the code.

**Rule:** a format in this table ships with a version and an unknown-field policy, and any change to it needs a design note. Additive change means: new optional fields, new values with a documented fallback, new names. Renaming, removing or re-typing is a breaking change.

| Format | Today | Owner module | Version rule | Status | Doc |
|---|---|---|---|---|---|
| Pack ids and `packs.<id>` keys | None | `packs` (planned) | Ids are never reused or renamed | planned | [core-packs.md](core-packs.md) |
| `pack.changed` event | None | `packs` (planned) | New fields optional | planned | [core-packs.md](core-packs.md) |
| Error code `disabled`, detail `{pack, can_enable}` | Code exists in `crates/seyal-core/src/api_schema.rs`; detail planned | core | Code never changes meaning | built (code), planned (detail) | [core-packs.md](core-packs.md) |
| Error code `locked` (administrator policy) | None | policy (planned) | Reserved now, distinct from `disabled` | planned | [leadership-roadmap.md](leadership-roadmap.md) E1 |
| Policy file schema | None | policy (planned) | Restrict-only; unknown key ignored with a warning; wrong type invalidates | planned | [leadership-roadmap.md](leadership-roadmap.md) E1 |
| Profile schema v1 | Older JSON manifest accepted; TOML profile not yet | agents (planned crate, ADR-0005) | `schema = 1`; unknown keys are errors; `v2` read beside `v1` | planned | [agent-profiles.md](agent-profiles.md) |
| Hook marker `# seyal-hook` | In use (`crates/seyal-core/src/hooks.rs`) | agents / hooks | Marker text never changes; removal is marker-owned | built | [agent-profiles.md](agent-profiles.md) |
| Environment `SEYAL_CLI`, `SEYAL_PANE` | In use (`hooks.rs`, `seyalctl.rs`, `pane_env.rs`) | core | Names never change | built | [agent-profiles.md](agent-profiles.md) |
| Environment `SEYAL_RUN` | None | agents (planned) | Reserved now | planned | [agent-runs.md](agent-runs.md) |
| Report vocabulary (session, session_end, working, blocked, idle, turn_end, tool_start, tool_end, compaction, subagent_start, subagent_stop, file_edit, worktree_create, worktree_remove) | Part built in `hooks.rs`; full list designed | agents | Words added, never renamed | built in part | [agent-profiles.md](agent-profiles.md) |
| `AgentEvent` kinds and fields `{run, source, source_seq, kind, data}` | None | agents (planned) | Old readers ignore unknown kinds and fields | planned | [agent-platform.md](agent-platform.md) |
| Run record `run.json`, `timeline.jsonl`, `tasks.jsonl`, `index.json` | None | runs (planned) | Each file carries a version | planned | [agent-runs.md](agent-runs.md) |
| Run id `r-<base36 ms>-<4 rand>` | None | runs (planned) | Never reused | planned | [agent-runs.md](agent-runs.md) |
| Task status enum | Older task statuses exist | runs (planned) | New status needs a documented fallback | planned | [agent-orchestration.md](agent-orchestration.md) |
| Result-source labels (ACP reply, agent.result, hook reply, transcript, screen) | None | runs (planned) | Labels added, never renamed | planned | [agent-orchestration.md](agent-orchestration.md) |
| Action names `run.*`, `agent.task` family, event `run.updated` | None on `main`; `agent.task`, `agent.await`, `agent.task_cancel` built on the unmerged `feat/agent-orchestration` stack (stand-in tested); `run.*` designed only | core registry | Reserved now | planned | [agent-runs.md](agent-runs.md) |
| Existing names kept: `hooks.install`, `integration.*`, `agent.presets`, `agent.delegate`, `agent.handover` | In the registry; guarded by `crates/seyal-core/tests/fixtures/policy-snapshot.json` for names and policy attributes | core registry | Never removed or renamed; new verbs wrap them | built | [leadership-roadmap.md](leadership-roadmap.md) A3 |
| Plugin manifest | Has `version`, `state_version`, a minimum core version (`crates/seyal-core/src/plugins.rs`) | plugins | Add declared kind and schema version; unknown fields tolerated; context payload variable names fixed | built in part | `plugin-kinds.md` (to be written) |
| Per-owner store files | One `more/more.json` | per owner (planned split) | Each file `version` and `store_id`; machine-local split from shareable | planned | [core-packs.md](core-packs.md) section 4 |
| Protocol `hello` capabilities | Negotiation exists (`crates/seyal-core/src/server.rs`) | protocol | Add pack list and feature flags; clients ignore unknown flags | planned | [core-packs.md](core-packs.md) |
| Caller principal and device identity | Token-based callers | core permissions | Reserved optional field, callers passed by reference; token format unchanged | planned | [leadership-roadmap.md](leadership-roadmap.md) C1 |
| Pack hook interface | None | `packs` (planned) | Request and reply shaped, so a remote transport can carry it | planned | [core-packs.md](core-packs.md) section 3.3 |
| Team pack manifest | None | `teamwork` (planned) | Reserve now: `schema_version`, `kind`, id regex `[a-z0-9][a-z0-9-]{1,40}`, unknown-field tolerance (preserve and ignore); body unfrozen until reviewed | planned | [agent-teams.md](agent-teams.md) |
| Usage ledger record | None | runs (planned) | Versioned record; every figure labelled `reported`, `estimated` or `unknown`; labels added, never renamed | planned | [agent-teams.md](agent-teams.md) |
| Context packet envelope | None | `teamwork` (planned) | Versioned; references with digest, source label, size; no transcript field | planned | [agent-teams.md](agent-teams.md) |
| Settings namespaces `runs.*`, `agents.*`, `packs.*`, `policy.*`, `relay.*`, `budget.*` | `agents.*` partly in use; `budget.*` reserved, none used | settings | Reserved prefixes; unknown keys under them preserved | built in part | [core-packs.md](core-packs.md) |

**Enforcement (A3):** `crates/seyal-core/tests/compat_baseline.rs` checks the committed snapshot `crates/seyal-core/tests/fixtures/compat-baseline.json` (protocol range and features, frame and `core.hello` fields, error codes, the `disabled` detail, event kinds, every action's parameter names, types and required flags from `api.schema`, store schema numbers, marker texts). Removing, renaming or re-typing fails it; additions pass. Change it deliberately with a design note, then `SEYAL_UPDATE_COMPAT_BASELINE=1`. `seyalctl` exit codes are frozen too: 0 ok, 1 action error, 2 usage, 3 daemon unreachable, 4 denied, 5 not found, 6 incompatible service. The window, `seyalctl`, `seyal-mcp` and `seyald` control flags send `core.hello` on every connection and refuses a service it shares no major with (`incompatible_protocol`, `missing_feature`). Not frozen: result shapes (typed as `json`), event `data` bodies, descriptions.
