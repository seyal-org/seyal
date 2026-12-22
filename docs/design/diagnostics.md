# Diagnostics instead of telemetry

## Problem
ADR-11 and SEC-006 rule out default telemetry, and Core makes no network calls of its own. Bug
reports still need the facts a maintainer cannot see: the build, the platform, the GPU adapter
the window actually rendered with, and recent crashes. Core already has `diagnostics.bundle`
(versions, health with contained panics, settings sources, agent detection, connections), but it
has no view of the client: the GPU belongs to Term, and a panic outside Core's containment (the
renderer, the window's event loop) leaves no record.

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
- **One reply (#539)**: the reply must fit one 64 KiB control frame, so Core's inline bundle is
  kept under 48 KiB, leaving room for the client section. It lists settings only where the value
  differs from this version's default (`{key, value, source}`, plus `settings_summary`), setting
  sources only where they are not the default, at most 32 agents, detections and resource
  sessions, 16 live and 16 recent connections, and setting text cut to 160 characters. If it is
  still too large, setting rows are dropped from the end. Each cut adds a `<name>_truncated` count
  and `truncated_note`. Masking runs before any cut. `diagnostics.bundle {path, confirm:true}`
  writes the full report (every row, uncapped) to a file. The schema stays
  `seyal.diagnostics/1`; the rows lost their per-version fields (description, type, default).
- **GPU adapter via `window.report`**: a window adds `{name, backend, device_type, driver,
  driver_info, hardware}` to the report it already sends. The service never opens a GPU itself:
  it reports the adapter a real window used, and says so when no window is attached.
- **Crash records**: every role of the binary (window, service, ctl) installs a panic hook that
  keeps the last 20 panics in `<state dir>/crashes.jsonl` (owner-only): time, version, role,
  thread, source location and the message, masked with Core's secret scrubbing, the home
  directory shortened and the message cut to 200 characters. A Core panic contained by
  `catch_unwind` is recorded too (it is also in `core.health`). The previous hook still runs.

## Limits
- Panic messages can quote data (a string slicing panic includes the string); masking is best
  effort, which is why the output is reviewed by the user, never sent.
- Named sessions (`--session`) share the default state directory's `crashes.jsonl`; concurrent
  panics may drop a record.
- Hard crashes that do not unwind (abort, SIGSEGV in a driver) leave no record; the OS crash
  reporter remains the source for those.
- Crash and adapter text made of characters that JSON escapes (control characters) is not
  budgeted: 20 such crash records can push `app.diagnostics` past the frame.
- Adoption is measured outside the app: release download counts (`scripts/release-stats.sh`)
  and package manager statistics.
