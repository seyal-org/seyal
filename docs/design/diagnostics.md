# Diagnostics instead of telemetry

## Problem
ADR-11 and SEC-006 rule out default telemetry, and Core makes no network calls of its own. Bug
reports still need the facts a maintainer cannot see: the build, the platform, the GPU adapter
the window actually rendered with, and recent crashes. Core already has `diagnostics.bundle`
(versions, health with contained panics, settings sources, agent detection, connections), but it
has no view of the client: the GPU belongs to Term, and a panic outside Core's containment (the
renderer, the window's event loop) leaves no record. The bundle is one 64 KiB protocol frame, so
its settings carry values and sources only, without the registry's text (`allowed`, `example`,
`description`), which `settings.list` returns; `sec_core` keeps it under 85% of the frame.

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
- Adoption is measured outside the app: release download counts (`scripts/release-stats.sh`)
  and package manager statistics.
