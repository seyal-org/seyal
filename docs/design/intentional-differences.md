# Intentional differences — choices Seyal makes on purpose

**Status:** record for owner review. It documents decisions; it implements nothing. **Baseline:** `main` at `1603c5005`, plus the unreleased integration branch `core/packs` at `8d4285b0c`, read on 2026-12-23. Every "today" line says where it holds: **on main**; **on `core/packs`** (unreleased integration branch, not in a release); **on a named `core/packs-*` branch, not yet integrated**; or **designed only**. **Nothing here was run live or with a stand-in for this document.** Where a line cites earlier evidence, it says which kind.

## How to read this

Each section names a place where Seyal deliberately does something other than the common approach, so the reason survives and the choice is not reversed by accident. "Common approach" is a generic one-sentence description, never a comparison to a named product. "Seyal today" is verified against the repository. "Seyal tomorrow" is **planned** and cites its roadmap item or issue; planned means not built. Evidence levels are fixed words: **live** (real program, account or hardware), **stand-in** (fixture or substitute), **not tested**. A decision is **decided** when the owner has said so, and **proposed** when it is the recommendation of a design note. Changing one follows the rule in the last section. Companions: [leadership roadmap](leadership-roadmap.md), [core and packs](core-packs.md), [agent teams](agent-teams.md), [frozen formats](frozen-formats.md).

## Summary

| Id | Topic | Seyal's choice, in eight words | Status | Evidence today |
|---|---|---|---|---|
| D-01 | Agents recognised | Claim only agents with a recorded conformance row | decided | stand-in; live not tested |
| D-02 | Remote machines | Over your own ssh; no listener; nothing hidden | decided (direction); build planned | stand-in (fake ssh), one live loopback ssh test |
| D-03 | After a restart | Layout returns; programs run again only by choice | decided | stand-in |
| D-04 | Orchestration | No mandatory coordinator; person or any agent | decided | stand-in; mostly designed only |
| D-05 | Agent state honesty | Unknown preferred to a wrong guess | decided | stand-in |
| D-06 | Permissions | Exact-parameter single-use approvals; limits stated | decided | stand-in; cross-user test not run |
| D-07 | Packs | All on; only a person switches them | decided | not built |
| D-08 | Administrator policy | Restrict only; strictest source wins | proposed | not built |
| D-09 | Network and telemetry | None by default; every request listed and tested | decided; page and test planned | code read; test partial |
| D-10 | Plugins | Three tiers; approval; hash pin; no sandbox claim | decided | stand-in |
| D-11 | Updates and signing | Notify-only updates; signed releases planned | decided; signing planned | not built |
| D-12 | Compatibility | Frozen baseline, additive change, negotiated versions | proposed | partial |
| D-13 | Usage and cost | Labelled reported, estimated or unknown; budgets | proposed | not built |
| D-14 | Settings | One human option per concern; detail in TOML | decided | code read |
| D-15 | Claims | Say only what was tested, with its level | decided | docs |
| D-16 | Review | Evidence-bound; reviewer is not the producer | decided; partly built | stand-in |
| D-17 | Credentials | Seyal keeps no key store | decided | partly unverified (see D-17) |
| D-18 | Browser for agents | macOS claimed only after live runs | decided | Linux headless only |
| D-19 | Saved layouts and sharing | Exports carry no credentials, paths or transcripts | proposed | not built |

## D-01. Agents recognised

- **Common approach.** Claim support by listing the names of agents a tool can launch.
- **Seyal today (verified).** **On main:** nine built-in kinds hard-coded in `crates/seyal-core/src/agents/manifest.rs`; Claude Code and Codex have specific screen rules, hooks, a resume form and MCP registration; six more (`gemini`, `opencode`, `amp`, `pi`, `droid`, `copilot`) are launch-only. **On `core/packs` (unreleased):** the kinds are data. `Manifest::builtin()` loads one embedded TOML profile per kind (`agents/profiles/*.toml`, `agents/profile.rs`; a user directory overrides), and `agents/identify.rs` is the single place that decides which kind a process is (executable name, plus the script or package for an interpreter or launcher; two matches or none is "unknown"). The six launch-only kinds are still 14-line profiles with `hide_presets = true`, so they gain no resume form or kind rules from this. A `generic` kind carries shared screen rules. Discovery never confirms an agent from a process name alone (`agents/discover.rs` header: the screen must also match `identify` text; a wrapper's inside is "unknown, not guessed"). Real-agent runs: not tested live ([status](../status.md), real agent sessions line).
- **Seyal tomorrow (planned).** Agent kinds become data profiles ([agent-profiles.md](agent-profiles.md), ADR-0006); the first slice is in flight on branch `core/packs-profiles` and is not merged. Recognition follows an evidence order: process facts, structured protocol, the agent's own report or hooks, and screen text last, labelled inferred. Unknown is preferred to a wrong guess (owner decision, 2026-12-19). The number of agents claimed equals the number with a recorded conformance row, never a count of names (roadmap A2, "Agent integration kit"). The target is as many agents as can be honestly qualified; each is added as a data file plus recorded fixtures.
- **Why we chose this.** A name on a list tells a person nothing about whether prompts, approvals, resume or results work. A wrong "idle" or "done" sends work into a busy or blocked agent.
- **What it costs us.** A smaller headline number than tools that claim by name, and each agent takes longer to add.
- **When we would revisit.** If recorded fixtures prove cheap enough that qualification keeps pace with demand, the target moves up. The rule "no row, no claim" is not revisited.
- **Status and who decided.** Decided: owner, 2026-12-19 (unknown over guess) and 2026-12-23 (claims).
- **How it is verified.** The conformance matrix has one row per kind and version and one column per capability, each cell live, stand-in, not tested or unsupported (roadmap A2). A kind with no row is shown unqualified, and a test that counts supported kinds equals the row count.

## D-02. Remote machines

- **Common approach.** Install an agent on every remote host and expose a network service that a client connects to.
- **Seyal today (verified; on main, and on `core/packs` with the Remote pack switchable).** SSH panes, saved hosts, port forwards, resumable copy, port discovery, and command-line access to a remote Seyal runtime if one is installed: `crates/seyal-core/src/remote/` (`hosts.rs`, `ssh.rs`, `forwards.rs`, `copy.rs`, `ports.rs`, `host_calls.rs`). There is no full remote attach. Core can list the agents of a saved host through the bridge (`agent.list` with `host_id` and `forward_id`, exercised in `crates/seyal-core/tests/agent_hosts.rs` against a fake `ssh` and a real daemon on a forwarded socket: stand-in). The window never asks: its calls use `agent.list` with `{}` (`crates/seyal-term/src/backend.rs`, `app/palette_input.rs`), so the sidebar shows local agents only. The service accepts only a local socket and its own uid (`docs/security.md`, trust classes); the only TCP binds in core are loopback checks for forwards (`remote/forwards.rs`, `remote/modes.rs`). Live: one real loopback sshd test exists (`crates/seyal-core/tests/live_ssh.rs`, per [status](../status.md)); real remote hosts were not tested.
- **Seyal tomorrow (planned; roadmap C1; issues #37, #38, #43, #49).** Attach over the person's own ssh with no listener of ours. Caller and device identity first; read-only before input; one window with several machines and one agent list labelled by host. No Seyal runtime is needed for ordinary SSH panes. A remote agent list needs a remote runtime and says so. Principles: no hidden remote activity (a documented guarantee and an enforcement test, issue #446); nothing is installed or run on a remote machine without the person seeing the command first; no key store (D-17); a network listener or hosted relay needs explicit owner approval and defaults off.
- **Why we chose this.** Organisations audit remote logins. Riding the person's own ssh keeps their audit trail, their keys and their network policy in charge, and gives us no new open port to defend.
- **What it costs us.** A slower route to a one-window multi-machine view, and remote agents need our runtime on the host.
- **When we would revisit.** If ssh-based attach cannot meet reconnect and latency targets on real hosts, a listener is proposed to the owner with its threat model; it never ships on by default.
- **Status and who decided.** Direction decided (owner, roadmap section 2: listeners and telemetry need the owner). Build planned.
- **How it is verified.** Two real hosts and one window, agents from both labelled by host (**live**); the remote-command census shows no hidden activity; a port scan of an idle service shows no listener.

## D-03. After a restart

- **Common approach.** Reopen the session and quietly run the programs that were running before.
- **Seyal today (verified).** `core.restore` defaults to `on`: "Recreate the saved layout with new shells" (`crates/seyal-core/src/settings/defs.rs` ~840). Each pane's folder returns with a new shell; old programs are never silently re-run (`persistence/restore.rs`; [core-state](../core-state.md); [quit-and-background](quit-and-background.md) lines 59 to 75). `core.restore_card` defaults to true and asks once per resumable program. Only an explicit `resume.run` with `confirm: true` starts one (`restore.rs` spec, "needs confirm:true"). Resume forms exist for Claude Code and Codex only (`manifest.rs`, `resume:`); live resume is not verified.
- **Seyal tomorrow (planned; roadmap B3; issues #301, #302, #303, #171).** An opt-in setting for automatic agent resume, off by default, resuming only programs with a verified resume form, reporting each one restarted, cancelled by typing first; a failed resume leaves a plain shell. Layout templates capture folders and optionally commands and can be imported; named layout snapshots. Today templates are arrangement only, with no import (`layout.template.*` in `action_catalogue.toml`; roadmap section 3).
- **Why we chose this.** Seyal defaults to caution and offers ease by choice: nothing runs again unless the person asked for it. A restored command can be destructive or expensive and the person may not remember it.
- **What it costs us.** One extra confirmation by default.
- **When we would revisit.** After the opt-in has live evidence with both full-support agents. Turning it on by default is a default change and needs the owner.
- **Status and who decided.** Decided: an earlier deliberate decision (quit-and-background), kept as the default; the opt-in reverses nothing by default (roadmap B3 note).
- **How it is verified.** With the setting off, behaviour is unchanged. With it on, only allow-listed programs restart, each is reported, typing first cancels, a failed resume leaves a plain shell; live resume checked with both agents.

## D-04. Orchestration without a mandatory coordinator

- **Common approach.** A fixed built-in lead agent plans and dispatches to others in a predefined pattern.
- **Seyal today (verified).** **On main:** delegation, handover, mail, fan-out, older tasks and waits, stand-in tested ([roadmap A2b](leadership-roadmap.md)). **On `core/packs-orch`, not yet integrated into `core/packs`:** the newer task model (`agent.task` and related) with the packs framework merged in, stand-in tested only. **Designed only:** teams ([agent-teams.md](agent-teams.md)).
- **Seyal tomorrow (planned; roadmap A2b "Orchestration front end", D1; TW-001 to TW-029).** Any profiled agent, a person or an MCP client may orchestrate (ADR-0007); Core is the deterministic coordinator, not another model. Workflows and Team Packs are user-defined data: teams of any agents and people, predefined, dynamic or ad hoc workflows, bounded context packets. Not a beta prerequisite.
- **Why we chose this.** A forced pattern fits some work and breaks the rest, and a mandatory lead is one more model whose mistakes everything inherits.
- **What it costs us.** More to explain, and less automatic behaviour out of the box.
- **When we would revisit.** Never as a mandatory lead; an optional conversational orchestrator may arrive as a data or skill plugin adding no authority.
- **Status and who decided.** Decided: owner, restated 2026-12-23.
- **How it is verified.** The shared scenario in agent-teams.md section 8 passes unchanged for four sample teams with no team, role or vendor name in Rust (grep test, P13).

## D-05. Agent state honesty and evidence

- **Common approach.** Read the screen and show the best guess as fact.
- **Seyal today (verified).** Discovery requires screen text to confirm a process (`agents/discover.rs`); hooks are trusted for state per agent and version only, and state stays screen-detected where hooks do not cover a case ([agent-profiles.md](agent-profiles.md) line 9). A working agent read as idle once (#134, roadmap A2b). Results come back as plain JSON a client must check (`docs/security.md`, "Results are plain JSON").
- **Seyal tomorrow (planned; A2b).** Evidence-ordered state with each value carrying its source label; "unknown" preferred to a guess; a result bound to its task and accepted once; agent output and results treated as untrusted data.
- **Why we chose this.** A false idle or false blocked costs a person's trust and can lose work.
- **What it costs us.** More "unknown" shown, and visible gaps in agents we cannot yet verify.
- **When we would revisit.** When measured false-idle and false-blocked rates over a fixed set of real sessions justify a looser rule.
- **Status and who decided.** Decided: owner, 2026-12-19.
- **How it is verified.** Rates measured over a fixed number of real sessions, count stated (roadmap A2 acceptance); a fixture for every observed failure.

## D-06. Permissions

- **Common approach.** One broad grant, or a prompt that approves a command by name.
- **Seyal today (verified).** One registry and one gate: scopes, targets, and approvals bound to the caller, token or connection, action, exact parameters, an expiry and a single use spent under one lock (`docs/security.md`, "Approvals"). Authority-effect and approval actions are never delegable. Consent keys change only on a person's answer (`crates/seyal-core/src/settings.rs` `CONSENT_KEYS`). The limit is stated: a same-user process is not contained; `os_isolated_callers` is `unsupported`; the cross-user test (`tests/cross_uid.rs`) was not run. Evidence: stand-in tests (`tests/authz.rs`, `approvals.rs`).
- **Seyal tomorrow (planned; [consent-hardening](consent-hardening.md); agent-teams P9, TW-013).** No member approves its own work (refused in test); approvals bind to an exact tree; no input to a pane awaiting approval; a separate approval route for agents (roadmap A2b).
- **Why we chose this.** An approval that does not name exactly what it allows can be reused for something else.
- **What it costs us.** More prompts, and a security boundary weaker than an operating-system one, which we say plainly instead of implying.
- **When we would revisit.** When approval authority moves out of reach of a same-user process (roadmap L, "Permissions").
- **Status and who decided.** Decided; the approval-authority location is an open security-review item (roadmap section 5.1).
- **How it is verified.** Tests replaying an approval with changed parameters, a second use and another caller all refuse; cross-user test run on a machine with a second user (**not tested** yet).

## D-07. Packs

- **Common approach.** Hide features from the interface and ship separate editions.
- **Seyal today (verified).** **On main:** no packs; one service starts everything. **On `core/packs` (unreleased):** the pack framework (`crates/seyal-core/src/packs/`: one `PACKS` table of six ids, an owner table, a gate, `packs.<id>` settings, `packs.list`). Review, Remote, Plugins, Automation and Browser actions are owned by their packs and refuse with `disabled` when off. Teamwork is registered and owns the delegation and mail actions in the owner table; the Teamwork task stack is on `core/packs-orch` only ([core-packs.md](core-packs.md)).
- **Seyal tomorrow (planned; roadmap B1).** Six packs (Review, Remote, Plugins, Teamwork, Automation, Browser), all on by default. Switching on or off needs a person, through the consent mechanism. An off pack refuses with a stable code on every surface (window, CLI, MCP, agents). Hiding from the UI never disables: a removed command still works from CLI, MCP and agents. Stored data is kept when a pack is off.
- **Why we chose this.** One build to qualify, and an agent cannot quietly disable the check on its own work.
- **What it costs us.** Switching alone shrinks nothing for a default install; the saving depends on idle packs holding no thread, which is expected and not measured (core-packs section 1).
- **When we would revisit.** If the baseline measurement in slice M shows no justifying saving, fall back to deferred loading without packs.
- **Status and who decided.** Decided: owner (roadmap section 1, items 1, 2, 7; core-packs section 9 row 1).
- **How it is verified.** Every action has exactly one pack owner (startup check); an off pack refuses with its code from each surface; a caller without approval authority cannot switch one.

## D-08. Administrator policy

- **Common approach.** Per-user settings the same user can change.
- **Seyal today (verified).** **On main and `core/packs`:** nothing. **On `core/packs-policy`, not yet integrated:** a first slice. Restrict-only locks read once at start from a root-owned file (`/Library/Application Support/Seyal/policy.json` on macOS, `/etc/seyal/policy.json` elsewhere), `policy.status`, and a distinct `locked` refusal ([device-policy.md](device-policy.md) on that branch). The schema still needs owner approval.
- **Seyal tomorrow (planned; roadmap E1; issues #173, #169).** A policy file administrator-owned, on macOS also delivered as a managed preference. It restricts only and never grants; the strictest source wins; no flag or setting can point at another policy. A present but invalid or wrongly owned policy locks everything policy-controlled off. A locked capability refuses with its own stable code, distinct from `disabled`.
- **Why we chose this.** An administrator-owned file is a boundary a same-user agent cannot cross, which the consent mechanism cannot give.
- **What it costs us.** The policy schema becomes a compatibility surface to freeze.
- **When we would revisit.** Before the first release that reads the policy.
- **Status and who decided.** Proposed; the owner must confirm restrict-only (roadmap section 6).
- **How it is verified.** Each lockable capability is refused from every surface across restart and user config edit; a symlinked or user-owned file locks everything and `policy.status` exits non-zero; **live** run on a Mac with a real configuration profile.

## D-09. Network and telemetry

- **Common approach.** Collect usage analytics and crash reports by default and check for updates in the background.
- **Seyal today (verified).** No telemetry, analytics or background network calls (`docs/security.md`, Privacy SEC-006). No network listener (D-02). The update check is off: `update.auto_check` defaults to false, one request, no identifier sent (`settings/defs.rs` ~606); the settings that let Seyal contact a host are consent keys (`settings.rs` comment on `CONSENT_KEYS`). No automatic detection-rule fetch exists. The only fetch found is `agent.manifest_load {url, sha256}`, which runs `curl` on an approved request (https or loopback http, 15 s limit, 256 KiB cap; `agents/ops.rs` ~540). Programs Seyal runs on request shell out (system ssh, `git`, hosting tools, a local browser). **On `core/packs` (unreleased):** a reviewed inventory (`docs/network-inventory.toml`), a generated page (`docs/network-and-data.md`) and a check (`scripts/check-network-inventory.py`, run by `make check`) that fails when code gains a request or program not listed; it is a source scan, and no live packet capture has been run. **On main:** no inventory; the test is partial.
- **Seyal tomorrow (planned; roadmap E2; issues #158, #22, #153).** The inventory reaches `main` with the integration; customer-facing pages are on `core/packs-custdocs`, not yet integrated; a live capture of an idle install remains to do.
- **Why we chose this.** A reviewer can answer "what does it send" from one page, backed by a test.
- **What it costs us.** No usage data to guide product decisions; no automatic crash reports.
- **When we would revisit.** Telemetry or any listener needs the owner (roadmap section 2) and would default off.
- **Status and who decided.** Decided; inventory built on `core/packs`, live capture planned.
- **How it is verified.** The census of an idle service and window records zero outbound connections; each listed request is made only under its trigger; one **live** packet capture on a clean machine.

## D-10. Plugins

- **Common approach.** Install anything from an unreviewed index with one command and run it with the user's rights.
- **Seyal today (verified).** Install takes a local folder or a hash-pinned local index (`crates/seyal-core/src/plugins.rs`, `plugins/directory.rs` `tree_digest`, `plugins/market.rs`). Activation needs an approved request showing every hook, action and migration (`plugins.rs` `approval_detail`, ~297 and ~424); the program starts from the copy that was hashed, and any changed byte needs approval again (roadmap section 3). Plugin actions carry read, input or control scope, never approve, and are neither approvable nor schedulable (`plugins.rs` ~36; `docs/security.md`). No sandbox: plugin processes run with the user's privileges. These hold **on main and `core/packs`**; on `core/packs` the Plugins pack is switchable and `docs/design/plugin-kinds.md` is present. Further plugin gaps (manifest schema, startup hooks, link handlers) are in progress on `core/packs-plugin-gaps` and not claimed here.
- **Seyal tomorrow (planned; roadmap C2, C2b; issues #307, #308, #422).** Three tiers: data plugins (no code runs), command plugins (run as the user, same approval card with exact commands), declarative status UI (needs owner design approval). Git install at a pinned commit only, no unpinned branches, same card. No unreviewed index; a marketplace, if ever, is a reviewed index. No sandbox claim for command plugins.
- **Why we chose this.** What a person approves must be what runs; data plugins add capability with nothing to trust.
- **What it costs us.** Slower growth than an open index, and approval friction.
- **When we would revisit.** A sandbox claim only after a real containment exists and is tested; an unpinned source is not planned.
- **Status and who decided.** Decided (owner, plugin-kind decision input, 2026-12-23); build planned.
- **How it is verified.** A moved tag or changed byte re-prompts; nothing runs before approval; the card for a Git install matches a local install.

## D-11. Updates and signing

- **Common approach.** Silent automatic updates.
- **Seyal today (verified).** The update check only notifies, and is off by default (D-09). The bundle is ad-hoc signed; no Developer ID, notarization or stapling; a manifest-signing script exists and nothing calls it (roadmap section 3 row 1). Rule data loads from a path, inline or a hash-pinned URL, in memory only, with no signature or feed.
- **Seyal tomorrow (planned; roadmap A1, B6).** Signed, notarized releases; the update signer pinned in the build; detection-rule updates signed with a pinned key, opt-in, off by default, with one-step rollback and approval still required to change what a kind runs.
- **Why we chose this.** A person decides when software changes; a verifiable signer replaces a file named by the caller.
- **What it costs us.** Slower rollout of fixes.
- **When we would revisit.** Automatic installs are not planned; a managed-fleet need goes through D-08.
- **Status and who decided.** Decided; signing blocked on the owner's enrollment (roadmap section 6).
- **How it is verified.** `spctl` and `stapler validate` pass on a downloaded artifact (**live**); tampered or wrongly signed updates are refused; no request is made with the setting off.

## D-12. Compatibility

- **Common approach.** Change formats freely and rely on users updating everything together.
- **Seyal today (verified).** **On main and `core/packs`:** version constants, negotiation and typed errors exist, but the window, CLI and MCP bridge do not negotiate; only the remote-host bridge does. A snapshot guards action names and policy attributes (`tests/fixtures/policy-snapshot.json`, `POLICY_REVISION`); nothing guards parameter or result shapes. **On `core/packs-compat`, not yet integrated:** a frozen client-surface baseline (`tests/compat_baseline.rs`, `fixtures/compat-baseline.json`) with older/newer store tests, and the window negotiates `core.hello` on connect and refuses an incompatible service with a typed message (`seyal-term/src/backend.rs`). The CLI and MCP bridge are not checked on that branch.
- **Seyal tomorrow (planned; roadmap A3; issues #485, #306, #305).** A frozen baseline listed in [frozen-formats.md](frozen-formats.md); additive change only without a version bump; every client negotiates at connect; a cross-version test pair; written upgrade and downgrade rules.
- **Why we chose this.** The window and service ship separately and users keep old state directories.
- **What it costs us.** Slower format changes and a test burden.
- **When we would revisit.** Whether the baseline gates beta or the first stable release is the owner's call.
- **Status and who decided.** Proposed.
- **How it is verified.** Renaming a parameter fails the snapshot test; the old window against the new service connects or refuses with a typed message; upgrade then downgrade of the state directory.

## D-13. Usage and cost

- **Common approach.** Show one total and treat missing data as zero.
- **Seyal today (verified).** **Designed only** ([agent-teams.md](agent-teams.md) TW-009 to TW-012); a usage ledger is in progress and not claimed here.
- **Seyal tomorrow (planned; roadmap B7).** A per-machine ledger by run, role, model and day; each figure labelled `reported`, `estimated` or `unknown`; an unknown is never summed into a complete-looking total. Budgets warn, ask or stop, with no default values; a stop leaves a recoverable state. Settings under `budget.*`. Usage no agent reports is shown as not enforceable.
- **Why we chose this.** A total that hides gaps is a wrong total.
- **What it costs us.** Honest "unknown" cells that look incomplete.
- **When we would revisit.** A hosted or shared rollup needs the owner (network and data).
- **Status and who decided.** Proposed.
- **How it is verified.** Fixtures with a replayed event, a cumulative snapshot and an unknown source give the expected labelled totals.

## D-14. Settings

- **Common approach.** A large preferences window that mirrors every config key.
- **Seyal today (verified).** Every key is a typed `Def` with key, kind, default and a plain-language description (`crates/seyal-core/src/settings.rs` line 26; `settings/defs.rs`), so an agent can read what a key means. Detail lives in TOML ([config.md](../config.md)).
- **Seyal tomorrow (planned; core-packs section 3.2).** One human option per concern in Settings (one per pack); granular control stays in TOML.
- **Why we chose this.** People see a short list; agents and power users reach everything.
- **What it costs us.** Some options exist only in a file.
- **When we would revisit.** If a TOML-only key proves common in support requests, it gets a human option.
- **Status and who decided.** Decided: owner principle, 2026-12-19. Whether every key has a good description is a review item, not verified here.
- **How it is verified.** A test that every key has a non-empty description and a documented default.

## D-15. Claims

- **Common approach.** Publish feature counts and speed claims from the author's machine.
- **Seyal today (verified).** [status](../status.md) separates shipped from verified and states open gaps (macOS arm64 supported and run; Linux core tests in a container with no window or GPU run; Windows unsupported; real agents not exercised live). Performance targets are measured against a baseline ([performance](../performance.md)). Public copy describes a capability and its tested level until proof exists (roadmap L).
- **Seyal tomorrow (planned; roadmap section 5, item 13).** Live, stand-in and not tested adopted as fixed words in status, release notes and the website. Linux then Windows after macOS. Performance claims only from matched hardware with load recorded.
- **Why we chose this.** Claims people cannot reproduce cost trust.
- **What it costs us.** Fewer headlines at launch.
- **When we would revisit.** Never loosened for marketing.
- **Status and who decided.** Decided: owner (roadmap section 1, items 5 and 8).
- **How it is verified.** Every line in the install and release pages, the conformance matrix and the lead table links to its evidence at each release.

## D-16. Review and verification

- **Common approach.** The agent that wrote the change says it is done.
- **Seyal today (verified).** A policy can require an approved review of the current tree: otherwise `review_required` with "policy needs an approved review of the current tree (review.decide)" (`crates/seyal-core/src/work_review.rs` ~60). Baselines, checkpoints and Core-computed risk exist with hermetic tests; no real repository or real agent run (roadmap section 3). That the reviewer differs from the producer is **not verified in code**: no such check was found.
- **Seyal tomorrow (planned; TW-013, P9).** The reviewer is a different member, in a fresh session, and may be required to be a different model; self-review is refused; human approval is bound to the exact tree.
- **Why we chose this.** Self-review is not independent.
- **What it costs us.** Extra sessions and spend.
- **When we would revisit.** Whether a different model is required is a pack setting, not a global rule.
- **Status and who decided.** Decided; partly built.
- **How it is verified.** A self-review assignment is refused (test); an approval of a changed tree is refused; one **live** run on a real repository.

## D-17. Credentials

- **Common approach.** Keep a built-in vault for keys and tokens.
- **Seyal today (verified in code, on main and `core/packs`).** Seyal never asks the owner to paste a credential (roadmap section 2). The `secret.*` actions (`crates/seyal-core/src/security/secure.rs`) store **references only**: `secret.set` takes `{name, source, allow}` where source is a keychain item (service and account), an environment variable name, or an owner-only file path; `secret.list` returns names, kinds and allowed executables, never values. `secret.job` resolves a reference at the moment a job starts (for a keychain item, by running the system `security find-generic-password`), passes it to the job as environment, and only to executables the secret's grant names; values are not logged. So Seyal keeps no value of its own, and the file source reads a file the owner already holds. Limits: a resolved value lives in memory and the job's environment while the job runs; the claim about events, receipts and exports rests on `docs/security.md` and has no planted-secret test run for this document.
- **Seyal tomorrow (planned; issues #410, #446, #455).** Custody stays with ssh-agent, the keychain and kubeconfig; Seyal holds no key store.
- **Why we chose this.** A store of keys is a target; existing custody is already audited.
- **What it costs us.** Some conveniences a vault would give.
- **When we would revisit.** Only with an owner-approved design.
- **Status and who decided.** Decided as direction. Public wording: "Seyal stores references to secrets (keychain item, environment variable, file path), not secret values."
- **How it is verified.** A test that planted credentials are absent from the state directory, exports and logs.

## D-18. Browser for agents

- **Common approach.** Claim browser control on every platform.
- **Seyal today (verified).** Core drives a system Chromium-family browser over the debugging pipe; verified headless on Linux; headed, macOS and a live model session are not verified ([status](../status.md) agent browser line; [agent-browser.md](agent-browser.md)).
- **Seyal tomorrow (planned; roadmap L; issues #325, #326).** A macOS claim only after headed and headless runs on macOS and one live model session.
- **Why we chose this.** The engine is not macOS-specific, and that is not proof.
- **What it costs us.** The feature is described as unproven on the primary platform.
- **When we would revisit.** When the live runs are recorded.
- **Status and who decided.** Decided: roadmap rule "describe the capability and its tested level".
- **How it is verified.** Recorded macOS runs with the evidence label.

## D-19. Saved layouts and sharing

- **Common approach.** Export a configuration verbatim, including whatever it holds.
- **Seyal today (verified).** Named layout templates have save, load, delete, cycle (`action_catalogue.toml`); export exists and import does not (roadmap section 3). Templates are arrangement only.
- **Seyal tomorrow (planned; TW-022, TW-023; roadmap B3, D1 T6).** Templates and team packs carry no credentials, tokens, absolute paths, session ids or transcripts. A redaction preview is shown before export; prose is flagged and redaction says it is best-effort. Import parses in quarantine and installs, starts and changes nothing until a person approves.
- **Why we chose this.** A shared file travels beyond its author's machine.
- **What it costs us.** Imports need a review step.
- **When we would revisit.** The excluded list can grow; it does not shrink.
- **Status and who decided.** Proposed.
- **How it is verified.** Planted secrets and a home path are absent from an export; import leaves processes, settings and grants unchanged.

## Customer-facing plan (planned, not written)

The choices above will be stated on the website without comparisons. Planned page: `website/src/content/docs/start/choices-and-limits.md` ("Choices and limits"), with a second page, `reference/network-and-data.md`, from E2 once its census passes. Neither page exists yet. Each must say, in plain words and with its evidence level:

- **Agents:** which agents are fully supported, which launch only, how an agent is added, and that support means a recorded test (D-01, D-05).
- **Remote:** what works today, that Seyal uses the person's own ssh and opens no listener, what is not there yet (D-02).
- **After a restart:** what returns, that nothing runs again unless chosen, and where the opt-in is once it exists (D-03).
- **Permissions and plugins:** what an approval covers, the same-user limit, that plugins run with the user's rights and are not sandboxed (D-06, D-10).
- **Network, updates and credentials:** the full list of requests, off-by-default checks, no telemetry, no key store (D-09, D-11, D-17).
- **Limits:** platforms tested, the browser's tested level, what is planned (D-15, D-18).

## Decisions still open for the owner

| Question | Recommendation |
|---|---|
| Does the compatibility baseline gate the beta or the first stable release? (D-12) | Record it at beta; enforce the cross-version test from the release after |
| Confirm that an administrator policy may only restrict (D-08) | Yes |
| May the page say "no stored secrets"? Code check done: references only, values resolved at use (D-17) | Yes, worded as references, not values |
| Which security-review items block the beta (roadmap 5.1) | Decide before the beta date; agent-answering-agent prompts first |
| Do E2 and E3 (network page, organisation page) gate the beta? (D-09) | Yes for E2 |
| Should the reviewer-differs rule be enforced in Core before teams exist? (D-16) | Yes, on `review.decide`, since it is cheap and testable |
| Default for automatic resume once it has live evidence (D-03) | Keep off; revisit with evidence |
| Require a different model for review by default? (D-16) | No; a pack setting |
| Should `agents.mode` become person-only? (core-packs section 9 row 9) | Yes |

## How to change a decision

Write a short design note naming the decision id, what changes and why, with its evidence level. Anything touching authority, compatibility, recovery or a default needs the owner's approval before code, and the owner's approval is recorded in the note, not inferred from a merge. Update this file, the customer page it feeds and the roadmap in the same change, and keep the old text in history. Never reverse a decision by implementation alone.
