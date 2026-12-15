# ADR-0004: Live daemon handoff

Status: accepted for unix (implemented as `handoff.live`, src/persistence/live.rs). Covers STATE-009 and STATE-025.

## Context
Cold restart (state_ext) restores layout with new shells and says so; running processes end.
Users upgrading the daemon would like sessions to survive.

## Design
1. The old daemon stops accepting work, snapshots (`handoff.snapshot`, schema `seyal.handoff/1`:
   daemon version/protocol/pid, per session child pid, pgid, generation, screen digest, layout
   revision) and starts the new binary with a private socketpair.
2. It passes each PTY master descriptor to the successor with `SCM_RIGHTS`, plus the snapshot and
   layout. The children keep their pids because they never see their controlling terminal change.
3. The successor adopts the descriptors, rebuilds the emulators from a screen replay, and takes
   over the listening socket; the old daemon exits only after the successor answers `core.hello`.
4. `handoff.verify` compares the snapshot with the running state: pids alive and unchanged,
   output generation not behind. Any mismatch, an unknown schema version, or a failed step
   recovers by cold restart; nothing is reported as continuous without that evidence.

## Status
Implemented: `handoff.live` starts `seyald --adopt <private socket>`, sends the session list, a VT
replay of each screen and the master descriptors (SCM_RIGHTS, one `unsafe` block each way, same-user
peer check), waits for the successor to adopt, then lets it take over the public socket and exits
without running destructors (dropping a session signals its child). Any failed step, protocol
mismatch or running job leaves the old daemon serving. Evidence: tests/fr_c.rs `live_handoff_*`
(same pid, same screen, new daemon serves input). Not carried: scrollback, mouse/paste modes, exit
codes of adopted children; output in the instant before the old daemon exits can be lost. Cold
restart (`core.stop {restart:true}`) remains the separate, labelled fallback.
