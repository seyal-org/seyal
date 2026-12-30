---
title: What Seyal protects
description: Which changes require approval, and what programs running inside Seyal can do.
---

Seyal runs programs and agents under your own account. Some settings that affect recording, sharing, or agent access have extra checks.

## Settings that require approval

In release 2026.12.16, `mcp.grant` defaults to `false`. Local MCP adapters without a token need you to enable it before they can use the shared profile.

On the development branch, fresh installs enable `mcp.grant` by default and upgrades keep the existing choice. Turn it off under **Settings > Agents > Integrate with installed agents**. (**Not in release 2026.12.16**)

In release 2026.12.16, `settings.set` requires the `approve` scope for `mcp.grant`, `update.auto_check` and `update.release_source`. Agent profiles and issued tokens lack that scope.

In release 2026.12.16, a shared CLI reset of `mcp.grant` turns access off and can immediately stop work owned by the shared grant. The development branch checks the `approve` scope for resets of consent settings, adds `timeline.*` to the protected keys, and holds changes from the config file for your approval. A shared CLI reset of `mcp.grant` enables access on that branch. (**Not in release 2026.12.16** applies to the development rules.) See [resetting preferences](/configure/customize/#reset).

When the configuration file asks for a different value, Seyal keeps the approved value and raises a request. Choose **Allow once** when the [approval card](/terminal/notifications/#answer-a-request-or-approval) offers it to apply and save the new value, or **Don't allow** to keep the approved value. You can also answer from the CLI using the request ID. After a denial, Seyal waits for the file to ask for a different value. `config.issues` and the `config check` command list held changes. A held row in `config.issues` includes the `request` ID while a request is open. During the pause before Seyal can ask again, the row omits that field. (**Not in release 2026.12.16**)

Seyal keeps approved values in its settings store across upgrades. If the store is missing or damaged, most consent settings use their defaults. For `mcp.grant`, surviving state such as a saved layout identifies an existing installation, so the grant starts off. A file value can prompt for approval only if it differs from the effective approved value. To approve it without the window, run `seyal --ctl request.list`, then `seyal --ctl request.answer '{"id":"<id from the list>","approve":true}'`. After a denial, a different file value is listed as held and Seyal asks at most once every 10 minutes per setting. (**Not in release 2026.12.16**)

## Programs inside a pane

Without a valid token, a program identified as running inside a pane gets read and input scope restricted to its own session and pane. A program that a pane's shell left running, for example with `nohup`, keeps those limits after the shell exits or the pane is closed, until the program exits. A tokenless program identified inside a managed job gets read scope only. While panes or jobs are open, or such a program is still running, a tokenless program Seyal cannot identify, for example one whose parent has already exited, is limited to read scope. After successful authentication, the token's granted scopes and targets apply instead; an origin-restricted connection cannot use `approve`. (Not in release 2026.12.16)

Tools started inside an ordinary pane, such as an MCP server for an agent, must keep the pane's environment. A pane's shell receives `SEYAL_PANE_TOKEN` for access and `SEYAL_PANE_ROUTE` to find its service. The CLI and MCP adapter use that route for both default and named sessions, including when the service uses a custom socket directory. They stop if they cannot verify the pane's service. The pane environment contains a reference to the private route descriptor and keeps the underlying socket path out of the environment. A resumed session gets the route to its runtime and the current `SEYAL_SESSION` and `SEYAL_CLI`. It has no pane token or stale pane identity; a saved-host SSH pane gets no Seyal runtime variables. If a command from a Seyal pane is denied, for example a `settings.set` call, the message explains what was refused and suggests running it from a terminal outside Seyal or making the change in the Seyal window. If the pane command connected without authenticating, the message also reminds tool authors to preserve `SEYAL_PANE_TOKEN`. Start Seyal from Finder, the Dock or a terminal outside Seyal: a Seyal window started from inside a Seyal pane is treated like any other program in that pane and cannot change these settings. (Not in release 2026.12.16)

`token.list` can contain up to 256 authenticatable grants, including pane credentials. It also retains up to 256 inactive history rows through the expiry grace period and keeps ambiguous legacy rows separately for inspection. (**Not in release 2026.12.16**)

Key bindings run with your own authority when you press the key, so only you can change them (in the window, or with `seyal --ctl` from a terminal outside Seyal): a token or an agent cannot. A key binding, or a `[keys]` line in the configuration file, for a settings, approval or access action is refused; the config line is listed by `seyal --ctl config check` as not allowed and ignored. A binding saved by an earlier version for such an action is ignored too, and `seyal --ctl keys.doctor` lists it. (Not in release 2026.12.16)

## What Seyal runs on your machines

Seyal runs nothing on a remote machine unless you, or an agent you granted access to that host, ask for it. Typing `ssh` in a pane, saving a host, opening or searching Quick Connect or Connections, checking a connection's state and restoring a layout run no remote command. A saved-host pane opens only your interactive login shell, and the remote shell history holds only what you type. Seyal installs nothing remotely and never changes remote files or shell startup files on its own. (**Not in release 2026.12.16**)

The first table lists each action that can touch a remote machine and exactly what it runs there. "No command" means the action opens or closes the connection, or asks your local ssh client for a forward or the connection's state: it runs no command, though a sign-in and a forward request can appear in the remote's ssh log. The second table lists actions that reach a host only by calling one of the first table's actions. (**Not in release 2026.12.16**)

<!-- remote-commands:begin -->
| Action | On the remote | Command | When |
|---|---|---|---|
| `host.connect` | no command | `ssh -F /dev/null <base> -O check -- <dest>` | managed profile: is the connection already up |
| `host.connect` | no command | `ssh <base> -o ControlMaster=yes -o ControlPersist=900 -N -f -- <dest>` | managed profile |
| `host.connect` | no command | `ssh <user-base> -O check -- <dest>` | unmanaged profile: is your own ssh connection sharing (ControlMaster) already up for it |
| `host.connect` | no command | `ssh <base> -o ControlMaster=yes -o ControlPersist=5 -N -f -- <dest>, then ssh <base> -O exit -- <dest>` | unmanaged profile otherwise: a sign-in test on a private, temporary control path |
| `host.connect` | no command | `ssh -F /dev/null <base> -O forward -L\|-R\|-D <spec> -- <dest>` | managed profile: each saved forward rule marked auto_start that is not open yet; the ssh control connection only |
| `host.status` | no command | `ssh -F /dev/null <base> -O check -- <dest>` | managed profile marked connected; forward.list and forward.rule_list run the same check for each such host with an open forward |
| `host.disconnect` | no command | `ssh -F /dev/null <base> -O cancel -L\|-R\|-D <spec> -- <dest>` | each open forward; also host.remove, a connection change by host.edit and revoking the grant that owns the connection |
| `host.disconnect` | no command | `ssh <base> -O exit -- <dest>` | managed profile; also host.remove, a connection change by host.edit, revoking the owning grant and Seyal shutting down |
| `forward.open` | no command | `ssh -F /dev/null <base> -O forward -L\|-R\|-D <spec> -- <dest>` | also for a saved rule (rule_id); the ssh control connection only |
| `forward.socket` | no command | `ssh -F /dev/null <base> -O forward -L <local socket>:<remote socket> -- <dest>` |  |
| `forward.close` | no command | `ssh -F /dev/null <base> -O cancel -L\|-R\|-D <spec> -- <dest>` | also when the grant that opened the forward ends, and at start for forwards a run that crashed left open (through that run's control socket), and after a forward request that timed out |
| `host.check` | no command | `ssh -F /dev/null <base> -O check -- <dest> (unmanaged: <user-base>)` | first: is a shared connection already open, so that the run would check nothing anew |
| `host.check` | no command | `ssh -G [-F <file>] [-p <port>] [-i <identity>] [-o IdentitiesOnly=yes] [-J <jump>] -- <dest>` | then: your local StrictHostKeyChecking for the host; connects to nothing |
| `host.check` | runs this command | `uname -sm 2>/dev/null; echo @; command -v seyalctl 2>/dev/null; echo @; command -v seyald 2>/dev/null` |  |
| `host.check` | runs this command | `seyalctl core.info '{}'` | only when the probe found seyalctl and seyald |
| `host.exec` | runs this command | `<command>` | exactly the command given |
| `host.api` | runs this command | `seyalctl [--limits '<limits>'] '<method>' '<params>'` | without forward_id; --limits only for a limited caller |
| `host.api` | runs this command | `core.restrict '<limits>', then <method> '<params>'` | with forward_id: protocol calls over the forwarded seyald socket, not ssh commands; core.restrict is always sent first |
| `token.revoke` | runs this command | `[env SEYAL_SOCKET='<socket>'] seyalctl token.revoke '<params>'` | when a token that holds a grant on this host is revoked or ends; tells that host to stop the work the token started |
| `host.ports` | runs this command | `if command -v ss >/dev/null 2>&1; then echo @ss; ss -H -tlnp 2>/dev/null; elif command -v lsof >/dev/null 2>&1; then echo @lsof; lsof -nP -iTCP -sTCP:LISTEN 2>/dev/null; else echo @none; fi` |  |
| `host.copy_to` | runs this command | `if [ -f '<path>' ]; then wc -c < '<path>'; else echo -; fi` | size of the partial `<part>` |
| `host.copy_to` | runs this command | `if [ -d '<path>' ]; then echo dir; elif [ -e '<path>' ] \|\| [ -L '<path>' ]; then echo other; else echo none; fi` | what is at the target: a folder is refused, and so is anything else unless overwrite; checked again before the rename |
| `host.copy_to` | runs this command | `head -c <n> '<path>' \| <sha256> and cat '<path>' \| <sha256>` | to resume, and to verify the finished partial |
| `host.copy_to` | runs this command | `: > '<part>'` | starting from zero |
| `host.copy_to` | runs this command | `cat >> '<part>'` | each chunk, sent on stdin |
| `host.copy_to` | runs this command | `rm -f '<part>'` | the checksum did not match |
| `host.copy_to` | runs this command | `mv -f '<part>' '<remote_path>'` | verified |
| `host.copy_from` | runs this command | `if [ -f '<path>' ]; then wc -c < '<path>'; else echo -; fi` |  |
| `host.copy_from` | runs this command | `head -c <n> '<path>' \| <sha256> and cat '<path>' \| <sha256>` | to resume, and to verify |
| `host.copy_from` | runs this command | `tail -c +<offset> '<remote_path>' \| head -c <n>` | each chunk |
| `remote.open_session` | interactive login shell | `ssh -tt [-F <file>] [-p <port>] [-i <identity>] [-o IdentitiesOnly=yes] [-J <jump>] -a\|-A [-o ServerAliveInterval=<n>] -- <dest>` |  |
| `remote.open_typed` | interactive login shell | `ssh <your words>` | the ssh command line the person typed or pasted, run in a pane; nothing is added, and only a leading `~/` of a `-F` or `-E` file is written out in full. With typed_id: `ssh [-p <port>] [-l <user>] [-i <identity>] [-F <file>] [-J <jump>] [-o HostName=<name>] -- <host>`, from the fields kept of a remembered typed host |
| `remote.reopen_session` | interactive login shell | `ssh -tt [-F <file>] [-p <port>] [-i <identity>] [-o IdentitiesOnly=yes] [-J <jump>] -a\|-A [-o ServerAliveInterval=<n>] -- <dest>` | Reconnect: the saved host of the pane, again in that pane |
| `host.install_key` | interactive login shell | `ssh-copy-id -i <key.pub> [-F <file>] [-p <port>] [-o IdentityFile=<identity>] [-o IdentitiesOnly=yes] [-o ProxyJump=<jump>] <dest>` | only with confirm:true, after the preview showed this command; in a pane, so the password prompt reaches you; adds the key to ~/.ssh/authorized_keys unless it is already there |
| `host.install_key` | runs this command | `sh -c '<install script>' seyal '<public key line>'` | only with confirm:true and when ssh-copy-id is not found; run through ssh -tt (as remote.open_session) in a pane; the script creates ~/.ssh (mode 700), appends the key line unless it is already there and sets ~/.ssh/authorized_keys to mode 600 |
| `sshkey.list` | no command | `ssh -G [-F <file>] [-p <port>] [-i <identity>] [-o IdentitiesOnly=yes] [-J <jump>] -- <dest>` | once per saved host: prints what your local ssh config gives the host; connects to nothing (any `Match exec` command in your config still runs, as for every ssh run) |
| `host.known_hosts_path` | no command | `ssh -G [-F <file>] [-p <port>] [-i <identity>] [-o IdentitiesOnly=yes] [-J <jump>] -- <dest>` | one local evaluation of your ssh config, to say which known_hosts file the host uses; connects to nothing (`Match exec` commands in your config still run) |
| `remote.session` | interactive login shell | `ssh -tt -a -x -o ForwardX11=no -o ClearAllForwardings=yes -o ServerAliveInterval=15 -- <host>` |  |
| `remote.exec` | runs this command | `<command>` | exactly the command given, over `<direct>` |
| `remote.read_file` | runs this command | `head -c 8388609 -- '<path>'` | over `<direct>` |
| `remote.write_file` | runs this command | `t=$(mktemp '<path>'.XXXXXX) && cat > "$t" && mv -f "$t" '<path>'` | over `<direct>`; the text is sent on stdin |
| `host.import_ssh_config` | no command | `ssh -G [-F <file>] -- <alias>` | one local evaluation of your ssh config per listed alias, plus one `ssh -G -F /dev/null -- seyal-import-defaults` for ssh's built-in defaults; no connection (ssh runs your own `Match exec` commands and name lookups) |
| `host.export_ssh_config` | no command | `ssh -G [-F <file>] -- <alias>` | only for hosts imported from an ssh config, plus one `ssh -G -F /dev/null -- seyal-import-defaults`; a local evaluation, no connection |

| Action | Reaches the host through | When |
|---|---|---|
| `remote.open_url` | `forward.open` | a URL on a saved host: opens a loopback forward |
| `forward.rule_remove` | `forward.close` | the removed rule's forward, when it is open |
| `remote.fetch_open` | `host.copy_from` | downloads the file, then opens it here |
| `compose.call` | `host.api` | an item that lives on another host |
| `files.list` | `host.api` | with host_id |
| `files.preview` | `host.api` | with host_id |
| `files.select` | `host.api` | with host_id |
| `inbox.list` | `host.api` | with hosts |
| `inbox.dismiss` | `host.api` | with host_id |
| `inbox.snooze` | `host.api` | with host_id |
| `inbox.restore` | `host.api` | with host_id |
| `agent.list` | `host.api` | with host_id |
| `agent.get` | `host.api` | with host_id |
| (a grant ends) | `forward.close`, `host.disconnect` | a revoked or expired grant's forwards and connections are closed; no remote command |

| Placeholder | Stands for |
|---|---|
| `<base>` | `[-F <file>] -o BatchMode=yes -o ConnectTimeout=<s> [-o ServerAliveInterval=<n> -o ServerAliveCountMax=3] [-p <port>] [-i <identity>] [-o IdentitiesOnly=yes] [-J <jump>] -a\|-A -x -o ForwardX11=no [-o ClearAllForwardings=yes] [-o ControlPath=<private socket>]` |
| `<user-base>` | `<base>` without `-o ControlPath`: your ssh config's own ControlPath applies |
| `<dest>` | `[user@]host` of the saved profile, or `<alias>` for a host imported from an ssh config |
| `<alias>` | a `Host` name from your ssh config |
| `<your words>` | the words you typed or pasted after `ssh`, in order, with a leading `~/` of a `-F` or `-E` file written out in full |
| `<file>` | the ssh config an imported host came from, when it is not your default one (the forward and control-check rows use `-F /dev/null` instead) |
| `<host>` | the destination given to the action |
| `<part>` | the partial upload beside the remote path with a channel-specific suffix |
| `<direct>` | `ssh -a -x -o ForwardX11=no -o ClearAllForwardings=yes -o BatchMode=yes -o ConnectTimeout=<s> -o ServerAliveInterval=15 -- <host>` |
| `<sha256>` | `{ sha256sum 2>/dev/null \|\| shasum -a 256 2>/dev/null; } \| cut -d' ' -f1` |
<!-- remote-commands:end -->

Each call of an action in the first table is kept in a local record you can read back with `activity.remote_list` or export with `activity.remote_export`. It never holds output or what you type, and stays on this computer. See [See what ran](/terminal/connecting-machines/#see-what-ran). (**Not in release 2026.12.16**)

### Kubernetes

Kubernetes actions are separate from the ssh table above, because they run your own `kubectl` on this computer. Listing contexts (`kubectl config view`) reads local files and never calls a cluster. Four actions do reach a cluster, each only when you or an agent you granted call it: `kube.pods` runs `kubectl get pods` once, and `kube.exec_pane`, `kube.logs_pane` and `kube.port_forward` open a pane running `kubectl exec`, `logs` or `port-forward` with an explicit context and namespace. A port forward listens on this computer only and ends when its pane closes or the grant that opened it is revoked. Each call is kept in the same local record as the ssh actions, with the kubectl command that ran. A context with a protected label needs a grant issued with `"protected":true`, like a protected host. See [Pods](/terminal/connecting-machines/#pods). (**Not in release 2026.12.16**)

## Protected targets

On the development branch, panes and hosts with a protected environment label (only `prod` by default) need more than an ordinary grant. A token or agent can send input to them, or run commands on them, only when you issued its grant with `"protected":true`; otherwise the call is refused with `protected_target`. A grant of another machine never can. You are asked before a paste of several lines, broadcast input or a broadcast reaches such a pane. A pane is protected when it carries such a label, or while an `ssh` you typed in it names a saved host that does. The typed case is a safety net with [limits](/terminal/connecting-machines/#see-your-connections), so open protected machines from their saved host. One switch, `connections.protection`, turns this off. See [Environment labels](/terminal/connecting-machines/#environment-labels-and-protected-targets). (**Not in release 2026.12.16**)

## Agent access to hosts and contexts

On the development branch, a grant can name the saved hosts and Kubernetes contexts an agent may reach, and the kinds of action it may run there: `exec`, `open_pane`, `forward`, `copy`, `kube.read`, `kube.exec` and `protected`. A grant with no list allows every kind, as grants did before. Anything else is refused with `missing_scope`, naming what the grant lacks, and you can approve that one call when the agent asks. Revoking a grant closes the port forwards it opened at once; panes it opened on a host or context stay open unless you turn on `connections.revoke_close_panes`. A command it is already running on a host with `host.exec` or `remote.exec` is not stopped. The Connections view lists the agents that reach each host, on its **Agent Access** page and in a host's **Agents** tab, with a **Stop Access** button. (**Not in release 2026.12.16**)

## Where these checks apply

- Release 2026.12.16 checks the `approve` scope on direct `settings.set` calls for the three keys above. Reload applies valid configuration values for those keys without an approval request.
- On the development branch, Seyal also holds file changes to consent settings for approval and limits what tokenless programs can do from a pane or managed job. (**Not in release 2026.12.16**)

Seyal runs as you, and so do your other programs. For tokenless processes, the pane and job restrictions apply only when Seyal identifies them as running inside it. A `[keys]` entry for an ordinary action can still take effect when you press the key. Code running under your account can edit your configuration and state files directly.
