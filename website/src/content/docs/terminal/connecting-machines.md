---
title: Connecting machines
description: Use SSH from a pane or work with a configured SSH host.
---

## Open an SSH shell

Use your usual SSH command in a pane. Closing the Seyal window leaves the local shell running as long as its service stays up. If the SSH connection itself ends, reconnect and use whatever persistence your remote shell provides.

## Work with a saved host

Save the SSH hostname and account you already use. Replace the example values with your own:

```sh
seyal --ctl host.add '{"label":"Project server","host":"build.example.com","user":"alice"}'
```

Use the returned host ID in place of `HOST_ID` below. The check reports reachability, authentication, host trust, remote Seyal, and protocol compatibility. Verify the host identity before connecting. A plain SSH shell can work on a machine that lacks the remote Seyal runtime.

```sh
seyal --ctl host.check '{"host_id":"HOST_ID"}'
seyal --ctl host.connect '{"host_id":"HOST_ID"}'
seyal --ctl host.status '{"host_id":"HOST_ID"}'
```

Use `seyal --ctl host.list` to find saved IDs later. When you finish, `seyal --ctl host.disconnect '{"host_id":"HOST_ID"}'` closes the managed connection and its forwards.

## Preview a service on that machine

If a development server on the remote machine listens on port 3000, you can open a local loopback forward and view it at `http://127.0.0.1:4300`. Use a free local listen port.

```sh
seyal --ctl host.ports '{"host_id":"HOST_ID"}'
seyal --ctl forward.open '{"host_id":"HOST_ID","direction":"local","listen_port":4300,"target_port":3000}'
seyal --ctl forward.list '{"host_id":"HOST_ID"}'
```

Close the forward with `forward.close` and its returned `forward_id`. For file transfers, `host.copy_to` and `host.copy_from` verify the copy and require an explicit choice to overwrite. If the host has a compatible Seyal runtime, use `host.api` to call supported actions there.

## Recover a dropped connection

If a remote write returns `outcome_uncertain`, inspect the remote state before retrying. A lost response can follow a successful write. See [CLI error handling](/reference/cli/) and the [upgrade notes](https://github.com/seyal-org/seyal/blob/v2026.12.16/docs/upgrade.md).
