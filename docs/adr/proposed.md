# Proposed decisions (not approved)

Status: proposed. These fifteen decisions came from the retired product requirements document, which remains in git history (`git log -- terminal_prd_and_adrs.md`). Their IDs (ADR-01 to ADR-15) are kept so existing references still resolve; they are separate from the numbered, accepted records in this directory (`0001`-`0008`). A decision moves to a numbered record here once it is accepted. The "Gate" column names journeys (J01-J21) and requirement IDs; the journeys are in the retired document, and requirement IDs are the titles of GitHub issues.

## Reconciliation with accepted records

The table below is retained as historical proposal text. Its rows are not current implementation status or acceptance criteria. Numbered records supersede portions of these proposals. Scope not explicitly covered remains open and requires current issue and evidence.

| Retired proposal | Current record and evidence | Remaining scope |
|---|---|---|
| ADR-01 and ADR-13 | [ADR-0001](0001-renderer.md) records the renderer choice; [approved workspace design](../design/approved-workspace-ui.md) records the desktop contract. | Hardware qualification is tracked in [performance.md](../performance.md). |
| ADR-02, ADR-03 and ADR-05 | [ADR-0002](0002-agent-native-api.md), [ADR-0004](0004-live-handoff.md) and [ADR-0007](0007-agent-runs-and-orchestration.md) record the action protocol, restore/handoff boundaries and run/task authority. | Remaining requirement acceptance and platform qualification stay with their issues. |
| ADR-04 and ADR-10 | [ADR-0002](0002-agent-native-api.md) and [ADR-0003](0003-scripting-surface.md) record the shared registry and extension surface. | Block plugins remain deferred under ADR-0003. |
| ADR-06 | [ADR-0006](0006-agent-profiles.md) and [ADR-0008](0008-acp-driver.md) record profile capabilities and PTY/ACP paths. | Per-provider live qualification remains open where those records say so. |
| ADR-07 and ADR-14 | [ADR-0007](0007-agent-runs-and-orchestration.md) records run identity, Git evidence, tasks, scoped communication and recovery. | Full requirement completion and unqualified behavior remain tracked in linked issues and the completion plan. |
| ADR-09 | [ADR-0007](0007-agent-runs-and-orchestration.md) distinguishes managed runs, tasks and terminal sessions. | Arbitrary shell process-tree discovery is not promised. |
| ADR-11 | [ADR-0002](0002-agent-native-api.md), [security.md](../security.md) and [network-and-data.md](../network-and-data.md) record local service trust, grants and data boundaries. | Privacy, retention and remote-access requirements remain subject to their own acceptance evidence. |
| ADR-08, ADR-12 and ADR-15 | No accepted numbered record fully supersedes these proposals. | Keep proposed and open. |


| ID | Decision | Alternatives and consequences | Gate |
|---|---|---|---|
| ADR-01 | Evaluate existing terminal engine (including libghostty) before choosing; no bespoke emulator by default | Existing core reduces VT burden; integration/license/build constraints need proof. A fresh engine risks years of compatibility work. | License, conformance, latency and packaging spike |
| ADR-02 | Independent per-user runtime owns PTYs; clients are replaceable | UI-owned PTYs simpler but lose sessions when windows close. One daemon increases lifecycle/security responsibility. | Detach, crash, reconnect and isolation tests |
| ADR-03 | Separate live attach, layout restoration, native resume and live handoff | Generic checkpoint/replay is unsafe and not portable. Do not restart commands silently. | J02/J03; verified resume allowlist |
| ADR-04 | One versioned action schema and registry, distinct from raw shell input | Separate GUI/CLI logic drifts; one registry requires explicit targets, context and capability checks. | J08 plus CLI/API consistency tests |
| ADR-05 | Native prompts and approvals are separate; server enforces grants | UI-only approval can be bypassed; raw shell cannot provide semantic authorization. | Replay/race/expiry and exact-target tests |
| ADR-06 | Authoritative agent events preferred; heuristics are labeled fallback | Screen scraping alone is brittle; universal adapter availability is not guaranteed. | Per-harness capability tests |
| ADR-07 | Work records plus baseline Git evidence; optional dedicated worktrees | Shared checkout is convenient but attribution uncertain; worktrees do not sandbox. | J04/J11; clean/dirty baseline and concurrent mutation tests |
| ADR-08 | SSH-first authenticated remote access; optional other transport behind adapter | Embedded networking is convenient but enlarges security and dependency footprint. | Host-key, revocation, reconnect and no-local-fallback tests |
| ADR-09 | Managed processes distinct from interactive PTY children | Automatic background discovery cannot promise control of arbitrary shell job trees. | J07; owned-process cleanup and unknown-state tests |
| ADR-10 | Versioned, permissioned plugin and script interface | Unrestricted scripting is easy but trusted code can execute as user; isolate untrusted extensions or explicitly mark trusted. | J14 and manifest/permission tests |
| ADR-11 | Local-first, no telemetry by default, retention and secrets controls | Global cloud broker simpler for multi-device sync but introduces trust and account dependency. | Cross-user isolation, redaction, deletion, offline operation |
| ADR-12 | Headless capability adapters and typed result surfaces added independently of PTY | Rendering arbitrary output as UI breaks shell contract; declared schema enables useful views. | J09/J10, app UI sandbox qualification |
| ADR-13 | Separate pane identity, layout strategy, input mode and client-local focus state | Native tiling or terminal-native composition; avoid binding execution lifetime to a layout. | J15/J16; multi-client and TUI passthrough tests |
| ADR-14 | Durable task claims, evidence-bound review and scoped agent communication | A turn is not a task; agent mail is untrusted data; dispatch and publication have separate authorization. | J17–J19/J21; concurrency, permissions, stale revision and recovery tests |
| ADR-15 | Evaluate existing runtime adoption and compatibility bridges before runtime choice | Adopt an existing runtime, add a separate adapter, or build a new runtime; no claim of full compatibility. | Pinned license/source, API coverage, footprint, interoperability and failure spike (J20) |

**Implementation path:** evaluate (A) reuse or fork an existing runtime under its verified license and notices, (B) integrate an existing runtime as an independently versioned dependency, (C) build a clean runtime with an existing emulator. Compare architecture, upstream merge burden, license, platform support, GUI embedding and RPC fit. Do not pick until Phase 0. Rust is a reasonable candidate but not mandated before spike. No app name, license for our new product, repository or platform launch order has been approved.
