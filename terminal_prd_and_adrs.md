# Future Terminal — product requirements and architecture decision record

**Version:** 0.2 — another product + another product + another product expanded baseline | **Research date:** 12 December 2026 | **Status:** Draft for review; implementation not started

**Product extension (proposed):** [Role-based terminal experience and feature requirements](docs/product/role-based-terminal-experience.md) covers everyday developer, DevOps, system administrator, SRE, infrastructure, data, network/security and agent workflows, execution profiles and context navigation. Its appendix preserves all 310 requirement IDs and original acceptance criteria. The CSV remains the implementation status authority.

## 1. Executive decision

Build a terminal-first, headless-first execution workspace that preserves native shell and TUI behavior. Adopt the execution and orchestration lessons of another product, the action/popover model of another product, and another product’s terminal-native window management, agent inbox and task orchestration. Every feature in the inventory is in the planned product scope, subject to an explicit implementation disposition and qualification; phased delivery is sequencing, not silent deletion. The differentiation hypothesis is evidence-bound work records, concise background summaries, on-demand action popovers and optional headless application interfaces. another product already offers task cards, review, checkpoints and agent coordination; these are now parity requirements, not claims of uniqueness. Avoid a permanent dashboard, forced AI, forced accounts, a proprietary shell and invented state/progress.

**Evidence limitations.** This baseline contains 310 individually traceable requirements synthesized from public documentation, selected API reference sections, the public another product repository overview, selected another product release notes and another product official feature, architecture and workflow documentation. It is not an exhaustive line-by-line code audit, a complete extraction of every setting/API method, a feature equivalence certification or a hands-on test. No subagents were spawned in either research pass: the environment did not expose a delegation tool. No repository was forked, code edited or PR created. another product's public upstream advertises Apache-2.0; another product is free/self-hostable per its publisher but a reusable another product source license was not established. Use independently written implementations for another product-inspired behavior unless legal review establishes reuse rights. another product advertises MIT licensing; verify the license of the exact commit and its dependencies before reuse. Its public docs mix releases and previews (including guios, another product backend integration and experimental TRP options). No source build or live tests were performed. Verify source commit, exact release, platform and documentation date at Phase 0. another product's TUI docs are the primary another product reference; any separately shipped another product graphical application needs its own audit. another product references include preview/snapshot material and platform-specific functionality; do not assume it is all generally available. 

## 1A. Three-reference comparison and implications

| Area | another product | another product | another product | Product decision |
|---|---|---|---|---|
| Interaction surface | TUI multiplexer; agent-first | Native client with actions, floating UI | Terminal-native layered window manager; explicit modes | Default shell; optional native popovers and TUI mode |
| Layout | Workspace/tab/pane | Splits, expansion, float/minimize | BSP, master-stack, scrolling, floating, templates, multifocus | Support tiled layouts and templates; preserve process identity |
| Agent lifecycle | Hooks, detection and precedence | Program status/resume proposals | Harness hooks, inbox, seen/unread, settle, queued replies | Common lifecycle plus separate attention and task states |
| Change review | Worktrees and agent orchestration | Full change-review parity not established | Per-turn review, line notes, checkpoints, candidate fan-out and shipping | Adopt review/checkpoint workflow with exact revision and approval gates |
| Background work | Agent status and sessions | Activity-aware navigation | Agent inbox, task boards, dispatch and event subscriptions | Separate process jobs, agent turns, tasks and decisions; compact summary |
| Headless control | Socket API and CLI | CLI, Lua and UI prompts | JSON protocol, CLI, tape, hooks, agent mail | One authenticated registry, explicit input/execute distinction |
| Cross-host | Connected machines | Distributed client/server | SSH, remote panes, optional TRP | SSH baseline; transport spike; no silent target fallback |
| Compatibility | Native socket contract | Native actions/API | Documented another product and tmux compatibility; experimental another product bridge | Evaluate adapters before duplicating runtimes; unsupported means unsupported |
| Source reuse | Apache-2.0 advertised | Reuse rights not established | MIT advertised; Go implementation | Pin and verify licenses; independently implement another product-inspired behavior |

Sources: H1–H10, R1–R15, T1–T30. Comparison describes documented behavior, not hands-on certification. A blank or unverified competitor capability is not evidence of absence. The another product documentation index and command finder are Phase 0 extraction inputs, not yet exhaustively mapped. another product already combines several reference systems, so a another product runtime/adapter evaluation is mandatory before choosing a fork or a greenfield runtime.

## 2. Users, problems and success criteria

| Persona | Problem | Target outcome |
|---|---|---|
| Shell-first developer | New features consume terminal space, intercept input or slow startup | Open a normal shell instantly; all advanced surfaces optional |
| Multi-agent developer | Switching panes, missing decisions, ambiguous agent completion and conflicting edits | Discover attention, inspect changes/evidence and resume the exact session |
| Infrastructure engineer | SSH interruptions, remote host confusion, lost background tasks | Explicit host targeting, reliable reconnect, job receipts and safe remote access |
| Headless application user | Remembering many commands, parsing output and switching UIs | Discover registered actions, supply parameters, see typed results, no mandatory AI |
| Agent/script author | GUI-only workflows and fragile terminal scraping | Authenticated CLI/API parity, predictable lifecycle and typed errors |

Product validation: benchmark against a conventional terminal and the three references. Measure time to open a shell, navigation actions, missed blocked agents, time to inspect verified diffs, reconnection success, output accuracy and user understanding of destructive actions. No target is claimed achieved. Initial numeric budgets should be established from a reproducible spike, including idle RSS, input-to-render p50/p95/p99, cold launch, 1/10/100-session scaling and streaming throughput. Do not use arbitrary percentage complete.

## 3. UX contract

- Default screen: one full-size native terminal; minimal title/host identity and optional activity indicator. No mandatory sidebar, inspector or AI bar.
- Global action palette: action search and contextual targets with names, shortcuts and read/write scope. Inapplicable actions are disabled with reason. Escape restores focus and selection without sending bytes to the child process.
- Temporary popovers: session/host picker; background activity summary; agent list; pending decisions; registered application actions; parameter input; multi-select. Open a larger review sheet for long diffs or documents; don't squeeze them into pickers.
- Terminal layout uses tabs and tiled panes backed by real PTYs. Support BSP, master-stack, scrolling columns, layout templates and explicit multifocus. Pane headers expose split right, split down, zoom/restore and confirmed close. Broadcast input only after visible target selection and keep approvals separate.
- Background summary: “2 running · 1 needs attention · 3 finished” for a defined time range and scope. Show elapsed time, observed state, host, source and exit status when known. Open full logs on selection. Distinguish a blocked agent from a failed process and an unknown disconnected job.
- Changes: worktree/baseline, observed file changes, agent-reported summary, tests linked to exact revision, review state and external side effects (unknown when not observed). Never use a completion badge as merge authorization.
- Headless invocation: same action ID from keyboard, CLI, API and agent. If a human is required, return a structured pending request. UI is a client, not the authority.
- Accessibility: keyboard focus and escape, no color-only states, accessible labels, dynamic type/zoom, IME and reduced motion. The TUI receives all keys unless an explicit binding or mode owns them.

## 4. Functional journeys and acceptance scenarios

| Journey | Steps and expected result |
|---|---|
| J01: Ordinary shell | Open app → run command → enter Vim → split → paste → exit; no additional required setup or PTY corruption. |
| J02: Detach and reconnect | Launch long process → close UI → attach from another authorized client → same PID/output, one resize owner. |
| J03: Restart | Terminate server → restore layout → fresh shell or explicitly trusted native resume; old processes are marked ended, not recovered. |
| J04: Delegate | Create isolated worktree → launch named agent → send prompt → wait for observed state → inspect change record and exact test evidence. |
| J05: Blocked agent | Agent reports approval → popover links exact request → approve/reject through supported adapter → enforce once; no automatic grant. |
| J06: Multiple hosts | Start operations on two hosts → disconnect one → other remains usable; stale state labeled; CLI target never silently falls back to local. |
| J07: Background jobs | Managed start → detach → summary → failed job logs → cancel another → actual exit status/signal, no fabricated progress. |
| J08: Action popover | Open action → type/select arguments → validate → execute same action via CLI and GUI → compare typed receipt; cancel before execution. |
| J09: Headless human request | API requests input → two eligible clients respond → exactly one accepted; disconnected/no-client/timeout returns explicit outcome. |
| J10: Structured app | Invoke registered read-only CLI with JSON output → display table or raw output → invalid JSON falls back to raw; pipelines unchanged. |
| J11: Concurrent edits | Two agents share a checkout → UI reports worktree-level change attribution uncertainty; exact revision mutation invalidates evidence. |
| J12: High load | Slow client, large images and output flood → bounded memory, input remains responsive, recoverable snapshots, unaffected peer sessions. |
| J13: Recovery uncertainty | Remote mutating request accepted, response lost → show unknown outcome → inspect idempotency/evidence; never blindly resend. |
| J14: Plugin | Install reviewed manifest → invoke action → event fires → disable → action blocked → remove with explicit cleanup; crash does not kill daemon. |
| J15: Layout parity | Switch BSP/master-stack/scrolling, preselect/rotate/resize, and zoom/restore; verify original PTY IDs, no lost bytes and keyboard focus. |
| J16: Multifocus | Select two visible panes, broadcast benign input, remove one, search both outputs, copy matched text only; blocked approvals never broadcast. |
| J17: Task claim and dispatch | Two agents claim concurrently; no duplicate holder; verify exact revision; pause dispatch, simulate crash and ensure partial work is not blindly reassigned. |
| J18: Agent mailbox and inbox | Deliver authorized mail and queue reply while busy; blocked approval protected; mark unread/settle without marking objective successful. |
| J19: Fan and checkpoints | Run two attempts in distinct worktrees; compare exact results; restore checkpoint with safety snapshot and verify no HEAD/index modification. |
| J20: Compatibility and transport | Test supported another product/tmux verbs and another product bridge where available; reject unsupported and unauthorized actions; remote disconnect/upgrade recover or report unknown. |
| J21: Shipping | Preview exact commit, remote and PR; reject stale grants, dirty base and conflicting merges; no automatic merge on agent completion. |

## 5. Architecture and domain model

```text
Native GUI / TUI / CLI / authorized external agent
        │ authenticated versioned control + data streams
        ▼
Host runtime ─── action registry ─── prompt/approval service
  │        │                │
  │        ├── event journal + bounded state store + receipts
  │        ├── agent adapters / trusted lifecycle reports
  │        └── capability adapters (CLI/API/MCP, later)
  ├── PTY session owner + terminal engine / snapshots
  └── managed process supervisor + logs + cancellation
        │
        └── host OS, optional sandbox/container/VM, remote SSH
```

Entities: Host, Principal, Device, Client, Session, Workspace, Tab, Pane, Process, AgentInstance, Job, Action, Invocation, InputRequest, ApprovalGrant, Event, WorkRecord, ChangeSet, Artifact, ExecutionReceipt, ReviewDecision, TaskCard, TaskClaim, AgentMessage, TurnCheckpoint, DispatchPolicy and LayoutTemplate. IDs are immutable and host-scoped; client display names are not authorization credentials. Session topology and actual terminal/process identity are separate. A work record can link several sessions or jobs and remains after completion. Store explicit parent/child provenance rather than infer a graph from timestamps.

Lifecycle model: process = starting/running/exited/signaled/unknown; connection = connected/reconnecting/disconnected/incompatible; agent = idle/working/blocked/done/unknown/stale with authoritative vs inferred evidence; review = unreviewed/in-review/accepted/rejected/stale. These axes are independent. Managed invocation = admitted → started → completed/failed/cancelled/uncertain. `accepted` is not `executed`; `exited 0` is not proof of objective correctness. Timeouts and connection loss do not prove that an operation did not occur.

Control contract: methods support request correlation, explicit target, feature negotiation, authorization, structured error codes, resource limits and idempotency keys where safe. Stream terminal data separately from control/events. Events have per-host sequence, actor, source, resource ID, timestamp and schema version. Recover gaps by snapshots. For raw PTY input never promise exactly-once command execution; for managed mutating calls record admission and reconcile uncertain outcomes.

## 6. Proposed ADRs (not approved)

| ID | Decision | Alternatives and consequences | Gate |
|---|---|---|---|
| ADR-01 | Evaluate existing terminal engine (including libghostty) before choosing; no bespoke emulator by default | Existing core reduces VT burden; integration/license/build constraints need proof. A fresh engine risks years of compatibility work. | License, conformance, latency and packaging spike |
| ADR-02 | Independent per-user runtime owns PTYs; clients are replaceable | UI-owned PTYs simpler but lose sessions when windows close. One daemon increases lifecycle/security responsibility. | Detach, crash, reconnect and isolation tests |
| ADR-03 | Separate live attach, layout restoration, native resume and live handoff | Generic checkpoint/replay is unsafe and not portable. Do not restart commands silently. | J02/J03; verified resume allowlist |
| ADR-04 | One versioned action schema and registry, distinct from raw shell input | Separate GUI/CLI logic drifts; one registry requires explicit targets, context and capability checks. | J08 plus CLI/API parity tests |
| ADR-05 | Native prompts and approvals are separate; server enforces grants | UI-only approval can be bypassed; raw shell cannot provide semantic authorization. | Replay/race/expiry and exact-target tests |
| ADR-06 | Authoritative agent events preferred; heuristics are labeled fallback | Screen scraping alone is brittle; universal adapter availability is not guaranteed. | Per-harness capability tests |
| ADR-07 | Work records plus baseline Git evidence; optional dedicated worktrees | Shared checkout is convenient but attribution uncertain; worktrees do not sandbox. | J04/J11; clean/dirty baseline and concurrent mutation tests |
| ADR-08 | SSH-first authenticated remote access; optional other transport behind adapter | Embedded networking is convenient but enlarges security and dependency footprint. | Host-key, revocation, reconnect and no-local-fallback tests |
| ADR-09 | Managed processes distinct from interactive PTY children | Automatic background discovery cannot promise control of arbitrary shell job trees. | J07; owned-process cleanup and unknown-state tests |
| ADR-10 | Versioned, permissioned plugin and script interface | Unrestricted scripting is easy but trusted code can execute as user; isolate untrusted extensions or explicitly mark trusted. | J14 and manifest/permission tests |
| ADR-11 | Local-first, no telemetry by default, retention and secrets controls | Global cloud broker simpler for multi-device sync but introduces trust and account dependency. | Cross-user isolation, redaction, deletion, offline operation |
| ADR-12 | Headless capability adapters and typed result surfaces added independently of PTY | Rendering arbitrary output as UI breaks shell contract; declared schema enables useful views. | J09/J10, app UI sandbox qualification |
| ADR-13 | Separate pane identity, layout strategy, input mode and client-local focus state | Native tiling or another product-style composition; avoid binding execution lifetime to a layout. | J15/J16; multi-client and TUI passthrough tests |
| ADR-14 | Durable task claims, evidence-bound review and scoped agent communication | A turn is not a task; agent mail is untrusted data; dispatch and publication have separate authorization. | J17–J19/J21; concurrency, permissions, stale revision and recovery tests |
| ADR-15 | Evaluate another product adoption and compatibility bridges before runtime choice | Go another product runtime, another product Rust runtime, separate adapter, or new runtime; no claim of full compatibility. | Pinned license/source, API coverage, footprint, interoperability and failure spike (J20) |

**Implementation path:** evaluate (A) reuse/fork another product with Apache-2.0 notices, (B) integrate another product as an independently versioned runtime, (C) build a clean runtime with an existing emulator, (D) reuse/fork another product under verified MIT terms, (E) integrate another product via its native or compatibility API. Evaluate the documented another product–another product bridge as a separate experimental option, not a dependency. Compare architecture, upstream merge burden, license, platform support, GUI embedding and RPC fit. Do not pick until Phase 0. another product behavior is a reference; no code reuse assumed. Rust is a reasonable candidate given another product but not mandated before spike. No app name, license for our new product, repository or platform launch order has been approved.

## 7. Delivery plan and verification gates

| Phase | Scope | Exit gate |
|---|---|---|
| 0 — inventory closure | Pin upstream commit/release and archive docs; extract all CLI/API/action/settings/events entries; inspect another product and another product source/tests and official another product release capabilities | Independent mapping review: no unclassified entry; version/platform evidence for each |
| 1 — foundations (P0) | Terminal engine, runtime, basic multiplexer, CLI/API, state, local security, bounded I/O, managed jobs | J01–J03/J12/J13/J17 claim safety, conformance, security and performance gates |
| 2 — daily driver (P1) | Popovers, agents, Git worktrees/changes, tiled pane controls, keyboard/copy, notifications, remote attach, plugins and recovery | J04–J08/J11/J14–J19/J21; UX and platform regression tests |
| 3 — extended parity (P2) | Remaining platform/remote/settings/scripting features, structured app adapters, advanced result surfaces | Per-feature contract tests plus J09/J10/J20; policy and resource qualification |
| 4 — expansion (P3) | Mobile handoff, marketplace, block plugins investigation, sandboxed app hosting and composed workflows | Explicit design/security review and qualified support matrix |

Priorities describe sequencing; a phase must not be called complete until its mandatory acceptance tests pass. Every requirement needs owner, dependencies, source evidence, PR/test link and disposition. Use small independent PRs with integration contracts and a separate reviewer; no blanket approval or merge based on a mockup. If a feature is already supplied by an adopted component, verify it with a black-box test rather than reimplementing it. If impractical, record rationale and obtain maintainer decision.

## 8. Closure audit instructions (mandatory before claiming full parity)

1. Assign independent research lanes: another product source and CLI/socket/config; another product UX/agent/plugin/recovery; another product Mac actions/settings; another product iOS/Windows/platform release notes; another product server CLI/API/Lua/events/protocols; another product Go source/VT/daemon; another product layout and settings; another product agent inbox/tasks/dispatch/review; another product remote/compatibility/tape; security and failure modes. Give each reviewer a pinned source version and require raw inventory with exact source anchor and observed behavior.
2. another product: enumerate tracked files, Cargo modules, command definitions, API methods, config fields/defaults, keyboard bindings, tests, agent integration manifests, hooks, plugins, OS-specific paths and changelog. Include separate desktop app if in product scope. Reconcile source to docs; record removed/experimental methods separately (e.g., removed socket graphics overlay API).
3. another product: extract every action ID, setting key, method, CLI subcommand/flag, Lua function, event, platform-only behavior, release note and documented protocol field. Record stable/preview/snapshot status. Check binary help and hands-on fixtures where licensing and OS allow. No reverse engineering or proprietary source copying assumed.
4. another product: pin a release and commit; enumerate every verb, CLI flag, binding, option and default, hook, event, layout operation, pane/agent adapter, inbox action, task and attachment action, remote transport, plugin, tape command, recording command, library capability and platform/release note. Include documented another product and tmux subset tables and another product bridge limitations. Compare stable release vs preview (guios, TRP experimental flags, another product backend). Check source/tests and shipped help; public docs are not proof of complete parity.
5. For each source entry, map to requirement ID(s), add missing atomic rows or record explicit exclusion reason. Compare defaults, error handling, permission constraints, platform differences and UI placement; broad category matches are insufficient.
6. Validate with independent reviewer and exact-version evidence. Freeze a coverage report: total source entries, mapped, unverified, duplicates, deliberate exclusions and implementation gaps. Require zero unclassified entries. This draft is not that final report.

### Mandatory parity gates added in v0.2

- another product pane behavior: expand/restore, float, dock, minimize, resize, drag, focus, double-click, no process loss.
- another product lifecycle: authoritative vs inferred state, wrapper detection, suspension, identity expiry, blocked input, unseen completion and delegation.
- another product layout and modes: three tiling modes, float, preselection, templates, multifocus and client/server ownership.
- another product agent workflows: inbox, review notes, mail, task claims, dispatch, fan-out, checkpoints and safe shipping. Preserve mandatory project review/authorization; never replicate a shortcut that bypasses required hooks.
- another product interoperability: exact-version protocol and adapter tests, safe fallback and separate experimental qualification.

## 9. Feature-level implementation inventory

Each row contains a proposed requirement and minimum acceptance criterion; source IDs resolve to primary links in §11. P0 foundational, P1 daily-driver, P2 extended parity, P3 expansion. The accompanying CSV is intended for issue import and review. All rows remain unimplemented/unverified in this delivery.

### CORE — Terminal engine and native input (37)

| ID | Feature | Source | Priority | Acceptance criterion |
|---|---|---|---|---|
| CORE-001 | PTY ownership | H1 R1 | P0 | Start a login shell with a real PTY; confirm job control, resize signals and terminal modes. |
| CORE-002 | Windows console adapter | R10 R12 | P2 | ConPTY/OpenConsole fixtures preserve input and output; publish platform limits. |
| CORE-003 | Terminal emulation | H1 R1 T1 T25 | P0 | Run VT conformance fixtures including cursor movement, erase, modes, colors and alternate screen. |
| CORE-004 | GPU/native rendering | R1 | P0 | Measure native client input latency, CPU and memory with streaming output; choose engine after spike. |
| CORE-005 | TUI passthrough | H1 R10 T1 T25 | P0 | Vim, Neovim, htop, tmux and an interactive SSH session remain usable; overlays do not alter PTY bytes. |
| CORE-006 | Unicode/graphemes | R10 | P0 | Combining marks, wide characters, emoji, CJK and RTL fixtures preserve cursor and selection behavior. |
| CORE-007 | IME/dead keys | R10 | P1 | Compose Japanese and accented characters under ordinary and extended keyboard modes. |
| CORE-008 | Kitty keyboard and modifyOtherKeys | R10 T1 T25 | P0 | Negotiate keyboard modes and distinguish modifier chords without intercepting application keys. |
| CORE-009 | Mouse reporting | H4 R10 T1 T25 | P0 | Applications receive requested mouse events; modifier overrides and context-menu behavior are tested. |
| CORE-010 | Bracketed paste | H3 R10 | P0 | Respect live paste mode and preserve multiline input without accidental submit. |
| CORE-011 | Unsafe paste warning | R10 | P0 | Warn before unsafe multiline paste in unsupported modes; allow explicit cancel or proceed. |
| CORE-012 | Color palette and truecolor | R4 T1 T25 | P0 | Verify 16/256/truecolor and theme changes without corrupting application backgrounds. |
| CORE-013 | Font family, size and style | R3 R4 | P1 | Change/reset individual font controls; ensure cell geometry remains correct. |
| CORE-014 | Font fallback and Nerd Fonts | R10 | P1 | Render fallback fonts and icon glyphs in terminal, picker and titles. |
| CORE-015 | Ligatures and OpenType | R10 | P1 | Toggle ligatures and features; preserve selection and cursor at individual cells. |
| CORE-016 | Line height and smoothing | R4 R10 | P1 | Change metrics and smoothing with no clipping or corrupt scrollback. |
| CORE-017 | Cursor shape/blink/focus | R10 | P1 | Support block/bar/underline, blink control and inactive cursor rendering. |
| CORE-018 | Graphics protocol | H4 R10 T1 T25 | P1 | Kitty image placement, clipping, scrollback, reconnect and memory bounds verified; no proprietary overlay requirement. |
| CORE-019 | Terminal titles and working directory | H4 H5 R10 | P0 | Normalize titles and distinguish title owner, manual label and shell-reported cwd. |
| CORE-020 | Shell integration | R10 P | P1 | Detect prompt, command boundary, cwd and exit status only when supported; otherwise show unknown. |
| CORE-021 | Bell and notifications | R10 | P1 | Rate-limit bells and allow visual/audio preference without interrupting input. |
| CORE-022 | Clipboard selection and hyperlinks | R1 R10 T1 T25 | P0 | Copy selection and open validated links; enforce remote clipboard policy. |
| CORE-023 | Scrollback and reflow | H5 R1 T1 T25 | P0 | Bound history, resize with history and preserve alternate-screen semantics. |
| CORE-024 | Clear versus reset | R10 R3 | P1 | Clear history without killing process; reset emulator separately; confirm destructive operations. |
| CORE-025 | Search scrollback | R3 T1 T25 | P0 | Find next/previous, preserve selection and scroll position, handle empty/no matches. |
| CORE-026 | Prompt navigation | R10 | P1 | Jump to next/previous detected prompt; hide when integration absent. |
| CORE-027 | Copy mode movement | R3 T1 T25 | P1 | Character/word/line/page/paragraph/history navigation with counts; no bytes leak into child. |
| CORE-028 | Copy mode selection | R3 T1 T25 | P1 | Character, line and rectangular selections, swap ends, yank, yank to line end, cancel and search. |
| CORE-029 | Capture formats | H3 R2 R10 T1 T25 | P1 | Read visible/recent/unwrapped text and ANSI; evaluate HTML export and size limits. |
| CORE-030 | Render backpressure | R10 T1 T25 | P0 | Flood PTY output and slow clients; bounded queues, fair input and recoverable snapshots. |
| CORE-031 | Multifocus copy mode | T3 | P1 | Search selected panes with independent cursors; show match counts; copy only matching selections in stable order as text, Markdown or JSON. |
| CORE-032 | Terminal hints | T1 T2 | P1 | Keyboard labels identify visible URLs, paths and hashes; select copies exact text; URL opening requires user intent. |
| CORE-033 | Sixel placement and fallback | T2 T25 | P2 | Clip sixel to owning pane; test hosts without graphics and enforce image memory bounds. |
| CORE-034 | Synchronized output | T2 T25 | P1 | Honor supported synchronized-update sequences with bounded time and memory; recover on malformed sequences. |
| CORE-035 | Host color negotiation | T1 | P1 | Query supported outer-terminal colors and follow theme switches without overriding explicit child colors. |
| CORE-036 | Shared paste buffers | T26 | P1 | Named and rolling unnamed buffers with byte/count caps, ownership and deletion; redact sensitive content and do not expose buffers across unauthorized clients. |
| CORE-037 | Mouse selection details | T1 | P1 | Double-click word, triple-click line, drag selection, scroll and configurable copy-on-release; honor child mouse reporting. |

### MUX — Multiplexing, navigation and window lifecycle (50)

| ID | Feature | Source | Priority | Acceptance criterion |
|---|---|---|---|---|
| MUX-001 | Daemon independent of GUI | H1 R1 T6 | P0 | Close every client and reattach to the same live process without rerunning commands. |
| MUX-002 | Named sessions | H3 R1 T6 | P0 | Create/list/select/rename/close distinct sessions; stable server-scoped IDs. |
| MUX-003 | Workspace CRUD | H3 H4 T6 | P0 | Create with cwd, label and env; list/get/focus/rename/close; no focus stealing by default. |
| MUX-004 | Tabs CRUD | H3 R3 | P0 | Create/list/get/focus/rename/close and preserve the underlying panes on moves. |
| MUX-005 | Split directions and best fit | H4 R3 T3 T4 | P0 | Split left/right/up/down and automatic fit; accept ratio and explicit cwd/env. |
| MUX-006 | Pane focus and cycling | H4 R3 T3 T4 | P0 | Directional focus, optional wrap, next/previous and explicit target select. |
| MUX-007 | Pane layout queries | H4 T3 T4 | P0 | Inspect layout, neighboring panes and edge geometry using stable IDs. |
| MUX-008 | Pane resize and balance | H4 R3 T3 T4 | P0 | Keyboard and mouse resizing, equalization and optional autobalance. |
| MUX-009 | Pane move, swap and reorder | R3 R5 T3 T4 | P1 | Move in all directions; swap pane positions; preserve processes and focus. |
| MUX-010 | Pane zoom | H4 R3 R10 T3 T4 | P0 | Zoom/unzoom; focus changes and multi-client behavior follow defined ownership policy. Verify header double-click where available and restore exact previous layout. |
| MUX-011 | Floating panes and scratchpads | R3 R5 T3 T4 | P1 | Deferred: removed by owner decision (no floating panes) |
| MUX-012 | Minimized floats | R3 R10 T3 T4 | P1 | Deferred: removed by owner decision (no floating panes) |
| MUX-013 | Pane/tab transfer | R3 R10 | P1 | Move pane to new/existing tab; move tab to other session or window without claiming cross-host process migration. |
| MUX-014 | Drag/drop layout | H1 R10 T3 T4 | P1 | Drag borders, panes and tabs; preserve running processes. |
| MUX-015 | Tab navigation | R3 H5 | P0 | Next/previous, indexed selection including last, move forward/back, history back/forward. |
| MUX-016 | Session picker | R3 R1 T6 | P0 | Search local/remote sessions, tabs, panes and agents with identity and connection state. |
| MUX-017 | Workspace grouping | H4 | P1 | Collapse/expand group, close group only with explicit intent; retain checkout unless separately removed. |
| MUX-018 | Close confirmation | H3 R7 | P0 | Separate detach, close and terminate; confirm active/group/last-item destructive actions. |
| MUX-019 | Undo close | R7 R3 | P1 | Keep a closed pane temporarily alive with a bounded retention timer; restore within window, terminate after expiry. |
| MUX-020 | Close others | R3 | P1 | Close other panes/tabs only with clear target and confirmation where configured. |
| MUX-021 | Last-tab behavior | R3 H3 | P1 | Configurable close-session or keep-empty behavior; client handles empty state. |
| MUX-022 | New window behavior | R10 | P1 | Open current/recent session without unintended new process; handle no available session. |
| MUX-023 | Quick terminal | R10 | P1 | Global shortcut summons/hides scratch terminal; prohibit actions that would make its work unreachable. |
| MUX-024 | Tear-off window | R3 R10 | P1 | Create another view or move tab with explicit semantics; closing a view does not implicitly kill shared work. |
| MUX-025 | Multi-client focus/size ownership | R7 R10 T6 | P0 | One resize authority per PTY; takeover and simultaneous client resizing do not thrash layout. |
| MUX-026 | Client-local seen/read state | H3 R3 | P1 | Mark unread, mute and view completed item without mutating another client's seen state unless explicitly shared. |
| MUX-027 | Session refresh/reconnect state | R3 R10 T6 | P0 | Show stale/disconnected data with retry and last seen; refresh without destroying live processes. |
| MUX-028 | File/path insertion | R3 | P1 | Browse/select path or upload file/photo explicitly; insert escaped path rather than autoexecute. |
| MUX-029 | Directory navigation | R3 H3 | P1 | Open shell in selected path with correct host scope and cwd inheritance policy. |
| MUX-030 | Window title and icons | H5 R10 | P1 | Configure title tokens, manual overrides and reset; retain titles across reconnect. |
| MUX-031 | another product floating header double-click | R3 R10 | P1 | Deferred: removed by owner decision (no floating panes) |
| MUX-032 | Focus follows pointer | R4 T3 | P1 | Optional pointer-focus policy; keyboard focus remains deterministic; overlays and dragging do not steal input unexpectedly. |
| MUX-033 | Explicit window-management mode | T30 T2 | P0 | Mode switch clearly indicated; printable keys and bare Escape reach child in terminal mode; management keys never leak into child. |
| MUX-034 | BSP insertion schemes | T4 | P1 | Test spiral, alternating, longest-side and aspect-sensitive insertion; preserve existing ratios and process IDs. |
| MUX-035 | Directional split preselection | T4 | P1 | Preview next split direction without opening a pane; consume once; explicit split replaces pending selection; provide clear cancel. |
| MUX-036 | Split rotation | T4 | P1 | Rotate focused split axis without replacing either PTY; equalization resets ratios. |
| MUX-037 | Master-stack layout | T3 T4 | P1 | Toggle master/stack and adjust master ratio; respect minimum sizes and viewport orientation. |
| MUX-038 | Scrolling columns layout | T3 T26 | P1 | Append columns beyond viewport, scroll to focus, support configurable width presets; off-screen processes remain live. |
| MUX-039 | Free floating layout and snap | T3 T4 | P1 | Deferred: removed by owner decision (no floating panes) |
| MUX-040 | Shared borders and inner gaps | T3 T4 | P1 | Single shared divider resizes neighbors; configurable gaps respect minimum geometry and cell boundaries. |
| MUX-041 | Percentage resize | T3 T4 | P1 | Width and height presets respect available cells and minimum sizes; show actual size when constrained. |
| MUX-042 | Edge versus center drag targets | T4 | P1 | Center swaps, edge retiles; show drop preview with configurable delay; invalid drop restores topology. |
| MUX-043 | Named layout templates | T4 | P1 | Save, list, load, cycle, delete and export templates; reuse existing panes; keep surplus tiled; confirm any startup commands. |
| MUX-044 | Workspace quick slots | T2 T26 | P1 | Support nine numbered shortcuts and named workspaces; optionally create first shell once on empty switch even with two clients. |
| MUX-045 | Scratch group toggle | T27 T4 | P1 | Deferred: removed by owner decision (no floating panes) |
| MUX-046 | Search all panes with previews | T3 | P1 | Filter authorized panes by title, workspace, preview and known cwd; selecting reveals and focuses the exact pane. |
| MUX-047 | Multifocus membership | T3 | P1 | Select multiple panes with explicit visible membership; follows pane identity through swaps; clear on session change or detach. |
| MUX-048 | Multifocus input broadcast | T3 | P1 | Broadcast only to explicitly selected visible panes; respect per-pane bracketed paste; warn for multi-host mutations; never broadcast approval responses. |
| MUX-049 | Close and quit choice with background notice | H1 P | P1 | Close Window and Quit Seyal and End All are separate verbs in the app menu, palette and CLI; a remembered setting (ask, keep running, end all) applies on last-window close and platform quit; ask lists exactly what keeps running (agents by state, programs, jobs) from one Core impact action and appears only when something runs; a rate-limited notice says what continues in the background. |
| MUX-050 | Background status item | P | P1 | While the service runs without a window a menu bar or tray item shows agent counts (blocked first) and offers open, focus an agent and quit and end all through the same Core actions; configurable or hidden; desktops without a tray fall back to notifications, documented. |

### ACT — Action system, popovers and settings (38)

| ID | Feature | Source | Priority | Acceptance criterion |
|---|---|---|---|---|
| ACT-001 | Action registry | R2 R5 H9 T1 T2 | P0 | Register stable ID, title, category, keywords, argument schema, scope, permissions and origin. |
| ACT-002 | Action palette | R3 R5 T1 T2 | P1 | Fuzzy search, show shortcut, filter unavailable actions; keyboard navigate/execute/cancel. |
| ACT-003 | Shared invocation contract | R2 R5 H4 | P0 | CLI, GUI, TUI and authorized agents resolve same action ID and validate same arguments. |
| ACT-004 | Typed arguments | R2 R5 | P0 | Validate strings, numbers, integers, booleans, arrays and objects; reject unknown/invalid inputs. |
| ACT-005 | Text input popover | R6 | P1 | Prompt for a single value with label/default/validation; cancel returns explicit reason. |
| ACT-006 | Single and multiple choice picker | R6 | P1 | Return stable item IDs, keyboard/mouse support, empty list, filtering and cancellation. |
| ACT-007 | Client targeting | R2 R6 | P1 | Route human request to eligible client; no client returns typed failure, not indefinite wait. |
| ACT-008 | Multi-client response arbitration | R6 | P1 | Concurrent responses resolve exactly once; later/stale replies are rejected; timeout withdraws UI. |
| ACT-009 | Headless prompts | R6 P | P0 | Use noninteractive supplied args or return requires-input with request ID; never auto-approve. |
| ACT-010 | Prompt presentation constraints | P | P1 | Untrusted content cannot spoof native approval chrome; focus returns to original pane after close. |
| ACT-011 | Action context | R5 H9 | P0 | Include session/pane/client/host IDs and invocation origin; authorize targets server-side. |
| ACT-012 | Client action queue | R5 | P1 | Order dependent UI actions; discard queued actions on failure; report absent client. |
| ACT-013 | Keybindings and conflicts | R3 H5 T1 T2 | P0 | Bind/unbind, direct chords, prefix-first defaults, reset and conflict warning. |
| ACT-014 | Key sequences and modes | R5 H5 T1 T2 | P1 | Support multiple prefix aliases, modes, cancel/timeout, help, repeatable actions. |
| ACT-015 | Indexed and custom commands | H5 R5 | P1 | Bind parameterized actions or script commands; keep user typing safe from printable direct shortcuts. |
| ACT-016 | Keymap inspection | R2 H5 T1 T2 | P1 | Show effective bindings, source and unavailable actions; provide export and interactive help. |
| ACT-017 | Context menus | H1 R10 | P1 | Mouse actions for pane/tab/session; application right-click configurable and frame menu preserved. |
| ACT-018 | Toolbar and headers | R3 R4 | P1 | Top/left/right toolbar; always/hover/hidden; configurable buttons and shortcut hints. |
| ACT-019 | Tab appearance | R3 R4 | P2 | Fill available width, icon count/color and shell icon tint; preserve user layout. |
| ACT-020 | Pane appearance | R3 R4 | P2 | Compact/comfortable density, padding X/Y, program-color padding/header, active border and inactive dimming. |
| ACT-021 | Sidebar options | H5 R3 T1 T2 | P1 | Optional collapsed/expanded spaces/agents view, width persistence, text size, swipe toggle and row templates. |
| ACT-022 | Themes | H5 R1 R4 R10 T1 T2 | P1 | Light/dark auto switch, standard/custom palettes, import supported Ghostty/iTerm themes with validation. |
| ACT-023 | Reduced motion and gestures | R3 R10 T1 T2 | P1 | Animation off and accessible indicators; trackpad gestures configurable. |
| ACT-024 | Settings search and reset | R10 T1 T2 | P1 | Search by action/name, deep-link sections, per-value reset, preserve scroll position and validate config. |
| ACT-025 | Window preferences | R3 R10 | P2 | Restore size/position, display changes, launch behavior, Dock/menu bar visibility and tiling manager compatibility. |
| ACT-026 | Agent status indicators | H5 R10 T1 T2 | P1 | Shape/text as well as color; optional animation and mute; never encode state by color alone. |
| ACT-027 | Notifications and sound | H5 R10 T1 T2 | P1 | In-app/system/outer terminal/off, delay, position, per-agent mute, distinct done/request sounds, click target. |
| ACT-028 | Notification suppression | H5 R10 T1 T2 | P1 | Suppress focused-tab and subagent noise; deduplicate delivery and honor unread states. |
| ACT-029 | Mobile client interactions | R14 R10 | P2 | Hardware shortcuts, touch selection, key bar, sticky modifiers, gestures, pane overview and split resize. |
| ACT-030 | Mobile handoff and OS actions | R10 | P3 | Authorized device handoff, Shortcuts/Siri/Spotlight equivalent where available; no hidden action authorization. |
| ACT-031 | Application launcher | T2 T26 | P1 | Discover executables and trusted desktop entries; launch argv directly, never concatenate untrusted entry as shell code; distinguish GUI from terminal launch. |
| ACT-032 | Optional session rail | T5 | P1 | Toggle host/session/pane/file/agent projections; hide rail without changing PTY ownership; filter and navigate with keyboard. |
| ACT-033 | Option explorer and live settings | T1 T2 T26 | P1 | Browse typed options, defaults, scope and validation; distinguish client-local and session-shared changes; edit safely without restart where supported. |
| ACT-034 | Keymap presets and diagnostics | T1 T28 | P1 | Offer compatible tmux/another product-style presets, key explanation and conflict doctor; unsupported chords reported, not silently swallowed. |
| ACT-035 | Theme picker and imports | T1 T25 | P1 | Live preview and revert; import supported Kitty, Ghostty, another product and another product formats; verify color mapping. |
| ACT-036 | Glyph sets and terminal depth fallback | T1 | P1 | Choose border glyph sets and render readable chrome in 16/256/truecolor modes; no glyph dependency for operation. |
| ACT-037 | Custom dock components | T1 | P2 | Optional event/poll/stream-driven components with bounded refresh and subprocess output; no mandatory dashboard. |
| ACT-038 | Showkeys and spotlight | T1 | P2 | Optional demonstration overlay and focused-region dimming; suppress passwords and sensitive input; toggle without modifying child bytes. |

### AGT — Agent lifecycle, orchestration and integrations (79)

| ID | Feature | Source | Priority | Acceptance criterion |
|---|---|---|---|---|
| AGT-001 | Raw CLI agents | H1 H6 T8 T19 | P0 | Launch arbitrary installed harness in PTY; no vendor subscription or replacement required. |
| AGT-002 | Agent list and get | H3 H4 T8 T19 | P0 | Enumerate recognized live agents across permitted hosts with stable pane/session identity. |
| AGT-003 | Agent start | H3 T8 T19 | P1 | Start named agent only in suitable idle shell; validate executable/args; wait for actual readiness or timeout. |
| AGT-004 | Agent name and labels | H3 H6 T8 T19 | P1 | Unique live name, rename/clear, display alias; expire name when occupant is replaced. |
| AGT-005 | Agent read and capture | H3 T8 T19 | P1 | Read bounded visible/recent/unwrapped/detection output; protect private output and secrets. |
| AGT-006 | Send raw keys | H3 H4 T8 T19 | P1 | Target pane explicitly, support key chords; distinguish queued input from executed action. |
| AGT-007 | Atomic prompt submission | H3 R2 T8 T19 | P1 | Paste prompt and submit in order respecting bracketed paste; reject oversized canonical input without partial send. |
| AGT-008 | Wait on agent state | H3 T8 T19 | P1 | Wait for explicit settled states with timeout; already-matching behavior documented; no success inference. |
| AGT-009 | Prompt and wait correlation | H3 P | P1 | Detect observed activity after prompt; expose stall/uncertain outcome; use turn ID when native adapter supports it. |
| AGT-010 | Blocked agent handling | H3 H6 T8 T19 | P0 | Do not inject a new prompt into a blocked approval; route to exact request or native agent screen. |
| AGT-011 | Agent direct attach/takeover | H3 H7 | P1 | Attach to target live terminal; explicit takeover policy and concurrent writer tests. |
| AGT-012 | Agent focus | H3 T8 T19 | P1 | Focus exact target and mark seen according to documented client/server policy. |
| AGT-013 | Status precedence | H6 H4 R8 T8 T19 | P0 | Official lifecycle events outrank heuristic hints; show unknown or stale when evidence missing. Test idle/working/blocked/done/unknown/stale, native vs inferred transitions and process exit separately. |
| AGT-014 | Program status protocol | R8 R10 T8 T19 | P1 | Evaluate OSC 7501 compatibility; validate source, owner, payload size and lifecycle transitions. |
| AGT-015 | Heuristic detection fallback | H6 | P1 | Use opt-in versioned manifests for known agents; label inferred state and test recorded screens. Test wrapped agents and suspended identity explicitly. |
| AGT-016 | Manifest updates and overrides | H6 | P1 | Verify update provenance, local overrides, reload, rollback and malformed-manifest fallback. |
| AGT-017 | Detection explain | H6 | P1 | Explain active source, rule, version, confidence and evidence with redaction. |
| AGT-018 | Agent integration inventory | H3 R2 T8 T19 | P1 | Qualify each documented harness separately; do not claim universal structured state. |
| AGT-019 | Agent setup hooks and skill | R2 H10 T8 T19 | P1 | Install/update/uninstall idempotently without overwriting unrelated configuration; identify required user approval. |
| AGT-020 | Native agent adapters | P | P1 | Evaluate ACP and native APIs; capability negotiation for prompt, events, turn IDs, cancel and approvals. |
| AGT-021 | Subagent aggregation | R10 H4 T8 T19 | P1 | Child completion does not falsely complete parent; expose children without notification storms. |
| AGT-022 | Semantic state vs metadata | H4 T8 T19 | P0 | Separate lifecycle from display title, custom labels and tokens; metadata cannot forge success or approval. |
| AGT-023 | Metadata TTL and bounds | H4 H5 | P1 | Per-resource patches, null removal, TTL, sequence handling, sanitized bounded text and tokens. |
| AGT-024 | Agent rollups and custom view | H4 H6 T8 T19 | P1 | Aggregate blocked/working/done/unknown; filtered projection does not alter global counts or notification facts. Unread completion and agent objective success are independent. |
| AGT-025 | Agent-to-agent delegation | H10 R1 T8 T19 | P1 | Create target, launch agent, submit prompt, wait, collect evidence; authorize each operation independently. |
| AGT-026 | Agent interruption and cancellation | P | P1 | Use adapter cancel if supported, otherwise explicit signal/reattach; distinguish request from confirmed cancellation. |
| AGT-027 | Git worktree list | H3 H4 T9 T13 | P1 | Discover valid worktrees and base repo; reject untrusted ownership unless scoped override. |
| AGT-028 | Git worktree create/open | H3 H4 T9 T13 | P1 | Explicit base/branch/path, existing branch semantics, focus option, group and provenance. |
| AGT-029 | Git worktree remove | H3 H4 T9 T13 | P1 | Dirty checkout requires explicit force; remove checkout only; never delete branch automatically. |
| AGT-030 | Agent change review | P T9 T13 | P1 | Record initial commit and baseline dirty state, enumerate tracked/untracked/deleted/renamed/committed changes and render diff. |
| AGT-031 | Change attribution | P | P1 | Show worktree-scoped changes; assert agent attribution only with verified exclusive writer or provenance; report uncertainty. |
| AGT-032 | Evidence and review gates | P | P1 | Bind tests and approvals to exact revision/diff; invalidate on mutation; agent turn end never grants merge authority. |
| AGT-033 | Wrapper-aware agent discovery | H6 P | P1 | Test supported VM, container and sandbox launch wrappers; classify unavailable process visibility as unknown; never infer from name alone. |
| AGT-034 | Suspended agent identity | H6 P | P1 | Retain identity across observed suspension; distinguish stopped from done and invalidate identity on actual occupant replacement. |
| AGT-035 | Agent preset selection | T10 T8 | P1 | Pick installed harness, model, effort, permission mode and host; validate supported options; never silently weaken approvals. |
| AGT-036 | Agent status disabled mode | T8 T2 | P1 | Disable agent features without disabling terminal, PTY or jobs; no background agent hooks when disabled. |
| AGT-037 | Agent conversation thread | T9 | P1 | Render supported prompts, replies, edits and commands with source labels; fallback recap for unsupported harness; preserve raw session. |
| AGT-038 | Context usage reporting | T9 | P2 | Show context size/limit only when adapter reports valid values; unknown otherwise; never estimate tokens from screen text. |
| AGT-039 | Agent inbox grouping | T9 | P1 | Group needs input, review-ready, working, idle, settled and snoozed; keep observed status distinct from unread state. |
| AGT-040 | Settle and mark unread | T9 T19 | P1 | Explicit human settle and unread restore; record who acted and synchronize across authorized clients; no implicit task acceptance. |
| AGT-041 | Queued agent replies | T9 T12 | P1 | Queue replies for busy agents only through supported adapter; never inject into blocked or unknown program; report delivery separately. |
| AGT-042 | Agent mail | T12 | P1 | Send and read addressed messages or session notices with verified sender, unread/seen and thread IDs; content treated as untrusted data. |
| AGT-043 | Agent mail wake | T12 | P1 | Notify using metadata-only hook or opt-in bounded idle wake; do not paste sender-controlled body or wake blocked panes; enforce write grant. |
| AGT-044 | Delegation result mail | T12 | P1 | Track parent/child task ID and return result/evidence to parent through authorized mail; child finish cannot mark parent done. |
| AGT-045 | Fan-out attempts | T2 T10 T13 | P1 | Launch same prompt in distinct worktrees under configured concurrency; record each baseline, model and result independently. |
| AGT-046 | Fan comparison and selection | T2 T9 T11 | P1 | Compare separate diffs and verify results; explicitly select candidate; do not silently merge or delete rejected work. |
| AGT-047 | Review line comments | T9 | P1 | Attach comments to exact file/hunk/revision, send selected feedback to correct agent; invalidate outdated anchors on mutation. |
| AGT-048 | Turn checkpoints | T14 | P1 | Snapshot tracked and eligible untracked files at observed turn boundary using private refs and temporary index; leave HEAD/index untouched; disclose exclusions. |
| AGT-049 | Checkpoint diff and restore | T14 | P1 | Compare checkpoints and preview restore; create safety snapshot; refuse active writers or overwrite of excluded files unless separately resolved; verify undo. |
| AGT-050 | Worktree shipping preview | T15 | P1 | Commit/push/PR actions show exact revision, branch, remote and changes; enforce repo hooks/policy and explicit authorization; no force or automatic merge. |
| AGT-051 | Local merge conflict recovery | T15 | P2 | Refuse dirty or mismatched base checkout; test fast-forward/squash/conflict abort without unrelated file loss; separate merge authorization. |
| AGT-052 | Agent profiles as data | P H6 | P1 | One profile file per agent kind covers detection, launch, presets, resume, integration, MCP registration and capabilities; users add or override kinds without code; no kind-specific branch in Core's agent modules; a made-up kind works end to end. |
| AGT-053 | Integration installer by mechanism | P H10 | P1 | One installer per mechanism (JSON hooks, TOML managed block, registration command; plugin file later) selected by profile; one hook entry point maps the agent's payload fields into one normalized report; existing hook and registration actions keep names and results; install idempotent, backed up, marker-only uninstall. |
| AGT-054 | Per-kind hook authority and qualification | P H6 | P1 | Profile declares whether hook state outranks screen detection (lifecycle) or only reports session identity (session, default); each capability reports qualified only from a recorded fixture test with the tool version; unqualified kinds still detect and launch. |
| AGT-055 | Persistent agent run record | P | P1 | Every agent occupancy gets a stable never-reused run id with driver, parent/root run, starter, provider session, cwd, repo, linked worktrees with link kind, baseline and subagents; persisted owner-only; survives pane close and service restart; names stay aliases. |
| AGT-056 | Run timeline | P | P1 | Bounded append-only per-run events (state, prompts sent by Seyal per policy, turn ends, tasks, results, subagents, worktrees, checkpoints, commits, ship) each labelled seyal, observed or reported; no scrollback or transcript copied, only pointers; redaction at the writer. |
| AGT-057 | Run change evidence | P T13 | P1 | Files, stats and commits per linked worktree since the run baseline; base/head and an end snapshot of uncommitted work pinned under private refs so the diff stays viewable after worktree removal or branch move; HEAD and index untouched. |
| AGT-058 | Agent-created worktree discovery | P | P1 | Worktrees an agent creates itself are linked to its run by worktree-list diff, descendant process cwd or hook report, labelled reported, observed or candidate; ambiguity shown on every live run in the repo; never claims exclusive attribution without a lease. |
| AGT-059 | Run retention and cleanup | P | P1 | Age, count and byte limits with pins; pruning removes records and their private refs only; cleanup is a previewed plan applied only by its exact digest; dirty, unmerged, live or not-Seyal-created worktrees are never removed without a per-item explicit choice; branches never deleted. |
| AGT-060 | Orchestration task | P H10 T12 | P1 | Any agent, person or MCP client sends a task to an existing or new agent of any profiled kind, visible in a pane or tab by default (pty) or headless on request (acp); placement honors the request without stealing focus; tasks are persisted with the run tree; follow-ups keep the same child and pane; delegate and handover remain as aliases with unchanged fields. |
| AGT-061 | Await task results | P | P1 | Bounded blocking wait for any or all tasks returns results, run and change summary; returns early on blocked or orphaned; returns pending at timeout so tool-call clients can loop; a child's approval is never answered without the approve scope. |
| AGT-062 | Reply capture precedence | P | P1 | Task result source in order protocol turn reply, explicit result, hook reply field, transcript selector, screen extraction; every result labelled with its source, bounded, redacted and marked untrusted; the full reply of a turn is readable; turn mode completes without the child calling result. |
| AGT-063 | Orchestrator wake and child close policy | P T12 | P1 | An idle orchestrator gets a metadata-only notice when its task finishes, never the body and never while a person types; optional close of a child after its task only when its worktree has no uncommitted change, otherwise kept and reported. |
| AGT-064 | Run tree view | P T9 | P1 | Window shows the run tree (orchestrator, children, subagents) with state, activity and task status; per run the now view, timeline, worktree and link kind as text, files, diff, commits, approvals and, for headless runs, the conversation; the cross-agent inbox; recent ended runs with pin, export and confirmed cleanup. |
| AGT-065 | ACP driver | P | P1 | Any agent kind whose profile declares an ACP command runs headless under Seyal: negotiated protocol version, exact turn start/end and reply, tool call, plan, usage, subagent and mode updates as events, permission requests as Core requests, cancel, resume after restart; no fs/terminal client capabilities; crash or protocol violation ends only that run; schema-validated against the official schema. |
| AGT-066 | IBM Bob built-in profile | P | P1 | Bob Shell detected under its interpreter, launched and resumed in a pane with documented hooks only (session, prompt, tool, compaction, turn end with reply, session end) mapped silently from the global settings file, approvals screen-detected in the TUI, headless via its ACP command; license, trust and auto-approve never chosen for the person; each capability qualified by recorded fixtures with the tool version. |
| AGT-067 | Headless to TUI takeover | P | P1 | Between turns a headless run is closed on the protocol and continued in a pane with the profile's resume command as the same run (driver change recorded); one writer at a time; offered per kind only when a fixture proves the session resumes. |
| AGT-068 | Live agent monitoring | P H5 T9 | P1 | Per run: state with source and since, current activity (tool and target), elapsed turn, turn and tool counts, files touched, usage only when reported, plan progress, subagents; stall flagged after a configurable quiet period; adapter health; cross-agent inbox of blocked runs and pending approvals; coalesced live updates to every client. |
| AGT-069 | Approval routing for child agents | P | P1 | A child's permission request or detected block becomes one Core request decided by a user policy rule, a person's scoped expiring grant to an ancestor run, or a person; orchestrators cannot answer by default; every decision recorded with its decider; answered exactly once. |
| AGT-070 | Orchestration budgets, cancellation and deadlock refusal | P | P1 | Per root depth, children, parallel turns and per-task deadline limits with approval beyond them; subtree cancellation children first with requested vs confirmed outcome; an await that would close a wait cycle is refused; no automatic retry. |
| AGT-071 | Run audit export | P | P1 | Export a run or run tree as JSON or Markdown with profile versions, drivers, prompts and replies per policy, tool calls, approvals and deciders, tasks and result sources, worktrees and link kinds, commits and pinned refs; redacted; only stored data. |
| AGT-072 | Agent event pipeline and authority reducer | P H6 | P0 | Every source (process, protocol, hooks, screen, git, Seyal actions) becomes a sequenced source-labelled event bound to a run id; one serial reducer per run applies documented authority precedence (any source may raise a block); stale or foreign reports rejected; every consumer reads the same projections. |
| AGT-073 | Orchestrator onboarding for any kind | P H10 R2 | P1 | Any profiled kind can orchestrate: MCP registration from its profile, $SEYAL_CLI in every pane for agents without MCP, and the version-matched Seyal skill placed per profile (skill folder or managed block) with confirm, idempotent and marker-owned; the skill teaches task, dependencies, await loop, verify, follow-up, reply and the approval and cleanup rules. |
| AGT-074 | Task dependencies and result passing | P T12 | P1 | A task can wait for other tasks and is delivered only when all are done, otherwise ends dependency_failed; their results attach to it bounded, labelled and untrusted; the plan proceeds when the orchestrator's turn has ended. |
| AGT-075 | Task verification | P | P1 | A task may name a verify command run in the child's worktree after its turn through the evidence gate, bound to the exact tree; the result reports pass, exit and output tail; a failed check leads to a follow-up on the same child, never an automatic retry. |
| AGT-076 | Agent restore after restart | H1 P | P1 | After a cold restart each previously live run is offered for resume (ask, auto or off): pty runs reopen in their restored pane with the profile resume command and provider session, ACP runs use session resume; resumed runs link to the earlier run; open tasks continue or end orphaned. |
| AGT-077 | Multi-repo run evidence | P T13 | P1 | A run keeps a list of repositories, not one: a repository is linked when it first appears in a hook cwd, a tool target path, a descendant process cwd or the pane's reported cwd (including after cd or git -C), each with its own baseline, scan and pinned refs; changes before first sight are labelled, never guessed; edits outside any repository appear only as reported paths; work by untracked descendant processes counts toward the run that owns the process. |
| AGT-078 | Push and history-rewrite evidence | P | P1 | Pushes made during a run are recorded from the remote-tracking reflog (remote, branch, old and new sha, time) on each scan, with a pushed event on the run; a push whose old sha is not an ancestor of the new one is flagged as rewritten history and the old sha is pinned under the run's refs; pushes the reflog cannot show (URL remotes, hosting APIs) come only from tool events, labelled reported; Seyal never installs git hooks or changes hooksPath. |
| AGT-079 | Hand-off to an agent in another folder | P T12 | P1 | Any kind, same for every agent: a person can hand work from an agent pane to a new agent of any profiled kind in another folder (brief prefilled from the last reply, editable; content attached only as selected and bounded; nothing written into the target folder); an agent may request the same through agent.task but a working folder outside its own run's folders always needs a person's confirmation card listing folder, kind, task and content; the result returns to the sender labelled; Seyal never widens an agent's own folder access, never detects or parses an agent's refusal text, and agents.cross_workspace off refuses both paths; kind lists come from enabled profiles, no per-agent menu items. |

### REMOTE — Hosts, transport and remote interaction (28)

| ID | Feature | Source | Priority | Acceptance criterion |
|---|---|---|---|---|
| REMOTE-001 | Saved host profiles | H8 R1 R3 T6 T17 | P1 | Add/remove/edit/label/connect/disconnect profiles, show state and stable ID; no implicit fallback to local. |
| REMOTE-002 | Independent connections | H1 R10 T6 T17 | P1 | Maintain multiple hosts concurrently; reconnect one without affecting others. |
| REMOTE-003 | SSH remote attach | H3 H8 R1 T6 T17 | P1 | Honor user SSH config, host-key validation, authentication, named sessions and local UI keybindings. |
| REMOTE-004 | SSH bridge for headless CLI | H3 T6 T17 | P1 | Route explicit host-scoped API requests over SSH without shell interpolation; reject unsupported commands. |
| REMOTE-005 | Keepalive and connection reuse | H5 T6 T17 | P1 | Respect user keepalive settings and optional private control socket; allow disabling managed SSH configuration. |
| REMOTE-006 | Remote authentication recovery | H3 H8 | P1 | Expose actionable auth/network/version errors; retry only safe connections, never silently replay a write. |
| REMOTE-007 | Tailscale connectivity | R1 R10 T6 T17 | P2 | Optional existing tailnet, pairing and device revoke; evaluate embedded transport separately, no forced vendor. |
| REMOTE-008 | Unix socket and SSH-forwarded socket | R10 H4 T6 T17 | P1 | Use permissions-protected local sockets and explicitly forwarded socket addresses; reject unsafe exposure. |
| REMOTE-009 | Remote identity and policy | R11 R13 P | P0 | Authenticate principal/device and enforce session access; revoke connected devices and outstanding grants. |
| REMOTE-010 | Multi-user server modes | R13 | P2 | Personal server first; separately qualify shared-account and login/per-user modes with explicit trust boundaries. |
| REMOTE-011 | Port discovery | R10 | P2 | Enumerate bound TCP ports and process owner when OS permits; distinguish missing capability from no ports. |
| REMOTE-012 | Local/reverse port forwarding | R2 R3 R10 | P2 | List/open/close forwards with direction, bind scope, owner and conflict handling; default loopback. |
| REMOTE-013 | Port sharing and reconnect cleanup | R10 | P2 | Explicit external exposure; recover stale owned forwards or close them; never claim a port was secured without verification. |
| REMOTE-014 | SSH agent forwarding | R10 T6 T17 | P2 | Explicit opt-in per session, local key retention, revoke/close socket; explain remote signing risk. |
| REMOTE-015 | Open remote URLs/files locally | R2 R10 | P2 | Authorized target client, explicit path/URL, safe localhost forwarding; prevent automatic opens from untrusted output. |
| REMOTE-016 | Remote file transfer | R3 R10 T6 T17 | P2 | Explicit destination, path escaping, size limits and integrity check; no unsolicited upload or overwrite. |
| REMOTE-017 | Cross-device clipboard | R1 R10 | P2 | Consent and policy for read/write, direction and host; OSC clipboard requests cannot silently exfiltrate. |
| REMOTE-018 | Mobile/desktop reconnect | R10 | P2 | Network switch and sleep recover with stale view label; no duplicate processes or actions. |
| REMOTE-019 | Transport prioritization | R1 R10 T6 T17 | P0 | Control/input remains responsive during bulk output; bounded streams and flow control. |
| REMOTE-020 | Version negotiation | R2 R10 H3 T6 T17 | P0 | Advertise protocol/features, reject incompatible operations, provide upgrade guidance. |
| REMOTE-021 | Cross-host session and pane composition | T6 T27 | P1 | One client can attach remote session or individual panes on different hosts; titles and operations retain exact execution host. |
| REMOTE-022 | Host setup and discovery | T6 | P1 | Validate SSH host trust, remote install/setup, link test and optional tailnet discovery; no surprise installation or authorization. |
| REMOTE-023 | Resumable verified file copy | T17 | P2 | Restart interrupted transfer from verified offset; hash final bytes; constrain target path and prevent unapproved overwrite. |
| REMOTE-024 | SSH service mode | T25 T29 | P2 | Opt-in SSH server with public key auth, persistent or ephemeral sessions; no unauthenticated public listener by default. |
| REMOTE-025 | Browser terminal client | T2 T27 | P2 | Separate optional web client; authentication, origin checks and explicit session target; closing browser does not kill daemon. |
| REMOTE-026 | TRP transport evaluation | T17 T27 | P2 | Evaluate QUIC with TLS/TCP fallback and pinned peer keys against SSH; expose reconnect and revocation; qualify exact version before enabling. |
| REMOTE-027 | Slow-link rendering experiments | T17 | P2 | Evaluate latest-screen synchronization and speculative echo separately; clearly mark prediction, reconcile server echo and disclose skipped history. |
| REMOTE-028 | Scoped device/agent tokens | T17 T8 | P1 | Issue limited-expiry grants tied to identity/session/verbs; reject escalation, wrong target, expired or revoked token. |

### STATE — Persistence, recovery and process supervision (25)

| ID | Feature | Source | Priority | Acceptance criterion |
|---|---|---|---|---|
| STATE-001 | Live detach and attach | H1 H7 R1 T6 T7 | P0 | Kill client/network connection then reattach same PID and terminal state. |
| STATE-002 | Session snapshot persistence | H7 R1 R10 T6 T7 | P0 | Store stable IDs, names, layout, cwd and metadata atomically; recover corrupt snapshot safely. |
| STATE-003 | History restoration | H7 R1 T6 T7 | P1 | Replay recorded history distinctly from new output; enforce limits and clear-history policy. |
| STATE-004 | Cold restart | H7 R1 T6 T7 | P0 | Recreate layout/new shell; clearly label dead original processes; never claim PID continuity. |
| STATE-005 | Native agent resume | H7 R9 | P1 | Resume only supported session references with explicit trust and existing credentials; show failure honestly. |
| STATE-006 | Program resume protocol | R9 R10 | P1 | Evaluate OSC 7577; only allow trusted executable, cwd and constrained args; validate identity and expiry. |
| STATE-007 | Detection-based resume rules | R10 R2 | P2 | Opt-in allowlisted commands without protocol reports, keep/drop permitted flags and explicit replacement executable. |
| STATE-008 | Resume safety | R9 P | P0 | Do not restart arbitrary destructive commands from terminal output; fail closed on ambiguity; distinguish requested vs resumed. |
| STATE-009 | Live upgrade/handoff | H7 R10 T6 T7 | P1 | Qualify platform-specific live handoff separately from stop/restart; warn when processes will end. Distinguish supported live upgrade from cold restart; verify PID and output continuity. |
| STATE-010 | Server stop/restart controls | H3 R2 R10 T6 T7 | P0 | Stop, restart, if-idle, discard/restore-off with explicit destructive confirmation and clear status. |
| STATE-011 | Managed job start | R1 R2 P | P0 | Spawn explicit argv/cwd/env with captured stdout/stderr or PTY; return stable execution ID. |
| STATE-012 | Wait and exit result | R1 R2 | P0 | Wait for completion; preserve exit code/signal; timeout does not imply failure or termination. |
| STATE-013 | Job output matching | H3 | P1 | Literal/regex wait with bounded snapshot and documented existing-output match semantics; no implied causality. |
| STATE-014 | Cancellation and process tree | R10 P | P0 | Graceful signal then configured escalation to owned process tree; report survivors/uncertain state. |
| STATE-015 | Job detach and log retrieval | P | P0 | Continue managed job without GUI; bounded logs, timestamps, retrieval and explicit retention. |
| STATE-016 | Background summary | P | P1 | Show running, waiting, failed, finished with elapsed time and source; no invented percentages/ETA. |
| STATE-017 | Scheduling | R5 R10 P | P2 | Timer/periodic triggers persisted only where promised; catch-up and overlap policies explicit, secrets never stored in plain logs. |
| STATE-018 | Event ordering and recovery | R10 H4 P T6 T7 | P0 | Monotonic per-host sequence, gap detection and snapshot resync; duplicate events are idempotent. |
| STATE-019 | Upgrade state compatibility | R10 P T6 T7 | P0 | Schema version, migration, backup and rollback; compatibility test old/new client and server. |
| STATE-020 | Standalone runtime mode | T6 | P1 | Run without persistent daemon when selected; explain loss of live detachment; do not create duplicate default daemon. |
| STATE-021 | Stable per-user daemon discovery | T6 | P0 | Resolve desktop and SSH to same owned socket; reject insecure directories; handle legacy socket migration without split brain. |
| STATE-022 | Headless session defaults | T6 | P0 | Create session without TTY; set documented TERM, color and initial geometry; client appearance flags do not alter daemon state. |
| STATE-023 | Shared layout mutation ordering | T6 | P0 | Serialize concurrent topology edits and expose revisions; client-local modes/copy cursors remain independent. |
| STATE-024 | Restored history boundary | T6 | P1 | Persist bounded history atomically; show visible boundary before new shell; restored text never replays commands. |
| STATE-025 | Live daemon upgrade qualification | T7 T6 | P1 | Prove running PTYs and process IDs survive supported upgrade; version mismatch and failed handoff recover safely; cold restart remains distinct. |

### SCRIPT — CLI, RPC, extensions and events (29)

| ID | Feature | Source | Priority | Acceptance criterion |
|---|---|---|---|---|
| SCRIPT-001 | Discoverable CLI | H3 R2 T1 T24 | P0 | Help/version/completion, deterministic JSON and human output, stable exit codes and typed errors. |
| SCRIPT-002 | Headless server lifecycle | H3 R2 T1 T24 | P0 | Run/start/status/stop/config reload; no mandatory GUI/account; secure socket bootstrap. |
| SCRIPT-003 | Machine-readable API schema | H4 R7 R2 T1 T24 | P0 | Introspection lists methods, typed inputs/results, errors and revision; generated compatibility tests. |
| SCRIPT-004 | Socket protocol | H4 R7 T1 T24 | P0 | Correlate request IDs, bound frames, auth and timeouts; local and remote transports share semantics. |
| SCRIPT-005 | Explicit resource targeting | H3 R2 T1 T24 | P0 | Require host/session/pane identifiers for remote or mutating actions; reject ambiguous labels. |
| SCRIPT-006 | Send input and run distinction | H3 R2 T1 T24 | P0 | Raw send vs submit vs managed argv execution have separate semantics and acknowledgements. |
| SCRIPT-007 | Snapshot and event subscription | H4 R2 R7 T1 T24 | P0 | Filter session/all events by capability; reconnect/resync on gaps; bounded subscribers. |
| SCRIPT-008 | Lua custom actions | R5 R2 | P2 | Evaluate Lua vs other scripting host; schemas, invocation context, timeout and bounded recursion. |
| SCRIPT-009 | Lua/API helpers | R5 R10 | P2 | Equivalent call/invoke/JSON/exec helpers with explicit host scope and typed result. |
| SCRIPT-010 | Script timers and event handlers | R5 R10 T1 T24 | P2 | Schedule after/every, subscribe/unsubscribe, stop after timeout and handle callback errors. |
| SCRIPT-011 | Script argument and origin | R2 | P2 | Accept typed key=value/JSON/stdin/file inputs, explicit origin; no untrusted interpolation. |
| SCRIPT-012 | Config format and validation | H5 R2 R5 T1 T24 | P0 | Versioned readable config, default print, validate, origin/provenance, hot reload atomic last-good fallback. |
| SCRIPT-013 | Plugin manifest | H9 H4 T1 T24 | P1 | Declare ID/version/platforms/actions/entrypoints/events and permissions; reject incompatible manifest. |
| SCRIPT-014 | Plugin install/link/unlink | H9 H4 | P1 | Review source and capabilities, pin revision, disable/enable/unlink; no surprise execution on install. |
| SCRIPT-015 | Plugin actions | H4 H9 T1 T24 | P1 | Resolve qualified ID, pass scoped context, log invocation and enforce disabled/platform errors. |
| SCRIPT-016 | Plugin pane entrypoints | H4 H9 | P1 | Open declared TUI in targeted placement; respect native terminal protocols and process cleanup. |
| SCRIPT-017 | Plugin event hooks | H4 H9 T1 T24 | P1 | Filter event names, bounded execution/concurrency, prevent recursive storms and isolate failures. |
| SCRIPT-018 | Plugin config/state paths | H4 | P1 | Per-plugin directories with ownership, migrations and explicit cleanup; no false sandbox claim. |
| SCRIPT-019 | Plugin logs | H4 H9 | P1 | List recent action/hook log status, bounded stdout/stderr and redaction. |
| SCRIPT-020 | Marketplace | H2 H9 | P3 | Evaluate discovery and signed distribution; treat publication roadmap separately from shipped features. |
| SCRIPT-021 | Block plugins | R1 R7 | P3 | Investigate documented block creator interfaces; do not claim another product plugin parity until API and lifecycle verified. |
| SCRIPT-022 | Tape workflow language | T21 | P2 | Parse versioned replayable actions with typed targets, waits, error handling and dry-run; untrusted tapes cannot auto-execute. |
| SCRIPT-023 | Tape recording | T22 | P2 | Record explicit selected interactions and timing into editable script; pause/redact secrets and confirm replay before execution. |
| SCRIPT-024 | Pane screenshots | T1 | P1 | Export authorized pane as PNG, SVG, ANSI, HTML or plain text; sanitize HTML and enforce size caps. |
| SCRIPT-025 | Pane log capture | T1 T2 | P1 | Opt-in bounded output logs separate from shell history; retention controls and secret-aware access; no invisible recording. |
| SCRIPT-026 | Version-matched agent skill | T8 | P1 | Expose installed-version commands and errors through CLI skill topics; avoid stale examples; no arbitrary external instructions executed. |
| SCRIPT-027 | another product compatibility adapter | T19 | P2 | Map workspace/tab/pane and status semantics; advertise only supported verbs; return explicit unsupported errors; contract-test consumers. |
| SCRIPT-028 | tmux compatibility shim | T20 | P2 | Evaluate supported tmux verbs for existing agent teams and scripts; detect unsupported flags, preserve explicit target and enforce same permissions. |
| SCRIPT-029 | another product integration action bridge | T18 | P2 | Evaluate documented action/keymap bridge, optional backend and topology synchronization; transactional config install/uninstall and version checks; label experimental. |

### SEC — Security, performance, accessibility and release engineering (22)

| ID | Feature | Source | Priority | Acceptance criterion |
|---|---|---|---|---|
| SEC-001 | Local principal isolation | R13 P | P0 | Per-user socket/data permissions; cross-user access denied by default. |
| SEC-002 | Least privilege | R11 P | P0 | Scope read/input/launch/close/approval/forward/plugin capabilities; deny unauthorized paths and actions. |
| SEC-003 | Approval enforcement | P | P0 | Bind user, target, operation, args, expiry and nonce; atomic single-use grant; reject replay or mutation. |
| SEC-004 | No universal approval claims | P | P0 | Warn that raw PTY cannot enforce semantic tool policy; restrict managed operations at actual OS/API boundary. |
| SEC-005 | Untrusted terminal output | R8 R9 R10 P | P0 | Fuzz OSC/parser, cap payloads, strip controls in metadata; no arbitrary command from reported text. |
| SEC-006 | Secrets and logs | R15 P | P0 | No default telemetry; configurable recording, protected storage, redaction and export/delete. |
| SEC-007 | Credential brokerage | P | P2 | Use OS keychain/secret references and scoped grant; avoid copying long-lived tokens into agents or output. |
| SEC-008 | Execution isolation | P | P1 | Worktrees separate edits but not permissions; qualify OS sandbox/containers/VMs with explicit constraints. |
| SEC-009 | Resource limits | R10 P | P0 | Bound scrollback, queues, logs, image buffers, tasks, event fanout and retained snapshots. |
| SEC-010 | Resource measurement | P | P1 | Report host/process CPU/memory only with reliable ownership, OS support and timestamps; no fake metrics. |
| SEC-011 | Crash containment | P | P0 | Crash one renderer/adapter/plugin; independent sessions remain responsive or report degraded state. |
| SEC-012 | Performance budget | P | P0 | Benchmark startup/input latency/idle RSS/CPU, heavy output and many sessions on each supported platform; set evidence-based budgets. |
| SEC-013 | Power efficiency | R10 P | P1 | Measure idle and background load, sleeping clients and redraw throttling; reduce motion honors OS preference. |
| SEC-014 | Accessibility | R10 P | P1 | Keyboard-only navigation, accessible labels/focus, screen reader, zoom, contrast and noncolor state markers. |
| SEC-015 | Diagnostics | R10 H6 H5 | P1 | Version, config source, connection logs, detection explanation, resource diagnostics; user-controlled redacted export. |
| SEC-016 | Packaging and installation | H1 H3 R12 | P1 | Native packages, versioned binaries, offline install and uninstall; no surprise shell modifications. |
| SEC-017 | Update channels | H3 R10 | P1 | Stable/preview opt-in, signed/checksummed releases, compatible migration and clear restart impact. |
| SEC-018 | Supply chain and licensing | H1 P | P0 | Record component versions/licenses, notices, SBOM, provenance; independent review of reuse and distribution rights. |
| SEC-019 | Platform qualification | H1 R12 P | P0 | Publish supported client/server OS matrix with exact tests; unsupported capabilities are disabled, not simulated. |
| SEC-020 | Agent control verb grants | T8 T11 T12 | P0 | Separate read, input, task, admin and other scoped privileges; cross-pane and cross-host denied by default unless granted; same checks through every adapter. |
| SEC-021 | Git execution trust boundary | T14 T15 | P0 | Do not execute untrusted repository hooks, filters or config implicitly; explicit trusted policy; never bypass required project hooks to publish work. |
| SEC-022 | Optional native desktop client spike | T27 T25 | P2 | Qualify native client or embedding only against actual shipped release; do not promise preview guios functionality. |

### WORK — Differentiation: work records and headless applications (32)

| ID | Feature | Source | Priority | Acceptance criterion |
|---|---|---|---|---|
| WORK-001 | Work record | P | P1 | Persist objective, owner, host IDs, sessions, execution receipts, artifacts, changes and decisions; no forced workflow graph. |
| WORK-002 | Work record CLI and API | P | P1 | Create/list/get/link/close/archive authorized work without GUI; preserve records after process exit. |
| WORK-003 | Execution receipts | P | P1 | Capture actor, target, start/end, inputs with redaction, exit/uncertain outcome and evidence reference. |
| WORK-004 | Activity inbox | P R10 H6 T9 T11 T12 | P1 | Group blocked/failed/working/done/unknown across hosts; prioritize attention; filters and acknowledge. Include task and mail events without conflating them with approvals. |
| WORK-005 | Changes popover | P T9 T11 T12 | P1 | Show concise agent/worktree summary, changed file count and review state; open full diff on demand. |
| WORK-006 | Background activity popover | P | P1 | Default concise aggregate, recent failures/completions and elapsed times; inspect exact logs when selected. |
| WORK-007 | Review sheet | P T9 T11 T12 | P1 | Full-width diff for large changes, artifact/test links and manual review decision; never auto-merge. |
| WORK-008 | Capability registry | P | P2 | Register CLI/API/MCP operation, schemas, read/write side effects, required permissions and result type. |
| WORK-009 | Headless CLI adapter | P | P2 | Invoke declared argv without shell interpolation; capture stdout/stderr and parse structured output only when declared. |
| WORK-010 | API/MCP adapters | P | P2 | Discover and call authorized tools; capability negotiation, timeout and typed result; no unsupported guarantees. |
| WORK-011 | Structured result viewer | P | P2 | Raw output plus validated JSON/table/diff/artifact views; do not mutate stdout or pipeline semantics. |
| WORK-012 | MCP Apps host investigation | P | P3 | Sandbox interactive UI with narrowly authorized bridge and no ambient credentials; qualify against official specification. |
| WORK-013 | Human request API | R6 P | P2 | Headless app can request input/selection/decision; exact-once response, timeout, cancel and no-client behavior. |
| WORK-014 | Cross-agent handoff | P T9 T11 T12 | P2 | Transfer selected scoped context and evidence; no automatic credential/history sharing. |
| WORK-015 | Workflow composition | R5 H9 P | P3 | Compose explicit operations with dependencies, typed outputs, partial failures and safe retry; no graph for unrelated work. |
| WORK-016 | Artifact indexing | P T9 T11 T12 | P2 | Register actual files with host/path/hash/media type, access control and retention; avoid claiming remote files accessible locally. |
| WORK-017 | Search and history | P | P2 | Search work, sessions, commands, outputs and artifacts under retention/access rules; no mandatory AI indexing. |
| WORK-018 | Uncertain outcome | P | P0 | Distinguish transport error, queued input, running, exit, cancelled, unknown and verified outcome; no blind retry of mutations. |
| WORK-019 | File explorer and previews | T23 T5 | P1 | Browse authorized local or remote files, preview within limits and select a path without executing content; no implicit transfer. |
| WORK-020 | Task capture and board | T11 | P1 | Create durable task cards with title, prompt, optional repository/host, attachments and stage; keyboard list/board and draft retention. |
| WORK-021 | Task claim arbitration | T11 | P0 | Atomic claim grants only one holder; enforce holder-only finish/release; idempotent repeat after lost response; release stale holders with evidence. |
| WORK-022 | Task stages and blocking | T11 | P1 | Track todo, plan, doing, verify, review, shipped and done separately; block/unblock with reason; stage changes journaled and policy gated. |
| WORK-023 | Repository-wide task federation | T11 | P1 | Normalize repository identity cautiously; owner host arbitrates cross-host claims; partition shows unknown, not duplicate assignment. |
| WORK-024 | Independent verification command | T11 | P1 | Human-configured verification runs on target worktree with timeout, captured exit/output and exact revision; failed verification returns task for correction. |
| WORK-025 | Task dispatch manual and pull | T11 | P1 | Manual default; pull offers eligible next task only after explicit completion, not mere turn end; no dispatch to blocked agents. |
| WORK-026 | Automatic task dispatch | T11 | P2 | Opt-in auto starts worktree/agent from approved preset; per-host and total caps, ask-first exclusion, partial launch cleanup and no silent restart of in-progress work. |
| WORK-027 | Dispatch safety switches | T11 | P1 | Pause, quiet hours, consecutive failure cutoff and provider-limit stop; persist policy, require authorized resume and never answer approvals. |
| WORK-028 | Task attachment storage | T11 | P1 | Store content by hash with byte/count quotas and authorization; accept bytes not arbitrary daemon paths; preview typed content safely, support download and GC. |
| WORK-029 | Task history and board event subscription | T11 | P1 | Expose claims, stage, verify, attachment and release events to CLI/API and GUI; explicit ordering and replay recovery. |
| WORK-030 | Task ready-to-publish surface | T11 T15 | P1 | Show commit, push and open-PR separately from merge; bind confirmation to immutable revision and destination; observe remote outcome independently. |
| WORK-031 | Inbox dismiss and snooze | T9 | P1 | Dismiss or snooze informational events, restore unread; never snooze away an active approval or required human response; preserve audit record. |
| WORK-032 | Inbox phone notifications | T16 T9 | P2 | Opt-in paired notifications only for allowed event types; redact sensitive payloads; avoid duplicate delivery, route to authenticated exact request. |

### BROWSER — Agent browser (8)

| ID | Feature | Source | Priority | Acceptance criterion |
|---|---|---|---|---|
| BROWSER-001 | Agent-owned browser started by Core | P | P1 | Core starts a system Chromium-family browser over the debugging pipe (no TCP port), headless by default or headed on request, with a throwaway owner-only profile; discovery is data (setting, env, documented candidates) and a missing browser is a clear error naming what was tried. |
| BROWSER-002 | Accessibility snapshot with element refs | P | P1 | browser.snapshot returns compact role/name/state lines with short refs; refs stay valid across snapshots and become stale_ref (never another element) after navigation; interactive-only mode and a line cap. |
| BROWSER-003 | Act on the page with honest outcomes | P | P1 | click/fill/press/navigate/wait/eval/screenshot; real pointer and key input; a covered, hidden or disabled target is refused with the reason; every input action answers url, title, navigated and new problems. |
| BROWSER-004 | Browser talks back to the agent | P | P1 | Console errors, page exceptions, failed and 4xx/5xx requests, dialogs, navigations and window.seyal.send messages reach the agent through browser.events (after/wait/kinds) and Core events; dialogs never block the page. |
| BROWSER-005 | Person points at an element for the agent | P | P1 | browser.pick shows an outline and returns the clicked element with a ref; the picker runs in an isolated world so page scripts cannot forge a pick. |
| BROWSER-006 | Browser isolation and policy | P | P1 | A pane-token agent sees and drives only browsers its pane opened; URL schemes limited by setting; page-derived text marked untrusted; no background browser traffic. |
| BROWSER-007 | Curated MCP browser tools | P | P1 | Agents find the browser from the curated MCP list without searching. |
| BROWSER-008 | Browser pane in the terminal client | P | P2 | Term shows a browser pane from screencast frames with input forwarding, so the person can watch and steer without a separate window. |

## 10. Open decisions, blockers and risk register

| Item | Resolution needed |
|---|---|
| Exhaustiveness | Complete Phase 0; selected public pages do not prove every minor feature was inventoried. |
| Reference versions | Capture exact another product and another product commits/tags and another product release/channel; audit newly added and removed capabilities. |
| another product desktop scope | Investigate separately if different from the documented TUI. |
| another product reuse | Free availability is not an open-source grant; clean implementation until license evidence. |
| Runtime adoption | Compare another product and another product forks or integrations vs new runtime; quantify ongoing upstream maintenance and adapter limitations. |
| GUI client platforms | Confirm macOS/Linux/Windows/mobile priority; per-platform native features may differ. |
| Scripting | Decide configuration and extension language after security, compatibility and packaging evaluation. |
| App hosting | Evaluate MCP Apps and sandbox boundary with primary spec before committing. |
| Agent fidelity | Real agent hooks/API and version-specific fixture matrix needed; unknown states are acceptable. |
| Approval semantics | Explicitly distinguish managed operations, external agent approvals and unrestricted raw shell. |
| Data retention | Define default log/history retention, encryption at rest and export/delete policies. |
| Performance | Measure before fixing numeric launch/RSS/latency goals. |
| Product validation | No user study or hands-on competitive benchmark performed. |
| Execution environment | No parallel delegated agents, no target repo or approved implementation base, no code changes. |

## 11. Primary source register

Public sources consulted on 12 December 2026. These are documentation pointers, not exact pinned release artifacts. Source IDs in the matrix indicate reference inspiration, not a claim of exact feature parity. Proposed requirements labeled P are ours; mixed P/reference rows explicitly extend the reference behavior. Some rows summarize settings or release-note groups and need atomization in the closure audit.

- **H1** — [another product upstream repository and license](https://example.invalid/)
- **H2** — [another product TUI documentation index](https://example.invalid/)
- **H3** — [another product CLI reference](https://example.invalid/)
- **H4** — [another product socket API](https://example.invalid/)
- **H5** — [another product configuration](https://example.invalid/)
- **H6** — [another product agents](https://example.invalid/)
- **H7** — [another product session state](https://example.invalid/)
- **H8** — [another product connecting machines](https://example.invalid/)
- **H9** — [another product plugins](https://example.invalid/)
- **H10** — [another product agent skill](https://example.invalid/)
- **R1** — [another product architecture and product features](https://example.invalid/)
- **R2** — [another product command reference](https://example.invalid/)
- **R3** — [another product Mac actions](https://example.invalid/)
- **R4** — [another product Mac settings](https://example.invalid/)
- **R5** — [another product Lua API](https://example.invalid/)
- **R6** — [another product custom UI](https://example.invalid/)
- **R7** — [another product server API](https://example.invalid/)
- **R8** — [another product program status proposal](https://example.invalid/)
- **R9** — [another product program resume proposal](https://example.invalid/)
- **R10** — [another product changelog](https://example.invalid/)
- **R11** — [another product device policy](https://example.invalid/)
- **R12** — [another product installation and platform availability](https://example.invalid/)
- **R13** — [another product server modes](https://example.invalid/)
- **R14** — [another product iOS actions](https://example.invalid/)
- **R15** — [another product public availability announcement, 2026-12-03](https://example.invalid/)
- **T1** — [another product upstream (MIT) and feature overview](https://example.invalid/)
- **T2** — [Documentation index](https://example.invalid/)
- **T3** — [Layout modes](https://example.invalid/)
- **T4** — [BSP tiling](https://example.invalid/)
- **T5** — [Session rail](https://example.invalid/)
- **T6** — [Sessions and daemon](https://example.invalid/)
- **T7** — [Daemon restart and live upgrade](https://example.invalid/)
- **T8** — [Agents](https://example.invalid/)
- **T9** — [Inbox and review](https://example.invalid/)
- **T10** — [Starting an agent](https://example.invalid/)
- **T11** — [Task boards](https://example.invalid/)
- **T12** — [Agent messaging](https://example.invalid/)
- **T13** — [Worktrees](https://example.invalid/)
- **T14** — [Checkpoints](https://example.invalid/)
- **T15** — [Ship](https://example.invalid/)
- **T16** — [Push notifications](https://example.invalid/)
- **T17** — [Remote over TRP](https://example.invalid/)
- **T18** — [another product integration](https://example.invalid/)
- **T19** — [another product compatibility](https://example.invalid/)
- **T20** — [tmux shim](https://example.invalid/)
- **T21** — [Tape scripting](https://example.invalid/)
- **T22** — [Tape recording](https://example.invalid/)
- **T23** — [Files view](https://example.invalid/)
- **T24** — [Command finder](https://example.invalid/)
- **T25** — [Architecture](https://example.invalid/)
- **T26** — [Workspaces and windows configuration](https://example.invalid/)
- **T27** — [Product overview, preview and experimental features](https://example.invalid/)
- **T28** — [Comparison (vendor-authored)](https://example.invalid/)
- **T29** — [CLI scripting examples](https://example.invalid/)
- **T30** — [Getting started and modes](https://example.invalid/)
- **P** — Product proposal; not competitor parity evidence

## 12. Completion accounting

| Area | Requirements |
|---|---:|
| Terminal engine and native input | 37 |
| Multiplexing, navigation and window lifecycle | 50 |
| Action system, popovers and settings | 38 |
| Agent lifecycle, orchestration and integrations | 79 |
| Hosts, transport and remote interaction | 28 |
| Persistence, recovery and process supervision | 25 |
| CLI, RPC, extensions and events | 29 |
| Security, performance, accessibility and release engineering | 22 |
| Differentiation: work records and headless applications | 32 |
| Agent browser | 8 |
| **Total** | **348** |

Priority distribution: P0: 82, P1: 212, P2: 49, P3: 5. All are planned, not implemented.

## 13. Revision notes

- v0.1: 219 requirements, another product and another product.
- v0.2: 91 new atomic requirements (including four explicit another product/another product gaps); all 219 original IDs retained; overlapping source mappings and acceptance criteria updated. 15 proposed ADRs and 21 end-to-end journeys.
- Research coverage remains provisional: another product documentation reviewed, not an exhaustive version-pinned source/CLI/config audit; independent reviewers not available in this chat. No repository changes or implementation performed.
- v0.3 (15 Dec 2026): 13 agent requirements AGT-052..064 (profiles as data, run ledger, orchestration tasks and await, run tree view); decisions in docs/adr/0005..0007; reference integration architecture studied from another product source (fc0f99a, read-only).
- v0.4 (15 Dec 2026): AGT-065..072 (ACP driver, IBM Bob profile, headless-to-TUI takeover, live monitoring, approval routing, orchestration budgets/cancel/deadlock, audit export, event pipeline and authority reducer); ADR-0008; architecture map docs/design/agent-platform.md. Bob facts verified from its 2.1.0 package and official docs.
- v0.5 (15 Dec 2026): AGT-073..076 (orchestrator onboarding for any kind, task dependencies and result passing, task verification, agent restore after restart); visible panes are the default for orchestrated children; Bob Shell in scope, Bob IDE out of scope.
- v0.6 (15 Dec 2026): MUX-049 close/quit choice with background notice, MUX-050 background status item (docs/design/quit-and-background.md); system restart behaviour stated in one place.
- v0.7 (15 Dec 2026): AGT-077 multi-repo run evidence (runs follow cd and git -C across repositories), AGT-078 push and history-rewrite evidence (remote-tracking reflog, force push flagged, old sha pinned).
- v0.8 (15 Dec 2026): AGT-079 hand-off to an agent in another folder for agents limited to their own folder; person-started or person-confirmed, any kind, never widens an agent's access; agent kinds in the UI come from profiles, no per-agent menu items.
- v0.9 (15 Dec 2026): BROWSER-001..008 agent browser (docs/design/agent-browser.md), listed here and counted; BROWSER-001..007 are built (docs/status.md).
