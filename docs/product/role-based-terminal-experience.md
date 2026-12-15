# Seyal — role-based terminal experience and feature requirements

**Status:** Proposed product requirements for review, 14 December 2026  
**Scope:** Future product development after the [Engineering Foundation milestone](https://github.com/seyal-org/seyal/milestone/1).

**Baseline:** [Product PRD and ADRs](../../terminal_prd_and_adrs.md), [feature backlog](../../terminal_feature_backlog.csv), [Engineering Foundation tracker](https://github.com/seyal-org/seyal/issues/3). This is an extension of the existing product requirements. It preserves the existing 310 requirements, current UI behavior, bug fixes, terminal fidelity, security boundaries and agent orchestration. It introduces no implementation or approval of an architecture change.

## 1. Product intent

Seyal is a native, general-purpose terminal and execution workspace for people who work in terminals throughout the day. It must serve users who never use an AI agent as well as users running many collaborating agents. The product should feel contemporary, fast, discoverable and flexible. The shell or TUI remains a fully functional first-class application inside each terminal.

The problems to solve are finding the right execution context, safely switching among machines and environments, arranging live work, maintaining multiple sessions, recovering interrupted work, and coordinating humans and agents. Avoid permanent dashboards, forced role modes, mandatory AI, fake metrics, arbitrary display limits, duplicated tool implementations or product-specific wrappers required for ordinary shell commands.

### Design principles

- Open a usable terminal immediately. Every extra surface is optional and accessible by keyboard and mouse. Preserve scrollback, focus, IME, terminal modes, accessibility, resize behavior and shell/TUI input semantics.
- A user can organize work across windows, named sessions, workspaces, tabs and panes. Offer several layout styles, per-user defaults, quick switching, and independent show/hide/resize controls. No fixed design limit of four tabs or panes. Resource ceilings, where needed, follow measured capacity and explicit error reporting; UI overflow never silently drops sessions.
- Treat context as a property of a launch and a live session. Show the source, scope, freshness and trust of a context value when it matters. Do not imply a shell command necessarily uses a displayed default.
- Use system tools, credential providers and existing configuration where possible. Support arbitrary commands and extensibility. A generic profile works without vendor-specific integration.
- Keep the central terminal runtime independent of UI, optional integrations, cloud services and external authentication. Use existing actions for CLI, MCP, GUI and headless automation consistently.
- Preserve working features and regression evidence. The original PRD/backlog remains the authority for original requirement IDs, implementation status, dependencies, milestones and acceptance. This document preserves their acceptance criteria in Appendix A; if the source changes, reconcile the appendix rather than creating a conflicting baseline.

## 2. Personas and daily workflows

Examples are illustrative usage scenarios, not product limits, measured deployments, or claims that all integrations already exist.

| Role | Real daily workflow and tools | Example concurrent work | Seyal value |
|---|---|---|---|
| DevOps/platform engineer | AWS CLI, Azure CLI, kubelogin, kubectl, k9s, Helm, Argo CD/Flux, stern, Ansible, Terraform/OpenTofu, gh, jq | 15 tabs, 40 panes across dev, staging, production and on-premises clusters | Explicit cluster/account/namespace per launch, multiple independent login contexts, persistent logs, reusable deployment workspace, fast switching |
| System administrator | OpenSSH, rsync, scp, sftp, tmux, vim, journalctl, systemctl, htop, Ansible | 50 saved hosts across environments, 15 simultaneous connections | Host groups, SSH config discovery, jump hosts, current sessions vs new connections, clear reconnection and transfer/forwarding controls |
| Software developer | git, gh, lazygit, cargo, pnpm, npm, Python, Docker/Podman, psql, Redis CLI, Neovim, Claude Code, Codex | 4 projects, 15+ panes, several build/watch jobs and agents | Restore project layouts, start dependency servers, worktrees, test output, searchable terminal history, agent delegation and review |
| SRE/on-call engineer | kubectl, stern, journalctl, psql, curl, dig, tcpdump, monitoring CLIs, Git deployment history | 20–30 panes during an incident, changing focus rapidly | Incident workspace, pin/zoom, timestamped bookmarks, output search, selective diagnostics, background monitors and safe context labeling |
| Cloud/infrastructure engineer | aws, az, gcloud, terraform/tofu, helm, kubectl, vault | Several accounts/subscriptions/projects, 10–20 terminal sessions | Scoped environment settings, named cloud and tool configuration, auth renewal, explicit workspace/backends and safe switching |
| Database/data engineer | psql, mysql, redis-cli, Python, dbt, migration tools, jq | Several read-only and development database connections, query and migration panes | Profiles with secret references, clear target/database identity, reusable task layouts, output capture under consent |
| Network/security engineer | SSH to network appliances, dig, traceroute, tcpdump, ip, nmap in authorized environments, log analysis | Many saved devices and simultaneous monitoring sessions | Host grouping, host identity, optional scratch panes, safe broadcast membership, scoped diagnostics and redacted evidence |
| AI developer/technical lead | Claude Code, Codex, other CLI agents, git worktree, tests, gh, MCP | Multiple projects, 10–20 agents/subagents and many ordinary terminals | Retain another product-like orchestration, parent/child topology, attention and approval inbox, task delivery and receipts, direct terminal takeovers, worktree isolation and evidence |

Roles are examples of how the same capabilities compose. Users must be able to mix any role, tool, custom command, or layout in a session.

### 2.1 DevOps journey: multiple Kubernetes and cloud logins

1. Discover configured clusters and contexts from user-selected kubeconfig sources and provider configurations. Do not automatically import untrusted kubeconfigs or invoke exec credential plugins during discovery.
2. From the command palette, select AWS development, Azure staging or production, or on-premises. Show location, cluster, namespace, identity and account/region when supported by a trusted adapter. Display unknown fields honestly.
3. Open the selected target in a new tab, split, workspace or new window; alternatively focus a matching live pane. Selecting a profile never changes another live pane or a running watch.
4. Keep independent sessions for developer, staging and production. Use per-launch environment configuration, separate user-selected kubeconfigs where needed, or explicit context flags. Do not call global context switching commands implicitly or mutate shared kubeconfig. Child processes may override their target; the UI distinguishes configured/observed defaults from actual command destinations.
5. Run ordinary tools directly: kubectl get pods, k9s, stern, helm or kubelogin. Keep full interactive behavior. Authentication remains with provider CLIs and configured exec helpers. Explicitly handle expired credentials, browser/device login, cancellation, account selection and failed renewal without exposing tokens. Detect and report shared auth/config state limitations rather than promising isolation.
6. Persist the workspace and recall it later. A live process stays on its original target unless the user explicitly changes it. An explicit context change in an idle shell is performed through an adapter that can verify the effect, otherwise launch a new shell; do not inject commands into a running TUI.
7. Production accent and label make the chosen default visible. Such appearance is a reminder, not a substitute for cloud IAM, Kubernetes RBAC, or agent action authorization. Destructive managed actions use the existing approval policy.

Example: Pane A uses a named EKS dev context in the payments namespace with a read-only AWS profile; pane B uses an AKS staging context and Azure CLI/kubelogin; pane C tails production logs. Switching A to another cluster must not stop or redirect B/C, rewrite their kubeconfig, or alter their authentication identity. Kubernetes contexts group cluster, namespace and user; an explicit command flag may override the configured default.

### 2.2 Administrator journey: connections and remote sessions

- Search or group hosts by name, tag, environment, location, username and jump host; pin favorites and see recent connections. Respect OpenSSH configuration, including aliases, identity selection, ProxyJump and host-key policy. Avoid guessing resolved destinations, credentials or connection status.
- A host entry offers focus existing pane, open additional SSH pane, open a new tab/window, or open an explicitly supported file transfer/port forward task.
- Distinguish local terminal, SSH subprocess, and resumable remote runtime/multiplexer session. Closing/hiding the UI keeps eligible live sessions. Reconnecting a transport alone cannot recreate a dead shell or resurrect its remote process. Show reconnecting, disconnected, auth required, host-key changed and process-ended states with explicit recovery.
- Provide file copy progress and cancellation when supported by underlying tools, and forwarding status and explicit close. Keep remote privileges and existing forwarding policies. No automatic host-key acceptance, broad agent forwarding or unintended public listener.
- User may open 50 saved hosts and several live connections to one host. Do not conflate a host profile with a live connection or close other sessions when switching.

### 2.3 Developer journey: local project workspace

- Open a repository or worktree and restore a preferred layout with editor, shell, build/watch jobs, database, application logs, test runner and agents. Startup actions are explicit and distinguish an existing live process from a saved command. Never rerun a non-idempotent command automatically.
- Move or reorder tabs/panes, tear off a window, float a scratch terminal, zoom a pane and restore a layout without restarting processes or losing scrollback.
- Search across panes and output with scope filters. Open a matching result to its original session. Existing Git/worktree functions remain fully available. Find changed files and diffs on demand and invoke user tools.
- Launch agents under selected project/worktree profiles, preserve parent/child links and task information, monitor real attention states, navigate to the original pane, send input explicitly, cancel, and collect actual results. Agent status must be correlated with runtime and adapter evidence; a terminal's text alone cannot approve or authorize a task.

### 2.4 Incident workspace

- Start a temporary named incident workspace with a template for logs, deployment status, SSH, traces, database, network and optional agents. Choose environment and scope before launching any commands.
- Pin selected monitoring panes, bookmark command/output ranges with timestamps and source identity, search selected panes, compare relevant log excerpts and focus the affected terminal. Background processes keep running within their normal lifetime and resource budget.
- Provide reliable failure indicators only where the shell/runtime provides exit status. Unknown exit status remains unknown. Do not invent incident severity, outage diagnosis or progress.
- Export selected diagnostics locally, with preview, consent, provenance, retention and redaction. Never automatically export full histories, secrets or customer data.
- Close or retain the incident workspace explicitly and restore the prior working layout.

### 2.5 Cloud, database and infrastructure contexts

Cloud contexts cover named AWS profiles/account/role/region; Azure tenant/subscription/identity; Google Cloud named configuration/project/account. Terraform/OpenTofu supports working directory and observed workspace/backend metadata (do not implicitly run init, plan or apply). Database profiles support executable, connection alias, database/role/host references and safe display names. Never embed passwords or authentication tokens in tab labels, command history, logs, profile exports, process arguments where avoidable, or generated config.

Use provider-specific adapters and official tooling; show unsupported, unknown or stale values rather than assuming successful auth or verified identity. Generic user profiles may set shell working directory, a literal argv and environment references without a recognized adapter.

## 3. Workspace experience and presentation

### 3.1 Flexible navigation

- Support user-selected horizontal or vertical tabs, multiple windows, nested split trees, master/stack, scrolling columns, tiled and floating/scratch layouts, quick-focus and zoom. Reuse existing MUX features. Preserve focus, terminal modes and scrollback while rearranging.
- Support tab groups, pin/reorder/rename, scrolling and a searchable overflow list. A workspace list, pane search and agent inbox can navigate all live sessions including those not visible. Users decide counts, arrangement and grouping; layout density adapts to viewport, terminal minimum sizes, font scale and measured capacity. Do not silently hide a session or terminate it because the window is small.
- One searchable switcher supports profiles, clusters, hosts, tabs, workspaces, panes, recent commands (opt-in), agents and work records. Clearly distinguish focus existing from launch new and show actual target, location and command preview. No global context mutation by default.
- Allow sidebars to be hidden, docked on either side, resized, reordered and configured by section. Show only useful data, counts and current attention; no required left rail, footer or permanent dashboard. Optional git/file panels and agent hierarchy retain native functionality. Keep keyboard shortcuts configurable and focus behavior accessible.

### 3.2 Context-visible terminal chrome

Design target for each pane: an optional focused header with user title, location (local / SSH / remote service / container / VM), repository/worktree, environment, provider context, agent state and meaningful actions. Only display supported information at user-selected density. Production or critical labels use color plus text/icon. Avoid color-only differentiation. Distinguish configured, observed (with timestamp/source), stale and unavailable. Omit unrelated fields rather than filling the UI with placeholders.

The terminal may show a clean shell-only mode, a split view, an operations workspace with host/cluster switcher, an agent hierarchy, or a zoomed incident monitor. These are composable views over the same state, not mutually exclusive role-specific products.

### 3.3 Configurability

Settings include typeface/fallback, font size/weight/line height/ligatures, terminal padding, gaps, divider thickness/color, focused border, tab/header height and density, sidebar position/width/visibility/order, labels and badges, themes, cursor, animation and reduced motion, shortcut conflicts, layout defaults and per-profile appearance. Keep startup defaults lightweight. Offer preview, search, reset and export/import of non-sensitive settings. Define inheritance and override behavior, and apply live settings safely where supported. Avoid hardcoded environment names, output, colors or agent tool assumptions.

## 4. Execution profiles and context providers (proposed)

A profile is a reusable launch configuration. It is separate from a running terminal, workspace layout, connection and credential. A profile can reference a saved host and template rather than copying their configuration.

| Field | Meaning |
|---|---|
| ID, name, tags, favorite, group, optional criticality | Stable identity, search and user-defined categorization |
| Execution location | Local shell, saved SSH host, remote runtime, or supported VM/container adapter |
| Shell/program argv and working directory | Literal argument list, launch target and directory validated on the execution host |
| Environment | Explicit per-launch overrides and references; configured inheritance, unset values and precedence; secrets represented as references |
| Provider context references | Kubernetes kubeconfig/context/namespace; AWS profile/account/region; Azure association; GCP configuration; optional other integration fields |
| Authentication | Existing OS/provider credential mechanisms and user-authorized renewal; no credential values in the profile |
| Startup behavior | Optional explicitly approved startup command, attach existing vs create new; no automatic replay of effects |
| Workspace/layout/appearance | Optional template, placement preferences and overrides |
| Policy and provenance | Owner, source, version, validation, capability scope, disclosure and edit/import history where relevant |

Resolution should be deterministic: explicit launch override, selected profile, workspace defaults, application defaults, then the documented host/shell inheritance. Resolve secret references at use time only where authorized. Distinguish execution host vs UI host when resolving paths, environment or identity. Changes to saved profiles apply to future launches; do not silently alter live panes. Profile import/export includes schema version; secrets excluded; validate unknown integration fields and preserve forward-compatible values where safe.

Context adapters have bounded discovery, typed capabilities, cancellation, error reporting and source/freshness metadata. Discovery is read-only by default and runs off PTY/UI hot paths. Launch, reauth or configuration edits are explicit actions. Use the existing action registry and policy enforcement for native GUI, CLI, MCP and plugins. Providers should be independently selectable and disableable; generic terminals work with none installed. Credential helper output and secrets must not enter pane metadata, logs, previews, event payloads or diagnostics.

### Native vs integration

| Native responsibility | Optional adapter or plugin responsibility |
|---|---|
| PTY, VT, renderer, windows, layouts, focus and sessions | Tool-specific status decoding where documented |
| Profiles, context metadata contract, launcher, action registry | Kubernetes/AKS discovery and login dispatch via configured tooling |
| Connection lifecycle, SSH host manager, remote runtime | Cloud configuration discovery and safe tool invocation |
| Authentication request UI, policy, secret reference handling | Existing provider credential renewal mechanisms |
| Agent lifecycle and orchestration, attention, permissions | Optional new CLI agent detection/adapter and custom workflow |
| Bookmarks, scoped output search, export controls, settings | Git/database/containers/custom context sources and status widgets |

Do not create a new crate, runtime, proprietary shell or separate orchestration authority solely for this feature. Decide boundaries under the established Foundation architecture and measure dependencies and runtime cost before changes.

## 5. Additional requirements beyond the existing 310

The following proposed IDs supplement the existing inventory. Existing entries in the source backlog remain intact. Before implementation, reconcile overlaps and only add genuinely new CSV rows through a later scoped issue or PR. IDs and priority here are product proposals, not a release commitment. Each row states the acceptance behavior and relevant existing foundation.

| ID | Priority | Requirement / acceptance | Related existing IDs |
|---|---|---|---|
| EXP-001 | P0 | Named execution profiles with stable IDs, optional hosts/templates, program argv, cwd, environment references, tags and presentation overrides; create/edit/duplicate/delete validates inputs and preserves live sessions. Launch ordinary shell with no profile. | REMOTE-001, MUX-043, SCRIPT-012 |
| EXP-002 | P0 | Define and test deterministic environment precedence, per-launch variables and config roots, unset values, remote path resolution and inheritance. A change in one profile/pane does not mutate another or shared tool config. | ACT-011, SCRIPT-004, SEC-006 |
| EXP-003 | P0 | Unified target switcher can search, filter, favorite, pin and open/focus existing workspaces, panes, sessions and profiles with exact IDs; explicitly distinguishes open-new vs focus-existing; no implicit termination. | ACT-002, ACT-006, MUX-015, MUX-016, MUX-046 |
| EXP-004 | P0 | Context metadata describes intended and observed target independently, with source, scope, freshness and unknown/error state. Command overrides are not falsely attributed to the default. UI/CLI/MCP consume one contract. | ACT-011, SCRIPT-003, SCRIPT-007 |
| EXP-005 | P0 | Context adapters expose typed discovery, launch hints, refresh/reauth capabilities; bounded asynchronous read-only discovery, cancellation, failure states and optional enable/disable. Generic terminal works without adapters. | SCRIPT-013–018, ACT-031 |
| EXP-006 | P0 | Kubernetes adapter discovers trusted kubeconfig context/namespace/identity without running auth plugins on enumeration; two concurrently open profiles use their chosen targets without rewriting shared context. Verify with test kubeconfigs and isolated cluster fixtures. | EXP-002, EXP-004, EXP-005 |
| EXP-007 | P0 | Multiple Kubernetes authentication workflows, including kubelogin exec provider and supported cloud login mechanisms, preserve existing credential store; expiry, cancellation, failed login and shared provider cache limits are visible. Never log or copy token material. | EXP-006, REMOTE-006, SEC-006 |
| EXP-008 | P1 | Named AWS/Azure/GCP configuration adapters expose observed account/project/subscription/region and launch with explicit scoped settings where supported. Discovery must not silently select or change global accounts. Test independent profile launches and renewal failure. | EXP-002, EXP-004, EXP-005 |
| EXP-009 | P0 | Host manager imports selected OpenSSH config aliases, including supported Include/ProxyJump settings via system SSH semantics; favorite/group/tag/search/recent and live-connection list. Verify known host identity, explicit auth/reconnect and no hidden credential storage. | REMOTE-001–006, REMOTE-009, REMOTE-014, REMOTE-022 |
| EXP-010 | P0 | Reopen/focus live session vs launch new vs attach surviving remote session is explicit. Test lost UI, lost transport, exited remote process, auth timeout and non-replay of commands. | MUX-001–003, MUX-027, REMOTE-003, REMOTE-005–006, REMOTE-024, STATE-024 |
| EXP-011 | P1 | Configure optional tab/pane header fields (location, profile, actual observed context, branch, criticality, agent state), density and accessible text/icon cues. Metadata must be accurate or unknown and layout must handle narrow windows. | ACT-018–023, ACT-026, ACT-032 |
| EXP-012 | P0 | Tab overflow and scaling: user-selected horizontal/vertical arrangement, grouping/pinning/reorder/search and no arbitrary product cap imposed by chrome. Preserve process and focus when changing layouts. | MUX-004–010, MUX-013–017, MUX-037–046, ACT-019–021 |
| EXP-013 | P1 | Profile or template launch restores layout, cwd and explicit startup steps. Distinguish existing live processes from new ones; restart confidence and failure state explicit; no duplicate effects or automatic replay. | MUX-001–003, MUX-043–044, STATE-024, SCRIPT-022 |
| EXP-014 | P1 | Named or temporary incident workspaces support pin/zoom, real exit status, timestamped output bookmarks, scoped cross-pane search and restore previous layout. Record data source and opt-in retention/export. | CORE-025, CORE-029, MUX-010, MUX-046, WORK-017, SCRIPT-025 |
| EXP-015 | P1 | Optional Terraform/OpenTofu, database, container/VM and custom integrations discover safe metadata (workspace, DB, execution location) using user tools. Never implicitly run provisioning, migration, privileged operations or an untrusted hook. | ACT-031, SCRIPT-013–018, REMOTE-009 |
| EXP-016 | P0 | Scope managed actions, user/agent permissions and multi-input membership to explicit target identities; display target before consequential operation; profile criticality does not establish authorization. Reject spoofed status/identity, unauthorized cross-profile actions and secrets in outputs. Raw PTY same-user limits remain documented. | MUX-047–048, AGT-013–017, REMOTE-009, SEC-005–006 |
| EXP-017 | P0 | Preserve current another product-like orchestration across profile/workspace/host changes, including agent/subagent parentage, task delivery, input/wait/cancel, attention, worktrees, direct terminal focus, evidence, cleanup and recovery. Agent tree lists all eligible agents with filtering/scrolling; no fabricated progress. | AGT-001–051, ACT-026–028, WORK-020 |
| EXP-018 | P2 | User-controlled profile export/import of versioned non-secret data; reject unsupported versions or invalid references and never autoexecute commands on import. Settings and profile edits require no app restart where safe. | SCRIPT-012–014, ACT-024, SEC-006 |
| EXP-019 | P0 | Scale qualification across real roles and viewport sizes; 1/4/16/50 panes, 24 tabs, 20 agents and 100 saved hosts as initial workloads, not maximums. Search/list overflow, focus, switching and background sessions remain functional under stress; measure RSS, CPU, input latency and idle redraw, report genuine resource ceilings. | MUX-046, ACT-032, AGT-022–024, SEC-009–010, SEC-012–014, SEC-019 |
| EXP-020 | P0 | All profile/connection/context actions use the shared action registry and typed errors, including scoped targets, permission checks, cancellation and events. GUI/CLI/MCP tests verify protocol compatibility and independent review. | ACT-001–004, SCRIPT-001–007, REMOTE-028 |

## 6. Delivery sequence and verification

- **First:** After Foundation qualification/owner review, inventory current feature implementation and validate against existing 310 requirements. Include partial, deferred, unverified and absent items; no requirement disappears because a new experience is proposed. Preserve existing bug fixes and regressions. Gather real UI screenshots and workflow feedback before approving chrome changes.
- **Phase A:** Profile contract, launch semantics, context evidence and switcher (EXP-001–005, 011). Test generic unmodified shell, isolated launch environment and invalid profile. No provider-specific hard dependency.
- **Phase B:** Kubernetes/AKS, SSH manager, connection lifecycle and cloud configuration (EXP-006–010, 016), with explicit failure and auth/host identity cases. Scope delivery to supported platforms, config sources and authentication methods.
- **Phase C:** Scalable navigation, layout/template restoration, incident and developer workflows, other integrations (EXP-012–015, 017–018). Preserve existing agent orchestration and prior UI capabilities. Review overlaps with 310 items and reuse working code.
- **Phase D:** Role-based and capacity qualification (EXP-019–020), visual accessibility, compatibility and milestone-end performance. Review the integrated experience on representative hardware. No new mandatory full benchmark for every PR. Follow repository engineering standards.

### Acceptance scenarios for release planning

| Scenario | Demonstrated behavior |
|---|---|
| Ordinary user | Open a fast login shell with all optional integrations and chrome disabled. Vim, tmux, k9s and other full-screen tools retain native key handling and resizing. |
| DevOps | Connect to two clusters with distinct user-selected configs and auth state, switch one pane, confirm watchers in other panes remain bound to their original context; expire auth and recover without token exposure. |
| Sysadmin | Discover existing SSH aliases and jump-host configuration, open several sessions per host, reconnect after interruption, distinguish a surviving remote process from an ended one; reject host-key change without bypass. |
| Developer | Restore multi-repo/worktree layout, move 15+ live panes, continue background compilation, run two different agent harnesses, submit tasks, recover from disconnection and review output. |
| SRE | During a synthetic incident use 20+ panes, pin and zoom, search actual output, bookmark evidence, export selected redacted data, restore prior layout. |
| Cloud/DB | Select independent account/project/DB configs and verify no cross-pane shared-setting rewrite; user command overrides remain explicit/inferred only from reliable evidence. |
| Accessibility/config | Keyboard-only navigation, screen reader labels on supported platform, light/dark theme, color-independent status, configurable padding/borders/fonts, reduced motion, overflow on small windows. |
| Security and reliability | Deny unauthorized managed actions, isolate supported profiles within documented limits, never trust escape-derived strings as authority, no shared credential leakage, no automatic replay of unsafe operations, no unbounded queues or stalled PTY I/O. |
| Scale | Use representative high-count session fixtures and hardware; record actual limits, performance and regressions. No arbitrary cap inferred from mockups. Compare old and new behavior, and preserve existing features. |

Record local verification by risk per PR. At milestone close qualify the complete performance matrix, including input-to-visible latency, idle redraw/CPU, startup, RSS per pane, wakeups, connection churn, switch/focus latency and background agent load. Separate hardware/backends and unavailable evidence. Reuse existing engineering gates instead of adding manual paperwork.

## 7. Primary references

- [Seyal baseline PRD](../../terminal_prd_and_adrs.md) and [310-item inventory](../../terminal_feature_backlog.csv) — current product requirements.
- [Kubernetes: organizing cluster access using kubeconfig](https://kubernetes.io/docs/concepts/configuration/organize-cluster-access-kubeconfig/) and [kubectl config](https://kubernetes.io/docs/reference/kubectl/generated/kubectl_config/) — context and config precedence; shared file writes and untrusted config concerns.
- [Microsoft AKS kubelogin authentication](https://learn.microsoft.com/en-us/azure/aks/kubelogin-authentication) — existing exec-plugin authentication modes.
- [OpenSSH ssh_config](https://man.openbsd.org/ssh_config) — host aliases, connection configuration and ProxyJump.
- [Google Cloud named configurations](https://docs.cloud.google.com/sdk/gcloud/reference/topic/configurations) — configuration-based context switching.
- [another product session rail](https://example.invalid/) and [another product](https://example.invalid/) — scalable navigation and layouts.
- [another product features](https://example.invalid/) and [another product window/tab documentation](https://example.invalid/) — multiplexing and layout precedents. another product and another product references remain in the existing PRD. Independently design implementation and UI; no copying proprietary assets.

## Appendix A. All 310 inherited feature requirements

This appendix includes every original backlog row, with its stable ID, requirement, priority, original disposition and acceptance criteria. The source CSV remains authoritative for status, dependencies, milestone and any updated acceptance. Inclusion here does not promote an existing P2, deferred, platform-limited or research item into a mandatory immediate implementation. Apply all items to the role-based experience where relevant, preserving scope and explicit dispositions. During planning classify each as implemented, partial, pending, intentionally deferred or inapplicable with evidence; review intentional exclusions with the owner. No silent dropping or renumbering.


### Terminal engine and native input

| ID | Requirement | Priority | Original disposition | Acceptance criteria |
|---|---|---|---|---|
| CORE-001 | PTY ownership | P0 | Evaluate/adopt or implement | Start a login shell with a real PTY; confirm job control, resize signals and terminal modes. |
| CORE-002 | Windows console adapter | P2 | Planned parity / platform qualification | ConPTY/OpenConsole fixtures preserve input and output; publish platform limits. |
| CORE-003 | Terminal emulation | P0 | Evaluate/adopt or implement | Run VT conformance fixtures including cursor movement, erase, modes, colors and alternate screen. |
| CORE-004 | GPU/native rendering | P0 | Evaluate/adopt or implement | Measure native client input latency, CPU and memory with streaming output; choose engine after spike. |
| CORE-005 | TUI passthrough | P0 | Evaluate/adopt or implement | Vim, Neovim, htop, tmux and an interactive SSH session remain usable; overlays do not alter PTY bytes. |
| CORE-006 | Unicode/graphemes | P0 | Evaluate/adopt or implement | Combining marks, wide characters, emoji, CJK and RTL fixtures preserve cursor and selection behavior. |
| CORE-007 | IME/dead keys | P1 | Evaluate/adopt or implement | Compose Japanese and accented characters under ordinary and extended keyboard modes. |
| CORE-008 | Kitty keyboard and modifyOtherKeys | P0 | Evaluate/adopt or implement | Negotiate keyboard modes and distinguish modifier chords without intercepting application keys. |
| CORE-009 | Mouse reporting | P0 | Evaluate/adopt or implement | Applications receive requested mouse events; modifier overrides and context-menu behavior are tested. |
| CORE-010 | Bracketed paste | P0 | Evaluate/adopt or implement | Respect live paste mode and preserve multiline input without accidental submit. |
| CORE-011 | Unsafe paste warning | P0 | Evaluate/adopt or implement | Warn before unsafe multiline paste in unsupported modes; allow explicit cancel or proceed. |
| CORE-012 | Color palette and truecolor | P0 | Evaluate/adopt or implement | Verify 16/256/truecolor and theme changes without corrupting application backgrounds. |
| CORE-013 | Font family, size and style | P1 | Evaluate/adopt or implement | Change/reset individual font controls; ensure cell geometry remains correct. |
| CORE-014 | Font fallback and Nerd Fonts | P1 | Evaluate/adopt or implement | Render fallback fonts and icon glyphs in terminal, picker and titles. |
| CORE-015 | Ligatures and OpenType | P1 | Evaluate/adopt or implement | Toggle ligatures and features; preserve selection and cursor at individual cells. |
| CORE-016 | Line height and smoothing | P1 | Evaluate/adopt or implement | Change metrics and smoothing with no clipping or corrupt scrollback. |
| CORE-017 | Cursor shape/blink/focus | P1 | Evaluate/adopt or implement | Support block/bar/underline, blink control and inactive cursor rendering. |
| CORE-018 | Graphics protocol | P1 | Evaluate/adopt or implement | Kitty image placement, clipping, scrollback, reconnect and memory bounds verified; no proprietary overlay requirement. |
| CORE-019 | Terminal titles and working directory | P0 | Evaluate/adopt or implement | Normalize titles and distinguish title owner, manual label and shell-reported cwd. |
| CORE-020 | Shell integration | P1 | Evaluate/adopt or implement | Detect prompt, command boundary, cwd and exit status only when supported; otherwise show unknown. |
| CORE-021 | Bell and notifications | P1 | Evaluate/adopt or implement | Rate-limit bells and allow visual/audio preference without interrupting input. |
| CORE-022 | Clipboard selection and hyperlinks | P0 | Evaluate/adopt or implement | Copy selection and open validated links; enforce remote clipboard policy. |
| CORE-023 | Scrollback and reflow | P0 | Evaluate/adopt or implement | Bound history, resize with history and preserve alternate-screen semantics. |
| CORE-024 | Clear versus reset | P1 | Evaluate/adopt or implement | Clear history without killing process; reset emulator separately; confirm destructive operations. |
| CORE-025 | Search scrollback | P0 | Evaluate/adopt or implement | Find next/previous, preserve selection and scroll position, handle empty/no matches. |
| CORE-026 | Prompt navigation | P1 | Evaluate/adopt or implement | Jump to next/previous detected prompt; hide when integration absent. |
| CORE-027 | Copy mode movement | P1 | Evaluate/adopt or implement | Character/word/line/page/paragraph/history navigation with counts; no bytes leak into child. |
| CORE-028 | Copy mode selection | P1 | Evaluate/adopt or implement | Character, line and rectangular selections, swap ends, yank, yank to line end, cancel and search. |
| CORE-029 | Capture formats | P1 | Evaluate/adopt or implement | Read visible/recent/unwrapped text and ANSI; evaluate HTML export and size limits. |
| CORE-030 | Render backpressure | P0 | Evaluate/adopt or implement | Flood PTY output and slow clients; bounded queues, fair input and recoverable snapshots. |
| CORE-031 | Multifocus copy mode | P1 | Planned implementation / qualification | Search selected panes with independent cursors; show match counts; copy only matching selections in stable order as text, Markdown or JSON. |
| CORE-032 | Terminal hints | P1 | Planned implementation / qualification | Keyboard labels identify visible URLs, paths and hashes; select copies exact text; URL opening requires user intent. |
| CORE-033 | Sixel placement and fallback | P2 | Planned parity / platform qualification | Clip sixel to owning pane; test hosts without graphics and enforce image memory bounds. |
| CORE-034 | Synchronized output | P1 | Planned implementation / qualification | Honor supported synchronized-update sequences with bounded time and memory; recover on malformed sequences. |
| CORE-035 | Host color negotiation | P1 | Planned implementation / qualification | Query supported outer-terminal colors and follow theme switches without overriding explicit child colors. |
| CORE-036 | Shared paste buffers | P1 | Planned implementation / qualification | Named and rolling unnamed buffers with byte/count caps, ownership and deletion; redact sensitive content and do not expose buffers across unauthorized clients. |
| CORE-037 | Mouse selection details | P1 | Planned implementation / qualification | Double-click word, triple-click line, drag selection, scroll and configurable copy-on-release; honor child mouse reporting. |

### Multiplexing, navigation and window lifecycle

| ID | Requirement | Priority | Original disposition | Acceptance criteria |
|---|---|---|---|---|
| MUX-001 | Daemon independent of GUI | P0 | Evaluate/adopt or implement | Close every client and reattach to the same live process without rerunning commands. |
| MUX-002 | Named sessions | P0 | Evaluate/adopt or implement | Create/list/select/rename/close distinct sessions; stable server-scoped IDs. |
| MUX-003 | Workspace CRUD | P0 | Evaluate/adopt or implement | Create with cwd, label and env; list/get/focus/rename/close; no focus stealing by default. |
| MUX-004 | Tabs CRUD | P0 | Evaluate/adopt or implement | Create/list/get/focus/rename/close and preserve the underlying panes on moves. |
| MUX-005 | Split directions and best fit | P0 | Evaluate/adopt or implement | Split left/right/up/down and automatic fit; accept ratio and explicit cwd/env. |
| MUX-006 | Pane focus and cycling | P0 | Evaluate/adopt or implement | Directional focus, optional wrap, next/previous and explicit target select. |
| MUX-007 | Pane layout queries | P0 | Evaluate/adopt or implement | Inspect layout, neighboring panes and edge geometry using stable IDs. |
| MUX-008 | Pane resize and balance | P0 | Evaluate/adopt or implement | Keyboard and mouse resizing, equalization and optional autobalance. |
| MUX-009 | Pane move, swap and reorder | P1 | Evaluate/adopt or implement | Move in all directions; swap pane positions; preserve processes and focus. |
| MUX-010 | Pane zoom | P0 | Evaluate/adopt or implement | Zoom/unzoom; focus changes and multi-client behavior follow defined ownership policy. Verify header double-click where available and restore exact previous layout. |
| MUX-011 | Floating panes and scratchpads | P1 | Deferred | Float an existing pane or open new float; move, resize, raise, lower and dock without restarting it. |
| MUX-012 | Minimized floats | P1 | Deferred | Minimize/restore one or all floats; choose taskbar corner; processes keep running. |
| MUX-013 | Pane/tab transfer | P1 | Evaluate/adopt or implement | Move pane to new/existing tab; move tab to other session or window without claiming cross-host process migration. |
| MUX-014 | Drag/drop layout | P1 | Evaluate/adopt or implement | Drag borders, panes and tabs while preserving each running process. |
| MUX-015 | Tab navigation | P0 | Evaluate/adopt or implement | Next/previous, indexed selection including last, move forward/back, history back/forward. |
| MUX-016 | Session picker | P0 | Evaluate/adopt or implement | Search local/remote sessions, tabs, panes and agents with identity and connection state. |
| MUX-017 | Workspace grouping | P1 | Evaluate/adopt or implement | Collapse/expand group, close group only with explicit intent; retain checkout unless separately removed. |
| MUX-018 | Close confirmation | P0 | Evaluate/adopt or implement | Separate detach, close and terminate; confirm active/group/last-item destructive actions. |
| MUX-019 | Undo close | P1 | Evaluate/adopt or implement | Keep a closed pane temporarily alive with a bounded retention timer; restore within window, terminate after expiry. |
| MUX-020 | Close others | P1 | Evaluate/adopt or implement | Close other panes/tabs only with clear target and confirmation where configured. |
| MUX-021 | Last-tab behavior | P1 | Evaluate/adopt or implement | Configurable close-session or keep-empty behavior; client handles empty state. |
| MUX-022 | New window behavior | P1 | Evaluate/adopt or implement | Open current/recent session without unintended new process; handle no available session. |
| MUX-023 | Quick terminal | P1 | Evaluate/adopt or implement | Global shortcut summons/hides scratch terminal; prohibit actions that would make its work unreachable. |
| MUX-024 | Tear-off window | P1 | Evaluate/adopt or implement | Create another view or move tab with explicit semantics; closing a view does not implicitly kill shared work. |
| MUX-025 | Multi-client focus/size ownership | P0 | Evaluate/adopt or implement | One resize authority per PTY; takeover and simultaneous client resizing do not thrash layout. |
| MUX-026 | Client-local seen/read state | P1 | Evaluate/adopt or implement | Mark unread, mute and view completed item without mutating another client's seen state unless explicitly shared. |
| MUX-027 | Session refresh/reconnect state | P0 | Evaluate/adopt or implement | Show stale/disconnected data with retry and last seen; refresh without destroying live processes. |
| MUX-028 | File/path insertion | P1 | Evaluate/adopt or implement | Browse/select path or upload file/photo explicitly; insert escaped path rather than autoexecute. |
| MUX-029 | Directory navigation | P1 | Evaluate/adopt or implement | Open shell in selected path with correct host scope and cwd inheritance policy. |
| MUX-030 | Window title and icons | P1 | Evaluate/adopt or implement | Configure title tokens, manual overrides and reset; retain titles across reconnect. |
| MUX-031 | another product floating header double-click | P1 | Deferred | Double-click header expands the same floating PTY and toggles back to prior geometry; no process restart. |
| MUX-032 | Focus follows pointer | P1 | Planned implementation / qualification | Optional pointer-focus policy; keyboard focus remains deterministic; overlays and dragging do not steal input unexpectedly. |
| MUX-033 | Explicit window-management mode | P0 | Evaluate/adopt or implement | Mode switch clearly indicated; printable keys and bare Escape reach child in terminal mode; management keys never leak into child. |
| MUX-034 | BSP insertion schemes | P1 | Planned implementation / qualification | Test spiral, alternating, longest-side and aspect-sensitive insertion; preserve existing ratios and process IDs. |
| MUX-035 | Directional split preselection | P1 | Planned implementation / qualification | Preview next split direction without opening a pane; consume once; explicit split replaces pending selection; provide clear cancel. |
| MUX-036 | Split rotation | P1 | Planned implementation / qualification | Rotate focused split axis without replacing either PTY; equalization resets ratios. |
| MUX-037 | Master-stack layout | P1 | Planned implementation / qualification | Toggle master/stack and adjust master ratio; respect minimum sizes and viewport orientation. |
| MUX-038 | Scrolling columns layout | P1 | Planned implementation / qualification | Append columns beyond viewport, scroll to focus, support configurable width presets; off-screen processes remain live. |
| MUX-039 | Free floating layout and snap | P1 | Deferred | Toggle tiling while preserving prior topology; snap to halves, corners and full area; maintain z order. |
| MUX-040 | Shared borders and inner gaps | P1 | Planned implementation / qualification | Single shared divider resizes neighbors; configurable gaps respect minimum geometry and cell boundaries. |
| MUX-041 | Percentage resize | P1 | Planned implementation / qualification | Width and height presets respect available cells and minimum sizes; show actual size when constrained. |
| MUX-042 | Edge versus center drag targets | P1 | Planned implementation / qualification | Center swaps, edge retiles; show drop preview with configurable delay; invalid drop restores topology. |
| MUX-043 | Named layout templates | P1 | Planned implementation / qualification | Save, list, load, cycle, delete and export templates; reuse existing panes; keep surplus tiled; confirm any startup commands. |
| MUX-044 | Workspace quick slots | P1 | Planned implementation / qualification | Support nine numbered shortcuts and named workspaces; optionally create first shell once on empty switch even with two clients. |
| MUX-045 | Scratch group toggle | P1 | Deferred | Show or hide scratch group over tiles without killing processes; retain geometry and prior focus. |
| MUX-046 | Search all panes with previews | P1 | Planned implementation / qualification | Filter authorized panes by title, workspace, preview and known cwd; selecting reveals and focuses the exact pane. |
| MUX-047 | Multifocus membership | P1 | Planned implementation / qualification | Select multiple panes with explicit visible membership; follows pane identity through swaps; clear on session change or detach. |
| MUX-048 | Multifocus input broadcast | P1 | Planned implementation / qualification | Broadcast only to explicitly selected visible panes; respect per-pane bracketed paste; warn for multi-host mutations; never broadcast approval responses. |

### Action system, popovers and settings

| ID | Requirement | Priority | Original disposition | Acceptance criteria |
|---|---|---|---|---|
| ACT-001 | Action registry | P0 | Evaluate/adopt or implement | Register stable ID, title, category, keywords, argument schema, scope, permissions and origin. |
| ACT-002 | Action palette | P1 | Evaluate/adopt or implement | Fuzzy search, show shortcut, filter unavailable actions; keyboard navigate/execute/cancel. |
| ACT-003 | Shared invocation contract | P0 | Evaluate/adopt or implement | CLI, GUI, TUI and authorized agents resolve same action ID and validate same arguments. |
| ACT-004 | Typed arguments | P0 | Evaluate/adopt or implement | Validate strings, numbers, integers, booleans, arrays and objects; reject unknown/invalid inputs. |
| ACT-005 | Text input popover | P1 | Evaluate/adopt or implement | Prompt for a single value with label/default/validation; cancel returns explicit reason. |
| ACT-006 | Single and multiple choice picker | P1 | Evaluate/adopt or implement | Return stable item IDs, keyboard/mouse support, empty list, filtering and cancellation. |
| ACT-007 | Client targeting | P1 | Evaluate/adopt or implement | Route human request to eligible client; no client returns typed failure, not indefinite wait. |
| ACT-008 | Multi-client response arbitration | P1 | Evaluate/adopt or implement | Concurrent responses resolve exactly once; later/stale replies are rejected; timeout withdraws UI. |
| ACT-009 | Headless prompts | P0 | Evaluate/adopt or implement | Use noninteractive supplied args or return requires-input with request ID; never auto-approve. |
| ACT-010 | Prompt presentation constraints | P1 | Proposed extension | Untrusted content cannot spoof native approval chrome; focus returns to original pane after close. |
| ACT-011 | Action context | P0 | Evaluate/adopt or implement | Include session/pane/client/host IDs and invocation origin; authorize targets server-side. |
| ACT-012 | Client action queue | P1 | Evaluate/adopt or implement | Order dependent UI actions; discard queued actions on failure; report absent client. |
| ACT-013 | Keybindings and conflicts | P0 | Evaluate/adopt or implement | Bind/unbind, direct chords, prefix-first defaults, reset and conflict warning. |
| ACT-014 | Key sequences and modes | P1 | Evaluate/adopt or implement | Support multiple prefix aliases, modes, cancel/timeout, help, repeatable actions. |
| ACT-015 | Indexed and custom commands | P1 | Evaluate/adopt or implement | Bind parameterized actions or script commands; keep user typing safe from printable direct shortcuts. |
| ACT-016 | Keymap inspection | P1 | Evaluate/adopt or implement | Show effective bindings, source and unavailable actions; provide export and interactive help. |
| ACT-017 | Context menus | P1 | Evaluate/adopt or implement | Mouse actions for pane/tab/session; application right-click configurable and frame menu preserved. |
| ACT-018 | Toolbar and headers | P1 | Evaluate/adopt or implement | Top/left/right toolbar; always/hover/hidden; configurable buttons and shortcut hints. |
| ACT-019 | Tab appearance | P2 | Planned parity / platform qualification | Fill available width, icon count/color and shell icon tint; preserve user layout. |
| ACT-020 | Pane appearance | P2 | Planned parity / platform qualification | Compact/comfortable density, padding X/Y, program-color padding/header, active border and inactive dimming. |
| ACT-021 | Sidebar options | P1 | Evaluate/adopt or implement | Optional collapsed/expanded spaces/agents view, width persistence, text size, swipe toggle and row templates. |
| ACT-022 | Themes | P1 | Evaluate/adopt or implement | Light/dark auto switch, standard/custom palettes, import supported Ghostty/iTerm themes with validation. |
| ACT-023 | Reduced motion and gestures | P1 | Evaluate/adopt or implement | Animation off and accessible indicators; trackpad gestures configurable. |
| ACT-024 | Settings search and reset | P1 | Evaluate/adopt or implement | Search by action/name, deep-link sections, per-value reset, preserve scroll position and validate config. |
| ACT-025 | Window preferences | P2 | Planned parity / platform qualification | Restore size/position, display changes, launch behavior, Dock/menu bar visibility and tiling manager compatibility. |
| ACT-026 | Agent status indicators | P1 | Evaluate/adopt or implement | Shape/text as well as color; optional animation and mute; never encode state by color alone. |
| ACT-027 | Notifications and sound | P1 | Evaluate/adopt or implement | In-app/system/outer terminal/off, delay, position, per-agent mute, distinct done/request sounds, click target. |
| ACT-028 | Notification suppression | P1 | Evaluate/adopt or implement | Suppress focused-tab and subagent noise; deduplicate delivery and honor unread states. |
| ACT-029 | Mobile client interactions | P2 | Planned parity / platform qualification | Hardware shortcuts, touch selection, key bar, sticky modifiers, gestures, pane overview and split resize. |
| ACT-030 | Mobile handoff and OS actions | P3 | Planned parity / platform qualification | Authorized device handoff, Shortcuts/Siri/Spotlight equivalent where available; no hidden action authorization. |
| ACT-031 | Application launcher | P1 | Planned implementation / qualification | Discover executables and trusted desktop entries; launch argv directly, never concatenate untrusted entry as shell code; distinguish GUI from terminal launch. |
| ACT-032 | Optional session rail | P1 | Planned implementation / qualification | Toggle host/session/pane/file/agent projections; hide rail without changing PTY ownership; filter and navigate with keyboard. |
| ACT-033 | Option explorer and live settings | P1 | Planned implementation / qualification | Browse typed options, defaults, scope and validation; distinguish client-local and session-shared changes; edit safely without restart where supported. |
| ACT-034 | Keymap presets and diagnostics | P1 | Planned implementation / qualification | Offer compatible tmux/another product-style presets, key explanation and conflict doctor; unsupported chords reported, not silently swallowed. |
| ACT-035 | Theme picker and imports | P1 | Planned implementation / qualification | Live preview and revert; import supported Kitty, Ghostty, another product and another product formats; verify color mapping. |
| ACT-036 | Glyph sets and terminal depth fallback | P1 | Planned implementation / qualification | Choose border glyph sets and render readable chrome in 16/256/truecolor modes; no glyph dependency for operation. |
| ACT-037 | Custom dock components | P2 | Planned parity / platform qualification | Optional event/poll/stream-driven components with bounded refresh and subprocess output; no mandatory dashboard. |
| ACT-038 | Showkeys and spotlight | P2 | Planned parity / platform qualification | Optional demonstration overlay and focused-region dimming; suppress passwords and sensitive input; toggle without modifying child bytes. |

### Agent lifecycle, orchestration and integrations

| ID | Requirement | Priority | Original disposition | Acceptance criteria |
|---|---|---|---|---|
| AGT-001 | Raw CLI agents | P0 | Evaluate/adopt or implement | Launch arbitrary installed harness in PTY; no vendor subscription or replacement required. |
| AGT-002 | Agent list and get | P0 | Evaluate/adopt or implement | Enumerate recognized live agents across permitted hosts with stable pane/session identity. |
| AGT-003 | Agent start | P1 | Evaluate/adopt or implement | Start named agent only in suitable idle shell; validate executable/args; wait for actual readiness or timeout. |
| AGT-004 | Agent name and labels | P1 | Evaluate/adopt or implement | Unique live name, rename/clear, display alias; expire name when occupant is replaced. |
| AGT-005 | Agent read and capture | P1 | Evaluate/adopt or implement | Read bounded visible/recent/unwrapped/detection output; protect private output and secrets. |
| AGT-006 | Send raw keys | P1 | Evaluate/adopt or implement | Target pane explicitly, support key chords; distinguish queued input from executed action. |
| AGT-007 | Atomic prompt submission | P1 | Evaluate/adopt or implement | Paste prompt and submit in order respecting bracketed paste; reject oversized canonical input without partial send. |
| AGT-008 | Wait on agent state | P1 | Evaluate/adopt or implement | Wait for explicit settled states with timeout; already-matching behavior documented; no success inference. |
| AGT-009 | Prompt and wait correlation | P1 | Evaluate/adopt or implement | Detect observed activity after prompt; expose stall/uncertain outcome; use turn ID when native adapter supports it. |
| AGT-010 | Blocked agent handling | P0 | Evaluate/adopt or implement | Do not inject a new prompt into a blocked approval; route to exact request or native agent screen. |
| AGT-011 | Agent direct attach/takeover | P1 | Evaluate/adopt or implement | Attach to target live terminal; explicit takeover policy and concurrent writer tests. |
| AGT-012 | Agent focus | P1 | Evaluate/adopt or implement | Focus exact target and mark seen according to documented client/server policy. |
| AGT-013 | Status precedence | P0 | Evaluate/adopt or implement | Official lifecycle events outrank heuristic hints; show unknown or stale when evidence missing. Test idle/working/blocked/done/unknown/stale, native vs inferred transitions and process exit separately. |
| AGT-014 | Program status protocol | P1 | Evaluate/adopt or implement | Evaluate OSC 7501 compatibility; validate source, owner, payload size and lifecycle transitions. |
| AGT-015 | Heuristic detection fallback | P1 | Evaluate/adopt or implement | Use opt-in versioned manifests for known agents; label inferred state and test recorded screens. Test wrapped agents and suspended identity explicitly. |
| AGT-016 | Manifest updates and overrides | P1 | Evaluate/adopt or implement | Verify update provenance, local overrides, reload, rollback and malformed-manifest fallback. |
| AGT-017 | Detection explain | P1 | Evaluate/adopt or implement | Explain active source, rule, version, confidence and evidence with redaction. |
| AGT-018 | Agent integration inventory | P1 | Evaluate/adopt or implement | Qualify each documented harness separately; do not claim universal structured state. |
| AGT-019 | Agent setup hooks and skill | P1 | Evaluate/adopt or implement | Install/update/uninstall idempotently without overwriting unrelated configuration; identify required user approval. |
| AGT-020 | Native agent adapters | P1 | Proposed extension | Evaluate ACP and native APIs; capability negotiation for prompt, events, turn IDs, cancel and approvals. |
| AGT-021 | Subagent aggregation | P1 | Evaluate/adopt or implement | Child completion does not falsely complete parent; expose children without notification storms. |
| AGT-022 | Semantic state vs metadata | P0 | Evaluate/adopt or implement | Separate lifecycle from display title, custom labels and tokens; metadata cannot forge success or approval. |
| AGT-023 | Metadata TTL and bounds | P1 | Evaluate/adopt or implement | Per-resource patches, null removal, TTL, sequence handling, sanitized bounded text and tokens. |
| AGT-024 | Agent rollups and custom view | P1 | Evaluate/adopt or implement | Aggregate blocked/working/done/unknown; filtered projection does not alter global counts or notification facts. Unread completion and agent objective success are independent. |
| AGT-025 | Agent-to-agent delegation | P1 | Evaluate/adopt or implement | Create target, launch agent, submit prompt, wait, collect evidence; authorize each operation independently. |
| AGT-026 | Agent interruption and cancellation | P1 | Proposed extension | Use adapter cancel if supported, otherwise explicit signal/reattach; distinguish request from confirmed cancellation. |
| AGT-027 | Git worktree list | P1 | Evaluate/adopt or implement | Discover valid worktrees and base repo; reject untrusted ownership unless scoped override. |
| AGT-028 | Git worktree create/open | P1 | Evaluate/adopt or implement | Explicit base/branch/path, existing branch semantics, focus option, group and provenance. |
| AGT-029 | Git worktree remove | P1 | Evaluate/adopt or implement | Dirty checkout requires explicit force; remove checkout only; never delete branch automatically. |
| AGT-030 | Agent change review | P1 | Proposed extension | Record initial commit and baseline dirty state, enumerate tracked/untracked/deleted/renamed/committed changes and render diff. |
| AGT-031 | Change attribution | P1 | Proposed extension | Show worktree-scoped changes; assert agent attribution only with verified exclusive writer or provenance; report uncertainty. |
| AGT-032 | Evidence and review gates | P1 | Proposed extension | Bind tests and approvals to exact revision/diff; invalidate on mutation; agent turn end never grants merge authority. |
| AGT-033 | Wrapper-aware agent discovery | P1 | Planned implementation / qualification | Test supported VM, container and sandbox launch wrappers; classify unavailable process visibility as unknown; never infer from name alone. |
| AGT-034 | Suspended agent identity | P1 | Planned implementation / qualification | Retain identity across observed suspension; distinguish stopped from done and invalidate identity on actual occupant replacement. |
| AGT-035 | Agent preset selection | P1 | Planned implementation / qualification | Pick installed harness, model, effort, permission mode and host; validate supported options; never silently weaken approvals. |
| AGT-036 | Agent status disabled mode | P1 | Planned implementation / qualification | Disable agent features without disabling terminal, PTY or jobs; no background agent hooks when disabled. |
| AGT-037 | Agent conversation thread | P1 | Planned implementation / qualification | Render supported prompts, replies, edits and commands with source labels; fallback recap for unsupported harness; preserve raw session. |
| AGT-038 | Context usage reporting | P2 | Planned parity / platform qualification | Show context size/limit only when adapter reports valid values; unknown otherwise; never estimate tokens from screen text. |
| AGT-039 | Agent inbox grouping | P1 | Planned implementation / qualification | Group needs input, review-ready, working, idle, settled and snoozed; keep observed status distinct from unread state. |
| AGT-040 | Settle and mark unread | P1 | Planned implementation / qualification | Explicit human settle and unread restore; record who acted and synchronize across authorized clients; no implicit task acceptance. |
| AGT-041 | Queued agent replies | P1 | Planned implementation / qualification | Queue replies for busy agents only through supported adapter; never inject into blocked or unknown program; report delivery separately. |
| AGT-042 | Agent mail | P1 | Planned implementation / qualification | Send and read addressed messages or session notices with verified sender, unread/seen and thread IDs; content treated as untrusted data. |
| AGT-043 | Agent mail wake | P1 | Planned implementation / qualification | Notify using metadata-only hook or opt-in bounded idle wake; do not paste sender-controlled body or wake blocked panes; enforce write grant. |
| AGT-044 | Delegation result mail | P1 | Planned implementation / qualification | Track parent/child task ID and return result/evidence to parent through authorized mail; child finish cannot mark parent done. |
| AGT-045 | Fan-out attempts | P1 | Planned implementation / qualification | Launch same prompt in distinct worktrees under configured concurrency; record each baseline, model and result independently. |
| AGT-046 | Fan comparison and selection | P1 | Planned implementation / qualification | Compare separate diffs and verify results; explicitly select candidate; do not silently merge or delete rejected work. |
| AGT-047 | Review line comments | P1 | Planned implementation / qualification | Attach comments to exact file/hunk/revision, send selected feedback to correct agent; invalidate outdated anchors on mutation. |
| AGT-048 | Turn checkpoints | P1 | Planned implementation / qualification | Snapshot tracked and eligible untracked files at observed turn boundary using private refs and temporary index; leave HEAD/index untouched; disclose exclusions. |
| AGT-049 | Checkpoint diff and restore | P1 | Planned implementation / qualification | Compare checkpoints and preview restore; create safety snapshot; refuse active writers or overwrite of excluded files unless separately resolved; verify undo. |
| AGT-050 | Worktree shipping preview | P1 | Planned implementation / qualification | Commit/push/PR actions show exact revision, branch, remote and changes; enforce repo hooks/policy and explicit authorization; no force or automatic merge. |
| AGT-051 | Local merge conflict recovery | P2 | Planned parity / platform qualification | Refuse dirty or mismatched base checkout; test fast-forward/squash/conflict abort without unrelated file loss; separate merge authorization. |

### Hosts, transport and remote interaction

| ID | Requirement | Priority | Original disposition | Acceptance criteria |
|---|---|---|---|---|
| REMOTE-001 | Saved host profiles | P1 | Evaluate/adopt or implement | Add/remove/edit/label/connect/disconnect profiles, show state and stable ID; no implicit fallback to local. |
| REMOTE-002 | Independent connections | P1 | Evaluate/adopt or implement | Maintain multiple hosts concurrently; reconnect one without affecting others. |
| REMOTE-003 | SSH remote attach | P1 | Evaluate/adopt or implement | Honor user SSH config, host-key validation, authentication, named sessions and local UI keybindings. |
| REMOTE-004 | SSH bridge for headless CLI | P1 | Evaluate/adopt or implement | Route explicit host-scoped API requests over SSH without shell interpolation; reject unsupported commands. |
| REMOTE-005 | Keepalive and connection reuse | P1 | Evaluate/adopt or implement | Respect user keepalive settings and optional private control socket; allow disabling managed SSH configuration. |
| REMOTE-006 | Remote authentication recovery | P1 | Evaluate/adopt or implement | Expose actionable auth/network/version errors; retry only safe connections, never silently replay a write. |
| REMOTE-007 | Tailscale connectivity | P2 | Planned parity / platform qualification | Optional existing tailnet, pairing and device revoke; evaluate embedded transport separately, no forced vendor. |
| REMOTE-008 | Unix socket and SSH-forwarded socket | P1 | Evaluate/adopt or implement | Use permissions-protected local sockets and explicitly forwarded socket addresses; reject unsafe exposure. |
| REMOTE-009 | Remote identity and policy | P0 | Evaluate/adopt or implement | Authenticate principal/device and enforce session access; revoke connected devices and outstanding grants. |
| REMOTE-010 | Multi-user server modes | P2 | Planned parity / platform qualification | Personal server first; separately qualify shared-account and login/per-user modes with explicit trust boundaries. |
| REMOTE-011 | Port discovery | P2 | Planned parity / platform qualification | Enumerate bound TCP ports and process owner when OS permits; distinguish missing capability from no ports. |
| REMOTE-012 | Local/reverse port forwarding | P2 | Planned parity / platform qualification | List/open/close forwards with direction, bind scope, owner and conflict handling; default loopback. |
| REMOTE-013 | Port sharing and reconnect cleanup | P2 | Planned parity / platform qualification | Explicit external exposure; recover stale owned forwards or close them; never claim a port was secured without verification. |
| REMOTE-014 | SSH agent forwarding | P2 | Planned parity / platform qualification | Explicit opt-in per session, local key retention, revoke/close socket; explain remote signing risk. |
| REMOTE-015 | Open remote URLs/files locally | P2 | Planned parity / platform qualification | Authorized target client, explicit path/URL, safe localhost forwarding; prevent automatic opens from untrusted output. |
| REMOTE-016 | Remote file transfer | P2 | Planned parity / platform qualification | Explicit destination, path escaping, size limits and integrity check; no unsolicited upload or overwrite. |
| REMOTE-017 | Cross-device clipboard | P2 | Planned parity / platform qualification | Consent and policy for read/write, direction and host; OSC clipboard requests cannot silently exfiltrate. |
| REMOTE-018 | Mobile/desktop reconnect | P2 | Planned parity / platform qualification | Network switch and sleep recover with stale view label; no duplicate processes or actions. |
| REMOTE-019 | Transport prioritization | P0 | Evaluate/adopt or implement | Control/input remains responsive during bulk output; bounded streams and flow control. |
| REMOTE-020 | Version negotiation | P0 | Evaluate/adopt or implement | Advertise protocol/features, reject incompatible operations, provide upgrade guidance. |
| REMOTE-021 | Cross-host session and pane composition | P1 | Planned implementation / qualification | One client can attach remote session or individual panes on different hosts; titles and operations retain exact execution host. |
| REMOTE-022 | Host setup and discovery | P1 | Planned implementation / qualification | Validate SSH host trust, remote install/setup, link test and optional tailnet discovery; no surprise installation or authorization. |
| REMOTE-023 | Resumable verified file copy | P2 | Planned parity / platform qualification | Restart interrupted transfer from verified offset; hash final bytes; constrain target path and prevent unapproved overwrite. |
| REMOTE-024 | SSH service mode | P2 | Planned parity / platform qualification | Opt-in SSH server with public key auth, persistent or ephemeral sessions; no unauthenticated public listener by default. |
| REMOTE-025 | Browser terminal client | P2 | Planned parity / platform qualification | Separate optional web client; authentication, origin checks and explicit session target; closing browser does not kill daemon. |
| REMOTE-026 | TRP transport evaluation | P2 | Planned parity / platform qualification | Evaluate QUIC with TLS/TCP fallback and pinned peer keys against SSH; expose reconnect and revocation; qualify exact version before enabling. |
| REMOTE-027 | Slow-link rendering experiments | P2 | Planned parity / platform qualification | Evaluate latest-screen synchronization and speculative echo separately; clearly mark prediction, reconcile server echo and disclose skipped history. |
| REMOTE-028 | Scoped device/agent tokens | P1 | Planned implementation / qualification | Issue limited-expiry grants tied to identity/session/verbs; reject escalation, wrong target, expired or revoked token. |

### Persistence, recovery and process supervision

| ID | Requirement | Priority | Original disposition | Acceptance criteria |
|---|---|---|---|---|
| STATE-001 | Live detach and attach | P0 | Evaluate/adopt or implement | Kill client/network connection then reattach same PID and terminal state. |
| STATE-002 | Session snapshot persistence | P0 | Evaluate/adopt or implement | Store stable IDs, names, layout, cwd and metadata atomically; recover corrupt snapshot safely. |
| STATE-003 | History restoration | P1 | Evaluate/adopt or implement | Replay recorded history distinctly from new output; enforce limits and clear-history policy. |
| STATE-004 | Cold restart | P0 | Evaluate/adopt or implement | Recreate layout/new shell; clearly label dead original processes; never claim PID continuity. |
| STATE-005 | Native agent resume | P1 | Evaluate/adopt or implement | Resume only supported session references with explicit trust and existing credentials; show failure honestly. |
| STATE-006 | Program resume protocol | P1 | Evaluate/adopt or implement | Evaluate OSC 7577; only allow trusted executable, cwd and constrained args; validate identity and expiry. |
| STATE-007 | Detection-based resume rules | P2 | Planned parity / platform qualification | Opt-in allowlisted commands without protocol reports, keep/drop permitted flags and explicit replacement executable. |
| STATE-008 | Resume safety | P0 | Evaluate/adopt or implement | Do not restart arbitrary destructive commands from terminal output; fail closed on ambiguity; distinguish requested vs resumed. |
| STATE-009 | Live upgrade/handoff | P1 | Evaluate/adopt or implement | Qualify platform-specific live handoff separately from stop/restart; warn when processes will end. Distinguish supported live upgrade from cold restart; verify PID and output continuity. |
| STATE-010 | Server stop/restart controls | P0 | Evaluate/adopt or implement | Stop, restart, if-idle, discard/restore-off with explicit destructive confirmation and clear status. |
| STATE-011 | Managed job start | P0 | Evaluate/adopt or implement | Spawn explicit argv/cwd/env with captured stdout/stderr or PTY; return stable execution ID. |
| STATE-012 | Wait and exit result | P0 | Evaluate/adopt or implement | Wait for completion; preserve exit code/signal; timeout does not imply failure or termination. |
| STATE-013 | Job output matching | P1 | Evaluate/adopt or implement | Literal/regex wait with bounded snapshot and documented existing-output match semantics; no implied causality. |
| STATE-014 | Cancellation and process tree | P0 | Evaluate/adopt or implement | Graceful signal then configured escalation to owned process tree; report survivors/uncertain state. |
| STATE-015 | Job detach and log retrieval | P0 | Proposed extension | Continue managed job without GUI; bounded logs, timestamps, retrieval and explicit retention. |
| STATE-016 | Background summary | P1 | Proposed extension | Show running, waiting, failed, finished with elapsed time and source; no invented percentages/ETA. |
| STATE-017 | Scheduling | P2 | Planned parity / platform qualification | Timer/periodic triggers persisted only where promised; catch-up and overlap policies explicit, secrets never stored in plain logs. |
| STATE-018 | Event ordering and recovery | P0 | Evaluate/adopt or implement | Monotonic per-host sequence, gap detection and snapshot resync; duplicate events are idempotent. |
| STATE-019 | Upgrade state compatibility | P0 | Evaluate/adopt or implement | Schema version, migration, backup and rollback; compatibility test old/new client and server. |
| STATE-020 | Standalone runtime mode | P1 | Planned implementation / qualification | Run without persistent daemon when selected; explain loss of live detachment; do not create duplicate default daemon. |
| STATE-021 | Stable per-user daemon discovery | P0 | Evaluate/adopt or implement | Resolve desktop and SSH to same owned socket; reject insecure directories; handle legacy socket migration without split brain. |
| STATE-022 | Headless session defaults | P0 | Evaluate/adopt or implement | Create session without TTY; set documented TERM, color and initial geometry; client appearance flags do not alter daemon state. |
| STATE-023 | Shared layout mutation ordering | P0 | Evaluate/adopt or implement | Serialize concurrent topology edits and expose revisions; client-local modes/copy cursors remain independent. |
| STATE-024 | Restored history boundary | P1 | Planned implementation / qualification | Persist bounded history atomically; show visible boundary before new shell; restored text never replays commands. |
| STATE-025 | Live daemon upgrade qualification | P1 | Planned implementation / qualification | Prove running PTYs and process IDs survive supported upgrade; version mismatch and failed handoff recover safely; cold restart remains distinct. |

### CLI, RPC, extensions and events

| ID | Requirement | Priority | Original disposition | Acceptance criteria |
|---|---|---|---|---|
| SCRIPT-001 | Discoverable CLI | P0 | Evaluate/adopt or implement | Help/version/completion, deterministic JSON and human output, stable exit codes and typed errors. |
| SCRIPT-002 | Headless server lifecycle | P0 | Evaluate/adopt or implement | Run/start/status/stop/config reload; no mandatory GUI/account; secure socket bootstrap. |
| SCRIPT-003 | Machine-readable API schema | P0 | Evaluate/adopt or implement | Introspection lists methods, typed inputs/results, errors and revision; generated compatibility tests. |
| SCRIPT-004 | Socket protocol | P0 | Evaluate/adopt or implement | Correlate request IDs, bound frames, auth and timeouts; local and remote transports share semantics. |
| SCRIPT-005 | Explicit resource targeting | P0 | Evaluate/adopt or implement | Require host/session/pane identifiers for remote or mutating actions; reject ambiguous labels. |
| SCRIPT-006 | Send input and run distinction | P0 | Evaluate/adopt or implement | Raw send vs submit vs managed argv execution have separate semantics and acknowledgements. |
| SCRIPT-007 | Snapshot and event subscription | P0 | Evaluate/adopt or implement | Filter session/all events by capability; reconnect/resync on gaps; bounded subscribers. |
| SCRIPT-008 | Lua custom actions | P2 | Planned parity / platform qualification | Evaluate Lua vs other scripting host; schemas, invocation context, timeout and bounded recursion. |
| SCRIPT-009 | Lua/API helpers | P2 | Planned parity / platform qualification | Equivalent call/invoke/JSON/exec helpers with explicit host scope and typed result. |
| SCRIPT-010 | Script timers and event handlers | P2 | Planned parity / platform qualification | Schedule after/every, subscribe/unsubscribe, stop after timeout and handle callback errors. |
| SCRIPT-011 | Script argument and origin | P2 | Planned parity / platform qualification | Accept typed key=value/JSON/stdin/file inputs, explicit origin; no untrusted interpolation. |
| SCRIPT-012 | Config format and validation | P0 | Evaluate/adopt or implement | Versioned readable config, default print, validate, origin/provenance, hot reload atomic last-good fallback. |
| SCRIPT-013 | Plugin manifest | P1 | Evaluate/adopt or implement | Declare ID/version/platforms/actions/entrypoints/events and permissions; reject incompatible manifest. |
| SCRIPT-014 | Plugin install/link/unlink | P1 | Evaluate/adopt or implement | Review source and capabilities, pin revision, disable/enable/unlink; no surprise execution on install. |
| SCRIPT-015 | Plugin actions | P1 | Evaluate/adopt or implement | Resolve qualified ID, pass scoped context, log invocation and enforce disabled/platform errors. |
| SCRIPT-016 | Plugin pane entrypoints | P1 | Evaluate/adopt or implement | Open declared TUI in targeted placement; respect native terminal protocols and process cleanup. |
| SCRIPT-017 | Plugin event hooks | P1 | Evaluate/adopt or implement | Filter event names, bounded execution/concurrency, prevent recursive storms and isolate failures. |
| SCRIPT-018 | Plugin config/state paths | P1 | Evaluate/adopt or implement | Per-plugin directories with ownership, migrations and explicit cleanup; no false sandbox claim. |
| SCRIPT-019 | Plugin logs | P1 | Evaluate/adopt or implement | List recent action/hook log status, bounded stdout/stderr and redaction. |
| SCRIPT-020 | Marketplace | P3 | Planned parity / platform qualification | Evaluate discovery and signed distribution; treat publication roadmap separately from shipped features. |
| SCRIPT-021 | Block plugins | P3 | Planned parity / platform qualification | Investigate documented block creator interfaces; do not claim another product plugin parity until API and lifecycle verified. |
| SCRIPT-022 | Tape workflow language | P2 | Planned parity / platform qualification | Parse versioned replayable actions with typed targets, waits, error handling and dry-run; untrusted tapes cannot auto-execute. |
| SCRIPT-023 | Tape recording | P2 | Planned parity / platform qualification | Record explicit selected interactions and timing into editable script; pause/redact secrets and confirm replay before execution. |
| SCRIPT-024 | Pane screenshots | P1 | Planned implementation / qualification | Export authorized pane as PNG, SVG, ANSI, HTML or plain text; sanitize HTML and enforce size caps. |
| SCRIPT-025 | Pane log capture | P1 | Planned implementation / qualification | Opt-in bounded output logs separate from shell history; retention controls and secret-aware access; no invisible recording. |
| SCRIPT-026 | Version-matched agent skill | P1 | Planned implementation / qualification | Expose installed-version commands and errors through CLI skill topics; avoid stale examples; no arbitrary external instructions executed. |
| SCRIPT-027 | another product compatibility adapter | P2 | Planned parity / platform qualification | Map workspace/tab/pane and status semantics; advertise only supported verbs; return explicit unsupported errors; contract-test consumers. |
| SCRIPT-028 | tmux compatibility shim | P2 | Planned parity / platform qualification | Evaluate supported tmux verbs for existing agent teams and scripts; detect unsupported flags, preserve explicit target and enforce same permissions. |
| SCRIPT-029 | another product integration action bridge | P2 | Planned parity / platform qualification | Evaluate documented action/keymap bridge, optional backend and topology synchronization; transactional config install/uninstall and version checks; label experimental. |

### Security, performance, accessibility and release engineering

| ID | Requirement | Priority | Original disposition | Acceptance criteria |
|---|---|---|---|---|
| SEC-001 | Local principal isolation | P0 | Evaluate/adopt or implement | Per-user socket/data permissions; cross-user access denied by default. |
| SEC-002 | Least privilege | P0 | Evaluate/adopt or implement | Scope read/input/launch/close/approval/forward/plugin capabilities; deny unauthorized paths and actions. |
| SEC-003 | Approval enforcement | P0 | Proposed extension | Bind user, target, operation, args, expiry and nonce; atomic single-use grant; reject replay or mutation. |
| SEC-004 | No universal approval claims | P0 | Proposed extension | Warn that raw PTY cannot enforce semantic tool policy; restrict managed operations at actual OS/API boundary. |
| SEC-005 | Untrusted terminal output | P0 | Evaluate/adopt or implement | Fuzz OSC/parser, cap payloads, strip controls in metadata; no arbitrary command from reported text. |
| SEC-006 | Secrets and logs | P0 | Evaluate/adopt or implement | No default telemetry; configurable recording, protected storage, redaction and export/delete. |
| SEC-007 | Credential brokerage | P2 | Proposed extension | Use OS keychain/secret references and scoped grant; avoid copying long-lived tokens into agents or output. |
| SEC-008 | Execution isolation | P1 | Proposed extension | Worktrees separate edits but not permissions; qualify OS sandbox/containers/VMs with explicit constraints. |
| SEC-009 | Resource limits | P0 | Evaluate/adopt or implement | Bound scrollback, queues, logs, image buffers, tasks, event fanout and retained snapshots. |
| SEC-010 | Resource measurement | P1 | Proposed extension | Report host/process CPU/memory only with reliable ownership, OS support and timestamps; no fake metrics. |
| SEC-011 | Crash containment | P0 | Proposed extension | Crash one renderer/adapter/plugin; independent sessions remain responsive or report degraded state. |
| SEC-012 | Performance budget | P0 | Proposed extension | Benchmark startup/input latency/idle RSS/CPU, heavy output and many sessions on each supported platform; set evidence-based budgets. |
| SEC-013 | Power efficiency | P1 | Evaluate/adopt or implement | Measure idle and background load, sleeping clients and redraw throttling; reduce motion honors OS preference. |
| SEC-014 | Accessibility | P1 | Evaluate/adopt or implement | Keyboard-only navigation, accessible labels/focus, screen reader, zoom, contrast and noncolor state markers. |
| SEC-015 | Diagnostics | P1 | Evaluate/adopt or implement | Version, config source, connection logs, detection explanation, resource diagnostics; user-controlled redacted export. |
| SEC-016 | Packaging and installation | P1 | Evaluate/adopt or implement | Native packages, versioned binaries, offline install and uninstall; no surprise shell modifications. |
| SEC-017 | Update channels | P1 | Evaluate/adopt or implement | Stable/preview opt-in, signed/checksummed releases, compatible migration and clear restart impact. |
| SEC-018 | Supply chain and licensing | P0 | Evaluate/adopt or implement | Record component versions/licenses, notices, SBOM, provenance; independent review of reuse and distribution rights. |
| SEC-019 | Platform qualification | P0 | Evaluate/adopt or implement | Publish supported client/server OS matrix with exact tests; unsupported capabilities are disabled, not simulated. |
| SEC-020 | Agent control verb grants | P0 | Evaluate/adopt or implement | Separate read, input, task, admin and other scoped privileges; cross-pane and cross-host denied by default unless granted; same checks through every adapter. |
| SEC-021 | Git execution trust boundary | P0 | Evaluate/adopt or implement | Do not execute untrusted repository hooks, filters or config implicitly; explicit trusted policy; never bypass required project hooks to publish work. |
| SEC-022 | Optional native desktop client spike | P2 | Planned parity / platform qualification | Qualify native client or embedding only against actual shipped release; do not promise preview guios functionality. |

### Differentiation: work records and headless applications

| ID | Requirement | Priority | Original disposition | Acceptance criteria |
|---|---|---|---|---|
| WORK-001 | Work record | P1 | Proposed extension | Persist objective, owner, host IDs, sessions, execution receipts, artifacts, changes and decisions; no forced workflow graph. |
| WORK-002 | Work record CLI and API | P1 | Proposed extension | Create/list/get/link/close/archive authorized work without GUI; preserve records after process exit. |
| WORK-003 | Execution receipts | P1 | Proposed extension | Capture actor, target, start/end, inputs with redaction, exit/uncertain outcome and evidence reference. |
| WORK-004 | Activity inbox | P1 | Evaluate/adopt or implement | Group blocked/failed/working/done/unknown across hosts; prioritize attention; filters and acknowledge. Include task and mail events without conflating them with approvals. |
| WORK-005 | Changes popover | P1 | Proposed extension | Show concise agent/worktree summary, changed file count and review state; open full diff on demand. |
| WORK-006 | Background activity popover | P1 | Proposed extension | Default concise aggregate, recent failures/completions and elapsed times; inspect exact logs when selected. |
| WORK-007 | Review sheet | P1 | Proposed extension | Full-width diff for large changes, artifact/test links and manual review decision; never auto-merge. |
| WORK-008 | Capability registry | P2 | Proposed extension | Register CLI/API/MCP operation, schemas, read/write side effects, required permissions and result type. |
| WORK-009 | Headless CLI adapter | P2 | Proposed extension | Invoke declared argv without shell interpolation; capture stdout/stderr and parse structured output only when declared. |
| WORK-010 | API/MCP adapters | P2 | Proposed extension | Discover and call authorized tools; capability negotiation, timeout and typed result; no unsupported guarantees. |
| WORK-011 | Structured result viewer | P2 | Proposed extension | Raw output plus validated JSON/table/diff/artifact views; do not mutate stdout or pipeline semantics. |
| WORK-012 | MCP Apps host investigation | P3 | Proposed extension | Sandbox interactive UI with narrowly authorized bridge and no ambient credentials; qualify against official specification. |
| WORK-013 | Human request API | P2 | Planned parity / platform qualification | Headless app can request input/selection/decision; exact-once response, timeout, cancel and no-client behavior. |
| WORK-014 | Cross-agent handoff | P2 | Proposed extension | Transfer selected scoped context and evidence; no automatic credential/history sharing. |
| WORK-015 | Workflow composition | P3 | Planned parity / platform qualification | Compose explicit operations with dependencies, typed outputs, partial failures and safe retry; no graph for unrelated work. |
| WORK-016 | Artifact indexing | P2 | Proposed extension | Register actual files with host/path/hash/media type, access control and retention; avoid claiming remote files accessible locally. |
| WORK-017 | Search and history | P2 | Proposed extension | Search work, sessions, commands, outputs and artifacts under retention/access rules; no mandatory AI indexing. |
| WORK-018 | Uncertain outcome | P0 | Proposed extension | Distinguish transport error, queued input, running, exit, cancelled, unknown and verified outcome; no blind retry of mutations. |
| WORK-019 | File explorer and previews | P1 | Planned implementation / qualification | Browse authorized local or remote files, preview within limits and select a path without executing content; no implicit transfer. |
| WORK-020 | Task capture and board | P1 | Planned implementation / qualification | Create durable task cards with title, prompt, optional repository/host, attachments and stage; keyboard list/board and draft retention. |
| WORK-021 | Task claim arbitration | P0 | Evaluate/adopt or implement | Atomic claim grants only one holder; enforce holder-only finish/release; idempotent repeat after lost response; release stale holders with evidence. |
| WORK-022 | Task stages and blocking | P1 | Planned implementation / qualification | Track todo, plan, doing, verify, review, shipped and done separately; block/unblock with reason; stage changes journaled and policy gated. |
| WORK-023 | Repository-wide task federation | P1 | Planned implementation / qualification | Normalize repository identity cautiously; owner host arbitrates cross-host claims; partition shows unknown, not duplicate assignment. |
| WORK-024 | Independent verification command | P1 | Planned implementation / qualification | Human-configured verification runs on target worktree with timeout, captured exit/output and exact revision; failed verification returns task for correction. |
| WORK-025 | Task dispatch manual and pull | P1 | Planned implementation / qualification | Manual default; pull offers eligible next task only after explicit completion, not mere turn end; no dispatch to blocked agents. |
| WORK-026 | Automatic task dispatch | P2 | Planned parity / platform qualification | Opt-in auto starts worktree/agent from approved preset; per-host and total caps, ask-first exclusion, partial launch cleanup and no silent restart of in-progress work. |
| WORK-027 | Dispatch safety switches | P1 | Planned implementation / qualification | Pause, quiet hours, consecutive failure cutoff and provider-limit stop; persist policy, require authorized resume and never answer approvals. |
| WORK-028 | Task attachment storage | P1 | Planned implementation / qualification | Store content by hash with byte/count quotas and authorization; accept bytes not arbitrary daemon paths; preview typed content safely, support download and GC. |
| WORK-029 | Task history and board event subscription | P1 | Planned implementation / qualification | Expose claims, stage, verify, attachment and release events to CLI/API and GUI; explicit ordering and replay recovery. |
| WORK-030 | Task ready-to-publish surface | P1 | Planned implementation / qualification | Show commit, push and open-PR separately from merge; bind confirmation to immutable revision and destination; observe remote outcome independently. |
| WORK-031 | Inbox dismiss and snooze | P1 | Planned implementation / qualification | Dismiss or snooze informational events, restore unread; never snooze away an active approval or required human response; preserve audit record. |
| WORK-032 | Inbox phone notifications | P2 | Planned parity / platform qualification | Opt-in paired notifications only for allowed event types; redact sensitive payloads; avoid duplicate delivery, route to authenticated exact request. |

**Inventory reconciliation:** 310 inherited requirements captured, across the nine original areas, plus 20 proposed EXP requirements. Existing CSV IDs, dependencies, priorities and status are unchanged.
