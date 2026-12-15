---
title: Connecting machines
description: Use SSH from a pane or work with a configured SSH host.
---

## Open an SSH shell

Use your usual SSH command in a pane. Closing the Seyal window leaves the local shell running as long as its service stays up. If the SSH connection itself ends, reconnect and use whatever persistence your remote shell provides.

## Work with a saved host

Seyal's host actions use SSH. Inspect saved entries with `seyal --ctl host.list`. Use `actions.list` to look up the host parameters and current permissions. Check the host name, account, and SSH host identity before sending commands. Some actions require compatible Seyal software on the remote machine.

## Recover a dropped connection

If a remote write returns `outcome_uncertain`, inspect the remote state before retrying. A lost response can follow a successful write. See [CLI error handling](/reference/cli/) and the [upgrade notes](https://github.com/seyal-org/seyal/blob/main/docs/upgrade.md).
