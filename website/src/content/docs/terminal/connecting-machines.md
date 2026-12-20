---
title: Connecting machines
description: Use SSH from a pane or work with a configured SSH host.
---

## Open an SSH shell

Use your usual SSH command in a pane. Closing the Seyal window leaves the local shell running as long as its service stays up. If the SSH connection itself ends, reconnect and use whatever persistence your remote shell provides.

## See your connections

In release 2026.12.16, click **Connections** in the title bar when there is room for it. It opens the action palette filtered to `host.*`. If the button is hidden, open the palette with **Cmd+Shift+P** and type `host.`.

On the development branch, click the host chip at the foot of the visible sidebar or press **Cmd+Shift+K** (**Ctrl+Shift+K** on Linux) to open the dedicated **Connections** popover. The chip names this Mac or the focused pane’s host. The popover lists this Mac and your saved hosts, with active connections first. (**Not in release 2026.12.16**)

The development popover offers these actions. (**Not in release 2026.12.16**)

| State | Meaning | What the row offers |
|---|---|---|
| Connected | The managed connection is up | **Focus** (switch to a pane on that host, when one is open) and **Open Pane** |
| Connecting | You asked for a connection and it has not answered | nothing until it does |
| Lost | The connection was up and its transport is gone | **Reconnect** |
| Host key rejected | The host key is unknown or changed. Nothing was trusted | **Retry** |
| Failed | Sign-in, network or timeout failure, with the reason | **Retry** |
| Saved | Saved, not connected | **Open Pane** and **Connect** |

Left and Right choose among a row's actions, Enter runs the chosen one, and typing filters the list. A saved-host row shows its state dot, name and `user@host · ssh · state`. When an action is available, its label appears at the right. The **This Mac** row shows a workspace count. **Add Host…** opens the same form as the palette’s **Add Remote Host**. **Open SSH Pane Here…** asks for a host and opens an SSH session beside the focused pane with `remote.open_session`. (**Not in release 2026.12.16** applies to the development popover.)

**Open Pane** on a saved host uses its saved port, identity file, and jump host. Both Open Pane and Open SSH Pane Here attach a new SSH session as a pane; the latter asks for a destination and places the pane beside the focused pane. Both use `remote.open_session`. A pane shows managed status when its saved profile still matches the settings used to open it. A free-form pane or a pane whose profile changed shows the destination alone. When `pane.broadcast_text` targets panes on distinct SSH endpoints, it lists the destinations and asks for confirmation. This includes panes on the same hostname with different ports. Live handoff preserves those endpoints and asks for confirmation when endpoint metadata is unavailable. Disconnect managed SSH hosts and close grant-owned SSH sessions before handing off. A daemon using live handoff format `seyal.handoff.live/1` requires a cold restart to upgrade. (**Not in release 2026.12.16** applies to these development-branch behaviors.)

For SSH clients that support `ForkAfterAuthentication`, Seyal sets it to `no` for saved and free-form pane launches and ordinary profile commands, so SSH stays attached until the shell or remote command finishes. Mux control requests (`-O check`, `-O exit`, forward and cancel) ignore the user's SSH config. (**Not in release 2026.12.16** applies to this behavior.)

Before a foreground SSH launch, Core checks the selected client with a bounded `ssh -F /dev/null -G` probe. A wrapper must pass that probe through and return a complete result. A clear unsupported-option response means Core omits the option; a timeout or incomplete response refuses the launch with a retryable error. Existing mux cleanup and `host.api` calls over an open forwarded socket do not probe, so cleanup remains available when a wrapper cannot answer `-G`. (**Not in release 2026.12.16**)

A pane running a plain `ssh` command is not marked, because Seyal cannot tell where it goes.

For **Host key rejected**, verify the host key and update `known_hosts` as described below before choosing **Retry**. For **Failed**, check the sign-in, network or timeout error before retrying. (**Not in release 2026.12.16**)

A pane attached to a saved host can show a badge with the host name and managed connection state. A plain `ssh` command in a local pane does not add a badge. (**Not in release 2026.12.16**)

## Work with a saved host

Save the SSH hostname and account you already use. Replace the example values with your own:

```sh
seyal --ctl host.add '{"label":"Project server","host":"build.example.com","user":"alice"}'
```

The reply carries a `host_id` such as `h1`. Add `"port"` or `"identity_file"` when you need them. Saving a host connects to nothing and trusts nothing. `host.list` shows saved hosts and their last known state without touching the network.

### Trust the host key yourself

Seyal never trusts a host key for you. The first `host.check` or `host.connect` to a host your `~/.ssh/known_hosts` does not know fails with:

```text
host key is unknown or changed. Verify the fingerprint out of band and update known_hosts yourself; nothing was trusted automatically
```

This is the intended behavior. Get the fingerprint from the machine's owner or its console, compare it with what your SSH client shows (`ssh-keyscan HOST | ssh-keygen -lf -`), and add the key to `known_hosts` only when they match. Then retry with `force`, because a failed connection is remembered and not retried automatically:

```sh
seyal --ctl host.connect '{"host_id":"HOST_ID","force":true}'
seyal --ctl host.check '{"host_id":"HOST_ID"}'
seyal --ctl host.status '{"host_id":"HOST_ID"}'
```

### Read the check

`host.check` reports each step separately: `link`, `host_trust`, `authentication` and `platform`. On a machine without the remote Seyal runtime the last item, `seyald_installed`, is false and the overall `ok` is false. The earlier steps can all be true, and a plain SSH shell works. Seyal does not install anything on the remote machine.

`host.status` reports the connection state and whether it is stale. A lost managed connection reports `disconnected` in release 2026.12.16. On the development branch it reports `failed` with `error.code` set to `connection_dropped`. (**Not in release 2026.12.16**)

Use `host.connect` to reconnect after a drop. When you finish, `seyal --ctl host.disconnect '{"host_id":"HOST_ID"}'` closes the managed connection and its forwards.

### Known limit

`remote.exec` takes an SSH destination, not a saved host ID. It does not use the saved port or key, so it reaches the default port 22 of whatever name you give. Use a saved host for `host.connect` and the forwards below, and test `remote.exec` against a host that SSH can reach with plain settings.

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

## Kubernetes and other contexts

Release 2026.12.16 has no Kubernetes actions, settings or context labels. Run `kubectl` and your usual tools in a pane. Seyal does not read or change your kube context and does not warn about the wrong cluster. Until there is first-class support, put the environment in the pane or tab name so it is visible, and check the context with `kubectl config current-context` before a change that matters. Use a test cluster, not a production one, while you learn the setup.
