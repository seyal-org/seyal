# Status

One place for what is shipped, what is verified and what is open. Detail lives in the linked documents; the former per-feature log is in git history (`git log -p -- docs/status.md`). Requirements: the GitHub issues (ID in the title). Decisions: [ADRs](adr/).

## What exists

- **`seyal-core`**: headless runtime (`seyald`, `seyalctl`, `seyal-mcp`). Sessions (PTY + libghostty-vt), layout, agents and activity, jobs, requests and approvals, plugins, git worktrees/checkpoints/ship, ssh hosts, scoped tokens, persistence with recovery. Everything is a typed action in one registry ([architecture](architecture.md)).
- **`seyal-term`**: the native client (wgpu, winit, AccessKit). A window is a client of a persistent service (`seyal-term --service`); `--local` embeds a runtime. Also `--ctl` and `--mcp` ([service](service.md), [keys](term-keys.md), [panels](panels.md), [config](config.md)).
- **Run channels** ([REL-002](https://github.com/seyal-org/seyal/issues/783), in 0.0.1-beta.6). Production, Beta and Dev use distinct macOS app identities and independent service, config and state defaults. See [local launch commands](term-product-README.md#run-channels-side-by-side-on-macos).
- **Connections** (#445 build order A and B, #555; in 0.0.1-beta.6): Quick Connect (⇧⌘K), the Connections view (⌥⇧⌘K) with New Host, connection test, forwards, keys, activity, agent access and Kubernetes pages, scope pills, typed-host memory and recovery cards for a saved-host pane whose ssh failed. Checked on Linux by unit and scene tests (`crates/seyal-core/tests/{open_typed,typed_hosts,ended}.rs`, `crates/seyal-term/src/cx/*_tests.rs`, [scenes](screens/README.md)). macOS presentation, GPU and screen reader are **not verified**. Cloud accounts, run on many hosts, shared settings and a known-hosts list are not built.
- **Code review comments** (not in release 0.0.1-beta.6). Changes takes comments on diff lines, ranges and hunks, on added and removed code; Core keeps them (`more/review.json`), follows the code as it changes, and sends the chosen ones to one running agent of any kind. Checked on Linux by `crates/seyal-core/tests/review_workflow.rs` and the window journey test `review_journey_tests.rs`; a native macOS window and live model sessions are not yet checked ([panels](panels.md)). A second round adds a note with the send, the agent marking its own fixes (`review.fixed`), an All changes / New since I sent view, undo of one hunk (`changes.revert_hunk`) and a wide review view (unified and side by side) from the palette; checked on Linux by `crates/seyal-core/tests/review_round2.rs` and the window journey `review_full_journey_tests.rs`; the new window surfaces await owner approval of their look. Syntax highlighting and the review decision of WORK-007 (#319) are still open.
- **Agent browser** (BROWSER-001..007): Core drives a system Chromium-family browser for agents over the debugging pipe: accessibility snapshot with refs, actions that answer their consequence, `browser.events` back to the agent, `browser.pick` for the person. Verified headless on Linux; headed, macOS and a live model session not yet ([design](design/agent-browser.md)).
- **`seyal-protocol`, `seyal-client`**: the wire contract and the typed client shared by both ([architecture](architecture.md), section 7).
- Behaviour contracts: [limits](limits.md), [recovery](recovery.md), [runtime](runtime.md), [security](security.md), [MCP permissions](mcp-permissions.md). Changes that affect existing users: [upgrade notes](upgrade.md).

- **Local agent orchestration** (in 0.0.1-beta.6). Core supports profile-based PTY and ACP execution, isolated workers, task dependencies, guarded approvals, verification and retained run history with optional Git evidence. Term shows the objective, attention and changes for the selected work. See the [implementation and qualification matrix](design/agent-orchestration-completion.md#candidate-evidence-2026-12-28) and the [agent platform design](design/agent-platform.md).

## Verified, and how

| Claim | Evidence |
|---|---|
| 1.0.0 (built from the 0.0.1-beta.6 commit, `d6d7ae573`) is signed with a Developer ID, notarized and stapled, with SBOM and signed provenance | `RELEASE-VERIFICATION.json` on the [release](https://github.com/seyal-org/seyal/releases/tag/v1.0.0); [how to verify](homebrew.md#verify-public-release-evidence) |
| Builds and passes the local checks on macOS arm64 | `make check`, `make test`, `make test-full` ([engineering](engineering.md)) |
| Live ssh against a real loopback sshd (needs docker) | `crates/seyal-core/tests/live_ssh.rs`; host-key and uncertain-outcome cases in `tests/remote_ext.rs` (fake ssh) |
| Terminal compatibility: byte-exact PTY input/replies, 12 hostile streams, real programs | [compat](compat.md), [macOS](compat-results-macos.md) and [Linux](compat-results-linux.md) results |
| GPU renderer on hardware | Apple M5 Pro, Metal, `seyal-term --bench` ([baseline-perf](baseline-perf.md)); no other adapter |
| Supply chain: advisories, licences, sources, secrets, workflows, unsafe | `make audit` ([engineering](engineering.md)) |
| Leak soak | `make soak` (45 min) / `make soak-smoke` (60 s); [memory per closed pane](fuzzing.md#memory-per-closed-pane-390) |

## Performance

Method and harness: [performance](performance.md), [perf-harness](perf-harness.md). Recorded baseline (200,000,000-byte PTY flood at 80x24, 200x60 GPU frames, `seyald` RSS; M5 Pro, macOS, release, 3 runs): [baseline-perf](baseline-perf.md). No milestone-qualification run of the full harness has been recorded yet, and no comparison against other terminals exists. Treat performance targets in `AGENTS.md` as targets, not results.

## Platforms

[platforms](platforms.md). Supported and run: macOS arm64. Linux: core and compat tests in an aarch64 Debian container; no Linux window or GPU run. Windows: unsupported. x86_64: not run.

## Hosted CI

Pull requests run hygiene, docs, website and Linux tests. The `ci macos` workflow runs the Apple Silicon tests separately, and a release needs both to pass on its exact commit. See [GitHub Actions](https://github.com/seyal-org/seyal/actions) for the latest results and [engineering](engineering.md) for local verification commands.

## Planned (designed, not built)

- **Workflows and Team Packs**: a portable description of a team of agents, its workflow, permissions and budgets. [Design](design/agent-teams.md).
- **Workflows in the window**: the workflow engine exists in Core (`workflow.*`, not in release 1.0.0); the window has no screen for it yet.

## Open

- Accessibility: AccessKit tree (Connections surfaces included) has unit tests only; no screen-reader, zoom or contrast run ([accessibility](accessibility.md)).
- Local trials cover Claude Code, Codex and OpenCode in terminal panes, plus Codex and OpenCode over ACP. The OpenCode worker used an existing OpenAI connection. Bob Shell remains unverified. See the [provider checks](design/agent-recording.md#opencode-acp-and-mixed-drivers) and [open #89, #134 and #388 gates](performance.md#status-of-134-and-388).
- No remote network transport (local Unix socket only); no sixel; one window per client process (no tear-off or global hotkey).
- Perf rows the harness reports as `unsupported` (input-to-present latency, atlas pressure, idle wakeups): [perf-harness](perf-harness.md). Scale is measured, not unsupported: the `service` row records seyald and child RSS at 1, 4, 16 and 50 panes with the per-pane increment (F15); other scale columns (search, scrollback, reconnect under load) are not measured.
- Historical notes per task, kept for context only: [`docs/tasks/`](tasks/), [`docs/design/`](design/), [baseline](baseline.md) (a snapshot of the repository before the Foundation work).
