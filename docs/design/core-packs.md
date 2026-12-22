# Core and packs — proposed architecture

**Status:** proposal for owner and independent design review. Nothing here is implemented. It changes authority (who may switch a pack), compatibility (a new refusal, a store layout) and recovery (per-pack stores), so it needs an accepted decision before code. Companion: [leadership roadmap](leadership-roadmap.md).

**Baseline:** `main` at `1603c5005`, read on 2026-12-23. Findings below are from reading code and docs. Nothing was built, run or measured for this note.

## 1. Problem and decision

One service process owns everything: about 549 typed actions, built and started unconditionally. `Runtime` construction loads every store and starts every background thread whether or not the person uses review, remote hosts, plugins, agent teamwork, automation or the browser. The result is a large always-on surface: more to start, more to tick while idle, more that the default agent grant can reach, and more that a fault in one area can take down.

**Decision proposed:** keep one service and one binary. Inside it, name a small **core** and six **packs**: Review, Remote, Plugins, Teamwork, Automation, Browser. A pack is a group of actions with its own store, background work and hooks. A pack can be switched off by a person. Packs may use the core; the core never names a pack.

Packs are modules and data, not crates, cargo features, processes or plugins. This follows the repository rule of modules over new crates and keeps one build to qualify.

### Owner decisions this design must hold

1. All packs are on by default. Only a person can turn one on.
2. A command removed from the UI still works from the CLI, MCP and agents.
3. Ask before removing actions, changing defaults, or an irreversible data migration.

### What "on" means

Because every pack stays on by default, switching alone shrinks nothing for a default install. The saving comes from a second rule: **an enabled pack that has not been used holds no thread, no timer and no loaded store.** A pack starts on first use, or at startup only when its store shows live work to resume (a saved schedule, an active forward). "Off" is the person's explicit choice; "idle" is the default state of an unused pack.

## 2. What is core, what is a pack

Core keeps terminals, layout, save and restore, settings, permissions, events and alerts, and basic agent control and status. The table assigns today's action prefixes. Counts are from the spec sources at the baseline.

| Owner | Action prefixes |
|---|---|
| **Core** | `session`, `pane`, `tab`, `workspace`, `layout`, `copymode`, `buffer`, `screen`, `sidebar`, `panel`, `font`, `theme`, `keys`, `target`, `link`, `notice`, `bulk`, `events`, `alert`, `notify`, `attention`, `request`, `approval`, `token`, `core`, `config`, `settings`, `state`, `privacy`, `api`, `actions`, `help`, `capability`, `connection`, `power`, `diagnostics`, `update`, `resource`, `history`, `resume`, `restore`, `handoff`, `activity`, `clipboard`, `files`, `secret` (except `secret.job`), `agents`, `hooks`, `integration`, `adapter`, and the basic `agent.*` actions below |
| **Review** | `work`, `receipt`, `artifact`, `attachment`, `verify`, `review`, `ship`, `publish`, `worktree`, `changes`, `checkpoint`, `diff`, `git`, `gate`, `attribution`, `repo` |
| **Remote** | `host`, `remote`, `forward`, `port`, `compose`, `service`, `server`, and the Connections actions now in flight (`kube`, `sshkey`) |
| **Plugins** | `plugin`, `market`, `skill`, `bridge`, `compat`, `block`, `view`, and every registered `plugin.<name>.<action>` |
| **Teamwork** | `fan`, `dispatch`, `task`, `thread`, `federation`, `context`, and the orchestration `agent.*` actions below |
| **Automation** | `job`, `schedule`, `script`, `tape`, `capture`, `background`, `flow`, `isolation`, `tool`, `secret.job` |
| **Browser** | `browser` |

**`agent.*` split.** Core keeps what a person or a single caller needs to run and watch one agent: start, list, get, describe, meta, read, keys, prompt, interrupt, cancel, close, close_impact, label, rename, focus, attach, release, answer, blocked, report, explain, discover, auto_detect, manifest, manifest_load, manifest_rollback, presets, start_preset, settle, snooze, mark_unread, inbox, wait, and the saved views. Teamwork takes agent-to-agent work: delegate, delegation, delegation_result, handover, handovers, result, children, rollup, queue_reply, queue_list, and mail.

Placements that need a decision are in section 9. The assignment is recorded per action, not per prefix, so one prefix can be split.

## 3. The pack contract

### 3.1 Declaration

Each action spec gains one field, its owner (`core` or a pack id). A registry check, run where the policy table is already validated at startup, fails if any action lacks an owner. One static table describes each pack:

| Field | Meaning |
|---|---|
| id, title, description | Shown in Settings, `packs.list`, help and schema, so an agent can understand it without the code |
| requires | Other packs this one needs. A pack cannot be on while one it requires is off |
| stores | The files it owns under the state directory |
| hooks | The core extension points it registers for (3.3) |

This adds one more attribute to a registry that already keeps about a dozen parallel lists. It should be added as a field on the spec, not as another list, and it is a first user of the planned single action declaration.

### 3.2 Switching

- One setting per pack, `packs.<id>` with values `on` and `off`, default `on`. One human option per pack in Settings; no finer switch in the UI.
- The keys join the consent settings, so the existing mechanism applies: a change from the config file or from a caller without approval authority is held, and a person answers one approval request. This is what makes "only a person can turn one on" true for an agent that edits the config file or drops its pane token.
- `packs.list` (read) reports each pack: state (`off`, `idle`, `running`), what it requires, live objects, and its store health. `packs.set` changes one and is the only writer.
- Turning a pack off while it holds live objects (running jobs, open forwards, browser instances, tasks in progress) answers with the list and needs `confirm`. On confirm the pack stops them through its own shutdown path, the same one service shutdown uses.
- Stored data is kept when a pack is off. Nothing is deleted or migrated by switching. `privacy.delete` still reaches an off pack's stores.

### 3.3 Hooks: how core reaches a pack without naming it

Core defines a small set of extension points. Packs register; core iterates over whatever is registered and on.

| Hook | Replaces today's direct call |
|---|---|
| `handles(action)` / `call` | The per-domain arms in the central dispatch |
| `on_event(event)` | Every emitted event going straight to plugin dispatch |
| `on_session_end(session)` | Session end scanning the task table |
| `tick(now)` with a declared interval | Supervisor and scheduler loops calling job, timeline and dispatch sweeps |
| `health()`, `flush()`, `retry_saves()`, `repair()` | Persistence code naming each pack store |
| `freeze()`, `rollback(store)` | State-lock and rollback paths naming work and more |
| `privacy_delete(kinds)` | The fixed list of stores privacy erases |
| `shutdown()` | Shutdown naming jobs, power and more |
| `action_scope(action)` | The call gate asking the plugin host for a scope |

A pack that is off or idle registers no tick, so the service wakes less. A hook that panics is contained to its pack and marks that pack unhealthy; core keeps serving terminals.

### 3.4 Refusal when a pack is off

An action whose pack is off fails before parameter validation with the existing stable code `disabled`, plus machine-readable detail: the pack id and the fact that a person can enable it. The same answer on every entry point, embedded and service.

| Surface | Pack on | Pack off |
|---|---|---|
| CLI, protocol, agents | Works | `disabled` with pack detail |
| MCP | Tools listed per profile | Tools not listed; a direct call gets `disabled` |
| `actions.search` / palette | Listed per presentation | `available: false`, code `pack_off`, reason names the pack |
| Term chrome | Shown | Entry points for that pack hidden or shown as off, per the approved design |
| Help, schema, `actions.list` | Listed | Still listed, marked with pack and state |

**Two different things, kept apart:**

- **Presentation** decides whether an action appears in the palette, menus or Settings. Removing a row from the UI never changes whether the action works. This is the owner rule, and it needs a test.
- **Pack state** decides whether the action runs at all. Only a person changes it.

The existing `agents.mode` switch stays. It is the wider agent-integration switch (it refuses core agent actions too); the Teamwork pack is narrower. Both should refuse through the same code path.

## 4. State: splitting `more.json`

`more/more.json` is one struct saved whole. Its fields belong to different owners:

| Field | Owner after the split |
|---|---|
| `restore`, `notify`, `integ`, `secure` (secrets, update channel), clipboard policy | Core |
| `attrib`, `gittrust`, `worktree_repos` | Review |
| `sched`, `tools`, flow settings | Automation |
| `dispatch` | Teamwork |
| compose items | Remote |
| `market` | Plugins |
| file roots | Core (they are a permission) |

Two hazards exist today and matter more with packs:

1. Every field uses a default and nothing preserves unknown fields. A build that omits a field silently drops that data on its next whole-file save.
2. One poisoned lock or one rollback freezes every family in the file together.

**Target:** one file per owner under `more/` (`core.json`, `review.json`, `remote.json`, `plugins.json`, `teamwork.json`, `automation.json`), each with its own schema version, save ticket, write lock, freeze flag and rollback entry. The mechanics are unchanged; they apply per file. An off or idle pack's file is not opened.

**Migration, in reversible steps:**

1. Preserve unknown fields on save. No layout change. Fixes hazard 1 on its own.
2. Read the old file, write the per-owner files, keep the old file untouched as the rollback copy. `state.rollback` restores it. An older build that finds the new layout must open read-only, as it does for any newer store today.
3. Only after a release in which step 2 held: stop reading the old file.

Step 2 changes on-disk layout for existing users. Step 3 is irreversible. **Both need owner approval** and an entry in the upgrade notes. Live handoff must carry the new stores, and the compatibility baseline (roadmap item 3) must record the store versions first.

**Other stores:** `work/work.json` holds review records and the task table. `ext/tokens.json` is a core permission store loaded by remote-host state today; it moves to core ownership without changing the file. `ext/hosts.json`, `ext/plugins/`, `jobs/` and `worktrees/` already belong to one pack each.

## 5. Dependency direction and the edges to cut

Today's ownership file orders domains with workspace (layout, settings) at the top and work near the bottom. That allows core layout code to import pack code and forbids the direction this design needs. The rule has to be inverted: core domains at the bottom, packs above them, no pack importing another unless it is declared in `requires`.

The architecture test sees only imports. It states that calls through `Runtime` methods defined in another domain's file are invisible to it. Enforcement therefore needs both of these:

- Pack state leaves the `Runtime` struct for per-pack slots that core holds as opaque values, so a core file cannot reach a pack field.
- A test profile runs the core suite with every pack off. This is the real proof that core does not depend on a pack.

Known core-to-pack edges at the baseline, grouped by fix:

| Edge | Fix |
|---|---|
| `Runtime` construction loads work, remote, scripting, families and plugins, restores jobs, starts the scheduler | Lazy pack start (3.3) |
| Supervisor ticks timeline every 500 ms and jobs every 100 ms; scheduler thread also sweeps permission grants and task dispatch | Pack ticks; the grant sweep moves to core |
| Every emitted event goes to plugin dispatch | `on_event` hook |
| Token table lives inside remote-host state | Move tokens to core |
| Scripting state mixes the plugin host with copy mode, buffers and config keys | Split: plugin host to Plugins, the rest to core |
| Remote exec, read, write and session handlers sit in the central dispatch file | Move to Remote |
| An intercept runs before every call and a result note after every call, both from the families module | Core gate with pack hooks |
| Call gate asks the plugin host for a scope | `action_scope` hook |
| Session end scans the task table | `on_session_end` hook |
| Saved-host placement is part of session and layout code | Core keeps an opaque pane origin; Remote interprets it. With Remote off, such a pane restores as a plain pane with a notice and nothing connects |
| Broadcast confirmation lists hosts | Hook for extra confirmation context |
| Health, state sweep, rollback, freeze, flush and shutdown name each pack store | Hooks in 3.3 |
| Server and alerts import a clock helper from the work domain | Move the helper to platform |
| Privacy deletion names pack stores | `privacy_delete` hook |

## 6. Interactions to respect

- **Compatibility baseline.** Pack ids, the `disabled` detail shape, `packs.list` and the store versions become part of the client and service contract. The baseline freezes first; packs land as an additive change with a policy revision bump.
- **Default agent reach.** The shared agent grant is on by default and reaches most actions. Pack ownership gives a simple narrowing later (a grant per pack). This design does not change any default; narrowing is a separate owner decision.
- **Remote attach.** A service should advertise its packs in negotiation so a window attached to another machine can show what is off there.
- **Plugins.** Plugin actions belong to the Plugins pack. With it off, no plugin hook runs and no plugin action is callable; approvals and pins are kept.
- **Named sessions.** Pack state is per service state directory, so a named session can differ. Confirm this is wanted (section 9).
- **Security review in progress.** A separate December 2026 review covers approval authority and agent identity. Packs do not replace those fixes and should not be scheduled ahead of them.

## 7. Delivery slices

Each slice is one reviewable change with its own tests. None starts before the public-release gates in the roadmap, because the release plan allows no broad refactor during qualification.

| Slice | Outcome | Asks the owner |
|---|---|---|
| P0 | Owner field on every action, the pack table, the startup check, `packs.list`. No behaviour change | — |
| P1 | `packs.<id>` settings as consent keys, the refusal, `actions.search` availability, Settings rows | Approve the Settings design from screenshots |
| P2 | Hooks and lazy start for one pack end to end. Browser first: it has the fewest edges | — |
| P3 | Remaining packs moved to hooks, one PR each: Automation, Plugins, Remote, Review, Teamwork | — |
| P4 | Unknown-field preservation, then the `more.json` split with rollback | Approve the migration (section 4) |
| P5 | Inverted ownership rules, pack state out of `Runtime`, the core-only test profile | — |
| P6 | Measurement: startup, idle wake-ups, memory and thread count, default against all packs idle against all packs off | — |

## 8. Acceptance tests

1. **Ownership.** Every registered action has exactly one owner; the build fails otherwise.
2. **Default unchanged.** On a fresh install and on an upgrade, every pack is on and every action answers as before. The policy snapshot differs only by the added attribute.
3. **Only a person.** A pane program, a caller holding any token without approval authority, and a config-file edit each fail to turn a pack on; each produces one held approval request. A person's approval turns it on.
4. **Off refuses everywhere.** For each pack: every owned action returns `disabled` with the pack id from the CLI, the protocol, MCP and the embedded adapter; MCP does not list its tools; `actions.search` reports `pack_off`.
5. **UI removal is not removal.** An action hidden from every palette and menu still succeeds from the CLI, MCP and a pane agent while its pack is on.
6. **Core stands alone.** The core test profile passes with every pack off: terminals, layout, save and restore, settings, permissions, events and alerts, single-agent control and status.
7. **Off is quiet.** With a pack off or idle, none of its threads exist and none of its files are opened (checked by thread names and file opens in the hermetic harness).
8. **Data survives.** Off then on returns the same schedules, hosts, plugins, tasks and review records. Off with live objects is refused without `confirm` and stops them cleanly with it.
9. **Store split.** Upgrade from the single file gives identical data per owner; rollback restores the single file; a damaged pack file freezes that pack only; an older build opens the new layout read-only; live handoff carries every file.
10. **Containment.** A panic inside one pack's hook leaves terminals working and reports that pack unhealthy.
11. **Measured.** P6 numbers recorded with both commits, machine and load, per the performance method. No claim without them.

Each result is reported as run live, run with a stand-in, or not run.

## 9. Open decisions

| # | Question | Recommendation |
|---|---|---|
| 1 | May an agent turn a pack **off**? | No. Off also needs a person: turning Review off removes a check on agent work |
| 2 | Where does the task table live? It is stored with review records and used by agent dispatch | Teamwork owns `task.*` and declares `requires: review` first. Splitting the file later is a migration to approve separately |
| 3 | Timeline (`pane.timeline*`) and its recorder | Core for now; it already does nothing when its two settings are off. Revisit after P6 |
| 4 | `worktree.*` | Review. The New Worktree command stays in the UI while Review is on |
| 5 | `tool.*`, `skill.*`, `view.*` | As in section 2; confirm against how people use them |
| 6 | Is pack state per named session or one choice for the machine? | Per state directory, matching every other setting |
| 7 | Should a pack that is off disappear from Settings search and help? | No. Listed and marked off, so people and agents can find how to enable it |
| 8 | A per-pack agent grant | Later, as its own decision; it changes a default |

## 10. Not in scope

Separate processes or sandboxes per pack, packs as downloadable units, a cargo feature per pack, any change to a default, and any removal of an action.
