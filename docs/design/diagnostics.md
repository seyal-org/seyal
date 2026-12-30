# Diagnostics instead of telemetry

## Problem
ADR-11 and SEC-006 rule out default telemetry, and Core makes no network calls of its own. Bug
reports still need the facts a maintainer cannot see: the build, the platform, the GPU adapter
the window actually rendered with, and recent crashes. Core already has `diagnostics.bundle`
(versions, health with contained panics, settings sources, agent detection, connections), but it
has no view of the client: the GPU belongs to Term, and a panic outside Core's containment (the
renderer, the window's event loop) leaves no record. The bundle is one 64 KiB protocol frame, so
its settings carry values and sources only, without the registry's text (`allowed`, `example`,
`description`), which `settings.list` returns; Core caps it below the frame (see One reply) and
`sec_core` also checks it stays under 85% of the frame.

## Options
1. **Opt-out telemetry** (anonymous events by default): the most data, but contradicts ADR-11
   and the product's local-first promise. Rejected.
2. **Opt-in telemetry with local counters** (upload only after `telemetry on`): compatible with
   ADR-11, but opt-in rates are low and skewed, and it needs an endpoint, a published schema and
   an ADR. Deferred: revisit only if download counts and bug reports prove insufficient.
3. **Local diagnostics, shared by hand**: nothing leaves the machine unless the user attaches
   the output to an issue. Chosen.

## Choice
- **`app.diagnostics`** (service action, admin scope, untargeted): Core's `diagnostics.bundle`
  plus a client section: Term version, OS/arch, each attached window's GPU adapter, and the local
  crash records. An action, so the CLI (`seyal-term --ctl app.diagnostics`), MCP and the UI all
  reach it (ADR-0002). Returned inline; the user redirects it to a file and reads it first.
- **One reply (#539)**: the reply must fit one 64 KiB control frame. Core's inline bundle is held
  under `DIAGNOSTICS_INLINE_BYTES` (48 KiB), a hard limit. It lists settings only where the value
  differs from this version's default, setting sources only where they are not the default, at
  most 32 agents, detections, resource sessions and terminals, 16 live and 16 recent connections, the last 8
  items of any list inside a row (evidence is in screen order, so a detection keeps its newest
  lines, with the line its rule matched last), and text cut to 160 characters. If it is still
  too large, rows are dropped from the end of each list, agent and client rows first (detections,
  agents, connections, sessions, terminals, hosts) and the user's own setting sources and settings last; if
  even that is not enough, only a summary (`summary_only`) is returned.
  Each cut adds a `<name>_truncated` count and `truncated_note`. Masking runs before any cut.
  The client section keeps the rest of the frame less 2 KiB: text cut to 200 characters
  (`text_values_truncated`), at most 8 windows, then the oldest crash records and the last
  windows dropped (`crashes_truncated`, `windows_truncated`). `diagnostics.bundle {path, confirm:true}` writes the full report (every
  setting and source, no caps) to a file.
- **Shape change, schema still `seyal.diagnostics/1`**: a `settings` row is `{key, value,
  source}` (description, type, default, section, scope, portable, changed and link are fixed per
  version; `settings.list` has them), with `settings_summary {total, changed, omitted?}` beside
  it. A `config_sources` entry is `{key, origin: {from, file?, line?}}`; it used to hold the whole
  `config.origin` reply, whose `value` is already in the settings row.
- **Terminal colours (#667)**: `theme` is what a new terminal would start with (`source`,
  `background`, `foreground`, `system_dark`, or the `error` code when the theme cannot be read).
  `terminals` has a row per session: the background and text colour drawn, the theme's under them
  (null: the engine's own black and white), whether the program set its own, the last 8 changes
  (`at_ms`, `cause` start, client or program), and the states that decide who owns a mouse
  selection (`alt_screen`, `mouse_reporting`, `selection_shown`, `scrolled_back`). It never holds
  text, titles, commands or paths. Inline it is capped like the other lists. A window reports the
  colours it hands out, their source and whether its last read got no answer (`theme` in
  `window.report`), so a window and Core that disagree can be told apart.
- **GPU adapter via `window.report`**: a window adds `{name, backend, device_type, driver,
  driver_info, hardware}` to the report it already sends. The service never opens a GPU itself:
  it reports the adapter a real window used, and says so when no window is attached.
- **Crash records**: every role of the binary (window, service, ctl) installs a panic hook that
  keeps the last 20 panics in `<state dir>/crashes.jsonl` (owner-only): time, version, role,
  thread, source location and the message, masked with Core's secret scrubbing, the home
  directory shortened and the message cut to 200 characters. A Core panic contained by
  `catch_unwind` is recorded too (it is also in `core.health`). The previous hook still runs.
- **Client notes** (`client_notes`): internal window events that a person cannot act on (a full
  command, input or resize queue, a focus change that overtook a request) are not shown. The
  last 50 are kept in `<state dir>/client-notes.jsonl` (owner-only) as kind, detail (cut to 200
  characters), time and a count: the same kind in a row is one entry. A short-lived thread writes
  the file one second after the first note of a batch, so the window never waits on the disk. Typing that was really lost also raises one hint, "Some keystrokes were not
  delivered".

## Limits
- Panic messages can quote data (a string slicing panic includes the string); masking is best
  effort, which is why the output is reviewed by the user, never sent.
- Named sessions (`--session`) share the default state directory's `crashes.jsonl`; concurrent
  panics may drop a record.
- Hard crashes that do not unwind (abort, SIGSEGV in a driver) leave no record; the OS crash
  reporter remains the source for those.
- Adoption is measured outside the app: release download counts (`scripts/release-stats.sh`)
  and package manager statistics.
