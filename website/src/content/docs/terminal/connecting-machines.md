---
title: Connecting machines
description: Use SSH from a pane or work with a configured SSH host.
---

## Open an SSH shell

Use your usual SSH command in a pane. Closing the Seyal window leaves the local shell running as long as its service stays up. If the SSH connection itself ends, reconnect and use whatever persistence your remote shell provides.

## See your connections

In release 2026.12.16, click **Connections** in the title bar when there is room for it. It opens the action palette filtered to `host.*`. If the button is hidden, open the palette with **Cmd+Shift+P** and type `host.`.

On the development branch, click the host chip at the foot of the visible sidebar or press **Cmd+Shift+K** (**Ctrl+Shift+K** on Linux) to open the dedicated **Connections** popover. The chip names this Mac or the focused pane’s location. The popover lists this Mac and your saved hosts, with active connections first. After a live service handoff, a pane whose location Seyal cannot confirm shows **Location unknown**. It is not listed under this Mac, Seyal doesn't read its folder, processes or repository on this Mac, and a broadcast that reaches it asks first. (**Not in release 2026.12.16**)

The development popover offers these actions. (**Not in release 2026.12.16**)

| State | Meaning | What the row offers |
|---|---|---|
| Connected | The managed connection is up | **Focus** (switch to a pane on that host, when one is open), **Open Pane** and **Forwards** (**Not in release 2026.12.16**) |
| Connecting | You asked for a managed connection and it has not answered | **Open Pane** (**Not in release 2026.12.16**) |
| Lost | The managed connection was up and its transport is gone | **Reconnect**, **Open Pane** (**Not in release 2026.12.16**) |
| Host key rejected | The managed connection rejected a host key. Nothing was trusted | **Retry**, **Open Pane** (**Not in release 2026.12.16**) |
| Failed | Managed sign-in, network or timeout failure, with the reason | **Retry**, **Open Pane** (**Not in release 2026.12.16**) |
| Saved | Saved, not connected | **Open Pane**, **Connect** (**Not in release 2026.12.16**) |

Left and Right choose among a row's actions, Enter runs the chosen one, and typing filters the list. Enter defaults to **Reconnect** or **Retry** for Lost, Failed and Host key rejected rows; press Right then Enter to choose **Open Pane**. A saved-host row shows its managed connection state and the label `user@host · ssh · state`. **Open Pane** is available regardless of that state and starts a new saved-profile SSH pane; it does not connect, reconnect, or change the managed status. The saved profile's **Forward agent** setting is explicit: off passes `-a`, on passes `-A`, and this setting takes precedence over `ForwardAgent` in SSH config; other applicable SSH config still applies. **Add Host…** opens the same form as the palette’s **Add Remote Host**. **Open SSH Pane Here…** asks for a destination and opens an SSH session beside the focused pane using `remote.session`, as before. (**Not in release 2026.12.16**)

For **Host key rejected**, verify the host key and update `known_hosts` as described below before choosing **Retry**. For **Failed**, check the sign-in, network or timeout error before retrying. (**Not in release 2026.12.16**)

A pane opened from a saved profile shows the saved name as its location; the separate managed connection state remains in the popover. While a plain `ssh` command you typed is running in a local pane, the location chip reads **name (likely)**: the saved host’s name when exactly one saved host matches what you typed, and otherwise the destination from the command. A matched host’s environment label shows too. Seyal reads this from the command alone, so it does not treat the connection as confirmed, and no forwards or files are offered for it. If any saved host with that name or `-o HostName` has a protected label, the pane is [protected](#environment-labels-and-protected-targets) while that `ssh` runs, whatever user or port you typed. This is a safety net, not a boundary. It sees only an `ssh` you run directly in the pane: not one behind `sudo`, later in a pipeline, inside a script or inside a terminal multiplexer. It misses a host that is not saved, a config alias saved under another name, and a command it cannot read. Broadcast that is already on does not ask again when a pane starts such an `ssh`. The chip goes back when `ssh` exits. Commands that only forward ports or query settings, and commands Seyal cannot read with certainty, add no location. (**Not in release 2026.12.16**) After a cold restart, a saved-profile pane restores as a local shell and shows **Last saved** location history; it does not reconnect automatically. (**Not in release 2026.12.16**)

### Find a host: search, favorites, recents and groups

(**Not in release 2026.12.16**) With nothing typed, the popover lists:

1. **Live**: this Mac and hosts whose managed connection is up, starting or just lost.
2. **Favorites**: hosts you marked.
3. **Recent**: the last five hosts you opened a pane from.
4. One section per group, in name order.
5. **Saved**: every other host.
6. **Kubernetes**: the contexts in your kubeconfig, when you have any. See [Kubernetes contexts](#kubernetes-contexts).
7. **Recent activity**: the last five remote calls on record. See [See what ran](#see-what-ran).

Each host appears once, in the first of these that fits.

Type to search. Hosts that match the label rank first, then those matching `user@host` (an OpenSSH alias saved as the host is found here), the group or a tag. A few letters are enough: the start of a word, or the first letters of several words in order (`frk` finds `edge-frankfurt`), work too. When two matches rank the same, a favorite comes first, then the host you opened most recently.

| Key | Does |
| --- | --- |
| Up, Down | Move the selection |
| Left, Right | Choose an action of the row |
| Enter | Run the chosen action |
| Cmd+Enter (Ctrl+Enter on Linux) | Open the selected saved host or Kubernetes context in a new tab |
| The palette favorite key, `palette.favorite_key` (default Ctrl+D) | Mark or unmark the selected host as a favorite |
| Esc | Close the popover |

Screen readers hear each row's section, group and favorite state. Each saved host also offers an **Add to Favorites** or **Remove from Favorites** action. In the command palette, every saved host is listed as **Open SSH: <name>**, which opens a pane on it beside the focused one.

Set a group and tags when you add or edit a host. A group is one name of up to 48 characters. Each host takes at most 8 tags, each of 1–24 letters, digits or `- _ . : /`:

```sh
seyal --ctl host.edit '{"host_id":"h1","group":"Production","tags":["web","eu-west"],"favorite":true}'
seyal --ctl host.list '{"group":"production"}'
seyal --ctl host.list '{"tag":"web","favorite":true}'
seyal --ctl host.list '{"text":"eu-"}'
```

`host.list` filters ignore case. Every filter you give must match. `text` looks in the label, host, user, group and tags. Group names that differ only in case are one group. `"group": null` removes the group. Opening a pane from a saved host records the time for **Recent**. Organizing a host is local data in `hosts.json`: it connects to nothing and never drops a live connection.

### Open a saved profile from the CLI

`remote.open_session` needs the stable `host_id` from `host.list`, a live pane anchor, and an explicit placement. `split` accepts `dir: right` or `down`; `new_tab` creates a tab in the anchor's workspace and does not take `dir`. (**Not in release 2026.12.16**)

The palette does not list `remote.open_session`; choose a saved profile in Connections, which supplies the required host and pane IDs. (**Not in release 2026.12.16**)

| Placement | Example | Availability |
|---|---|---|
| Split right | `seyal --ctl remote.open_session '{"host_id":"HOST_ID","pane":"PANE_ID","placement":"split","dir":"right"}'` | **Not in release 2026.12.16** |
| New tab | `seyal --ctl remote.open_session '{"host_id":"HOST_ID","pane":"PANE_ID","placement":"new_tab"}'` | **Not in release 2026.12.16** |

This starts an SSH child using the saved profile and normal system SSH configuration. An unknown or changed host key follows the ordinary SSH check inside the pane. Verify its fingerprint out of band and update `known_hosts`; Seyal adds no trust override. The saved-profile pane handoff is limited to the same-version live service: while such a pane is active, live daemon handoff returns `busy`. Cold restart restores the layout and historical location without reconnecting. (**Not in release 2026.12.16**)

## Work with a saved host

Save the SSH hostname and account you already use. Replace the example values with your own:

```sh
seyal --ctl host.add '{"label":"Project server","host":"build.example.com","user":"alice"}'
```

The reply carries a `host_id` such as `h1`. Add `"port"`, `"identity_file"` or `"forward_agent":true` when you need them. Add `"identities_only":true` to offer that host only the key files you name (SSH's `IdentitiesOnly`), not every key loaded in your agent. (**Not in release 2026.12.16**) For a saved-host pane, `forward_agent` controls agent forwarding. False (the default) passes `-a`, even if SSH config says `ForwardAgent yes`. True passes `-A`. Other applicable SSH config settings still apply. (**Not in release 2026.12.16**) Saving a host connects to nothing and trusts nothing. `host.list` shows saved hosts and their last known state without touching the network.

### Import hosts from your SSH config

**Import from SSH Config…** at the foot of the Connections popover lists the hosts in `~/.ssh/config`, or in the file the `remote.ssh_config_path` setting names. Seyal follows `Include` lines (globs and relative paths resolve under `~/.ssh`), skips wildcard and negated `Host` patterns and says how many it skipped, and asks your own `ssh -G <alias>` for each host's settings. Each host shows one of these statuses (**Not in release 2026.12.16**):

| Status | Meaning |
|---|---|
| New | Not saved yet. Ticked by default; untick it to leave it out |
| Already saved | A saved host has this alias, or points at the same host, user and port |
| Not imported | A saved host already uses this alias or name for another machine. Seyal never overwrites it |
| Skipped | ssh could not report it, or a value cannot be saved (the reason is shown) |

Nothing is saved until you press **Import N Hosts**. A summary then says what was imported. Up and Down move, Space or Enter ticks a row, and Escape goes back to the host list. (**Not in release 2026.12.16**)

An imported host keeps its alias. Its panes and connections run `ssh <alias>`, so your config, including `Match` rules, `ProxyCommand` and every `IdentityFile`, keeps applying, and a later change to the config takes effect without importing again. A host imported from a file other than `~/.ssh/config` connects with `ssh -F <file> <alias>`. A field you later set with `host.edit` (user, port, identity file, jump host, keepalive) is passed as well and wins. The saved **Forward agent** choice starts as the config's `ForwardAgent` value and stays explicit, as for any saved host. `host` holds the HostName at import time for display. To point the host somewhere else, clear the alias with `host.edit {"host_id":"h1","ssh_alias":null}` first. (**Not in release 2026.12.16**)

Reading the config makes no SSH connection: `ssh -G` prints the settings and exits. It does evaluate your config the way `ssh` would, so a `Match exec` line runs its local command and `CanonicalizeHostname` can look a name up in DNS. (**Not in release 2026.12.16**)

From the CLI, `host.import_ssh_config` is a dry run unless you pass `confirm` with the aliases you chose. Seyal keeps at most 256 saved hosts. An import that would go past that limit saves nothing and returns the error `limit`. (**Not in release 2026.12.16**)

```sh
seyal --ctl host.import_ssh_config '{}'
seyal --ctl host.import_ssh_config '{"confirm":true,"select":["build","nas"]}'
```

### Export saved hosts as SSH config

`host.export_ssh_config` writes saved hosts as an OpenSSH config snippet, each block marked with the saved host it came from. Without `path` the snippet is returned as text. For a host imported from your ssh config, the snippet holds the settings the local `ssh -G` reports for its alias (no SSH connection), so it stands on its own. With `path` it is written to a new file; only you can ask for that, while a granted agent gets the text. Seyal refuses a file that exists and never writes `~/.ssh/config`, so you review the snippet and copy what you want. Pass `host_ids` to export only some hosts. Hosts exported and imported again point at the same machines with the same settings; their names become config-safe aliases, so `build box` comes back as `build-box`. (**Not in release 2026.12.16**)

```sh
seyal --ctl host.export_ssh_config '{"path":"/path/to/seyal-hosts.conf"}'
```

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

`host.check` reports each step separately: `link`, `host_trust`, `authentication` and `platform`. On a machine without the remote Seyal runtime the last item, `seyald_installed`, is false and the overall `ok` is false. The earlier steps can all be true, and a plain SSH shell works. Seyal does not install anything on the remote machine. `host.check` and `host.ports` log in to the machine with your SSH identity, so a client that holds a limited token needs `control` scope for them (the shared MCP profile includes it; a read-only token does not). From your own terminal with `seyal --ctl` nothing changes.

`host.status` reports the connection state and whether it is stale. A lost managed connection reports `disconnected` in release 2026.12.16. On the development branch it reports `failed` with `error.code` set to `connection_dropped`. (**Not in release 2026.12.16**)

Use `host.connect` to reconnect after a drop. When you finish, `seyal --ctl host.disconnect '{"host_id":"HOST_ID"}'` closes the managed connection and its forwards.

### Known limit

`remote.exec` takes an SSH destination, not a saved host ID. It does not use the saved port or key, so it reaches the default port 22 of whatever name you give. Use a saved host for `host.connect` and the forwards below, and test `remote.exec` against a host that SSH can reach with plain settings.

## Upload and download files

Seyal moves a file between this Mac and a saved host without a file manager. Both directions use `host.copy_to` and `host.copy_from`: the copy is checked with a sha256 checksum, goes through a temporary `.seyal-part` file and is renamed only when the checksum matches, and a file that already exists is never replaced. Names with spaces and non-English letters work. (**Not in release 2026.12.16**)

- **Upload.** Drop one or more files on a pane that was opened from a saved host. A card names the host, the folder on it and each file, and nothing is sent until you choose **Upload**. The folder is the host's `upload_dir` (set it with `host.edit '{"host_id":"h1","upload_dir":"/srv/inbox"}'`, absolute or starting with `~/`), or your home folder there when it is not set. Seyal never asks the host for its current directory, because that would run a command you did not ask for. A drop on a local pane, or on a pane whose place Seyal does not know, still types the file's path, as before. A folder is refused.
- **Download.** Choose **Download from Host…** in the pane's context menu in the sidebar, or search for "Download from" in the command palette. Type the file's path on the host (`~/` means your home folder there) and the folder to save it in; the folder starts as your Downloads folder, or your home folder when there is none. The file keeps its name from the host.
- **Progress and cancel.** While a copy runs the palette shows **Cancel Upload** or **Cancel Download** with the percentage. Cancelling stops after the chunk in flight. The partial file stays, named `<name>.seyal-part` next to the target (on the host for an upload, here for a download), so it is never mistaken for the finished file, and repeating the copy continues from it.
- **Size limit.** The setting `remote.transfer_max_bytes` (default and maximum 4 GB) refuses a larger file before anything is sent.
- **Sign-in.** A copy uses the host's own connection, so a host that asks you to sign in again, for example with a second factor, asks again. Copying is not tied to the managed connection feature.
- **Record.** Every copy is in the local record of remote activity (see "See what ran"), with its paths, size and outcome. The commands a copy runs on the host are in the table under "What Seyal runs on the remote machine".

From a script, `host.copy_from` takes `local_path`, or `folder` to keep the host's file name. Outside the window, the local side must be inside a folder allowed by `files.roots`. The window's own confirmation counts as the permission for that one file's folder, and a token, a grant or an approved call never gets it.

## What Seyal runs on the remote machine

Seyal runs a command on a remote machine only when you, or an agent you granted that host, ask for it. That means `host.check`, `host.exec`, `host.api`, `host.ports`, a copy or one of the `remote.*` command actions, or an action that you point at a saved host and that calls one of those, such as `files.list` with a `host_id`. Connecting, checking status, listing hosts, opening or closing a forward and opening the Connections popover run no remote command. A saved-host pane opens only your login shell. The remote shell history holds only what you type there. On a host saved with `"managed_control":false`, `host.connect` first checks whether your own connection sharing (see below) is already up for the host. If it isn't, it signs in and closes the connection again. That proves the key and host trust work, without running a command. The full list of commands is on [What Seyal protects](/configure/security/#what-seyal-runs-on-your-machines). (**Not in release 2026.12.16**)

### See what ran

Seyal keeps a record of each remote action call on this computer: when it ran, who asked (you, or the agent grant that asked), the host, the exact command, API method or copied paths, and how it ended. It never records command output or what you type in a pane. It masks text shaped like a credential (`password=…`, `token: …`, common API key formats). A secret passed another way, such as a bare command-line argument, is not recognised, so keep secrets out of remote commands. Opening a saved-host pane and opening or closing a forward (`forward.open`, `forward.socket`, `forward.close`) are recorded too. When Seyal closes a forward because the agent grant that opened it ended, the entry names the grant and the reason (`"kind":"system","reason":"grant_ended"`). Connecting, checking status and disconnecting are not recorded. A call that fails, for example for an unknown host, is still recorded with its error. A call that Seyal refused before it ran (missing permission) is not.

```sh
seyal --ctl activity.remote_list '{"host_id":"HOST_ID","limit":20}'
seyal --ctl activity.remote_export '{"since":1796083200000}'
```

The Connections popover shows the last five entries under **Recent activity**: the command, then the host, the action, who asked (`you`, or `agent` and the grant), how it ended and how long ago. A dot's colour repeats the outcome that the words give. The rows are read-only. Type a host's name in the search field to see the last five entries for that host, listed under it. The popover looks through at most the newest 200 entries; use `activity.remote_list` with `host_id` for older ones. The popover reads the record when it opens and does not update while it is open. If the record has unreadable lines, the section title says how many were skipped.

`activity.remote_list` shows the newest entries first. Filter by `host_id` (saved hosts; `remote.*` calls to an ssh destination carry `host` instead), by `caller` (`"person"`, `"agent"` or a grant id, which also matches calls you approved for that grant) and by `since` (milliseconds). If Seyal could not write an entry, the reply says so in `write_error`. `activity.remote_export` returns JSON Lines a page at a time: pass the reply's `next` as `after` until it is `null`. An agent grant limited to some hosts or panes cannot read the record. The record stays on this computer in `remote-activity.jsonl` in Seyal's app data, readable only by you. It is kept to `remote.activity_max_bytes` and `remote.activity_max_days`, and the oldest entries go first. If a crash cuts the last line, the readable entries still show and the reply counts the unreadable lines as `damaged`. (**Not in release 2026.12.16**)

### Share one sign-in across panes

Seyal does not hold a connection for saved-host panes. Each pane runs your `ssh`, so your own SSH config decides whether panes share a connection. To sign in once (for example, one MFA prompt) and reuse it for later panes to the same host, turn on connection sharing for that host in `~/.ssh/config`:

```text
Host build.example.com
  ControlMaster auto
  ControlPath ~/.ssh/cm-%C
  ControlPersist 10m
```

The first pane signs in and later panes reuse its connection until `ControlPersist` runs out. End it early with `ssh -O exit build.example.com`. Keep the `ControlPath` short: a Unix socket path must stay under about 100 characters. (**Not in release 2026.12.16**)
## Hosts you type

On the development branch, when you run `ssh` yourself in a local pane, or open an address you typed, and it stays up for 30 seconds, Seyal remembers it so you can open it again. This is on by default. (**Not in release 2026.12.16**)

- **Kept:** user, host, port, jump host and the paths of a key (`-i`) or config (`-F`) file, in one file on this computer. At most 50.
- **Never kept:** key contents, passwords, the remote command and other options. An entry says when you used others.
- **Missed:** ssh inside a script, `sudo`, `tmux` or another host, and anything that ends within 30 seconds or happens while no window is looking.
- **Your control:** turn it off under **Settings > General > Connections > Remember hosts I type** (`connections.remember_typed`), which hides the list and records nothing more. `seyal --ctl host.typed_list` shows the entries, and `seyal --ctl host.typed_remove '{"all":true}'` deletes them.

## Environment labels and protected targets

The development branch labels a pane with the environment it works on and protects the ones that matter. (**Not in release 2026.12.16**)

- **Labels.** Seyal ships `dev`, `staging` and `prod`. Give a saved host its own label with `"environment":"prod"` in `host.add` or `host.edit`, or label whole groups and Kubernetes contexts in your configuration file. The pane header and the tab's row in the sidebar show the label in its colour with its name. An SSH pane on the same destination as a saved host takes that host's label.
- **Protected targets.** Only `prod` is protected out of the box. A protected pane shows a lock with its label, and the word **Protected** in its header where there is room. There, a paste of several lines always asks first and names the label, even inside a program that takes pasted text as data. Turning broadcast on in a tab with a protected pane, or adding one to a broadcast, opens a check that names each protected pane. Typing is never intercepted, and a single line pastes as usual.
- **Agents.** An agent's or token's input and commands on a protected pane or host, including prompts and keys sent to an agent that runs in one, are refused with `protected_target`, unless you issued its grant with `"protected":true` (for example `seyal --ctl token.issue '{"label":"release agent","kind":"agent","subject":"release","scopes":["read","input","control"],"ttl_secs":3600,"protected":true}'`). A pane's own agent can still work in its own pane. Such an agent or token cannot turn broadcast on over a protected pane either.
- **One switch.** Turn all of this off under **Settings > General > Connections > Protect production targets** (`connections.protection`); the labels still show.

```toml
[environments.prod]
display = "Production"
groups = ["Production"]
contexts = ["prod-eu"]

[environments.dr]
color = "#225588"
protected = true
```

A table with a bad value is left out whole and listed by `seyal --ctl config check`. See the [Connections settings](/configure/config-reference/#connections).

## SSH keys

Seyal has no key store, and it never stores a private key or a passphrase. Your keys stay where they already are: key files in `~/.ssh`, your SSH agent (including a password manager's or a hardware key's agent), the macOS Keychain through `ssh-add --apple-use-keychain`, and your kubeconfig for Kubernetes. Seyal shows them and runs your own `ssh-keygen` and `ssh-add` for you. (**Not in release 2026.12.16**)

Open the Connections popover and choose **SSH Keys…** to see:

- each key pair in your key folder, with its type, fingerprint and comment;
- whether the key has a passphrase and whether an agent holds it;
- which saved hosts would offer it.

**Create SSH Key…** opens a pane running `ssh-keygen` for a new Ed25519 key, and you type the passphrase there. **Add to Agent** (on a Mac, **Add to Agent and Keychain**) opens a pane running `ssh-add` for a key. On a Mac it also saves the passphrase in your Keychain. You type a passphrase into the tool itself: Seyal never reads, keeps or logs it. (**Not in release 2026.12.16**)

The same actions work from the CLI or an agent:

```sh
seyal --ctl sshkey.list
seyal --ctl sshkey.generate '{"comment":"laptop","pane":"PANE_ID","placement":"split"}'
seyal --ctl sshkey.add_to_agent '{"file":"~/.ssh/id_ed25519","pane":"PANE_ID","placement":"split"}'
```

- `sshkey.generate` refuses a file that already exists, or whose `.pub` exists. Without `file` it picks the first free name: `id_ed25519`, then `id_ed25519_2`, and so on.
- `type` can be `ed25519` (the default), `ecdsa` or `rsa`, with `bits` for the last two.
- `keychain:true` on `sshkey.add_to_agent` works on macOS only.

(**Not in release 2026.12.16**)

Listing keys runs only programs on this computer, and nothing in the background. It starts no new program after 20 seconds and marks the listing `incomplete`:

- `ssh-keygen -l` reads each `.pub` file.
- `ssh-keygen -y` with an empty passphrase tells whether a private key has one. Seyal discards its output and never opens the private key file itself.
- `ssh-add -l` asks your agent which keys it holds.
- `ssh -G` prints what your SSH config gives each saved host, without connecting. Like any `ssh` run, it still runs a `Match exec` command in your config.

The agent is the one in `SSH_AUTH_SOCK`, plus any `IdentityAgent` socket your SSH config names for a saved host (an external agent). Seyal lists keys from `~/.ssh` unless you set `remote.ssh_key_dir` to another absolute path or one starting with `~/`. Set `remote.ssh_keygen_path` and `remote.ssh_add_path` to use other programs. (**Not in release 2026.12.16**)

## Install a public key on a saved host

`host.install_key` adds one of your public keys to `~/.ssh/authorized_keys` on a saved host. That changes a file on the other machine, so Seyal shows you the command first and runs nothing until you confirm. (**Not in release 2026.12.16**)

```sh
# 1. Preview: the exact command, the host and the key's fingerprint. Nothing runs, no connection is made.
seyal --ctl host.install_key '{"host_id":"HOST_ID","public_key_file":"~/.ssh/id_ed25519.pub"}'
# 2. Confirm: opens a pane that runs that command.
seyal --ctl host.install_key '{"host_id":"HOST_ID","public_key_file":"~/.ssh/id_ed25519.pub","confirm":true,"fingerprint":"SHA256:...","pane":"PANE_ID","placement":"split"}'
```

- The pane runs your own `ssh-copy-id` (set `remote.ssh_copy_id_path` for another program). For a host imported from an ssh config file other than your default one, the command carries `-F <file>`, which needs an `ssh-copy-id` from a recent OpenSSH. If it is not found, the pane runs one short `sh` command through `ssh`. The preview says which, and shows the command word for word.
- You answer the host's password or passphrase prompt in that pane. Seyal never reads, keeps or logs it.
- The key is added only if its line is not already there, so a second run leaves one line. The `sh` fallback creates `~/.ssh` with mode 700 and sets `authorized_keys` to mode 600.
- `public_key_file` must be a public key (`.pub`) of one line. `confirm` needs the preview's `fingerprint`, so a key changed in between is refused.
- A confirmed install is written to the [local record of remote activity](#see-what-ran) with the command and the fingerprint. A preview is not.
- An agent needs a grant that names the host and the pane, and names `host.install_key` in its `actions`: the ready-made agent profiles do not include it. It cannot be scheduled.
- Removing keys from a host is not part of this.

## Preview a service on that machine

If a development server on the remote machine listens on port 3000, you can open a local loopback forward and view it at `http://127.0.0.1:4300`. Use a free local listen port.

```sh
seyal --ctl host.ports '{"host_id":"HOST_ID"}'
seyal --ctl forward.open '{"host_id":"HOST_ID","direction":"local","listen_port":4300,"target_port":3000}'
seyal --ctl forward.list '{"host_id":"HOST_ID"}'
```

Close the forward with `forward.close` and its returned `forward_id`. For file transfers, `host.copy_to` and `host.copy_from` verify the copy and require an explicit choice to overwrite. If the host has a compatible Seyal runtime, use `host.api` to call supported actions there.

### Save forwards and a SOCKS proxy

(**Not in release 2026.12.16**) A saved host can keep forward rules, so a port you use every day opens with one press, or opens by itself when the host connects. There are three kinds:

| Kind | `kind` | What it does |
|---|---|---|
| Local | `local` | A port on this machine reaches `target_host:target_port` as the remote machine sees it |
| SOCKS | `dynamic` | A SOCKS proxy on this machine; connections through it leave from the remote machine |
| Remote | `reverse` | A port on the remote machine reaches `target_host:target_port` on this machine |

In the Connections popover, a connected saved host, or one with rules, offers **Forwards**. Its view lists each rule and each open forward with its state: open, failed with the reason, or closed. Up and Down choose a row, Left and Right choose its action, Enter runs it and Esc goes back to the hosts. A closed rule offers **Open** while the host is connected, plus **Edit** and **Remove**. An open forward offers **Close**. A local forward also offers **Browser**, which opens `http://127.0.0.1:PORT/` in your browser only when you choose it. **Add Forward…** saves a new rule. While forwards are open on any saved host, the host chip shows how many in all.

From a terminal:

```sh
seyal --ctl forward.rule_add '{"host_id":"HOST_ID","kind":"dynamic","listen_port":1080,"label":"proxy","auto_start":true}'
seyal --ctl forward.rule_list '{"host_id":"HOST_ID"}'
seyal --ctl forward.open '{"host_id":"HOST_ID","rule_id":"r1"}'
seyal --ctl forward.open '{"host_id":"HOST_ID","direction":"dynamic","listen_port":1081}'
```

Point a browser or `curl --socks5-hostname 127.0.0.1:1080` at the proxy. `forward.rule_edit` changes a rule; an open forward keeps its old settings until it is opened again. `forward.rule_remove` deletes a rule and closes its forward. A host keeps at most 16 rules. They are stored in `hosts.json` with the host and hold no secrets.

Rules marked `auto_start` open when `host.connect` brings up a managed connection, and the `host.connect` reply lists each one's result. A rule that cannot open stays closed and reports why, and the connection still succeeds. `host.disconnect` closes every forward on the host. Local and SOCKS forwards listen on this machine's loopback address, and a Remote forward on the remote machine's; listening on every interface (`expose`) needs the `approve` scope.

Before asking ssh for a forward, Seyal checks the local port. If it is taken, the call fails with `port_in_use` and names the holder, either another Seyal forward or the process and its pid, and nothing opens. The same host, kind and port asked twice is `conflict`. `forward.list` lists what is open, and `"include_ended":true` adds the most recent forwards that closed or failed, with the reason.

Forwards ride the host's managed ssh connection and run no command on the remote machine. If Seyal ends without closing them, for example after a crash, the next start cancels them through the old connection. `forward.list` with `include_ended` reports each one with the reason `stale_after_restart`. Revoking an agent's grant closes the forwards that agent opened, including ones it opened from a rule; forwards you opened stay open.

**Not in release 2026.12.16.** A call made with a token keeps that token's limits on the other machine. It holds the same scopes there and can run only the action you named. If the token is limited to some sessions, panes or hosts here, it reaches none on the other machine. A token also cannot use the other machine's clipboard, erase its timeline or change its key bindings. Revoking the token also stops the jobs, agents and sessions it started there. If that machine cannot be reached, Seyal tries again, and the machine stops them itself when the token expires. `host.list` shows how many such notices a machine is still waiting for (`grants_ending`), and `token.list` names the machines for each token (`ending_on_hosts`). Seyal also tells a machine you have since removed from the list, but stops trying if it refuses the login. For access given by the `mcp.grant` setting, which does not expire, the machine stops them 30 days after the last call. Programs started with `host.exec` keep running. Update Seyal on both machines: an older one answers such a call with `missing_feature` and runs nothing. Calls you make yourself from the window or a terminal outside Seyal work with either version.

## Recover a dropped connection

If a remote write returns `outcome_uncertain`, inspect the remote state before retrying. A lost response can follow a successful write. See [CLI error handling](/reference/cli/) and the [upgrade notes](https://github.com/seyal-org/seyal/blob/v2026.12.16/docs/upgrade.md).

## Kubernetes and other contexts

Release 2026.12.16 has no Kubernetes actions, settings or context labels. Run `kubectl` and your usual tools in a pane. Seyal does not read or change your kube context and does not warn about the wrong cluster. Until there is first-class support, put the environment in the pane or tab name so it is visible, and check the context with `kubectl config current-context` before a change that matters. Use a test cluster, not a production one, while you learn the setup.

### Kubernetes contexts

The development branch can list your Kubernetes contexts, open a pane on one, and tell you which context a pane is on. (**Not in release 2026.12.16**)

In the window (**Not in release 2026.12.16**):

- **Connections popover.** A **Kubernetes** section lists each context with its cluster, its default namespace and which one is current. **Open Pane** opens a shell on that context beside the focused pane. Cmd+Enter (Ctrl+Enter on Linux) opens it in a new tab. Typing in the search field finds a context by its name, cluster or namespace. Seyal reads the list with your kubectl each time the popover opens. If kubectl is not installed or you have no contexts, there is no section. If kubectl cannot read your kubeconfig, the section says so.
- **Pane badge.** A pane opened on a context shows the context and namespace after its title, for example `prod · payments`. If you switch context or namespace inside that pane (`kubectl config use-context`, `kubectl config set-context --current`), the badge says `unknown` from then on, because Seyal no longer knows where the pane is. A shell startup file that sets its own `KUBECONFIG` is not noticed: the badge then shows the context the pane was opened on until a Kubernetes tool runs there. While kubectl, k9s or another of your `kube.tools` programs runs in any pane, that pane shows the context the program is using. If Seyal cannot tell, the badge says `unknown`. Other panes have no badge. Two panes on different contexts show different badges.

From the CLI and for agents:

| Task | Example | Availability |
|---|---|---|
| List contexts | `seyal --ctl kube.contexts '{}'` | **Not in release 2026.12.16** |
| Open a pane on a context | `seyal --ctl kube.open_pane '{"context":"staging"}'` | **Not in release 2026.12.16** |
| Choose the namespace too, in a new tab | `seyal --ctl kube.open_pane '{"context":"staging","namespace":"payments","tab":true}'` | **Not in release 2026.12.16** |
| Ask which context a pane is on | `seyal --ctl kube.pane_context '{"pane":"PANE_ID"}'` | **Not in release 2026.12.16** |

### Pods

Choose **Pods…** on a context row in the Connections popover to see the pods of one namespace. (**Not in release 2026.12.16**)

- **What it shows.** The context and namespace at the top, then one row per pod with its name, status, ready containers, restarts, age and node. The status is always written out; the dot only adds colour (green for Running and Completed, amber for Pending and ContainerCreating, red for anything else). The namespace starts as the context's own, or `default`. Choose **Namespace…** to type another one.
- **When it asks the cluster.** Only when you open the view, change the namespace or choose **Refresh**. There is no timer and nothing refreshes by itself. A failure shows one line with the reason and no rows. If the namespace has more pods than are listed, a line says how many more.
- **Actions on a pod.** **Shell** opens a pane running `kubectl exec -it` in the pod. **Logs** opens a pane that follows the pod's log. **Forward…** asks for ports (`8080:80`, or one port for both) and opens a pane running `kubectl port-forward`. Each names the context and namespace shown, never your current one. A pod with several containers uses kubectl's default container. Enter runs the highlighted action beside the focused pane, and Cmd+Enter (Ctrl+Enter on Linux) opens it in a new tab.
- **A forward ends with its pane.** Close the pane and the forward is gone. It listens on this machine only (`127.0.0.1`) and shows in `forward.list` as a `kube` forward.

What Seyal does and does not do:

- **Reads only names, locally.** Seyal runs your own `kubectl config view`. That command merges your kubeconfig files, reads only local files, runs no login plugin and never contacts a cluster. Seyal keeps the context, cluster, user and namespace names. It never reads, shows or stores tokens, certificates or login settings. Set the kubectl program and the files in the [Kubernetes settings](/configure/config-reference/#kubernetes).
- **Never changes your kubeconfig.** `kube.open_pane` splits the focused pane, or opens a tab with `"tab":true`. The new shell gets its own `KUBECONFIG`: a small private file that selects the context (and namespace), followed by your own files. Your global current context and your other panes stay as they are. Seyal deletes that file when the pane's session ends. While such a pane is open, a live service handoff returns `busy`; use a cold restart.
- **Says unknown rather than guessing.** `kube.pane_context` answers `open_pane` for a pane that `kube.open_pane` started. It answers `process_environment` when one of your `kube.tools` programs (kubectl, k9s, helm, oc by default) is running in front of the pane's shell: Seyal reads that program's context from its environment. Otherwise it answers `unknown`. It looks only when asked, so nothing runs while you are not using it.

Known limits:

- A shell startup file that sets `KUBECONFIG` replaces the pane's own setting. While a Kubernetes tool runs, `kube.pane_context` reports what that tool actually uses.
- Flags on a single command, such as `--context`, are not read.
- The badge follows the program in front of the shell. A plain shell that was not opened with `kube.open_pane` has no badge, even after you run `kubectl` in it, because the next command may use another context.
- Seyal cannot read the environment of another user's programs. On macOS it also cannot read the environment of Apple's own programs. In those cases a pane reports `unknown`, or the context it was opened on.
