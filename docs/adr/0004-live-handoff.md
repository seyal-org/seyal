# ADR-0004: Live daemon handoff

Status: accepted for Unix. Covers STATE-009 and STATE-025. The current development implementation lives in `src/persistence/live.rs`. Stable macOS upgrades use an explicit cold restart ([PR #743](https://github.com/seyal-org/seyal/pull/743)).

## Context

Cold restart restores layout with new shells and ends running processes. An eligible local upgrade should keep the same terminal processes and one owner of each input stream.

## Decision

Keep the public inspection snapshot (`seyal.handoff/1`) separate from the private transfer protocol (`seyal.handoff.live/5`). Both sides verify the channel, native protocol and history format before the successor opens shared state or receives terminal descriptors. A service on an earlier envelope needs a cold restart to join this protocol.

1. The incumbent stops admitting work, checks blockers and pauses session I/O at a writer barrier. Active jobs, live structured adapters, unverified agents and unfinished coordination can prevent transfer.
2. Core captures each eligible terminal's process ID, generation, size, location and visible screen. The replay preserves the input modes the program set (cursor and keypad keys, kitty keyboard flags, `modifyOtherKeys`, mouse tracking and encoding, focus reports, alternate scroll, bracketed paste) and its own text and background colours (OSC 10 and 11) and marks cells owned by restored history. The envelope includes history clearance, pane grants and eligible idle-agent identities. The incumbent checks the 200-session and 16 MiB message limits before it starts a successor. It refuses the entire offer if a live terminal lacks a transferable PTY descriptor, size or process ID.
3. The successor connects through a private Unix socket. The incumbent checks its user and process identity and verifies its schema, channel and native protocol while holding the state claim. It sends a descriptor-free offer and waits for the successor to confirm the predecessor’s channel and native protocol. It then releases the claim and passes the envelope and PTY master descriptors with `SCM_RIGHTS`.
4. The successor validates the transfer, reconstructs the sessions with I/O paused and acknowledges the exact set it adopted. After it takes over the public socket, it sends `serving: true` on the private connection. The incumbent then explicitly releases PTY ownership. Only then may the successor resume I/O. The incumbent exits without dropping sessions, which would signal their children.

If the offer includes grant-owned terminals, the successor must advertise grant ownership support before the incumbent releases state. Both sides bind each ownership record to exact session and agent identities and verify the active durable grant or MCP opt-in. The successor reinstates revocation ownership before serving.

## Failure and evidence

The incumbent keeps a private hard link to its listener while the handoff is tentative. A compatible successor that supports rollback marks its own listener before replacing the public socket. On failure before the complete PTY release frame, Core reaps the successor and retakes the state claim. It can then restore the original listener at the public path without replacing an unrecognized listener. If the state claim cannot be retaken, the incumbent keeps requests and terminal I/O paused. An earlier successor may omit the listener marker, in which case Core cannot confirm that a replacement pathname belongs to that successor. Once PTY ownership has been released, Core has no rollback guarantee. Cold restart remains an explicit choice.

`handoff.plan` reports service capability and the effects of a cold restart. `handoff.snapshot` records process, screen, generation and layout evidence. Its claims remain `live_handoff: false` and `pids_survive: "unverified"` because inspection does not transfer ownership.

The successor seeds each session's output generation from the predecessor before replay. Successors that report verification include their process and generation check in the adoption acknowledgement. A mismatch stops the transfer before socket takeover. The predecessor forwards verification as `verification` in a successful `handoff.live` reply. Earlier compatible successors may omit that evidence. `handoff.verify` can also compare an inspection snapshot against the running daemon and reports screen differences separately. These checks cannot establish task success.

Full scrollback, a palette the program changed (OSC 4), its scroll region, mode 1036 (Alt sends ESC), kitty keyboard flags below the top of the stack or on the inactive screen, and adopted child exit codes are outside the transfer contract. Output can be lost during the transfer. Tests in `tests/fr_c/handoff.rs` cover live input, refusal, rollback, history compatibility and retained grant ownership. `tests/agent_faults_live.rs` covers pane credentials, concurrent admission and bracketed paste in both settings.
