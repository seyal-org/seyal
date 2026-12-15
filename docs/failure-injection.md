# Runtime and local IPC failure injection (F13)

Tests that make the runtime and the local socket fail on purpose, deterministically, and assert what is left behind (descriptors, children, sockets, queued bytes, authority). Companion to [recovery](recovery.md) (persistence faults, F11), [limits](limits.md) (F10) and [runtime](runtime.md) (F07). Run serially where they count descriptors: `scripts/test.sh --release --locked -p seyal-core --test fault_pty --test fault_ipc --test fault_lifecycle --test fault_daemon`.

## Fault seams (no real exhaustion)

| Seam | Where | Release cost |
|---|---|---|
| `server::Accept` (`accept`, `fail_spawn`) with `server::serve_accepting` | the service loop is generic over its connection source; a test supplies EMFILE, aborted handshakes and a connection thread that cannot start | none: `UnixListener` is the only production type, the generic is monomorphized |
| `Session::adopt` over a socket standing in for the terminal master and a real child pid | output ends while the child lives (a real PTY cannot show it on macOS: a session leader keeps its controlling terminal open) | none: the production live-handoff path |
| kernel faults: close at every byte, `SO_LINGER 0` reset, `shutdown(Write)`, one-byte writes and reads, stalled partial frames | the real socket | none |
| `private::Inject` | persistence write steps (F11) | none |

Descriptor checks compare against the lowest of 40 samples (a background task opens a few for an instant) and require "back at or below it". A test that only inspects the fault outcome says so.

## Behavior this work changed

- `Session`: end of output no longer means exit. `exited` is true only when the output ended **and** the child was reaped; `Snapshot::output_ended` tells them apart. After the output ends a bounded reap check (2 ms doubling to 200 ms, ends with the session) reports the exit. A child that closes its terminal and runs on stays running and terminable; one that exits first is found at once.
- Service accept loop: a failed `accept` (descriptor or memory exhaustion) pauses 1, 2, 4 ... 100 ms before retrying instead of spinning, and is counted (`core.health` -> `limits.connections.accept_errors`); an aborted handshake is not pressure. A connection thread that cannot be created answers `busy` and releases its slot instead of ending the loop.
- A peer that closed mid-frame is now a counted `truncated` frame on macOS (setting a socket timeout on a closed peer fails with InvalidInput there; it is tolerated, the read reports the end).
- `session.wait` ends with `shutting_down` when shutdown begins instead of running to its own timeout. The code, and 51 others the completeness scan in `tests/fr_a.rs` could not see (it missed rustfmt's split form `err(\n "code"`), are now in `api_schema::ERROR_CODES`; the scan reads the split form.
- `Session` stop: ending a session whose output queue is full (a flooding program, a stalled engine) could hang forever, because the `Stop` message did not fit. A stop flag the engine checks each turn cannot be lost (`session::tests::terminating_and_dropping_a_session_whose_output_queue_is_full_returns`; reverting the flag makes it hang).

## Scenario map: source tests -> destination

Source: `crates/seyal-runtime/tests/runtime_adversarial.rs` and `local_ipc_failure_injection.rs` of the original runtime (a reactor with an execution table, leases and a display encoder; the new service is thread-per-connection with per-connection authority).

| Source test | Destination |
|---|---|
| `pty_eof_from_live_children_stays_running_without_a_reap_poll_loop_and_remains_terminable` | `fault_pty::eof_before_exit_is_not_reported_as_exit_and_the_child_stays_terminable` (polling is bounded, not absent) |
| `pty_eof_live_child_is_finalized_when_the_primary_later_exits_naturally` | `fault_pty::a_later_natural_exit_after_eof_is_reaped_and_then_reported` |
| `repeated_listener_resource_pressure_backs_off_without_starving_active_pty_work` | `fault_ipc::accept_failures_back_off_are_counted_and_a_healthy_client_is_served_after_them`; PTY progress under a stalled reader: `limits::a_reader_that_stops_reading_neither_starves_others_nor_stalls_pty_progress` |
| `termination_failed_recovers_after_forced_reap_miss`, `primary_exit_pending_escalates_to_termination_failed_then_recovers`, `request_termination_from_termination_failed_rearms_graceful_path` | Excluded: the source has a graceful-then-forced termination state machine; here `terminate` kills at once and the reap is observed (`fault_pty` EOF tests, `shutdown::*`). No state to port. |
| `attach_admission_failure_publishes_no_authority_and_fresh_controller_recovers` | `fault_lifecycle::a_failed_or_cut_authentication_publishes_no_authority_and_a_fresh_client_recovers` (authority is what `core.auth` publishes to its connection) |
| `writable_flush_failure_reclaims_published_authority` | `fault_lifecycle::an_authentication_whose_reply_is_lost_is_spent_not_replayable` |
| `socket_bind_failure_propagates_a_clean_error_and_releases_the_singleton` | `fault_lifecycle::an_unsafe_socket_directory_is_refused_...`, `a_path_too_long_to_bind_is_a_clean_error_with_no_stray_files`, `stale_and_planted_socket_paths_are_replaced_never_followed` |
| `accept_readiness_failure_does_not_corrupt_listener_or_pending_connection` | the accept test above (the connection queued behind the failures is served) |
| `listener_reactor_registration_failure_cleans_up_socket_and_releases_singleton` | Excluded: no reactor registration here. The singleton release on a failed start is asserted by the bind tests. |
| `connection_reactor_registration_failure_closes_connection_without_leaking_capacity` | `fault_ipc::a_connection_thread_that_cannot_start_is_refused_busy_and_frees_its_slot` |
| `client_disconnect_during_attach_releases_authority_without_stale_state` | `fault_ipc::a_peer_that_disappears_at_every_byte_of_a_request_leaves_the_service_clean`; authority: `fault_lifecycle` auth tests |
| `clean_controller_disconnect_releases_lease_for_immediate_reacquisition` | `fault_lifecycle::a_failed_or_cut_authentication_...` (the narrowing dies with the connection; a new one has ordinary access) |
| `connection_capacity_is_fully_recovered_after_disconnecting_all_connections` | `fault_ipc::saturating_and_draining_every_connection_slot_repeatedly_leaks_nothing`; `limits::connections_over_the_cap_...` |
| `resume_resync_n_times_display_encode_fault_stays_bounded` | Existing `screen_sync::resume_rejects_stale_diffs_and_a_new_epoch_sends_full_frames`, `a_follower_resumes_after_its_connection_drops_...`, `malformed_frames_are_rejected_without_changing_the_mirror`. A display-encode fault seam is not ported: screen frames here are state, rebuilt from the engine, with no encoder to fail. |

## Acceptance criteria (issue #12) -> tests

| Criterion | Test / evidence |
|---|---|
| Scenario map | this file |
| PTY EOF never falsely reports exit; terminable; later exit reaped; idle polling bounded; FD baseline | `fault_pty` (`eof_before_exit...` asserts not exited, no exit code, child alive, at most 14 reap checks in a second, terminate then exit known, baseline; `a_later_natural_exit...`; `exit_before_eof_with_a_descendant...` asserts "exited" implies output ended and child reaped at every observation; `repeated_start_and_stop_cycles...`) |
| Fork/exec failure leaves nothing | `fault_pty::a_program_that_cannot_be_started_is_an_error_and_leaves_nothing_behind` (missing program, not executable, through `session.create`/`tab.create`: no pane, no session, descriptors at baseline). A missing working directory falls back to home by design (`recovery::a_restart_restores_panes_whose_..._directories_no_longer_exist`) |
| Attach/resume failures publish no authority; disconnect revokes; fresh client recovers; truncated input does not crash or leak | `fault_lifecycle` auth tests; `fault_ipc` cut-at-every-byte (orderly and reset), `malformed_frames_...`, descriptor baselines; resume: `screen_sync` tests above |
| Slow readers and repeated pressure stay bounded; healthy clients recover | `limits::a_reader_that_stops_reading_...`, `limits_stress` (128 slow clients, byte budget), `fault_ipc::accept_failures_...`, `saturating_and_draining_...`, `a_stalled_partial_frame_is_dropped_at_the_deadline_while_a_healthy_client_is_served`, `a_reply_to_a_vanished_peer_ends_cleanly_...` (queued bytes back to 0), `partial_writes_and_partial_reads_are_reassembled`, `a_client_that_half_closes_...` |
| Daemon, agent, plugin, SSH, suspend/resume, GPU loss: explicit transitions, uncertain outcomes not definite or replayed | Daemon: `fault_daemon::a_killed_daemon_ends_every_live_client_...` (in-flight request ends `OutcomeUnknown`/`Link`, never success; shell hung up; restart serves a fresh client over the stale socket, layout restored). Weak spot, stated plainly: the request in flight there is `session.wait`, a read, so "a non-idempotent request is not replayed" is not exercised by this test; replay refusal is covered by the F11 tests below, not by a killed daemon. Lost reply, retries: `recovery::a_lost_reply_...`, `a_flow_repeats_only_the_steps_declared_idempotent`, `seyal-term` `backend::lost_reply_tests`. Agent/plugin: `agent_lifecycle`, `pool::script_invoke_times_out_and_abandons_cleanly`, `daemon::plugin_needs_approval_then_receives_events`, `shutdown::shutdown_stops_every_kind_of_work_...`. SSH: `live_ssh::live_connection_loss_closes_forwards_and_reconnect_is_independent` (needs docker; skips itself without). Shutdown over the socket: `fault_lifecycle::shutdown_while_requests_wait_...`. **Not testable here:** sleep/wake (no suspend/resume code path exists in core or term) and GPU/device loss (`crates/seyal-term/src/gpu/window.rs` reconfigures on a lost surface; needs a hardware adapter, unverified by rule) |
| Disk/crash injection verifies F11 atomicity | `recovery.rs` (F11, unchanged): `a_fault_at_every_write_step_...` and the rows of [recovery](recovery.md) |
| Each test asserts cleanup and records fault point and expected/observed outcome | the fault point is the first comment in each test; cleanup: descriptor baseline, connections/bytes/in-flight drained, child pid gone, socket and temp files absent. Tests run in private roots with `common::remove_own` (see [engineering](engineering.md)) |

The socket directory owned by another user needs a second account: `make test-cross-uid` runs the ignored `cross_uid` test (not run here).

## Known limits found by this work

- A waiting request whose client has left (or whose token was revoked) is cancelled: see "Waits end when the caller is gone" in [limits](limits.md) (`tests/waits_cancel.rs`; was: held until its own timeout, up to 60 s; #66, #89).
- Dropping a `Session` whose terminal is still held open by a background descendant waits for the reader thread; the runtime drops sessions off the shutdown thread, so shutdown is not held, but the thread lives until the descendant ends.
