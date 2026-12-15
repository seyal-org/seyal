---
title: Headless runtime
description: Start and inspect Seyal Core without a desktop window, and manage its local service.
---

Seyal Core runs terminal sessions, jobs, and other workspace actions without a window or GPU client. The separate Core package provides `seyald` for the runtime, `seyalctl` for commands, and `seyal-mcp` for [MCP clients](/reference/mcp/).

## Start Core

If you received a Core archive, extract the three binaries together and run them by path or put their directory on `PATH`. From a source checkout with the build prerequisites installed, run the build command from the repository root.

```sh
sh seyal-core/scripts/with-zig.sh cargo build --release --locked -p seyal-core
```

The binaries are in `target/release/` by default. Launch `seyald` from one shell. Run the checks in another shell with the same socket settings.

```sh
seyald --status
seyalctl session.list
seyalctl actions.list
```

A desktop service and the default headless service can contend for the same socket or state. First check whether an existing daemon is already running. To launch a second instance, pass `seyald` an explicit socket path in its own private directory. Its state lives beside the socket. Set `SEYAL_SOCKET` to the same path in clients that should reach that instance.

## Create and inspect a shell

```sh
seyalctl session.create '{"argv":[]}'
seyalctl session.list
```

An empty `argv` starts your login shell. Use the ID returned by the create or list operation to call `session.read`. For a single action without a daemon, use `seyalctl --standalone help` to inspect available actions. Standalone action calls create temporary in-process state. A subsequent standalone call cannot recover a session from the previous one.

## Manage the service

| Task | Command |
| --- | --- |
| Inspect the daemon | `seyald --status` |
| Re-read its configuration | `seyald --reload` |
| Request stop only when idle | `seyald --stop --if-idle` |
| Print a service-manager unit | `seyald --print-unit systemd` or `seyald --print-unit launchd` |

Printing a unit leaves its installation up to the operator. Review the executable and socket paths before deploying it. If using an explicit socket, pass its path to the daemon's status, reload, and stop commands too.

Stopping the daemon ends its live terminals. A later launch can recreate the saved layout with new shells. Inspect a runtime's health with `seyalctl core.health` and see [Troubleshooting](/help/troubleshooting/) if the daemon is unreachable.
