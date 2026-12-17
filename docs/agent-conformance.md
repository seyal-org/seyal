# Agent conformance matrix

Requirements: #88 (harness), #89 (mixed-agent orchestration), #7 (epic). Two classes of evidence are kept apart; a row of one never stands in for the other.

- **fixture**: `crates/seyal-core/tests/agent_conformance.rs` runs stand-in processes under each kind name and checks that the runtime treats every kind identically (approval is never answered by itself, a prompt is refused while blocked, an answer must be bound to the shown prompt, a clean exit is `done`). It proves the runtime has no provider branch. It says nothing about a real CLI.
- **live**: a real, signed-in CLI on a recorded OS. Opt-in (`SEYAL_TEST_REAL_HARNESSES=1`), authorised accounts only, no paid provisioning. A skipped or missing client is recorded as blocked, never as passed.

Run: `scripts/test.sh --locked -p seyal-core --test agent_conformance` (add `--nocapture` to see the `conformance kind=...` rows).

| Kind | Source | Fixture class | Live: version / OS | Live status |
|---|---|---|---|---|
| claude | built in | approval, exit | not recorded | blocked: no authenticated session run |
| codex | built in | approval, exit | not recorded | blocked: no authenticated session run |
| gemini | built in launch command | approval, exit | not recorded | blocked: not installed or signed in |
| opencode | built in launch command | approval, exit | not recorded | blocked: not installed or signed in |
| copilot | built in launch command | approval, exit | not recorded | blocked: not installed or signed in |
| bob | built in launch command only | approval, exit | not recorded | blocked: needs signed-in Bob Shell >= 2.1.0 (see tasks/agents-bob.md); no detection rules or capabilities until its screens and hooks are recorded |
| customx | manifest only (proves extensibility) | approval, exit, inventory | n/a | n/a (stand-in) |

Capability levels (#7): terminal-compatible, detected, lifecycle-integrated, orchestratable. No kind above is claimed beyond what its live column shows; `integration.inventory` reports `qualified: false` for all of them, and lists every manifest-defined kind that names a `command`. A kind's launch command comes from the active manifest first (`Runtime::launch_command`), then the built-in default, so a user-defined agent starts with `agent.start {kind}` and no argv, and a manifest override of a built-in command is honoured by start, fan-out and the inventory.

## Not yet run (blocked, not passed)

- Real CLI sessions for every kind above: no authorised account or install in the development container.
- SSH (real sshd, several hosts, jump hosts, forwarding, reconnect, remote TUIs) and Kubernetes workflows: no sshd, Docker daemon or cluster in the container. `tests/live_ssh.rs` still needs Docker.
- Native-application runs of local, SSH and mixed-agent sessions, and orchestration rows (delegation, concurrency, dependencies, review, intervention, recovery): need the above plus a display.

## What is data, what is code

- Launch command, resume form (`resume_args`, `{id}` placeholder, same id check as the built-in forms), detection rules, presets: manifest data (`agent.manifest_load`). The built-in claude and codex forms remain as defaults for kinds whose manifest names none.
- Code, selected by a table row rather than a provider branch: the hook installer mechanism per kind (`INSTALLERS` in `agents/integ.rs`: JSON hooks or a TOML notify block), hook events and settings paths (`hooks.rs`), and the MCP registration argv per agent CLI (`MCP_FORMS` in `integrations.rs`).
- Not yet data: MCP registration is a code table, not a manifest field, because `seyalctl mcp register` runs without a runtime; help and settings text still name claude and codex as examples, and the Term's start hint is a fixed list.

## Orchestration: what is built (#89)

`agent.await {tasks:[id], mode: any|all, timeout_ms}` blocks until handover or delegation tasks reach an outcome, so a lead no longer polls mail:
- `done` only when the receiver reported a result (labelled `claimed`, `untrusted`, clipped to 2 KiB with a `truncated` flag; the full text is `agent.handovers {task}`). Worker output is data, never typed into any pane.
- `blocked` returns at once with a pointer to `agent.blocked` / `agent.answer`; nothing answers it.
- `orphaned`: the receiver ended or was closed without a result. `undelivered`: the prompt never reached it. Neither is ever reported as done.
- At the timeout the unfinished tasks come back as `pending` and the caller loops with short calls. A pane may await only tasks it sent.

Covered by `tests/agent_orchestration.rs` (concurrent tasks and result correlation, forged result refused, blocked / dead / hostile workers, input validation, worst-case reply size) and the pane-token case in `tests/agent_lifecycle.rs`. All on stand-ins, so none of it is live-agent evidence.

Still designed, not built (`docs/design/agent-orchestration.md`, `docs/tasks/agents-orch.md`): `agent.task` (one call to start or reuse a worker, with `after` dependencies, `thread` follow-ups, `verify` and `deadline_secs`), persisted tasks (today they live in memory and are lost on restart), subtree cancel, budgets beyond the existing depth and fan-out ceilings, and the ACP driver.
