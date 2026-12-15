# Baseline inventory (F01)

**Historical snapshot**, taken before the Foundation changes and not updated: its failures, module paths (`agents_ext/`, `more/`, ...; now see [runtime](runtime.md)) and "stale" notes describe that checkout. Current status: [status](status.md).

Observed facts unless labelled otherwise. Labels: **implemented** (code and a passing test seen), **partial**, **unverified** (code exists, no run or evidence here), **absent**.

## What was inspected

- Baseline implementation: `full-implementation` head `3063abcd28153ba7604da0e6f5581eaed458bf0f` (PR #3, closed; identical tree to `master` 40492e8).
- Checkout used: `foundation/engineering` `a2443d914e7c91beb5d06f2e5201f3a842156ca4`. It differs from the baseline only by `AGENTS.md`, `README.md`, `docs/engineering.md`, `docs/performance.md` and the PR template (`git diff --stat 3063abc HEAD`; no Rust, script or workflow change).
- Environment: macOS 27.2.1 arm64 (Apple Silicon), rustc/cargo 1.100.1, Zig 0.15.2 (`/opt/homebrew/bin/zig`), `ssh`, `docker`, `nvim`, `less` on PATH; `htop` absent. Run 2026-12-13. The `claude` and `codex` on PATH are wrapper shims; no authenticated agent session was run.
- The default-branch README at the time described an older GPUI app; it is not used here. `docs/status.md` then still cited `main f28a0c2` (since rewritten).

## Commands run and results

| Command | Result |
|---|---|
| `git diff --check 3063abc HEAD` | clean |
| `make check` | **fails**: fmt and clippy `-D warnings` pass; then `crates/seyal-core/tests/agents_ext.rs: 1703 lines (limit 1660); split it into cohesive modules`, `make: *** [check] Error 1`. Pre-existing (PR #3 states it). Because it stops there, the licence step in `make check` did not run; `python3 -I scripts/licenses.py crates/seyal-core crates/seyal-term` run separately: exit 0 |
| `sh -n` on `scripts/*.sh`, `crates/seyal-core/scripts/*.sh` | all parse |
| `make test` (fast tier) | **fails**: core lib 162 passed, 3 ignored; core integration binaries all ok except `seyal-core --test files_changes`: `files_multiple_roots` panicked at `crates/seyal-core/tests/files_changes.rs:158:5` (`f1.txt` not in `files.list` of root 1). `scripts/test.sh fast` runs under `set -e`, so the seyal-term integration binaries of the fast tier did not run in this invocation (they ran in the full tier below) |
| `make test-full` | **fails**: 773 passed, 2 failed, 6 ignored across 64 test binaries. Failed: `files_changes::files_multiple_roots` (same assertion) and `live_ssh::live_copy_escapes_hostile_names_and_enforces_limits` (`host.copy_to: copy_failed stat failed (no exit status: killed or timed out)`, `live_ssh.rs:258`). seyal-term: 157 passed, 0 failed, 1 ignored |
| `scripts/test.sh --release --locked -p seyal-core --test files_changes` (alone) | passes: 8 of 8 runs including the whole binary 6 times |
| same for `--test live_ssh` (alone) | passes 11/11, twice |

Assessment: both failures reproduce only under the load of the full run and pass in isolation, so they look like timing or shared-state flakes (cause not investigated; **unverified**). PR #3 reported 760 passed, 0 failed, 6 ignored; the 6 ignored match, the pass count differs (773 here; assumption: the extra seyal-term binaries and `live_ssh` account for the difference). Not run: `make coverage`, `make soak`, `make package`/`bundle`, `--bench`, `scripts/e2e-agents.sh`, `scripts/check-independence.sh` (needs a clean release build of core alone; not part of this inventory).

## Crates and runtime paths

Cargo workspace (dev convenience only) of two independent packages (`Cargo.toml`). No Cargo features are declared in either manifest; behavior switches are CLI flags, settings and environment variables.

| Package | Role | Binaries | Main modules |
|---|---|---|---|
| `seyal-core` | headless runtime, no GUI/GPU deps | `seyald` (service), `seyalctl` (CLI), `seyal-mcp` (stdio MCP server) in `crates/seyal-core/src/bin/` | `engine/` (libghostty-vt VT), `pty.rs`, `session.rs`, `layout/` (workspaces, tabs, splits), `server.rs`/`proto.rs`/`client.rs` (JSON frames over an owner-only Unix socket), `agent*.rs` + `agents_ext/` (lifecycle, manifests, handover, ship), `activity.rs`, `hooks.rs`, `integrations.rs`, `jobs.rs`, `plugins.rs`, `remote.rs`, `vcs*.rs`, `work*.rs`, `more/` (history, flows, market, secure, remote helpers), `store_schema.rs` (versioned state), `mcp*.rs` |
| `seyal-term` | native client: wgpu + winit renderer, AccessKit, macOS via objc2 | `seyal-term` | `gpu/`, `ui_gpu.rs`, `scene.rs`, `app/` (events, keyboard, mouse, launch, accessibility), `panels/`, `popover.rs`, `palette.rs`, `tabstrip.rs`, `service.rs`, `backend.rs` |

Dependency direction: `seyal-term` depends on `seyal-core` by path (interim in-process integration, ADR-0002); core must not depend on term (checked by `scripts/check-independence.sh`, which fails if wgpu/winit/gpui/metal/ash/cosmic-text/fontdb appear in core's tree).

Runtime paths (code: `crates/seyal-term/src/app/launch.rs`, `crates/seyal-core/src/bin/seyald.rs`):
- GUI window: `seyal-term` renders streamed screens (`screen.sync`) from a persistent service or an embedded runtime; `--local`, `--snapshot`, `--bench` and tests use `Runtime::session()` directly.
- Headless: `seyald [socket]` (selected flags: `--status|--stop|--reload|--adopt|--print-unit|--version`), `seyalctl <action> [json]`, `seyal-mcp` (tools generated from the action registry).
- Term flags: `--service`, `--stop-all`, `--ctl`, `--mcp`, `--snapshot`, `--bench`, `--local`, `--session <name>`.
- Environment (selected): `SEYAL_SOCKET`, `SEYAL_PANE`, `SEYAL_PANE_TOKEN`, `SEYAL_TOKEN`, `SEYAL_SCOPES`, `SEYAL_CONFIG`, `SEYAL_CLI`, `SEYAL_MCP_PROFILE`, `SEYAL_AGENT_*` (set for agent children), `SEYAL_SSH`, `SEYAL_STANDALONE`, `SEYAL_SNAPSHOT_FONT`.

## Real agent integrations (no mocks)

- **Claude Code and Codex are the only built-in kinds** (`crates/seyal-core/src/agents_ext/manifest.rs`; a `generic` kind also exists). Launch commands, model/effort/permission flags are manifest data (`claude --model/--permission-mode/--dangerously-skip-permissions`; `codex --sandbox/-c model_reasoning_effort`), user-overridable.
- **MCP registration**: `integrations.rs` runs `claude mcp add --scope user seyal -- ...` and `codex mcp add seyal -- ...`. Test: `crates/seyal-core/tests/mcp_registration.rs` (command construction only), `tests/mcp_protocol.rs`.
- **Hooks**: `hooks.rs` installs reporting hooks into `~/.claude/settings.json` (UserPromptSubmit, Notification, Stop, SubagentStart/Stop) and `~/.codex/hooks.json` (UserPromptSubmit, PermissionRequest, Stop), with backup and removal. Unit tests in `hooks.rs` use temp homes.
- Test stand-ins (shell scripts, `scripts/e2e-agents.sh`) are used only by tests, not by production code. Recorded first screens of real harnesses exist as fixtures; the recorder is the ignored test `agents_finish::record_first_screens_of_installed_harnesses`.
- **Unverified here**: a live authenticated Claude or Codex session (blocked prompt, working/approval screens, hook delivery, subagent hooks), other harnesses (not supported by name; add via manifest), VM wrappers, hosted PR creation. Matches PR #3's unchecked item and `docs/status.md` (AGT-015, AGT-018 partial).

## Feature inventory

| Area | Label | Evidence |
|---|---|---|
| VT engine, PTY sessions, resize, scrollback | implemented | `crates/seyal-core/src/engine/`, `session.rs`, tests `compat.rs` (nvim, less, git), `tests/terminal_fixtures.rs`; throughput diagnostics are ignored tests |
| GPU rendering (atlas, damage, cursor, emoji, images) | implemented for tests; hardware presentation **unverified** this run | `crates/seyal-term/src/gpu/`, tests `glyph_*`, `font_rendering.rs`, `images.rs`; `--bench` not run here; the live-window test is ignored |
| Input, keys, key sequences, selection, hints, copy mode | implemented / partial | `crates/seyal-term/src/app/keyboard.rs`, `docs/term-keys.md`; status.md lists open parts (cross-pane search, scroll copy) |
| Sessions, workspaces, tabs, splits, zoom, templates | implemented | `crates/seyal-core/src/layout/`, `tests/layout_ops.rs`, `tests/state.rs`; UI-only interactions partial per status.md |
| Persistence and restore (schema 3, migration, backups) | implemented | `store_schema.rs`, `tests/state.rs` |
| Agents: start/prompt/wait/report/handover/close, parent-child, subagents, activity sidebar | implemented (fixtures and stand-ins); real models **unverified** | `agent.rs`, `agents_ext/`, `activity.rs`; `tests/agent_lifecycle.rs`, `agents_ext.rs`, `agents_finish.rs`, `activity*.rs`; `docs/design/agent-activity.md` |
| MCP server and action registry | implemented | `mcp.rs`, `mcp_tools.rs`, `tests/mcp_protocol.rs`, `crates/seyal-term/tests/mcp_stdio.rs` |
| Plugins (staged manifests, approval, event hooks, directory plugins) | implemented (core); plugin actions appear as MCP tools (suffix "(plugin)") in the full profile | `plugins.rs`, `tests/daemon.rs`, `tests/script_ext.rs`; no Lua (ADR-0003) |
| Jobs, requests/approvals, scopes and tokens, sandbox | implemented | `jobs.rs`, `requests.rs`, `access.rs`, `tests/security.rs`, `sec_core.rs`, `daemon.rs` |
| Git worktrees, changes, checkpoints, ship (pr/merge) | implemented locally; hosted PR creation **unverified** | `vcs*.rs`, `tests/ship_pr.rs`, `gitsafe.rs` |
| Remote: ssh exec/copy/forwards, host profiles | implemented against a loopback sshd (`live_ssh`, passes alone; 1 test failed under full load); key-based remote hosts beyond loopback and any network transport **unverified/absent** | `remote.rs`, `tests/remote_ext.rs`, `live_ssh.rs`; docs/platforms.md then still said live ssh unverified (since fixed) |
| Remote TCP/TLS transport, mobile/remote clients | absent | `docs/platforms.md` ("none exists") |
| Platform: macOS arm64 | implemented, verified here | this run |
| Platform: Linux (aarch64 container earlier; x86_64) | partial / unverified; CI not run on hosted runners | `docs/platforms.md`, `.github/workflows/ci.yml` |
| Platform: macOS x86_64, Windows | unverified / absent (Windows unsupported) | `docs/platforms.md` |
| Accessibility (AccessKit tree) | partial; screen-reader testing **not done** | `crates/seyal-term/src/app/accessibility.rs`, `docs/accessibility.md` |
| Animation, reduced motion | unverified (screen was not qualified) | `docs/status.md` |
| Performance targets vs other terminals | unverified; current status.md records a 200 MiB throughput phase timing out (120 s) on an earlier checkout | `docs/status.md`, `docs/performance.md`; `--bench` not rerun |
| Packaging and bundle | implemented locally; not run here | `scripts/package.sh`, `scripts/bundle-mac.sh`, `tests/packaging.rs` (slow tier, ran in full tier) |

## CI

`.github/workflows/ci.yml` (on push and pull_request): `hygiene` (file size, licences, `sh -n`), `core` and `term` (fmt, clippy `-D warnings`, `scripts/test.sh`, independence check for core) on macos-14 and ubuntu-latest, `package`, `soak-smoke` (ubuntu), and an advisory `cargo audit`. The file's header says it has never run on hosted runners. Hosted evidence: **none observed**; no hosted run was checked for this document. Foundation policy treats local verification as primary (`docs/engineering.md`).

## Test inventory, ignored tests and gaps

- Two tiers via `scripts/test.sh` (`fast`, `full`); the slow binaries are listed in `scripts/test-slow.txt`. All binaries run through `scripts/test-runner.sh` (private HOME, state, socket). About 50 core and 12 term test files.
- Ignored (6): `session::tests::{output_throughput,engine_feed_rate,raw_pty_read_rate}` (diagnostics, `session.rs`), `screen_latency::screen_sync_adds_at_most_one_frame_to_key_to_echo` (timing), `crates/seyal-term/tests/mcp_stdio.rs` live-window test (needs an active macOS desktop), `agents_finish::record_first_screens_of_installed_harnesses` (recorder, also gated on `SEYAL_RECORD`). None of the ignored tests was run here.
- Skips inside tests: live_ssh and docker-dependent tests skip themselves when the tooling is missing (not the case on this machine).
- Gaps: authenticated agent sessions; GPU hardware presentation and perf in this run; screen reader and visual qualification; Linux and other platforms on hosted runners; light theme look (PR #3); coverage not measured.
- Doc and PR conflicts: `docs/status.md` says live ssh is unverified and cites `main f28a0c2`, while `live_ssh.rs` runs a real loopback sshd and passes here; README says "no Rust file over 1,500 lines" but `agents_ext.rs` is 1703 lines against a 1660 allowlist cap. PR #3's test plan said 0 failures; this run saw two intermittent failures.

## Known failures (summary)

| Failure | Command | Expected | Actual | Status |
|---|---|---|---|---|
| File-size gate | `make check` | exit 0 | `crates/seyal-core/tests/agents_ext.rs: 1703 lines (limit 1660)`, exit 2 | deterministic, pre-existing |
| `files_multiple_roots` | `make test`, `make test-full` | pass | assertion at `files_changes.rs:158` | failed in 2 of 2 loaded runs; passes alone (8 of 8). Cause unknown |
| `live_copy_escapes_hostile_names_and_enforces_limits` | `make test-full` | pass | `copy_failed stat failed (no exit status: killed or timed out)` | failed 1 of 1 loaded run; passes alone (2 of 2). Likely a timeout under load, unverified |
