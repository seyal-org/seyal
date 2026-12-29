# Agent conformance matrix

Requirements: #88 (harness), #89 (mixed-agent orchestration), #7 (epic). Two classes of evidence are kept apart; a row of one never stands in for the other.

- **fixture**: `crates/seyal-core/tests/agent_conformance.rs` runs stand-in processes under each kind name and checks that the runtime treats every kind identically (approval is never answered by itself, a prompt is refused while blocked, an answer must be bound to the shown prompt, a clean exit is `done`). It proves the runtime has no provider branch. It says nothing about a real CLI.
- **live**: a real, signed-in CLI on a recorded OS. Opt-in (`SEYAL_TEST_REAL_HARNESSES=1`), authorised accounts only, no paid provisioning. A skipped or missing client is recorded as blocked, never as passed.

Run: `scripts/test.sh --locked -p seyal-core --test agent_conformance` (add `--nocapture` to see the `conformance kind=...` rows).

| Kind | Source | Fixture class | Live: version / OS | Live status |
|---|---|---|---|---|
| claude | built in | approval, exit | not recorded | blocked: no authenticated session run |
| codex | built in | approval, exit | not recorded | blocked: no authenticated session run |
| gemini | built in | 0.74.1 macOS screen excerpts, unsigned local test model | not recorded | blocked: no authenticated session run |
| opencode | built in launch command | approval, exit | not recorded | blocked: not installed or signed in |
| copilot | built in | 1.0.129 macOS screen excerpts, unsigned local test model | not recorded | blocked: no authenticated session run |
| bob | built in launch command only | approval, exit | not recorded | blocked: needs signed-in Bob Shell >= 2.1.0 (see tasks/agents-bob.md); no detection rules or capabilities until its screens and hooks are recorded |
| customx | manifest only (proves extensibility) | approval, exit, inventory | n/a | n/a (stand-in) |

The Copilot and Gemini screen excerpts in `crates/seyal-core/tests/fixtures/screens/` came from real client binaries in private macOS sessions with local fixture model endpoints. Paths and command output are synthetic. Border runs and surrounding terminal output were shortened. Gemini's color composer test retains the observed foreground relationships between the app-drawn cursor, input hint, and footer. Run the excerpts with `scripts/test.sh --locked -p seyal-core --test agent_screens`.

Capability levels (#7): terminal-compatible, detected, lifecycle-integrated, orchestratable. No kind above is claimed beyond what its live column shows; `integration.inventory` reports `qualified: false` for all of them, lists every manifest-defined kind that names a `command`, and gives each row a `source`: `builtin` while the kind launches what the shipped manifest says, `manifest` for a user-defined kind or a user override of a built-in command. A kind's launch command comes from the active manifest, so a user-defined agent starts with `agent.start {kind}` and no argv, and a manifest override of a built-in command is honoured by start, fan-out and the inventory.

## Fixture and environment baseline

The table above is the earlier per-kind conformance fixture inventory. It is not the newer
orchestration integration evidence. [PR #741](https://github.com/seyal-org/seyal/pull/741) records
focused local and native stand-in orchestration checks, plus limited live-provider trials. The
[completion evidence](design/agent-orchestration-completion.md#candidate-evidence-2026-12-28)
describes their exact scope and remaining gaps.

## Coverage still open (blocked or unqualified)

- Real CLI sessions for every kind above: no authorised account or install in the development container.
- SSH (real sshd, several hosts, jump hosts, forwarding, reconnect, remote TUIs) and Kubernetes workflows: no sshd, Docker daemon or cluster in the container. `tests/live_ssh.rs` still needs Docker.
- Full native-application matrix for local, SSH and mixed-agent sessions, plus complete orchestration coverage for delegation, concurrency, dependencies, review, intervention and recovery: the focused checks in #741 do not cover every row and platform. Some require authorized providers, a display or external service fixtures.

## What is data, what is code

- Launch command, resume form (`resume`, a launch prefix the id is appended to, same id check for every kind), detection rules, presets: manifest data (`agent.manifest_load`). The built-in manifest carries claude, codex and the launch-only kinds (including bob) as data.
- Code, selected by a table row rather than a provider branch: the hook installer mechanism per kind (`agents/integ.rs`: JSON hooks or a TOML notify block), hook events and settings paths (`hooks.rs`), and the MCP registration forms in the manifest (`mcp_list`, `mcp_add`).

## Orchestration: what is built (#89)

`agent.await {tasks:[id], mode: any|all, timeout_ms}` blocks until handover or delegation tasks reach an outcome, so a lead no longer polls mail:
- `done` only when the receiver reported a result (labelled `claimed`, `untrusted`, clipped to 2 KiB with a `truncated` flag; the full text is `agent.handovers {task}`). Worker output is data, never typed into any pane.
- `blocked` returns at once with a pointer to `agent.blocked` / `agent.answer`; nothing answers it.
- `orphaned`: the receiver ended or was closed without a result. `undelivered`: the prompt never reached it. Neither is ever reported as done.
- At the timeout the unfinished tasks come back as `pending` and the caller loops with short calls. A pane may await only tasks it sent.

Covered by `tests/agent_orchestration.rs` (concurrent tasks and result correlation, forged result refused, blocked / dead / hostile workers, input validation, worst-case reply size) and the pane-token case in `tests/agent_lifecycle.rs`. All on stand-ins, so none of it is live-agent evidence.

Implemented on the development branch by #741: `agent.task` start/reuse, dependencies and follow-ups, task result/verification, subtree cancellation, orchestration budgets and the ACP driver are integrated with the existing run/task model. Earlier rows and fixtures above remain fixture evidence, not live-provider qualification. The merge included focused live and native stand-in checks, while full live-provider matrix, live Bob Shell, full scale/performance qualification, and some cross-platform/UI scenarios remain open as recorded in #741 and the completion plan.

## Session recordings and known faults (#7, #88)

`scripts/agent-recorder.py` records a real signed-in session per scenario (short, pasted multi-line, long-running, queued, interrupted, approval with a raw Escape, self-continuing) on the owner's machine; see [agent recording](design/agent-recording.md). `tests/agent_replay.rs` replays recordings from `crates/seyal-core/tests/fixtures/agents/<kind>/`.

| Kind | Scenarios recorded live | Live status |
|---|---|---|
| claude | 7 of 7 recorded 2026-12-24 (claude 2.1.352, macOS); not reviewed, not committed | recorded, not qualified: hooks arrive; approval scenario never prompted (auto mode), so the Escape question is open; the committed fixtures are still SYNTHETIC |
| codex | 7 of 7 recorded 2026-12-24 (codex-cli 0.179.0, macOS), after restarting the shared `codex app-server` | recorded, not qualified: hooks arrive only when the app-server starts from the recorded pane (it runs hooks with the environment of the pane that started it); approval scenario never prompted; fixtures SYNTHETIC |

Whether Escape declines an approval is unproven for every kind: it is the question the approval recording answers. The stand-in fault tests in [agent architecture](design/agent-architecture.md#known-faults-and-their-tests) prove behaviour of the runtime only, never of a real CLI.

