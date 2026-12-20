# Agent conformance matrix

Requirement: #88 (harness), under #7 (epic). Two classes of evidence are kept apart; a row of one never stands in for the other.

- **fixture**: `crates/seyal-core/tests/agent_conformance.rs` runs stand-in processes under each kind name and checks that the runtime treats every kind identically (approval is never answered by itself, a prompt is refused while blocked, an answer must be bound to the shown prompt, a clean exit is `done`). It proves the runtime has no provider branch. It says nothing about a real CLI. Stand-in evidence only, not live-agent.
- **live**: a real, signed-in CLI on a recorded OS. Opt-in (`SEYAL_TEST_REAL_HARNESSES=1`), authorised accounts only, no paid provisioning. A skipped or missing client is recorded as blocked, never as passed.

Run: `scripts/test.sh --locked -p seyal-core --test agent_conformance` (add `--nocapture` to see the `conformance kind=...` rows).

| Kind | Source | Fixture class | Live: version / OS | Live status |
|---|---|---|---|---|
| claude | built in | approval, exit | not recorded | blocked: no authenticated session run |
| codex | built in | approval, exit | not recorded | blocked: no authenticated session run |
| gemini, opencode, amp, pi, droid, copilot | built in launch command only | approval, exit | not recorded | blocked: not installed or signed in |
| bob | built in launch command only | approval, exit | not recorded | blocked: needs a signed-in Bob Shell; no detection rules or capabilities until its screens and hooks are recorded |
| customx | manifest only (proves extensibility) | approval, exit, inventory, start without argv | n/a | n/a (stand-in) |

Capability levels (#7): terminal-compatible, detected, lifecycle-integrated, orchestratable. No kind above is claimed beyond what its live column shows; `integration.inventory` reports `qualified: false` for all of them.

## What is data

A kind's launch command, resume form, presets, detection rules and hooks are manifest data (`agent.manifest_load`); the built-in manifest is only the default. `integration.inventory` lists every kind whose manifest entry names a `command`, with `source: "builtin"` while it launches the shipped command and `source: "manifest"` for a user-defined kind or a user override of a built-in command. One resolver (`agents/launch.rs`) turns kind, optional argv and optional resume id into the program for `agent.start`, presets, fan-out and restore, so an override is honoured by all of them and by the inventory (covered by the override row in the test).

## Not yet run (blocked, not passed)

- Real CLI sessions for every kind above: no authorised account or install in the development container.
- SSH (real sshd, several hosts, jump hosts, forwarding, reconnect, remote TUIs) and Kubernetes workflows: no sshd, Docker daemon or cluster in the container.
- Native-application runs of local, SSH and mixed-agent sessions: need the above plus a display.
