---
title: Connecting machines
description: Use SSH from a pane or work with a configured SSH host.
---

## Open an SSH shell

Use your usual SSH command in a pane. Closing the Seyal window leaves the local shell running as long as its service stays up. If the SSH connection itself ends, reconnect and use whatever persistence your remote shell provides. When the integrated local shell returns to its prompt after SSH disconnects, arrow-key history and terminal scrolling resume.

## See your connections

Seyal has two surfaces for your hosts.

| Surface | Open it with | Use it to |
|---|---|---|
| **Quick Connect**, a card over the window | **Cmd+Shift+K** (**Ctrl+Shift+K** on Linux) | Find a host, or type an address, and connect |
| **Connections**, a view over the panes | **Cmd+Option+Shift+K** (**Ctrl+Alt+Shift+K** on Linux), the sidebar’s **Connections** row (**not in release 1.0.0**, where it shows the host name), or **Manage Connections** | Keep hosts, groups, forwards, keys and records in order |

In the palette, **Connections** opens Quick Connect and **Manage Connections** opens the view. Add, edit or remove a host using its menu and fields. The CLI and agents can still run those actions. Opening, searching and browsing either surface makes no remote connection.

The chip in the sidebar names this Mac or the focused pane’s location. After a live service handoff, a pane whose location Seyal cannot confirm shows **Location unknown**. It is not listed under this Mac, Seyal doesn't read its folder, processes or repository on this Mac, and a broadcast that reaches it asks first.

### Connect by typing an address

1. Press **Cmd+Shift+K**.
2. Type an address, as `user@host`, or `user@host:2222` for another port.
3. Press **Return** to go to a matching pane or start `ssh` in a new tab.

**Cmd+Return** also opens a new tab. **Option+Return** opens a split to the right. (On Linux: Ctrl+Return and Alt+Return.)

You can paste a whole `ssh` command instead. Quick Connect shows what it read, for example **Read as** `user deploy`, `host web.example.com`, `port 2222`. **Connect** then runs what you pasted, with nothing added; only a `~/` in front of a `-F` or `-E` file is written out in full, as your shell would. A saved host with that name does not take its place. **Save as Host…** carries the port and key into a new host. Text that a shell would read as more than one command is refused, and so is a password in an address.

Wherever **Return** opens, runs or saves something, Seyal takes your text exactly or not at all. A field refuses several lines at once, text that is too long, and text with a tab or an invisible, control or direction character (**It holds characters that cannot be shown**). One trailing newline is dropped, and a line that ends in a backslash joins the next one. An address or command can be up to 4096 bytes. Lists find names in any script and in either letter case. A letter that only looks like another is not that letter, and only a plain space parts words.

An `ssh` command you paste runs as written. An option in it, such as agent forwarding or a `ProxyCommand`, applies. So only you can run it. An agent cannot.

### Your SSH config hosts, before you save anything

With no saved hosts, Quick Connect lists the SSH config aliases under **From your SSH config** with the file's path and the first literal settings it can identify. Settings that require SSH to resolve are left blank. **Return** reuses an open pane or connects with `ssh <alias>` in a new tab. It saves nothing. When `remote.ssh_config_path` names another file, the row opens with that file (`ssh -F <file> <alias>`).

**Save These Hosts…** saves them so you can add groups, labels and forwards. **Save as Host…** on a host of another config file opens that import with the one host ticked, so what is saved still reads that file. With neither, the card offers **New Host…** and **Choose an SSH Config File…** (a file chooser on macOS, the setting on Linux); **Tab** moves between them. Once you have saved hosts, the config's other hosts are not listed until you type. Typing in the card, or under the **SSH** pill, lists the matching ones that no saved host stands for, under **From your SSH config** after your saved matches. Seyal reads the config for this at most once in five minutes, and not when the card opens. A file with many aliases is read in parts, and nothing from it is listed until all are in. If part of it cannot be read, **Return** runs an exact name as you typed it rather than picking a weaker match. **Save as Host…** of an `ssh` command without `-F` reads the default config, not the other file.

Listing them runs no `ssh`, so no `Match exec` line runs.

### Find a host in Quick Connect

With nothing typed, Quick Connect lists these sections.

| Section | What it holds |
|---|---|
| **Open now** | Hosts that have a pane |
| **Recent** | The last five: saved hosts you opened, hosts you typed and Kubernetes contexts |
| **Favorites** | Hosts you marked, not already listed |
| **Saved hosts** | Your saved hosts, only when none of the above has anything |

Typing searches names, addresses, groups, tags and environment labels, and lists matching saved hosts that are not in a section. Every word must match. A name that starts with what you typed ranks first. If nothing else matches, letters of a name in order also count, so `frk` finds `edge-frankfurt`. Opening Quick Connect or Connections also checks, on this computer only, that connections shown as up still are. An IP literal or text with a user or port is an address. A saved host is picked only if it goes there.

Names that differ only in upper and lower case, such as `Db` and `db`, are different names. Type one exactly to pick it. Text that matches both and neither exactly picks nothing until you choose, and neither do two saved hosts that match equally but go different ways, for example by another jump host, key or port.

Return can wait for an exact match in your SSH config, recent Kubernetes contexts or remembered hosts. For an address, it waits up to 1.5 seconds for Kubernetes. A failed list is tried twice. If your SSH config holds the typed name or is too large to list, **Return** uses the typed name. An explicit port is kept.

| Key | Does |
|---|---|
| Up, Down | Move the selection |
| Return | Go to the matching pane or connect in a new tab |
| Cmd+Return (Ctrl+Return on Linux) | Connect in a new tab |
| Option+Return (Alt+Return on Linux) | Connect in a split to the right |
| Tab or Cmd+K (Ctrl+K on Linux) | What the selected host can do. Where a row has buttons, Tab moves through them |
| Cmd+I (Ctrl+I on Linux) | The host's details |
| Ctrl+D, or your `palette.favorite_key` | Add to or remove from Favorites |
| Esc | Close |

A host in trouble says so. While it signs in for its forwards, the row offers **Cancel**. After its `ssh` ended, it reads, for example, **ssh ended 2 minutes ago. Likely no answer.** and offers **Retry**. It also offers **Show Output** while the pane is still there.

### Words that narrow the list: ssh, k8s, forward

Type a word on its own, in Quick Connect or in the command palette, then press **Space** or **Tab**. The word becomes a pill and the list shows only that kind of thing. **Backspace** in an empty field removes the pill, and **Esc** goes back. The words work only there, never in a terminal pane.

| Words | Pill | What you can do |
|---|---|---|
| `ssh`, `host` | SSH | Search saved hosts, type an address, or find a command about hosts and keys. **Tab** on a host lists its actions |
| `k8s`, `kube`, `kubectl` | Kubernetes | Pick a context, then a namespace: **Open Shell** or **Pods…**. Only **Pods…** asks the cluster. Part of a context's name searches the list and **Return** opens the first match; a name typed exactly is always first. A namespace that is not listed opens as you typed it |
| `forward`, `fwd` | Forward | Pick a host, then a port. Turn a saved forward on or off, or start a new one from a port |

A pasted `ssh staging-web` makes no pill: it runs as pasted.

Change the words in your configuration file. A list replaces the shipped words for that scope, and `words = []` switches them off. See [Settings](/configure/config-reference/).

```toml
[palette.scopes.ssh]
words = ["ssh", "host", "box"]
```

`seyal --ctl palette.scopes` lists the words in force.

### The Connections view

Press **Cmd+Option+Shift+K**. The view covers the panes, and the sidebar and title bar stay. The programs in the panes keep running, and what you type goes to the view, not to a pane. **Done** or **Esc** closes it.

The left rail lists **All Hosts**, **Favorites**, **Recent**, **Open Now**, your groups, and under **More**: **Kubernetes**, **Forwards**, **SSH Keys**, **Activity** and **Agent Access**. In a narrower window the rail becomes a menu, and in a very narrow one the view shows one thing at a time.

**Not in release 1.0.0.** See [what changed in Connections](/help/release-status/#connections) for page tabs, host settings, namespace selection, forwards and keys.

In the list, search **Find a host, group or tag**. Click a group heading to fold it. Hosts without a group are under **No group**. **Tab** also reaches the **+** beside **Groups** and, on **Recent**, the **Remember hosts I type** switch. **Cmd+K** on a typed host under **Recent** lists **Save as Host…** and **Remove**. After the wheel, the selection is on a row that shows. The host you are on stays chosen and listed when it leaves the page, for example when its last pane closes on **Open Now**. If it is removed, nothing is chosen until you choose again, and what you had typed for it is not saved anywhere else.

- **Several hosts.** Hold **Shift** with Up or Down, or Cmd-click or Shift-click, then use **Group…** or **Label…**. Removing a protected label from hosts asks first. From the keyboard, **Tab** reaches those two buttons, and **Cmd+K** (**Ctrl+K** on Linux) lists them.
- **Groups.** A group's menu has **Rename Group…**. Renaming a group that an environment label covers is refused unless the same label covers the new name, so a rename never removes protection.
- **The `···` menu** has **Save Hosts from SSH Config…**, **Export as SSH Config…**, **Choose SSH Config File…** and **Environment Labels…**.

If the running Seyal service is older than the window, the view still opens and says so: saved hosts work, and quitting Seyal and its service updates it, which ends its shells. Typed hosts are not listed until then.

### A host's panel

Select a host to see it beside the list: its name, a star, its state and its environment label. **Connect** (or **Go to Pane** when it has one) is the main button, and its arrow offers **New Tab** and **Split Right**. **Upload…** and **Download…** need an open pane on the host. The tabs are **Details**, **Forwards**, **Activity** and **Agents**. **Cmd+K** or `···` lists everything the host can do. Before anything connects to the host, tests it or goes to it, Seyal saves what you typed in its panel. If a value is refused, nothing starts and that field keeps the keyboard. A pane you typed `ssh` in counts as open on a saved host only when your command goes exactly the way the host is saved, and a pane whose ssh has exited never counts.

**Details** holds the address, user, port, **Connect through** (a jump host, or several in order), key, group, environment and tags. **More options** holds the upload folder and agent forwarding. Under **Connect through**, **Return** takes what you typed, unless a saved host is called exactly that; choose another from the list with the arrows. **Edits save as you go**: a field is saved when you leave it. A value Seyal cannot accept stays on screen with the rule under it, for example **Port must be 1 to 65535. Not saved.**, and is never saved. Turning on agent forwarding asks first. Changes to a host with open panes apply on the next connect. **Esc** while the list of hosts is open leaves **Connect through** as it was. A held **Backspace** empties a field and takes no tag or jump host away.

A host saved from your SSH config says which file it follows. **Open the File** opens it. **Edit Here Instead** lets you set a value in Seyal, which then wins. Until you press it, **Test Connection**, **Connect** or **Read Settings**, the panel shows the file’s own lines and runs no `ssh`. **Remove…** forgets the host and its saved forwards, changes nothing on the host, and needs its panes closed first.

### Save a host

In the Connections view, choose **New Host**. One field is enough: an address, a name from your SSH config, or a whole `ssh` command such as `ssh -p 2222 -l deploy -i ~/.ssh/id_ed25519 web.example.com`. Seyal fills in what it read, suggests a name, and keeps options it cannot save out of the host. A key given by a relative path has to be chosen. **Group, key, jump host and more** holds the rest. To replace a field, focus it, press **⌘A** (Ctrl+A on Linux), then type or paste the new value.

**Save** stores the host and contacts nothing. **Save and Connect** (Return) also opens a tab. **Esc** hides the form and keeps the draft. **Cancel** discards it. A save that cannot be done opens the field that is in the way and says why. A saved host is shown and chosen: under **All Hosts** when the page you were on does not list it.

### Test a connection

**Test Connection** on a host runs `host.check` once, when you press it. Each press is a fresh test, also after an earlier sign-in or host-key failure. It shows four steps: reaching the host, the host key, sign-in and a system check. The card says only what that run checked: when it reused an open connection, the host key and sign-in were not checked again, and it says so. A step that fails says why and offers a fix: **Install This Key…**, **Use Another Key…** or **Connect in a Pane**, where `ssh` asks you for a password itself. The test runs one read-only command there and is recorded in **Activity**. Seyal never accepts a host key for you. See [Trust the host key yourself](#trust-the-host-key-yourself).

### When ssh ends

When the `ssh` of a pane opened on a **saved** host fails, a card appears under its output. It appears only after `ssh` has exited, and only when `ssh` itself failed (exit status 255, or a signal). A shell you leave normally shows no card. A host you typed, or a plain `ssh` command, gets none.

The card says the host key likely changed only when `ssh` said so; a key `ssh` does not know yet, or one you answered **no** to, is not called changed. The reason is read from the last lines on screen. The far side can print text too, so every card says **likely**, and the reason changes only the words. Nothing is retried by itself. A card takes a key only after it has been on screen for half a second with nothing typed, so a line you were typing when the connection dropped presses nothing, and a key held down presses nothing anywhere in the window. There is no button to trust a host key.

| Card | Buttons |
|---|---|
| **… likely did not answer** | Retry, Edit Host, Close Pane |
| **… likely refused the connection** | Retry, Edit Host, Close Pane |
| **The address was likely not found** | Edit Host, Retry, Close Pane |
| **It likely did not accept your key** | Install Key…, Copy Public Key, Retry |
| **The host’s identity has likely changed** | Copy Known Hosts Path |
| **ssh ended at HH:MM, likely a lost connection** | Reconnect, Close Pane |
| **ssh ended with an error** | Test Connection, Retry, Close Pane |

**Retry** and **Reconnect** start `ssh` again in the same pane. The old output stays above **— reconnected HH:MM · code —** as plain text, with secrets masked and cleared or deleted lines left out. If Seyal cannot read the history, the ended pane stays open so you can retry. In the focused pane, **Return** presses the first button and **Tab** moves between them, except while input goes to several panes. **Copy Known Hosts Path** copies the path from your SSH config.

### The host chip on a pane

A pane opened from a saved host shows the saved name. Click it for **New Pane Here**, **Forwards…**, **Upload File…**, **Download File…**, **Host Details**, **Install Key…**, **Activity** and **Agent Access**.

While a plain `ssh` command you typed is running in a local pane, the chip reads **name (likely)**: the saved host’s name when exactly one saved host matches what you typed, and otherwise the destination from the command. A matched host’s environment label shows too. Its menu has **Save as Host…**, **New Pane Here** and **Copy Address**. Seyal reads this from the command alone, so it does not treat the connection as confirmed, and forwards and files need a saved host. **New Pane Here** runs the pane's own remembered connection again. When your command gave only a user, a host and a port, it opens that address as a split. Otherwise it opens Quick Connect with the address and you choose.

If any saved host with that name or `-o HostName` has a protected label, the pane is [protected](#environment-labels-and-protected-targets) while that `ssh` runs, whatever user or port you typed. This is a safety net, not a boundary. It sees only an `ssh` you run directly in the pane: not one behind `sudo`, later in a pipeline, inside a script or inside a terminal multiplexer. It misses a host that is not saved, a config alias saved under another name, and a command it cannot read. Broadcast that is already on does not ask again when a pane starts such an `ssh`. After a cold restart, a saved-profile pane restores as a local shell and shows **Last saved** location history; it does not reconnect automatically.

### Organize saved hosts from the command line

Set a group and tags on a host in its panel, or from a script. A group is one name of up to 48 characters. Each host takes at most 8 tags, each of 1–24 letters, digits or `- _ . : /`:

```sh
seyal --ctl host.edit '{"host_id":"h1","group":"Production","tags":["web","eu-west"],"favorite":true}'
seyal --ctl host.list '{"group":"production"}'
seyal --ctl host.list '{"tag":"web","favorite":true}'
seyal --ctl host.list '{"text":"eu-"}'
seyal --ctl host.rename_group '{"from":"Production","to":"Prod Web"}'
```

`host.list` filters ignore case. Every filter you give must match. `text` looks in the label, host, user, group and tags. Group names that differ only in case are one group. `"group": null` removes the group. Opening a pane from a saved host records the time for **Recent**. Organizing a host is local data in `hosts.json`: it connects to nothing and never drops a live connection.

### Open a saved profile from the CLI

`remote.open_session` needs the stable `host_id` from `host.list`, a live pane anchor, and an explicit placement. `split` accepts `dir: right` or `down`; `new_tab` creates a tab in the anchor's workspace and does not take `dir`.

**Not in release 1.0.0.** If the anchor pane closes while SSH is starting, Seyal stops the new session and reports that the placement was cancelled. You can still split and focus panes in another workspace during startup.

The palette does not list `remote.open_session`; choose a saved host in Quick Connect or Connections, which supplies the required host and pane IDs.

| Placement | Example |
|---|---|
| Split right | `seyal --ctl remote.open_session '{"host_id":"HOST_ID","pane":"PANE_ID","placement":"split","dir":"right"}'` |
| New tab | `seyal --ctl remote.open_session '{"host_id":"HOST_ID","pane":"PANE_ID","placement":"new_tab"}'` |

This starts an SSH child using the saved profile and normal system SSH configuration. The saved profile's **Forward agent** setting is explicit: off passes `-a`, on passes `-A`, and this setting takes precedence over `ForwardAgent` in SSH config; other applicable SSH config still applies. An unknown or changed host key follows the ordinary SSH check inside the pane. Verify its fingerprint out of band and update `known_hosts`; Seyal adds no trust override. The saved-profile pane handoff is limited to the same-version live service: while such a pane is active, live daemon handoff returns `busy`. Cold restart restores the layout and historical location without reconnecting.

## Work with a saved host

Save the SSH hostname and account you already use. Replace the example values with your own:

```sh
seyal --ctl host.add '{"label":"Project server","host":"build.example.com","user":"alice"}'
```

The reply carries a `host_id` such as `h1`. Add `"port"`, `"identity_file"` or `"forward_agent":true` when you need them. Add `"identities_only":true` to offer that host only the key files you name (SSH's `IdentitiesOnly`), not every key loaded in your agent. For a saved-host pane, `forward_agent` controls agent forwarding. False (the default) passes `-a`, even if SSH config says `ForwardAgent yes`. True passes `-A`. Other applicable SSH config settings still apply. Saving a host connects to nothing and trusts nothing. `host.list` shows saved hosts and their last known state without touching the network.

### Import hosts from your SSH config

**Save Hosts from SSH Config…** in the Connections view's `···` menu, or **Save These Hosts…** in Quick Connect, lists the hosts in `~/.ssh/config`, or in the file the `remote.ssh_config_path` setting names. Seyal follows `Include` lines (globs and relative paths resolve under `~/.ssh`), leaves out wildcard and negated `Host` patterns and says how many, and asks your own `ssh -G <alias>` for each host's settings, running any `Match exec` line. If the save is refused, **Back to the List** returns to your ticks and group.

| What a row shows | Meaning |
|---|---|
| A tick | Not saved yet. Untick it to leave it out |
| **Saved** | A saved host has this alias, or points at the same host, user and port |
| **Name in use** | A saved host already uses this alias or name for another machine. Seyal never overwrites it |
| **Skipped** | ssh could not read the entry, or a value cannot be saved (the reason is shown) |

You can **Put them in group** while you save. Nothing is saved until you press **Save N Hosts**. Saved hosts keep following that file, so a change there applies to them too. Seyal never writes to it.

An imported host keeps its alias. Its panes and connections run `ssh <alias>`, so your config, including `Match` rules, `ProxyCommand` and every `IdentityFile`, keeps applying, and a later change to the config takes effect without importing again. A host imported from a file other than `~/.ssh/config` connects with `ssh -F <file> <alias>`. A field you later set with `host.edit` (user, port, identity file, jump host, keepalive) is passed as well and wins. The saved **Forward agent** choice starts as the config's `ForwardAgent` value and stays explicit, as for any saved host. `host` holds the HostName at import time for display. To point the host somewhere else, clear the alias with `host.edit {"host_id":"h1","ssh_alias":null}` first.

Reading the config makes no SSH connection: `ssh -G` prints the settings and exits. It does evaluate your config the way `ssh` would, so a `Match exec` line runs its local command and `CanonicalizeHostname` can look a name up in DNS.

From the CLI, `host.import_ssh_config` is a dry run unless you pass `confirm` with the aliases you chose, and `group` puts the hosts it saves in a group. Seyal keeps at most 256 saved hosts. An import that would go past that limit saves nothing and returns the error `limit`.

```sh
seyal --ctl host.import_ssh_config '{}'
seyal --ctl host.import_ssh_config '{"confirm":true,"select":["build","nas"]}'
```

With `confirm`, the reply says what was saved and what was not. A config with very many aliases can make the full listing too large for one reply; list it in pages with `{"compact":true}` and pass each reply's `next` as `after`.

### Export saved hosts as SSH config

**Export as SSH Config…** in the `···` menu shows the snippet, and copies it or saves it to a new file. `host.export_ssh_config` writes saved hosts as an OpenSSH config snippet, each block marked with the saved host it came from. Without `path` the snippet is returned as text. For a host imported from your ssh config, the snippet holds the settings the local `ssh -G` reports for its alias (no SSH connection), so it stands on its own. With `path` it is written to a new file; only you can ask for that, while a granted agent gets the text. Seyal refuses a file that exists and never writes `~/.ssh/config`, so you review the snippet and copy what you want. Pass `host_ids` to export only some hosts. Hosts exported and imported again point at the same machines with the same settings; their names become config-safe aliases, so `build box` comes back as `build-box`.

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

`host.check` also gives each step a `state` (`ok`, `failed` or `not_run`) and a failure `code`, and says which user, key and jump host it used.

`host.status` reports the connection state and whether it is stale. A lost managed connection reports `failed` with `error.code` set to `connection_dropped`.

Use `host.connect` to reconnect after a drop. When you finish, `seyal --ctl host.disconnect '{"host_id":"HOST_ID"}'` closes the managed connection and its forwards.

**Not in release 1.0.0.** If a managed connection does not answer its check during `host.connect`, Seyal keeps the connection and its forwards. Retry Connect when the host responds again.

### Known limit

`remote.exec` takes an SSH destination, not a saved host ID. It does not use the saved port or key, so it reaches the default port 22 of whatever name you give. Use a saved host for `host.connect` and the forwards below, and test `remote.exec` against a host that SSH can reach with plain settings.

## Upload and download files

`host.copy_to` and `host.copy_from` verify the SHA-256 checksum before renaming the partial file to its final name. They preserve existing files and support spaces and non-English letters.

- **Upload.** Drop files on a saved-host pane. The confirmation names the host, folder and files. **Upload** sends them to the host’s `upload_dir` or its home folder. Set an absolute or `~/` path with `host.edit '{"host_id":"h1","upload_dir":"/srv/inbox"}'`. Seyal does not ask for the remote shell’s current directory. A drop on a local pane or a pane with unknown location types the file path. Folders are refused.
- **Download.** Choose **Download from Host…** in the pane’s sidebar menu or find it in the palette. Enter the remote file’s path and a local folder. `~/` means your home on the host. The local folder defaults to Downloads or Home. The original filename is kept.
- **Progress and cancel.** The palette shows progress with **Cancel Upload** or **Cancel Download**. The current chunk finishes, and the channel’s partial file stays beside the target. Repeat the copy to resume.
- **Size limit.** The setting `remote.transfer_max_bytes` (default and maximum 4 GB) refuses a larger file before anything is sent.
- **Sign-in.** A copy uses the host's own connection, so a host that asks you to sign in again, for example with a second factor, asks again. Copying is not tied to the managed connection feature.
- **Record.** Every copy is in the local record of remote activity (see "See what ran"), with its paths, size and outcome. The commands a copy runs on the host are in the table under "What Seyal runs on the remote machine".

From a script, `host.copy_from` takes `local_path`, or `folder` to keep the host's file name. Outside the window, the local side must be inside a folder allowed by `files.roots`. The window's own confirmation counts as the permission for that one file's folder, and a token, a grant or an approved call never gets it.

## What Seyal runs on the remote machine

Seyal runs a command on a remote machine only when you, or an agent you granted that host, ask for it. That means `host.check`, `host.exec`, `host.api`, `host.ports`, a copy or one of the `remote.*` command actions, or an action that you point at a saved host and that calls one of those, such as `files.list` with a `host_id`. Connecting, checking status, listing hosts, opening or closing a forward and opening Quick Connect or Connections run no remote command. A saved-host pane opens only your login shell. The remote shell history holds only what you type there. On a host saved with `"managed_control":false`, `host.connect` first checks whether your own connection sharing (see below) is already up for the host. If it isn't, it signs in and closes the connection again. That proves the key and host trust work, without running a command. The full list of commands is on [What Seyal protects](/configure/security/#what-seyal-runs-on-your-machines).

### See what ran

Seyal keeps a record of each remote action call on this computer: when it ran, who asked (you, or the agent grant that asked), the host, the exact command, API method or copied paths, and how it ended. For an `ssh` line you typed in Quick Connect it keeps only the destination read from the line (user, host, port, jump host, key and config file names) and notes that there were other options or a remote command, never their text. It never records command output or what you type in a pane. It masks text shaped like a credential (`password=…`, `token: …`, common API key formats). A secret passed another way, such as a bare command-line argument, is not recognised, so keep secrets out of remote commands. Opening a saved-host pane and opening or closing a forward (`forward.open`, `forward.socket`, `forward.close`) are recorded too. When Seyal closes a forward because the agent grant that opened it ended, the entry names the grant and the reason (`"kind":"system","reason":"grant_ended"`). Connecting, checking status and disconnecting are not recorded. A call that fails, for example for an unknown host, is still recorded with its error. A call that Seyal refused before it ran (missing permission) is not.

```sh
seyal --ctl activity.remote_list '{"host_id":"HOST_ID","limit":20}'
seyal --ctl activity.remote_export '{"since":1796083200000}'
```

The **Activity** page of the Connections view, and a host's **Activity** tab, show the record: what ran, on which host, who asked and how it ended. The page searches **Find a host or command**, filters by **Everyone**, **Me** or **Agents**, and **Copy as JSON Lines** copies it. A line says how many records could not be read. It never shows what you type in a pane or what a command printed. It loads the newest records, up to 100. When there are more, it says how many of how many it shows, and the search looks only in those.

`activity.remote_list` shows the newest entries first. Filter by `host_id` (saved hosts; `remote.*` calls to an ssh destination carry `host` instead), by `caller` (`"person"`, `"agent"` or a grant id, which also matches calls you approved for that grant) and by `since` (milliseconds). If Seyal could not write an entry, the reply says so in `write_error`. `activity.remote_export` returns JSON Lines a page at a time: pass the reply's `next` as `after` until it is `null`. An agent grant limited to some hosts or panes cannot read the record. The record stays on this computer in `remote-activity.jsonl` in Seyal's app data, readable only by you. It is kept to `remote.activity_max_bytes` and `remote.activity_max_days`, and the oldest entries go first. If a crash cuts the last line, the readable entries still show and the reply counts the unreadable lines as `damaged`.

### Share one sign-in across panes

Seyal does not hold a connection for saved-host panes. Each pane runs your `ssh`, so your own SSH config decides whether panes share a connection. To sign in once (for example, one MFA prompt) and reuse it for later panes to the same host, turn on connection sharing for that host in `~/.ssh/config`:

```text
Host build.example.com
  ControlMaster auto
  ControlPath ~/.ssh/cm-%C
  ControlPersist 10m
```

The first pane signs in and later panes reuse its connection until `ControlPersist` runs out. End it early with `ssh -O exit build.example.com`. Keep the `ControlPath` short: a Unix socket path must stay under about 100 characters.

## Hosts you type

When you run `ssh` yourself in a local pane, or open an address you typed in Quick Connect, and it stays up for 30 seconds, Seyal remembers it so you can open it again. This is on by default.

- **Kept:** user, host, port, jump host, `HostName` and the paths of a key (`-i`) or config (`-F`) file, in one file on this computer. The `-o` forms of these count too. At most 50.
- **Never kept:** key contents, passwords, the remote command and other options. An entry says when you used others.
- **Opening again:** if you used an option that could change where the command goes or who it signs in as, such as `-o ProxyCommand`, `-4` or a second `-i`, the entry stays listed but cannot be opened in one step. It says **Used other ssh options**, and **Return** puts its address in the field so you can type the rest.
- **Missed:** ssh inside a script, `sudo`, a terminal multiplexer or another host, anything that ends within 30 seconds, anything started by an agent, and anything that happens while no window is looking.
- **Where you see it:** under **Recent** in Quick Connect and Connections, with **Save as Host…** and **Remove**. **Save as Host…** fills the form with the entry’s user, port, jump host and key, and says what a saved host cannot keep, such as a config file, other options or a remote command. Saving removes the remembered entry only when the saved host goes exactly the same way.
- **Your control:** turn it off with that switch or **Settings > General > Connections > Remember hosts I type** (`connections.remember_typed`). Off records nothing and hides the list. Turning it off in Connections offers **Remove All**, and **Keep Them** is the default. `seyal --ctl host.typed_list` shows the entries, and `seyal --ctl host.typed_remove '{"all":true}'` deletes them.

## Environment labels and protected targets

Seyal labels a pane with the environment it works on and protects the ones that matter.

- **Labels.** Seyal ships `dev`, `staging` and `prod`. Give a saved host its own label with `"environment":"prod"` in `host.add` or `host.edit`, or label whole groups and Kubernetes contexts in your configuration file. The pane header and the tab's row in the sidebar show the label in its colour with its name. An SSH pane on the same destination as a saved host takes that host's label.
- **Protected targets.** Only `prod` is protected out of the box. A protected pane shows a lock with its label, and the word **Protected** in its header where there is room. There, a paste of several lines always asks first and names the label, even inside a program that takes pasted text as data. Turning broadcast on in a tab with a protected pane, or adding one to a broadcast, opens a check that names each protected pane. Typing is never intercepted, and a single line pastes as usual.
- **Agents.** An agent's or token's input and commands on a protected pane or host, including prompts and keys sent to an agent that runs in one, are refused with `protected_target`, unless you issued its grant with `"protected":true` (for example `seyal --ctl token.issue '{"label":"release agent","kind":"agent","subject":"release","scopes":["read","input","control"],"ttl_secs":3600,"protected":true}'`). A pane's own agent can still work in its own pane. Such an agent or token cannot turn broadcast on over a protected pane either.
- **Agent Access.** The **Agent Access** page of the Connections view lists every grant on this computer that can reach a saved host, an ssh destination or a Kubernetes context. A host's **Agents** tab lists those that reach that host, under any user or name. Each row says what the grant can do there, as Seyal enforces it, for example **run commands**, **use forwards** or **list pods**. A grant limited to particular hosts, contexts, panes or sessions can at most list pods in a context, because it cannot open the panes that shells, logs and port forwards run in. A grant without protected targets says what is refused there, for example **commands and uploads not on Protected**; opening panes, forwards and downloads are not. Two things are not in the rows: an agent that can type in a pane can also type in an `ssh` open there, unless the pane is protected, and access given on another computer. **Stop Access** asks first. The grant's token stops working at once and its forwards close. Panes it opened on hosts stay open unless `connections.revoke_close_panes` is on, and a command it is already running on a host is not stopped.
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

Seyal has no key store, and it never stores a private key or a passphrase. Your keys stay where they already are: key files in `~/.ssh`, your SSH agent (including a password manager's or a hardware key's agent), the macOS Keychain through `ssh-add --apple-use-keychain`, and your kubeconfig for Kubernetes. Seyal shows them and runs your own `ssh-keygen` and `ssh-add` for you.

A key whose path is too long to hold is not listed, and the page says so.

The **SSH Keys** page of the Connections view shows each key pair in your key folder by name, whether it has a passphrase and whether your agent holds it. A key whose agent did not answer, or whose fingerprint could not be read, shows **Not known**. **Check Server Settings** runs `ssh -G` for every saved host and says how many servers may be offered each key, from what your SSH configuration names. An identity path through a symlink counts toward the same key.

**Not in release 1.0.0.** See [key details and public-key copy](/help/release-status/#keys).

**Create Key…** opens a pane running `ssh-keygen` for a new Ed25519 key, and you type the passphrase there. **Load Key…** opens a pane running `ssh-add` for a key. On a Mac it also saves the passphrase in your Keychain. **Install on Host…** opens a pane running the key-install command, as below. The Activity record says **Started key installation**: it records that the pane was launched, not the command's eventual exit, so inspect the pane for the result. It never labels this launch **Installed** or **Done** without an authoritative command outcome. You type a passphrase into the tool itself: Seyal never reads, keeps or logs it.

The same actions work from the CLI or an agent:

```sh
seyal --ctl sshkey.list
seyal --ctl sshkey.generate '{"comment":"laptop","pane":"PANE_ID","placement":"split"}'
seyal --ctl sshkey.add_to_agent '{"file":"~/.ssh/id_ed25519","pane":"PANE_ID","placement":"split"}'
```

- `sshkey.generate` refuses a file that already exists, or whose `.pub` exists. Without `file` it picks the first free name: `id_ed25519`, then `id_ed25519_2`, and so on.
- `type` can be `ed25519` (the default), `ecdsa` or `rsa`, with `bits` for the last two.
- `keychain:true` on `sshkey.add_to_agent` works on macOS only.

Listing keys runs only programs on this computer, and nothing in the background. It starts no new program after 20 seconds and marks the listing `incomplete`:

- `ssh-keygen -l` reads each `.pub` file.
- `ssh-keygen -y` with an empty passphrase tells whether a private key has one. Seyal discards its output and never opens the private key file itself.
- `ssh-add -l` asks your agent which keys it holds.
- `ssh -G` prints what your SSH config gives each saved host, without connecting, though it runs a `Match exec` command. The window asks with `usage:false`, which skips this.

The agent is the one in `SSH_AUTH_SOCK`, plus any `IdentityAgent` socket your SSH config names for a saved host (an external agent). Seyal lists keys from `~/.ssh` unless you set `remote.ssh_key_dir` to another absolute path or one starting with `~/`. Set `remote.ssh_keygen_path` and `remote.ssh_add_path` to use other programs.

## Install a public key on a saved host

**Install Key…** (on a host, a pane's chip, a failed test or a card), or `host.install_key`, adds one of your public keys to `~/.ssh/authorized_keys` on a saved host. The picker keeps the selected key when the list refreshes. Seyal shows you the command first and runs nothing until you confirm.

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

A saved host can keep forward rules, so a port you use every day opens with one press, or opens by itself when the host connects. There are three kinds:

| Kind | `kind` | What it does |
|---|---|---|
| Local | `local` | A port on this machine reaches `target_host:target_port` as the remote machine sees it |
| SOCKS | `dynamic` | A SOCKS proxy on this machine; connections through it leave from the remote machine |
| Remote | `reverse` | A port on the remote machine reaches `target_host:target_port` on this machine |

The **Forwards** page of the Connections view, and a host's **Forwards** tab, show each forward as a sentence, such as `This Mac 8080 → db port 5432, by way of web`, with a switch. **Not in release 1.0.0.** The sentence reads `localhost:8080 opens port 5432 on db`, and a forward whose host connection was lost says **Lost connection**; its switch signs in again. **Off means the port is closed.** A forward that is on shows what it does now; after **Edit** the page says **Edited; turn it off and on to apply**. Turning one on signs in to the host first if needed. If that does not succeed shortly, Seyal says **The forward was not turned on**, and no later sign-in opens it. A port that is taken says who holds it and offers **use another port**. **Not in release 1.0.0.** It also names the next port nothing holds on this Mac, with a **Use 3001** button that moves the rule to it. **New Forward…** asks which way the port goes: **Use a port on the host from this Mac**, **Let the host use a port on this Mac** or **Browse the web through the host**, then the ports. A forward can turn on together with the host's other forwards. A forward's `···` menu has **Edit**, **Open in Browser** (a local forward that is on) and **Remove Rule**. A rule saved to listen on all interfaces says so in its row and in **Edit**, and saving keeps it.

**Not in release 1.0.0.** See [create a forward on the page](/help/release-status/#forwards).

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

A call made with a token keeps that token's limits on the other machine. It holds the same scopes there and can run only the action you named. If the token is limited to some sessions, panes or hosts here, it reaches none on the other machine. A token also cannot use the other machine's clipboard, erase its timeline or change its key bindings. Revoking the token also stops the jobs, agents and sessions it started there. If that machine cannot be reached, Seyal tries again, and the machine stops them itself when the token expires. `host.list` shows how many such notices a machine is still waiting for (`grants_ending`), and `token.list` names the machines for each token (`ending_on_hosts`). Seyal also tells a machine you have since removed from the list, but stops trying if it refuses the login. For access given by the `mcp.grant` setting, which does not expire, the machine stops them 30 days after the last call. Programs started with `host.exec` keep running. Update Seyal on both machines: an older one answers such a call with `missing_feature` and runs nothing. Calls you make yourself from the window or a terminal outside Seyal work with either version.

## Recover a dropped connection

If a remote write returns `outcome_uncertain`, inspect the remote state before retrying. A lost response can follow a successful write. See [CLI error handling](/reference/cli/) and the [upgrade notes](https://github.com/seyal-org/seyal/blob/v1.0.0/docs/upgrade.md).

## Kubernetes and other contexts

Run `kubectl` and your usual tools in a pane, as you would in any terminal. Seyal also has its own Kubernetes views and actions, described below. Check the context before a change that matters, and use a test cluster while you learn the setup.

### Kubernetes contexts

Seyal can list your Kubernetes contexts, open a pane on one, and tell you which context a pane is on.

In the window:

- **Quick Connect.** A context you opened shows under **Recent**, and the `k8s` word lists all contexts.
- **Kubernetes page.** The Connections view lists each context from your kubeconfig and searches **Find a context**. For the selected one, type a namespace and press **Open Shell** (Return) for a new tab, or Option+Return (Alt+Return on Linux) for a split to the right. Seyal reads the list with your own `kubectl` when the view opens. A context whose context, cluster, user or namespace name is over 253 bytes is listed with the reason and cannot be used. A line above the list says why something could not be read, and how many contexts were left out. **Space** presses the button that has the keyboard. A context typed by its exact name is listed first and is the one **Return** opens; part of a name lights the first match.
- **Pane badge.** A pane opened on a context shows the context and namespace after its title, for example `prod · payments`. It shows them only while its shell is at the prompt or one of your `kube.tools` programs is in front. While anything else runs there (an editor, a script, `ssh`, `sudo`), and once you change `KUBECONFIG` inside the pane, it says `unknown` rather than guess (a `kubectl config use-context` in the pane is followed: see **Switching in the shell** below). A new pane gets its badge once its shell has shown a prompt; that needs shell integration (zsh, bash and fish, with `terminal.shell_integration` on). While kubectl, k9s or another of your `kube.tools` programs runs in any other pane, that pane shows the context the program is using. An open window can take up to about ten seconds to catch up.
- **Environment label.** A pane opened on a labelled context shows the label. If the pane's shell then stops using the pane's own kubeconfig (`KUBECONFIG` changes), a label such as `staging` goes, because it may no longer be true. A protected label such as `prod` stays with its lock until you close the pane. **Not in release 1.0.0:** when you switch to another cluster inside the kubeconfig Seyal gave the pane (for example with `kubectl config use-context`), the name and the label follow, also from a protected cluster to one that is not. Programs that are still running keep the cluster they started with. While Seyal does not know the new cluster, the pane counts as protected.
- **Tab names.** **Not in release 1.0.0.** A tab you did not name is called after where its pane is: the saved host's name, the server you typed, or the Kubernetes context, with its label beside it (`prod`, `staging`) in the sidebar. Three clusters and two servers open at once are five different tabs. A name you typed always wins, and an agent's tab keeps the agent's title.
- **Switching in the shell.** **Not in release 1.0.0.** When you run `kubectl config use-context` or `set-context --current` in a pane Seyal opened on a context, the pane's badge, its tab name and its label follow to the new context, because kubectl writes the switch into that pane's own file and Seyal reads that file. Programs that were already running in the pane before the switch, such as a `kubectl logs -f`, a port forward or a shell inside a pod, keep the cluster they started with; only commands you start afterwards use the new one. If the pane's shell stops using that file (you change `KUBECONFIG`), or a context name cannot be read exactly, Seyal cannot say where the pane is: the badge says `unknown`, the pane counts as protected (a lock and **unknown**, and agents need a grant that includes protected targets) until a place is known again.
- **Change a pane's cluster or namespace.** **Not in release 1.0.0.** Click the context in a pane's header, or press the keys of **Change Pane's Kubernetes Context or Namespace…** (type `cluster` in the palette; you can bind it to a key under Shortcuts). With VoiceOver, the pane has a button **Change cluster or namespace**. The menu keeps the current namespace in a box, lists your other clusters under **Move this pane to** (with their labels), and says **Only this pane moves. Your kubeconfig file is not changed.** **Apply** rewrites that one pane's own kubeconfig; other panes and your own files stay as they are, and nothing is typed into the pane. It needs the shell at its prompt with nothing running behind it: while a program runs in the pane, or a stopped or background job is left, it keeps the cluster it started with, so Seyal says so and offers **Open New Pane** on the place you chose. If a program starts, or you switch in the shell, while Seyal is reading your clusters, nothing is written and it says so. Where Seyal cannot read the list of running programs it cannot see a background job, and only checks the program in front. It works for a pane that Seyal opened on a context. Namespaces are not read from the cluster: the list shows the ones you used here and you can type any other. An agent cannot move a protected pane to another cluster unless its grant includes protected targets.
- **Label a cluster once.** **Not in release 1.0.0.** **This cluster is** in that menu sets the cluster's environment label (`dev`, `staging`, `prod` or any label you defined) or **No label**. The first time you open a pane on a cluster that has no label, Seyal asks once, for example **Is prod-eu a prod cluster?**, with the labels to choose from and **Not now**; it does not ask again about that cluster in this window. The answer is written once to your configuration file (`[environments.<label>] contexts`, as it is on disk now, keeping your comments and everything else), so every pane on that cluster, including panes running `kubectl exec`, logs and port forwards, and every later session shows it, and it survives a restart. If your file or that label's table has a mistake, Seyal says what and changes nothing. Removing a protected label, or changing it to one that is not protected, asks first, as it does for a host, and an agent cannot do it at all.

**Not in release 1.0.0.** See [choose a namespace and work with its pods](/help/release-status/#kubernetes).

From the CLI and for agents:

| Task | Example |
|---|---|
| List contexts | `seyal --ctl kube.contexts '{}'` |
| Open a pane on a context | `seyal --ctl kube.open_pane '{"context":"staging"}'` |
| Choose the namespace too, in a new tab | `seyal --ctl kube.open_pane '{"context":"staging","namespace":"payments","tab":true}'` |
| Ask which context a pane is on | `seyal --ctl kube.pane_context '{"pane":"PANE_ID"}'` |
| Move one pane to another context or namespace (**Not in release 1.0.0**) | `seyal --ctl kube.pane_set '{"pane":"PANE_ID","context":"staging","namespace":"web"}'` |
| Label a context for every pane (**Not in release 1.0.0**) | `seyal --ctl kube.label_context '{"context":"prod-eu","environment":"prod"}'`, and `"environment":null` removes it (needs a person for a protected label) |

### Pods

Press **Show Pods** on the Kubernetes page, or choose **Pods…** under the `k8s` word, to see the pods of one namespace.

- **What it shows.** The context and namespace at the top, then one row per pod with its name, status, ready containers, restarts, age and node. The status is always written out; the dot only adds colour (green for Running and Completed, amber for Pending and ContainerCreating, red for anything else). The namespace starts as the context's own, or `default`. Type another one in the **Namespace** field.
- **When it asks the cluster.** Only when you press **Show Pods** or **Refresh**. Pods are not loaded before that. There is no timer and nothing refreshes by itself. While a read is under way, and after it failed, one line says so and no pods are listed, so none from an earlier read can be acted on. If the namespace has more pods than are listed, a line under them says how many are not shown. **Refresh** keeps the pod you selected, by its name.
- **Actions on a pod.** **Shell** opens a pane running `kubectl exec -it` in the pod. **Logs** opens a pane that follows the pod's log. **Forward…** asks for ports (`8080:80`, or one port for both) and opens a pane running `kubectl port-forward`. Each names the context and namespace shown, never your current one. A pod with several containers uses kubectl's default container. Return runs the highlighted action in a new tab, and Option+Return (Alt+Return on Linux) in a split to the right.
- **A forward ends with its pane.** Close the pane and the forward is gone. It listens on this machine only (`127.0.0.1`) and shows in `forward.list` as a `kube` forward.

What Seyal does and does not do:

- **Reads only names, locally.** Seyal runs your own `kubectl config view`. That command merges your kubeconfig files, reads only local files, runs no login plugin and never contacts a cluster. Seyal keeps the context, cluster, user and namespace names. It never reads, shows or stores tokens, certificates or login settings. Set the kubectl program and the files in the [Kubernetes settings](/configure/config-reference/#kubernetes).
- **Never changes your kubeconfig.** `kube.open_pane` splits the focused pane, or opens a tab with `"tab":true`. The new shell gets its own `KUBECONFIG`: a small private file that selects the context (and namespace), followed by your own files. Your global current context and your other panes stay as they are. Seyal deletes that file when the pane's session ends. While such a pane is open, a live service handoff returns `busy`; use a cold restart.
- **Says unknown rather than guessing.** `kube.pane_context` answers `open_pane` for a pane that `kube.open_pane` started, while its shell is at its prompt and has reported the pane's own `KUBECONFIG` as above. It answers `process_environment` when one of your `kube.tools` programs (kubectl, k9s, helm, oc by default) is running in front of the pane's shell: Seyal reads that program's context from its environment. Otherwise it answers `unknown`. It looks only when asked, so nothing runs while you are not using it.

A context whose name, cluster name, user name or namespace is longer than 253 bytes is listed with the reason and cannot be opened, so that nothing else is used in its place.

Known limits:

- A shell startup file that sets `KUBECONFIG` replaces the pane's own setting. While a Kubernetes tool runs, `kube.pane_context` reports what that tool actually uses.
- Flags on a single command, such as `--context`, are not read.
- The shell reports `KUBECONFIG` when it shows a prompt. A change made and used within one command line is not seen until the next prompt. In bash older than 4.4 (the `/bin/bash` on macOS), Seyal is not told when a command starts, so after `exec` of another shell the last report still counts.
- The badge follows the program in front of the shell. A plain shell that was not opened with `kube.open_pane` has no badge, even after you run `kubectl` in it, because the next command may use another context.
- Seyal cannot read the environment of another user's programs. On macOS it also cannot read the environment of Apple's own programs. In those cases a pane reports `unknown`, or the context it was opened on.
