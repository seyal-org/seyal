# ADR-0004: Live daemon handoff

Status: accepted for Unix. Covers STATE-009 and STATE-025. The current development implementation lives in `src/persistence/live.rs`. Stable macOS upgrades use an explicit cold restart, as recorded in [PR #743](https://github.com/seyal-org/seyal/pull/743).

## Context

Cold restart restores layout with new shells and ends running processes. An eligible local upgrade should keep the same terminal processes and one owner of each input stream.

## Decision

Keep the public inspection snapshot (`seyal.handoff/1`) separate from the private transfer protocol (`seyal.handoff.live/4`). Earlier development builds used incompatible version 3 formats for terminal history and agent adoption. Both sides must agree on version 4. The successor checks the native protocol and history format before it opens shared state.

1. The incumbent stops admitting work, checks blockers and pauses session I/O at a writer barrier. Active jobs, live structured adapters, unverified agents and unfinished coordination can prevent transfer.
2. Core captures each eligible terminal's process ID, generation, size, location and visible screen. The replay preserves bracketed paste and marks cells owned by restored history. The envelope includes history clearance, pane grants and eligible idle-agent identities. The incumbent checks the 200-session and 16 MiB message limits before it starts a successor.
3. The incumbent starts the successor while holding the state claim. The successor connects through a private Unix socket. The incumbent checks its user and process identity and waits for a compatible hello, then releases the claim before passing the envelope and PTY master descriptors with `SCM_RIGHTS`.
4. The successor validates the transfer and reconstructs the sessions with I/O paused. It acknowledges the exact set it adopted before taking over the public socket. The incumbent then explicitly releases PTY ownership. Only after that final release may the successor resume I/O. The incumbent exits without dropping sessions, which would signal their children.

## Failure and evidence

Before public socket takeover, a refusal leaves the incumbent serving. If the incumbent released the state claim, rollback attempts to reacquire it before resuming. If reacquisition fails, stores stay frozen. After takeover, a missing final release is an error; the successor cannot resume PTYs without that release and the incumbent exits. The successor publishes the pane route only after the final release, so failed tentative adoption keeps the previous route descriptor. Stable macOS upgrades select the separate cold-restart path explicitly rather than automatically stopping a service. See [PR #737](https://github.com/seyal-org/seyal/pull/737) for admission and handoff integration, [PR #743](https://github.com/seyal-org/seyal/pull/743) for explicit stable macOS restart, and [PR #741](https://github.com/seyal-org/seyal/pull/741) for task-aware agent integration. #589 remains partial because its source metadata claims and customer documentation acceptance are still open.

`handoff.snapshot` records process, screen, generation and layout evidence. `handoff.verify` checks that the same live children are attached and their output generations have not moved backwards. It reports screen differences separately. This check cannot establish task success.

Full scrollback, mouse mode and adopted child exit codes are outside the transfer contract. Tests in `tests/fr_c.rs` cover live input, refusal, rollback and history compatibility. `tests/agent_faults_live.rs` covers pane credentials, concurrent admission and bracketed paste in both settings.
