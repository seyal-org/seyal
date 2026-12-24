# Leadership roadmap — plan of record for later sessions

**Status:** proposal for owner review. A plan, not a status report: nothing here is implemented by this document. It does not add a release requirement, move a milestone or reorder the Foundation queue; #2 and #3 stay authoritative for the first public beta. Companions: [core and packs](core-packs.md), [frozen formats](frozen-formats.md), [intentional differences](intentional-differences.md) (why each deliberate choice was made).

**Baseline:** `main` at `1603c5005`, read on 2026-12-23, plus the unreleased integration branch `core/packs` (`8d4285b0c`) for the lines marked so. Each "today" statement says where it holds: **main**, **`core/packs`** (unreleased), a named **`core/packs-*` branch not yet integrated**, or **designed only**. Unmarked rows describe `main`. **Nothing was run live or with a stand-in for this document.** Where a row cites earlier evidence, it says which kind.

**How to continue from this file:** read sections 1 and 2 first, then take the first item in section 4 whose "needs" are met. Report every result as one of: **live** (real program, real account or hardware), **stand-in** (fixture or substitute), **not tested**.

## 1. Owner decisions (copied; do not reinterpret)

1. All packs stay on by default. Only a person can turn one on.
2. Commands removed from the UI must still work from the CLI, MCP and agents.
3. Never remove a worktree the owner created.
4. Do not copy another product's code or text. Do not name competing or reference products in the repository, commits, issues or pull requests.
5. Say honestly what was tested live, tested with a stand-in, or not tested.
6. Order: the public build, real-agent testing and the compatibility baseline come first.
7. Core keeps terminals, layout, save and restore, settings, permissions, events and alerts, and basic agent control and status. Optional features move into six packs inside the existing service: Review, Remote, Plugins, Teamwork, Automation, Browser. Packs may use the core, never the reverse. The shared `more.json` is split per pack.
8. Platform order after macOS: Linux, then Windows last.

## 2. Ask the owner before

Merging to `main`. Releasing. Removing an action. Changing a default. An irreversible data migration. Opening a network listener. Adding telemetry. Adding a major dependency.

Never ask the owner to paste a credential. Secrets go into the keychain or the repository's secret store by the owner's own hand.

## 3. The outside review, checked against the code

| Claim | Verdict | What the code shows |
|---|---|---|
| No signed, notarized public build | **True** | The bundle is ad-hoc signed. No Developer ID, notarization or stapling anywhere. The release workflow refuses beta and stable while #26 is open, runs no tests and does not check CI for the commit. A script that signs a release manifest exists and nothing calls it. No SBOM or provenance is attached to the app release |
| No one-command install | **Partly** | A Homebrew cask install is documented and generated for beta and stable, with a checksum. No public release exists, so it cannot be used yet. No installer verifies a signature |
| Real agents are not live-tested | **True** | Two kinds have full support in code. Agent tests use shell stand-ins; the one real-program test is opt-in and only checks that a first screen appears. Recorded live runs cover start-up screens, image previews and notifications. Prompts, approvals, hook delivery, resume and results were never verified live |
| Number of supported agent kinds | **Gap confirmed** | 9 built in: 2 with detection, hooks, resume and MCP setup; 1 generic; 6 launch-only that are not detected when typed by hand |
| No signed, opt-in updates for detection rules | **True** | Rules load at run time from a path, inline data or a hash-pinned URL (`agent.manifest_load`, which runs `curl`), with approval when they change what runs. No automatic or scheduled rule fetch exists. They are held in memory only and lost at restart. No signature, no feed |
| No full remote attach | **True** | Saved hosts, SSH panes, forwards, copies and a command-line bridge to a remote runtime exist. The sidebar never asks a remote host for its agents. The service binds a local socket only; no network listener exists |
| No frozen compatibility baseline | **Partly** (a baseline and window negotiation exist on `core/packs-compat`, not yet integrated) | Version constants, negotiation and typed errors exist. The window, the CLI and the MCP bridge do not negotiate; only the remote-host bridge does. A snapshot guards action names and policy attributes; nothing guards parameter or result shapes. An old window against a newer service has no check |
| No simple way for agent makers to integrate | **Partly** | A report-file contract, an in-band status sequence, pane environment, hooks and MCP all exist. One author page covers the report file only and is out of date in one detail. The in-band sequence is undocumented for customers |
| Plugins cannot install from a Git host | **True** (also on `core/packs`) | Install takes a local folder or a hash-pinned local index. The approval step is real: it shows permissions, hooks and commands, and any byte change needs approval again. No sandbox |
| Performance is not measured for hidden panes and idle CPU | **Partly** | Idle CPU is measured and budgeted in the full local test tier, not in hosted CI. Hidden panes are not measured, and the service rebuilds a full screen for every busy session at up to 8 ms intervals whether or not a window is watching. The service also wakes on fixed 100 to 1000 ms timers |
| No layout snapshots | **False** | Named layout templates exist with save, load, list, delete and export. Limits: arrangement only (no commands or folders), no import |
| No opt-in automatic agent resume | **True** | Restore brings back layout with new shells. A card asks once per resumable program. Nothing resumes on its own; an earlier design note chose that deliberately |
| Linux and Windows | **True** | Linux: core tests pass in a container; the window builds, with no GPU or window run. Windows: no code. Required CI is macOS arm64 plus hygiene |
| Lead: native Mac app | **Holds, partly proven** | Pure Rust with native menus and status item. No screen-reader run recorded |
| Lead: work review | **Holds, stand-in only** | Baselines, checkpoints, evidence-bound decisions and Core-computed risk exist with hermetic tests. No run on a real repository with a real agent |
| Lead: permissions | **Holds, with a stated limit** | Scopes, exact-parameter approvals and consent holds exist. A same-user process is not contained, and the cross-user test has not been run |
| Lead: agent coordination | **Holds, stand-in only** | Delegation, handover, mail, fan-out, tasks and waits are merged. The newer task model, structured driver and teams are design only |
| Lead: agent browser on macOS | **Not proven** | The browser engine is not macOS-specific. It is verified headless on Linux only. Headed, macOS and a live model session are not verified |

## 4. Priorities

A1 and A2 are existing first-beta gates in #2. A2b is the agent platform and the reliability work the A2 journey depends on; #89 and #134 are already beta gates. Group E (adoption by organisations) is ordered inside its own section. A3 is proposed here and is not in #2; the owner decides whether it gates the beta or the first stable release. B follows the beta. C follows B. D is later and gated on A2b and B7. Inside a group, order is top to bottom.

### A1. Public build: signed, notarized, one-command install

Issues: #26, #182, #154, #2. Today: section 3, rows 1 and 2.

Work, in order:
1. Developer ID signing with hardened runtime, notarization and stapling in the release workflow. A failed or partial step publishes nothing.
2. A release must name a commit with a completed, passing required CI run.
3. Attach SBOM, provenance and checksums for the exact artifact. Wire in or replace the unused manifest-signing script.
4. Pin the update signer in the build, so update verification no longer trusts a signer file named by the caller.
5. Publish the cask from the workflow; the customer install page states one command.
6. Negative tests: altered bytes, wrong identity, missing provenance, interrupted notarization.

Acceptance:
- On a clean Apple Silicon Mac, the one documented command installs the app and it opens under normal launch checks, with no quarantine workaround. **Live.**
- `spctl` and `stapler validate` pass on the downloaded artifact. **Live.**
- Independent verification of checksum, signature and provenance from a second machine. **Live.**
- Each negative case is rejected and leaves nothing published. **Stand-in** identities are acceptable for these.
- The workflow refuses a commit without a green required run.

Needs from the owner: Apple Developer enrollment status; a Developer ID certificate and notarization credentials placed in repository secrets by the owner; the tap token; a decision on a second release signer.

### A2. Real agents, tested live: Claude Code and Codex

Issues: #88, #89, #134, #374, #388, #417, #418; pull requests #208 and #415 (conformance matrix).

Work:
1. One conformance matrix, driven by the same scenarios for a stand-in and a real program, recording program version and date.
2. Per kind, live: detected when typed by hand and when launched; each state transition (starting, working, idle, blocked on approval, asking, done, failed); prompt delivered and submitted, including multi-line; approval prompt seen and answered by a person; hook install and delivery; resume after restart; MCP registration; a task result read back.
3. The mixed journey #2 already requires: a lead and two workers of different kinds, correlated results, approvals, independent cancellation, a person's draft protected.
4. Each failure becomes a fixture, so the stand-in suite catches it next time.

Acceptance:
- A published matrix with one row per kind and version and one column per capability, each cell marked live, stand-in, not tested or unsupported.
- No cell marked live without a recorded run on a signed-in account.
- False idle and false blocked rates measured over a fixed set of real sessions, with the count stated.

Needs from the owner: Claude Code and Codex signed in by the owner on a test profile; a spending limit for the runs; agreement on which program versions count.

### A2b. Agent platform delivery

Issues: #134, #388, #89, #418, #424, #469, #471, #472, #493, #265, #266, #287, #474, #95 to #113, #279, #263, #267, and the orchestration requirements #273, #274, #275, #283, #289, #282. Design: [agent-platform.md](agent-platform.md), [agent-profiles.md](agent-profiles.md), [agent-acp.md](agent-acp.md), [agent-runs.md](agent-runs.md), [agent-orchestration.md](agent-orchestration.md), [agent-teams.md](agent-teams.md); ADR-0005 to ADR-0008. Placement between core and packs: [core-packs.md](core-packs.md) section 11.

Today, **on `main`** (`1603c5005`): delegation, handover, mail, fan-out, older tasks and waits, passing with stand-ins. **Built on the unmerged integration branch `feat/agent-orchestration`** (pull request #526 merged into it on 2026-12-22; stacked branches `feat/orch-approval`, `feat/orch-374`, `feat/orch-sidebar`, `feat/agent-rows-561`, `feat/agent-task-pick`), tested with stand-in agents only: pane-token orchestrator rights, `agent.task`, `agent.await`, `agent.task_cancel`, `after`, `context.results`, deadlines, budgets, deadlock refusal, wake, `close: when_clean`, per-kind detection, `$SEYAL_CLI` in every pane, `agent.guide`, MCP registration per kind; approval routing only on `feat/orch-approval`. **On `core/packs-orch`** (not yet integrated into `core/packs`): that orchestration stack merged with the packs work, Teamwork owning the task and approval actions. **Designed only, built nowhere:** `agent.reply`, `agent.grant`, the task `verify` gate, the run store and tree (`run.*`), the structured driver and takeover, cross-folder handover, teams and recipes, the usage ledger. The `agent-orchestration.md` line "proposed interfaces" is accurate for `main` only. Replaces the former items B4, B5 and the agent parts of the earlier A2b.

**Order, as already designed:** A1 domain boundary (the agents crate, ADR-0005), A3 frozen formats, A2 profile engine, A5, A4, A6, then the run and overview views in the window. Gated on #388 and the Foundation queue. These letters are the platform design's own slice names, not the priority letters of this file, except that the live-testing gate below stays this file's A2.

**First slice: the profile engine.** TOML schema v1 with unknown keys an error; a loader; embedded built-ins for the 9 current kinds with a parity test against today's behaviour; a user override directory that persists across restart; and a made-up kind added with no Rust, end to end. **Built on `core/packs`** (unreleased): the TOML profile engine, 9 embedded built-ins, a user override directory and `agents/identify.rs` (the one process-to-kind decision). Not yet shown: the made-up-kind end-to-end check is not verified here.

**Reliability findings to reproduce before fixing.** A separate December 2026 review, from reading the code and not from running it, reports: a task counts as delivered once input is queued; a silent child leaves its task waiting with no default deadline; a result is matched by a quoted id in any state and can replace an earlier answer; state rests mostly on screen text (a working agent read as idle once, #134); waits are polls and delegation tables are never pruned; a caller with input authority can type into another agent's permission prompt and can assert state for another agent; a new child shares the parent's folder. Each is reproduced with the stand-in, then live (A2), then fixed by the designed path: one task path, evidence of delivery and a default deadline, a result bound to its task and accepted once, evidence-ordered state with "unknown" preferred to a guess, waits as subscriptions, no input to a pane awaiting approval, a separate worktree by default. A default deadline and a separate worktree are default changes and need the owner.

Acceptance:
- The profile slice: the parity test passes; the made-up kind is detected, launched and reports state with no Rust change; a user override survives restart.
- The mixed journey in A2 (a lead and two workers of different kinds) completes **live** ten times in a row with correct, correlated results.
- A child that is killed, asks a question or hits a usage limit ends its task with a labelled outcome inside the deadline. A late or replayed result is refused.
- 100 concurrent stand-in agents: no false idle; orchestration works after 1,000 tasks without a restart.

#### Land the orchestration stack

Decide how and when `feat/agent-orchestration` and its stacked branches reach `main` (squash policy, order, one combined pull request while the macOS runner is scarce). The Teamwork conversion on `core/packs` must not collide with it: the owner table makes any new unowned action fail startup, which is the intended guard, so each landed action gets a pack owner in the same change. Needs the owner (merge decision). Everything in D1 waits on this.

#### Agent integration kit

The owner wants more agents integrated. Profiles as data is what makes that scale: one file per kind, no per-kind Rust.

An agent maker or contributor provides:
1. A profile file (detect, launch, resume, integration, capabilities).
2. Recorded fixtures of the program's real output and hook payloads.
3. A conformance run against the shared scenarios, recording program version and date.
4. A docs row in the supported-agents page.

A kind is marked **qualified** only when its recorded fixture tests pass; until then it still detects and launches, and is shown as unqualified. A kind counts as supported only with a conformance row, at the level that row states.

Targets: the 9 built-ins; IBM Bob (AGT-066, first new built-in, task `docs/tasks/agents-bob.md`); the 19 provider issues #95 to #113 (their bodies redact the names; the first task of each is a feasibility go or no-go, so some will end as no-go); and any others people ask for. A self-check command an author runs on their own program reuses the A2 scenarios (#474). Detection reads the command line and unwraps launchers, so a kind started through a wrapper is still recognised.

#### Orchestration front end

The design has no mandatory chief. Any profiled agent, a person or an MCP client can orchestrate (ADR-0007); Core is the deterministic coordinator, not another model. An overview surface (run tree, inbox, per-root rollups, adapter health) is planned and optional.

**Decided (owner, 2026-12-23): no mandatory coordinator.** Orchestration can be delegated to a selected agent or done by the person, and Seyal forces no predefined multi-agent workflow. **Workflows and Team Packs** are the longer-term capability: user-defined teams of any agents and people, workflows (predefined, dynamic, ad hoc), bounded context packets, a usage ledger with budgets, independent review and portable packs. It is documentation first, built incrementally on reliable sessions, task awareness and lifecycle (this item), and is **not a prerequisite for the first public beta**; no Foundation or beta scope is added. Definition and requirements TW-001 to TW-029: [agent-teams.md](agent-teams.md). Staging: D1 below. An optional conversational orchestrator experience stays a later data or skill plugin over the same typed actions and adds no authority.

### A3. Compatibility baseline between window and service (proposed)

Issues: #485, #306, #305; F05 and F06 are closed and define the mechanism. A new issue is needed for the baseline itself.

Work:
1. Write down what is frozen, starting from [frozen-formats.md](frozen-formats.md): protocol major and negotiation, action names, parameters and result shapes, error codes, event kinds, screen-sync version, store schema versions, CLI commands and exit codes, environment variables given to panes, config keys.
2. A checked-in snapshot of the schema output, and a test that fails on any incompatible change without a deliberate version bump.
3. Every shipped client negotiates at connect: window, CLI, MCP bridge. (Window negotiation and a checked-in baseline are on `core/packs-compat`, not yet integrated; CLI and MCP bridge are not covered there.)
4. A cross-version test: the baseline window against the current service, and the current window against the baseline service.
5. A written rule for additive change, deprecation and removal, and for store upgrade and downgrade.

Acceptance:
- Renaming a parameter or removing a result field fails the snapshot test.
- The cross-version pair connects, or refuses with a typed message that tells the person what to do. No silent connect to an incompatible service.
- Upgrade then downgrade of the state directory is exercised; a newer store opens read-only in the older build.

Needs from the owner: decide whether the baseline blocks the first public beta or the first stable release (recommendation: record the baseline at the beta, enforce the cross-version test from the release after it).

### B1. Core and packs

Design: [core-packs.md](core-packs.md), slices M and P0 to P6 and its acceptance tests. **State:** on `core/packs` (unreleased) the framework, `packs.list`, the Review, Remote, Plugins, Automation and Browser packs and the reversible per-owner store split are built; Teamwork's task stack is on `core/packs-orch`. See the status table in core-packs.md. Starts after A; needs the A3 baseline first, and its baseline measurement (slice M) needs the wake-up measurement from B2, so B2's measurement work runs first. Owner approvals: the Settings design, and the store migration.

### B2. Measured performance: hidden panes and idle

Issues: #149, #156, #20, #390, #313.

Work: add hidden-pane, hidden-tab and occluded-window workloads to the harness; measure wake-ups and energy, which the harness reports as unsupported today; publish screens only for sessions a client follows; replace fixed timers with event-driven waits; move the idle budget tests into a gate that runs on every candidate.

Acceptance: a recorded table for 1, 16 and 64 busy sessions with none, one and all visible, showing service CPU, wake-ups per second and memory; an unwatched busy session costs measurably less than a watched one; idle wake-ups stated and budgeted. All on matched hardware with load recorded. **Live** on Apple Silicon; other hardware **not tested** until run.

### B3. Layout snapshots and opt-in automatic resume

Issues: #301, #302, #303, #300, #304, #171, #518.

Work: extend templates to capture folders and, when the person chooses, commands; add import; a setting for automatic agent resume, **off by default**, that resumes only programs with a verified resume form and shows what it restarted.

Acceptance: export on one machine, import on another, same arrangement and folders; with the setting off, behaviour is unchanged; with it on, only allow-listed programs restart, each is reported, typing first cancels it, and a failed resume leaves a plain shell. Live resume checked with both A2 kinds.

Note: this reverses an earlier deliberate "no automatic resume" decision, as an opt-in. Turning it on by default later is a default change and needs the owner.

### B6. Signed, opt-in updates for detection rules

Issues: ADR-0006; #265 is the data model it builds on. A new issue is needed for the signed channel.

Work: rule data signed with a key pinned in the build; off by default; fetched only when the person opts in; persisted; one-step rollback; rule updates can never change what a kind runs without the existing approval.

Acceptance: a tampered or wrongly signed update is refused; rollback restores the previous rules; with the setting off, no network request is made (checked by a network census test).

Ask first: this adds a network fetch and a signing key. It needs the A1 signing decision.

### B7. Usage and cost ledger

Design: [agent-teams.md](agent-teams.md) TW-009 to TW-012 (planned). Starts after the run ledger exists (A2b; designed only, built nowhere). It is also what organisations ask for (E).

Work: a per-machine ledger of usage per run, role, model and day, every figure labelled `reported`, `estimated` or `unknown` (an unknown is never summed into a complete-looking total); budgets at run, team and day with an explicit enforcement choice `warn`, `ask` or `stop`; no default budget values; a stop never kills work silently and leaves a recoverable state. Settings namespace `budget.*`.

Acceptance: fixtures with a replayed event, a cumulative snapshot and an unknown source give the expected labelled totals; each enforcement choice behaves as stated at its limit; usage that no agent reports is shown as not enforceable.

Ask first: any hosted or shared rollup (network and data); the ledger is per machine first.

### C1. Remote attach: many machines, one window, one agent list

Issues: #37, #43, #49, #38, #295, #299; design note `f21-remote-connectivity.md`.

Order: caller and device identity first; then attach over the person's own SSH with no listener; then read-only before input; then one agent list across hosts in the sidebar; then input and resize ownership.

Acceptance: two real hosts and one window, agents from both in one list, each labelled with its host; disconnect and reconnect without lost input or false output; revoking a host ends its access; the remote command census still shows no hidden remote activity. **Live** against real hosts, not a loopback stand-in.

Ask first: any network listener, and any runtime installed on a remote host.

### C2. Plugin install from a Git host, keeping approval

Issues: #307, #308, #422.

Work: fetch a repository at a pinned commit into the staging area, compute the digest, then the existing stage, approve and activate flow unchanged.

Acceptance: install by address and commit; the approval card shows the same permissions, hooks and commands as a local install; a moved tag or changed bytes needs approval again; nothing runs before approval.

Ask first: a network fetch from Core, and whether an unpinned branch is ever allowed (recommendation: no).

### C2b. Plugin kinds

Design: [plugin kinds](plugin-kinds.md); issues #635 (generic data packaging evaluation), #307 (installation/lifecycle), #172/#309 (declarative UI). Reconciled 2026-12-24 against `main` at `9ed42e9316b4e3bdcab2c8459dc911250976dc83`: the Plugins pack, command manifest schema, startup hooks, link resolver, bounded environment context, plugin lifecycle events and pane focus handling are in source following #612. Test definitions exist; not a release qualification. Dedicated workspace/tab/pane closure events, pinned Git installation and install-time builds are not built. Only `command` is accepted as a manifest kind; `data` and `status` are reserved. Native data contributions and agent profiles already exist and are reused, not rebuilt as plugins. A kind is not a grant. See the design for current limits and remaining qualification questions. C2/C2b remain post-beta; build steps are deferred evaluation, and no new Foundation or release gate is introduced.

### C3. Linux, then Windows

Issues: #33, #367, #213.

Linux acceptance: the window run on real GPU hardware, required CI on Linux, packaging and signature verification per #26. Windows starts only after Linux is supported and needs a console adapter and a local transport; it is a design task first.

### D1. Workflows and Team Packs (later)

Issues: #164, #170, #89. Design and requirements: [agent-teams.md](agent-teams.md). Longer-term, after the beta and after A2b and B7; not a beta prerequisite. Documentation first; no orchestration framework now.

- T1 reliable sessions, task awareness, lifecycle (A2b, #388, #134).
- T2 run ledger and task model (agent-runs, agent-orchestration).
- T3 team definition and workflows as local data, no sharing.
- T4 context packets: references and bounded excerpts, never transcripts.
- T5 usage ledger and budgets (B7); T6 export and import with redaction preview and approval.
- T7 optional overview views over the same typed state.

Acceptance: the shared scenario in agent-teams.md section 8 passes unchanged for four sample teams, with no team, role or vendor name in Rust.

### E. Adoption by organisations

An organisation that wants to allow Seyal on managed machines asks three things: can we restrict it centrally, what does it send and where, and what is the state of its security work. Today, from reading `main`:

| Question | Today |
|---|---|
| Central restriction | **Nothing on `main` or `core/packs`.** A first slice (restrict-only, root-owned file, `locked` refusal) is on `core/packs-policy`, not yet integrated. No managed-preferences support. Every restriction is a user setting the same user can change |
| What leaves the machine | No telemetry, no listener, and outbound requests only on request or opt-in. This is true in code. On `core/packs` a reviewed inventory, a generated `docs/network-and-data.md` and a source-scan check exist; customer pages are on `core/packs-custdocs`, not yet integrated; no live capture yet |
| Security status in one place | A private vulnerability-reporting policy and a customer security page exist. No single page states signing, review, data handling and known limits together |

Order: E2 and E3 are documentation of facts and belong with the first public beta (#158 is already a beta documentation gate). E1 follows the pack switch (B1 slice P1); its network and consent locks do not need packs and can come first.

#### E1. Administrator device policy

Issues: #173, #169; builds on #27.

A machine administrator restricts what Seyal may do on that machine. The person using it, and any agent running as that person, cannot lift the restriction.

Requirements:
1. **Where it lives.** A policy file in a system location writable only by an administrator, and on macOS the same content delivered as a managed preference by a configuration profile. Linux uses a system configuration path when Linux is supported.
2. **Restrict only.** A policy can lock a capability off. It can never turn something on or grant authority. With several sources, the strictest value wins. No flag, environment variable, user setting or user-level preference can point at another policy or weaken one.
3. **What it can lock**, as data so the list can grow: each pack off; remote attach and any network listener; the default agent grant; plugin installation and its allowed sources; the update check and the detection-rule fetch (or an allowed source for each); a minimum build for remote features; the authorized file roots.
4. **Tamper rules.** The file and its directory must be administrator-owned and not writable by others; symbolic links are refused. A policy that is present but invalid or wrongly owned locks every policy-controlled capability off.
5. **Forward compatible.** An unknown key is ignored with a warning, so a newer policy still applies to an older build. A known key with a wrong type makes the policy invalid.
6. **Visible.** A locked capability refuses with its own stable code, distinct from `disabled`, on every surface, naming the capability, the policy key and the organisation. Settings shows the row as managed and locked. A read-only `policy.status` action and CLI command report each capability as allowed or locked and each source as absent, valid or untrusted, need no administrator rights, and exit non-zero on an untrusted source so a fleet check can use it.
7. **When it applies.** Stated per key: which take effect at once and which at the next service start. A capability already running when it becomes locked is stopped through its normal shutdown path.

Why it matters beyond enterprise: an administrator-owned file is a boundary a same-user agent cannot cross. The consent mechanism cannot give that (see the pack design, section 3.2). On a managed machine, "an agent cannot turn Remote back on" becomes true without qualification.

Acceptance:
- Each lockable capability is refused from the window, the CLI, MCP and a pane agent, with the managed code and organisation name; it stays refused across restart and across a user config edit.
- A user-owned or symlinked policy file is treated as untrusted and locks everything policy-controlled; `policy.status` says why and exits non-zero.
- Two sources with different values give the stricter result.
- Removing the policy restores the person's own settings unchanged.
- A policy with an unknown key still applies its known keys.
- On macOS, delivery by a configuration profile is run **live** on a machine with a real profile installed; a user-level preference of the same name is ignored.

Ask first: the policy schema is a compatibility surface, so it is approved before the first release that reads it. No identity server, account or hosted service is part of this.

#### E2. Published network and data inventory

Issues: #158, #22, #153.

One customer page for a security reviewer:
- Every outbound request Seyal itself can make: destination, purpose, what triggers it, whether it is on by default, how to turn it off, and whether a policy can lock it. At the baseline that list is short: the release check (off by default), the `agent.manifest_load` URL fetch (runs `curl`, only on an approved request), and programs Seyal runs for the person on request (the system SSH client, the version-control and hosting tools, a locally installed browser for the Browser pack). The service opens no network listener.
- What is stored on disk, where, and for how long; what is never collected. No telemetry, no usage analytics, no crash reporting, no account.
- A plain statement that programs running inside a pane are not covered.
- Host names to allow, by name, for networks that filter egress.

The page is backed by a test, not maintained by hand alone: a census run of a default idle service and window records zero outbound connections, and each listed request has a test showing it is made only under its stated trigger. A new outbound request without a row on the page fails the census.

Acceptance: the census passes on the release candidate (**stand-in** network observation is acceptable; one **live** run with a packet capture on a clean machine before the page is published). The page states its tested level.

#### E3. One page for organisations evaluating Seyal

Issues: #158, #169, #153.

A status page for security, IT and procurement, each line marked done, in progress or planned, with its evidence level:
- signed and notarized builds and how to verify one (A1);
- how to report a vulnerability and the response times (exists);
- the network and data inventory (E2) and administrator policy (E1);
- the permission model and its stated limit: a same-user process is not contained;
- independent review status and what it covered;
- licence, supported versions and support window;
- restricted deployment: one build, with packs locked off by policy, instead of separate limited builds.

It makes no certification or compliance claim that has not been earned, and says what is not supported.

Acceptance: every line links to its evidence; a reviewer outside the project can answer "what does it send, what can we lock, how do we verify the binary" from this page alone.

### L. Keep and prove the lead

| Lead | Proof still missing | Issues |
|---|---|---|
| Native Mac app | A real screen-reader run; menu checks on current macOS; input and press-and-hold | #32, #381, #481, #148 |
| Work review | One real repository, one real agent, a person's decision bound to the exact tree, shown end to end | #319, #317, #289 |
| Permissions | The cross-user test; resolving where approval authority lives, from the separate security review | #27, #91 |
| Agent coordination | The live mixed journey in A2 | #89, #134 |
| Agent browser on macOS | Headed and headless runs on macOS and one live model session | #325, #326 |

Until a proof exists, public copy describes the capability and its tested level, and does not call it a lead.

## 5. What the owner's list did not cover

1. **Security findings gate "public" as much as signing does.** A separate December 2026 security and engineering review owns that roadmap. Its most urgent items (an agent answering another agent's permission prompt, the age of the terminal engine pin, saves acknowledged but not written on a full disk) should be dispositioned before a public beta. This roadmap does not duplicate them; the owner should decide which of them block the beta.
2. **Release gating.** A release today needs no passing CI, hosted CI runs unit tests only (#371), and the required macOS runner is often unavailable (#383). A1 depends on fixing the first.
3. **Caller and device identity** is a precondition for C1 and for any cloud feature. It is unbuilt.
4. **Crash survival.** A service crash ends every running program. "Persistent workspace" is the promise; decide whether a small terminal-holder process is in scope and when.
5. **Truthful public claims.** The install and release-status pages, the conformance matrix and the lead table must agree with evidence at every release (#22, #153, #158, #369). Two internal documents currently disagree about what gates a merge.
6. **Network inventory.** The only fetch found is `agent.manifest_load` running `curl`, on an approved request; no detection-rule fetch happens automatically. The list of every outbound request and its check are built on `core/packs`; B6 and C2 must add a row before they add a fetch (item E2).
7. **Switching cost.** Config, key and font import and a compatibility shim are tracked (#311, #310) and unscheduled; they affect adoption more than most features here.
8. **Reaching the person.** No notification when an agent needs you and the window is closed (#536, #537).
9. **Support window.** A private vulnerability-reporting policy exists. A public build also needs a stated support window per release (part of E3).
10. **Scope of the first beta.** Apple Silicon only; say so, and say that Intel Macs are not tested.
11. **Date risk.** The first-beta target is 2027-01-01 and is recorded as no-go while signing is blocked. If enrollment is not complete, the date needs an explicit decision.
12. **Central restriction for managed machines.** Only a first slice on `core/packs-policy`, not yet integrated; organisations cannot adopt a tool they cannot restrict (item E1).
13. **Evidence labels.** Adopt live, stand-in and not tested as fixed words in status, release notes and the website.

## 6. Needs from the owner, in one place

| Need | For | Blocks |
|---|---|---|
| Apple Developer enrollment status; signing and notarization secrets placed by the owner | A1 | Public build |
| Signed-in Claude Code and Codex on a test profile; a spending limit | A2 | Live matrix |
| Baseline timing: beta or stable | A3 | Baseline scope |
| Which security-review items block the beta | Section 5.1 | Beta go or no-go |
| Answers to the open decisions in the pack design | B1 | Pack slices P1 and P4 |
| Approval of the store migration | B1 | Slice P4 |
| Whether crash survival is in scope before stable | Section 5.4 | Sequencing of B and C |
| A second release signer | A1, B6 | Signed rule updates |
| Access to a Linux machine with a GPU, later a Windows machine | C3 | Platform work |
| A Mac where a configuration profile can be installed for testing | E1 | Live policy test |
| Confirm that a policy may only restrict, never enable | E1 | Policy schema |
| Whether E2 and E3 gate the first public beta | E2, E3 | Beta documentation scope |

## 7. First unblocked work

- **A3 step 1 and 2** (write the frozen list, add the schema snapshot test) need nothing from the owner and touch no behaviour.
- **A2 step 1** (the shared scenario matrix on stand-ins) continues pull requests #208 and #415 and needs no account.
- **A1** is blocked on enrollment. Its negative tests with stand-in identities are not.
- **B1 slice P0** is unblocked technically but waits for the beta freeze to end.
- **E2** (the inventory page and its census test) needs nothing from the owner.

## 8. Rules for later sessions

- One issue, one outcome, one focused pull request; reuse existing issues before opening one.
- Never name a competing or reference product in a tracked file, commit, issue or pull request.
- Batch ready work into fewer pull requests while the macOS runner is scarce.
- Open pull requests; do not merge without the owner.
- **Breaking-change avoidance.** No format listed in [frozen-formats.md](frozen-formats.md) ships without a version and an unknown-field policy. Any change to a listed format needs a design note. The A3 baseline starts from that registry.
- Update this file when a priority is finished, blocked or reordered, with the date and the evidence level.
