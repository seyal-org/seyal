# Plugin kinds

**Status:** proposal. "Built" means verified in the repository on 2026-12-23 with a path; everything else is **planned** and not in the code. Relates to [core-packs.md](core-packs.md) (the Plugins pack) and [frozen-formats.md](frozen-formats.md) (manifest rows).

## 1. Decision

Seyal is both a terminal and an agent manager, so extension comes in three tiers by how much trust each asks of the person. A plugin declares exactly one kind.

| Tier | What it is | Runs code | Review |
|---|---|---|---|
| 1. Data plugin | Typed data the app reads | No | Reviewable by reading; signable later |
| 2. Command plugin | Programs the person's own account runs | Yes, as the user, no sandbox | Approval card lists every command |
| 3. Declarative status item | Items rendered by the app from typed state | No plugin code in the app | Needs owner design approval from screenshots first |

Not plugins: remote transport, cloud relay, sync and the browser engine. They are first-party packs and keep first-party authority.

### 1.1 Tier 1, data plugins (planned unless noted)

Themes, key maps, layout templates, custom commands and snippets, link handlers (a pattern mapped to an action), process icons, agent kinds and profiles (detection, hook map, resume, MCP registration), connection profile kinds, review check definitions, agent views and filters.

An agent kind is a profile file and loads into the same profile registry as a built-in kind ([core-packs.md](core-packs.md) section 11). Team packs are tier 1 ([agent-teams.md](agent-teams.md)). A data plugin can request permissions and never grants them. Nothing in tier 1 adds a code path per kind.

### 1.2 Tier 2, command plugins

Actions, event hooks, startup hooks, pane programs, and an install-time build step that is shown on the approval card before it runs. Approval-card text for every command stays exactly as the person will run it.

### 1.3 Tier 3, declarative status items (planned, gated)

Status, sidebar and progress items declared from typed state and drawn by the app. No plugin code runs in the app and no new visual direction is introduced. It stays unbuilt until the owner approves the rendered design ([approved-workspace-ui.md](approved-workspace-ui.md)).

## 2. What exists today (tier 2 only)

| Capability | State | Where |
|---|---|---|
| Event hooks, event pattern or `prefix*`, argv, 10 s timeout, gated by concurrency, rate and a failure breaker | built | `crates/seyal-core/src/plugins.rs` (`dispatch`, `HOOK_TIMEOUT`); `plugins/directory.rs` (`admit_hook`) |
| Actions registered as `plugin.<name>.<action>` in the typed registry, scope `read`, `input` or `control`, never `approve`; they reach CLI, MCP and the palette through the registry | built | `plugins.rs` (`PluginAction`, `validate_shape`); `plugins/directory.rs` (`plugin_action_run`, `plugin_action_specs`) |
| Pane entry points opened in a real PTY (`plugin.pane`: split right or down, or a tab) | built | `plugins/compat.rs` |
| State migrations: `state_version` plus an absolute `migrate` argv, run once after approval, with `SEYAL_STATE_FROM` and `SEYAL_STATE_TO` | built | `plugins/directory.rs` (`migrate_state`) |
| Per-plugin state directory (0700) and a bounded, redacted run log | built | `plugins/directory.rs` (`state_dir`, `log`, `plugin.logs`) |
| Install from a local folder (`plugin.link`, `plugin.install`) or from a hash-pinned local index (`market.index`, `market.list`) | built | `plugins/directory.rs`; `plugins/market.rs` |
| Approval card: permissions, platforms, migration, every hook, action and pane with its argv | built | `plugins.rs` (`approval_detail`); `plugin.stage` makes the request |
| Re-approval on any changed byte: a linked folder is pinned by revision and content digest; a mismatch refuses with `revision_changed` or `integrity_failed` and runs nothing; the person unlinks and links again to review anew | built | `plugins/directory.rs` (`verify`, `verify_pin`) |
| Declared permissions must cover what the manifest uses; unknown permission or platform refused | built | `plugins.rs` (`check_compat`) |
| Sandbox | **none**. Plugins run with the person's privileges; the approval card is review, not containment | stated in `plugins/directory.rs` |
| Boot behaviour: staged and active plugins live in memory, so a restart starts with none active and nothing runs | built | `plugins/state.rs`; `packs/plugins.rs` |
| Manifest unknown fields | tolerated and ignored; a wrong type for a known field invalidates the manifest. Rule documented and tested | `plugins.rs` (`Manifest`) |
| Published manifest JSON Schema, with reserved `kind` (only `command`) and `schema_version` (only 1; anything else refused `incompatible`) | built | `crates/seyal-core/schemas/plugin-manifest.schema.json`; tests `the_published_schema_matches_the_parser`, `kind_and_schema_version_are_reserved` |
| Startup hooks: `startup: [{argv, timeout_ms?}]`, run once per activation (not at boot), in order, on one tracked thread, through the same admission as event hooks; a failure is logged (`plugin.logs`, kind `startup`) and blocks nothing; listed on the approval card | built | `plugins.rs` (`run_startup`); tests in `tests/packs_plugins.rs` |
| Link handlers: `link_handlers: [{pattern, action, params?}]` (literal scheme, `*` wildcard, at most 16, `{url}` filled into params). Data only; `plugin.resolve_link {url}` (scope `read`) returns the matching handlers of active plugins as `{action, params}`; the caller calls the action under its own scope, and a handler naming an action the caller cannot call is listed in `refused`, never widened. Shown on the approval card | built | `plugins/links.rs`; test `link_handlers_resolve_as_data_under_the_callers_own_scope` |
| Context payload: `SEYAL_CONTEXT_WORKSPACE`, `_TAB`, `_PANE`, `_AGENT`, `_SELECTION` (names frozen). Ids at most 128 characters of `[A-Za-z0-9_.:/@-]`; selection at most 4096 bytes, redacted. Taken only from what reached the plugin (a hook's event data, an action's own params, the opener pane of a pane program with its tab and workspace for an unrestricted caller); an absent, malformed, over-long or token-like value is omitted, never filled in. Daemon sockets and credentials are never passed. A tab-placed pane program gets them through `/usr/bin/env` (same argv) because `tab.create` takes no environment, and `plugin.pane` takes no agent or selection | built | `plugins/context.rs`; test `hooks_actions_and_pane_programs_receive_the_same_bounded_redacted_context` |
| Focus ownership: `plugin.pane` notes the opener's focused pane and the active tab and puts them back after the open, only where the open was the last change (a person who moved focus meanwhile keeps their choice). A plugin pane is never focused by being opened; a person focuses it with `pane.focus`. Its keys go to its own session | built | `plugins/focus.rs`; test `a_plugin_pane_never_takes_focus_from_the_person_and_its_input_stays_its_own` |
| Lifecycle events, each emitted once per occurrence and tested: `plugin.installed {name, version, copied, content}` (first link or install of a name), `plugin.activated {name}`, `plugin.deactivated {name, reason}` (`disabled`, `unlinked`, `removed` or `restaged`; only when it was active), `plugin.removed {name, via}` (`remove` or `unlink`), `plugin.updated {name, version, from, to}` (a changed revision), `plugin.approval_needed {name, version, request}` (a request now waits for a person). The older `plugin.disabled`, `plugin.unlinked`, `plugin.cleaned`, `plugin.revision_changed`, `plugin.action` stay; a plugin never receives events about itself | built | `plugins.rs`, `plugins/directory.rs`; test `every_lifecycle_event_fires_exactly_once_with_its_fields` |
| Workspace, tab and pane close events for plugins | not built: the core stream has `layout.changed` and `workspace.changed`/`tab.changed`, no dedicated close events; adding them is a core event change outside the plugin events | planned | |

## 3. Gaps to close (all planned), each with an acceptance test

| # | Gap | Acceptance test |
|---|---|---|
| G1 (built) | **Startup hooks**: a command that runs once when an active plugin starts | An approved plugin's startup hook runs once per activation; a refused or unapproved plugin never runs it; a hook that fails does not block start and is logged; a restart with nothing active runs none. |
| G2 (built) | **Link handlers** (tier 1): pattern to action mapping for links in pane output | A handler is data only; opening a matching link calls the named typed action under the caller's own scope; a handler naming an action the caller cannot call is refused, not widened. |
| G3 (built) | **Context payload**: every plugin process gets the same environment names for workspace, tab, pane, agent and selection | The variable names are fixed in this document and in the schema; a hook, action and pane program each receive them; a value the caller may not read is omitted, never filled in; the names are asserted by a test. |
| G4 (built) | **Manifest JSON schema** checked against the types that parse it | The schema file is generated, a test fails when it drifts from `Manifest`, and every shipped example validates. |
| G5 (built for plugins) | **Complete lifecycle events**: staged, approved, activated, disabled, removed, unlinked, revision changed, cleaned, and the workspace, tab and pane close events plugins need | One test per event proves it fires exactly once with the documented fields, including when a workspace or tab closes with several panes. |
| G6 (built) | **Plugin pane focus ownership**: while a plugin pane is open, focus and input return to the pane that opened it, never trapped in the plugin | Open a plugin pane over a pane with input pending; close it; focus and the pending input are intact. Typing into the plugin pane never reaches the opener. |
| G7 | **Install-time build step** shown on the card | The build argv is on the approval card; it runs only after approval, in the plugin's state directory, bounded by a timeout; a failed build leaves the previous copy active. |
| G8 | **Git install at a pinned commit** (section 4) | See section 4. |

## 4. Install sources

All sources lead to the same approval card and the same byte pinning. Nothing runs on install.

1. **Local folder**: built (`plugin.link`, `plugin.install`).
2. **Hash-pinned index**: built (`market.index`, `market.list`). The person obtains the index hash out of band. Today this is hash pinning, not asymmetric signatures, and no network is used.
3. **Git address at a pinned full commit id**: planned. The commit id is required; a branch, tag or missing id is refused with `invalid_params`. Fetching is an explicit person-started action, shows the card before anything is built, and records the commit and content digest as the pin. It needs a network allowance decision of its own and adds no listener.
4. **Reviewed marketplace**: planned, later. Only an index someone reviewed; no automatic indexing of public repositories.

## 5. Manifest compatibility rules

These extend the [frozen-formats.md](frozen-formats.md) row "Plugin manifest" and the "Team pack manifest" row. All are planned except where marked built.

- **Declared kind** (field reserved, built): a `kind` field with one of the tier values; only `command` is accepted today, `data` and `status` are reserved names refused as `incompatible`. A plugin without it is read as a command plugin (today's shape) so existing manifests keep working.
- **Schema version** (field reserved, built): `schema_version` is optional (absent = 1) and required for new kinds; a manifest newer than the core understands is refused with `incompatible`, never half-read. `min_core` and `platforms` are built and keep their meaning.
- **Unknown fields** (built: ignored; the warning is planned): ignored, never an error. A wrong type for a known field invalidates the manifest.
- **Names**: a new kind or field is additive; no kind is renamed or reused. Plugin names keep the existing validation (`validate_name`).
- **Context variable names** (G3) are frozen once published.

## 6. Plugins pack switch and administrator policy

- The pack switch `packs.plugins` is a person's choice ([core-packs.md](core-packs.md) section 3). **Off**: no hook runs, no plugin action is callable (`disabled` with the pack detail), the MCP tool list omits plugin tools, running plugin processes are stopped on confirm. Approval pins, hashes, staged requests and state directories stay on disk and return when it is turned on.
- **Planned administrator policy** (roadmap item E1) sits above the setting and can only restrict. It may lock the pack off, lock **install**, or lock the allowed **sources** (for example local only, or a named index). A refusal from policy uses its own code `locked`, distinct from `disabled`, so a person can tell "I turned this off" from "my organisation did". A lock never deletes data and never grants more than the person's setting.
- A plugin never changes the pack setting or any policy. A tier 3 or tier 1 item does not widen what its action may do.

## 7. Non-goals

- A sandbox or per-plugin resource isolation. Plugins run as the user; do not claim otherwise.
- Plugins that register UI code, draw into the window or run in the renderer.
- Asymmetric signing or publishing infrastructure in this design; hash pinning is the root of trust until a separate decision.
- Automatic discovery or installation of unreviewed public repositories.
- A storage API, secrets API or network permission model for plugins.
- Making first-party packs (remote, relay, sync, browser) plugins.
- Any change to approval authority; exact-parameter approvals and the "only a person approves" rule stay as they are.
