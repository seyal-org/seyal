//! The action specs this module registers.

use crate::runtime::ActionSpec;

const fn spec(
    name: &'static str,
    description: &'static str,
    scope: &'static str,
    params: &'static str,
) -> ActionSpec {
    ActionSpec {
        name,
        description,
        scope,
        params,
    }
}

pub const SPECS: &[ActionSpec] = &[
    spec(
        "host.add",
        "Save a validated host profile (explicit host id afterwards; never falls back to local)",
        "control",
        "{label, host, user?, port?, identity_file?, proxy_jump?, forward_agent?=false, keepalive_secs?=15|null, managed_control?=true, group?, tags?:[string], favorite?=false, environment?, identities_only?=false, upload_dir?}",
    ),
    spec(
        "host.edit",
        "Edit a profile; a live connection is dropped if connection fields change",
        "control",
        "{host_id, label?, host?, user?, port?, identity_file?, proxy_jump?, forward_agent?, keepalive_secs?, managed_control?, group?|null, tags?:[string], favorite?, environment?|null, identities_only?, upload_dir?|null}",
    ),
    spec(
        "host.remove",
        "Disconnect and delete a profile",
        "control",
        "{host_id}",
    ),
    spec(
        "host.rename_group",
        "Give every saved host of a group a new group name. Refused when an environment label of the config file covers the old name and not the new one. Contacts nothing",
        "control",
        "{from, to}",
    ),
    spec(
        "connections.show",
        "Ask your own window to show Quick Connect or the Connections view, optionally on a saved host. A person only: a token, an approved call or a limited caller is denied. Stores nothing and contacts nothing",
        "control",
        "{view:'quick'|'manage', host_id?, page?:'hosts'|'favorites'|'recent'|'open'|'kubernetes'|'forwards'|'keys'|'activity'|'agents', tab?:'details'|'forwards'|'activity'|'agents', group?, new_host?:bool, text?}",
    ),
    spec(
        "host.typed_list",
        "The hosts you reached by typing ssh in a pane, kept on this computer only (no network access): user, host, port, jump host and the paths of a key or config file",
        "read",
        "{}",
    ),
    spec(
        "host.typed_remove",
        "Forget one remembered typed host, or all of them; give exactly one of id or all:true",
        "control",
        "{id?, all?:bool}",
    ),
    spec(
        "host.list",
        "Saved hosts with their last known connection state, group, tags, favorite and last opened time (no network access); every filter given must match",
        "read",
        "{group?, tag?, favorite?:bool, text?}",
    ),
    spec(
        "connections.environments",
        "Environment labels (CONN-004) as they apply now: name, display, colour, whether the label is protected (`label_protected`) and whether that protection is on (`protected`, off when `connections.protection` is), with the host groups and Kubernetes contexts each label is assigned. Read from the config file's [environments.<name>] tables over the shipped dev, staging and prod; contacts nothing",
        "read",
        "{}",
    ),
    spec(
        "remote.open_session",
        "Open a pane using a saved host profile and an explicit pane anchor",
        "control",
        "{host_id, pane, placement:'split'|'new_tab', dir?:'right'|'down'}",
    ),
    spec(
        "host.read_address",
        "Read a typed address, ssh alias or ssh command line back as fields. Runs nothing, reads no file and contacts nothing. Only ssh asks you to sign in, in its pane: an address that carries its own sign-in is refused",
        "read",
        "{text}",
    ),
    spec(
        "remote.open_typed",
        "Open a pane running the ssh command line or address you typed (only a leading ~/ of a -F or -E file written out in full) (text), or ssh rebuilt from the fields of a remembered typed host (typed_id); give exactly one. Nothing is added and no host is saved. With reuse, panes whose ssh, still running, was given exactly the same user, host, port, HostName, jump, key and config file, and nothing else, are answered as {existing:[pane]} and nothing is opened. A person only: a token, an approved call, a schedule or a limited caller is denied. Options are passed to ssh as written, and an ssh option can start a local program",
        "control",
        "{text?, typed_id?, pane, placement:'split'|'new_tab', dir?:'right'|'down', reuse?:bool}",
    ),
    spec(
        "remote.reopen_session",
        "Reconnect a pane whose ssh to a saved host has ended: opens the same host in the same pane, under the old output (plain text) and a line saying when. Nothing is typed and nothing is run again. A person only: a token, an approved call or a remote grant is denied",
        "control",
        "{pane}",
    ),
    spec(
        "host.known_hosts_path",
        "The known_hosts file ssh uses for a saved host, from the local ssh -G: connects to nothing, though a `Match exec` line in your ssh config still runs. The file is not read",
        "read",
        "{host_id}",
    ),
    spec(
        "host.connect",
        "Open the host's private ssh connection. Auth failures are not retried; force:true retries after you fixed credentials",
        "control",
        "{host_id, timeout_ms?, force?}",
    ),
    spec(
        "host.disconnect",
        "Close the host's connection and every forward owned by it",
        "control",
        "{host_id}",
    ),
    spec(
        "host.status",
        "Probe the connection; stale forwards are cleaned up",
        "read",
        "{host_id}",
    ),
    spec(
        "host.check",
        "Host setup check: reachability, authentication, host trust, remote seyald and protocol compatibility. Installs nothing. Logs in to the host with the person's ssh identity, so it needs control",
        "control",
        "{host_id, timeout_ms?, force?:bool}",
    ),
    spec(
        "host.exec",
        "Run a command on a saved host (non-interactive; never retried). Once per idempotency_key: if the link drops or times out the outcome is reported uncertain (outcome_uncertain) and not repeated unless retry_uncertain:true",
        "control",
        "{host_id, command, timeout_ms?, idempotency_key?, retry_uncertain?:bool}",
    ),
    spec(
        "host.api",
        "Call an action on the remote seyald through ssh (argv-quoted) or a forwarded socket; rejects unsupported actions",
        "control",
        "{host_id, method, params?, forward_id?, timeout_ms?, idempotency_key?, retry_uncertain?:bool}",
    ),
    spec(
        "host.ports",
        "Listening TCP ports on a host (ss or lsof); says when neither tool exists. Logs in to the host with the person's ssh identity, so it needs control",
        "control",
        "{host_id, timeout_ms?}",
    ),
    spec(
        "port.discover",
        "Listening TCP ports on this machine (ss or lsof)",
        "read",
        "{}",
    ),
    spec(
        "forward.open",
        "Open a local (-L), reverse (-R) or dynamic SOCKS (-D) forward over the host connection, or a saved rule by rule_id (then give no other forward fields); without rule_id, direction and listen_port are required, and target_port unless dynamic. Loopback unless expose:true. The local port is checked first: a taken one is port_in_use, naming the holder when known",
        "control",
        "{host_id, direction?:'local'|'reverse'|'dynamic', listen_port?, target_port?, target_host?='127.0.0.1', expose?=false, rule_id?}",
    ),
    spec(
        "forward.rule_add",
        "Save a forward rule on a host (local -L, reverse -R or dynamic SOCKS -D; loopback unless expose:true, which needs the approve scope). auto_start rules open when the host is connected with host.connect",
        "control",
        "{host_id, kind:'local'|'reverse'|'dynamic', listen_port, target_host?='127.0.0.1', target_port?, label?, auto_start?=false, expose?=false}",
    ),
    spec(
        "forward.rule_edit",
        "Change a saved forward rule; an open forward keeps its settings until reopened. label, target_host and target_port take null to clear",
        "control",
        "{host_id, rule_id, kind?, listen_port?, target_host?, target_port?, label?, auto_start?, expose?}",
    ),
    spec(
        "forward.rule_remove",
        "Delete a saved forward rule and close its open forward",
        "control",
        "{host_id, rule_id}",
    ),
    spec(
        "forward.rule_list",
        "Saved forward rules with their state: open (forward_id), failed (last_error) or closed (no network access). One host's, or every host's without host_id",
        "read",
        "{host_id?}",
    ),
    spec(
        "forward.socket",
        "Forward a remote seyald unix socket to a private local socket. Use host.api with forward_id: that call is narrowed to your scopes. The socket path itself (a connection to it holds the remote daemon's full scope) is shown only to a caller that holds every scope",
        "control",
        "{host_id, remote_socket}",
    ),
    spec(
        "forward.list",
        "Open forwards with owner (opened_by), rule and exposure; include_ended adds the ones that lately closed or failed, with the reason and last error",
        "read",
        "{host_id?, include_ended?=false}",
    ),
    spec(
        "forward.close",
        "Close one forward. A caller limited to hosts may close only forwards of those hosts; host_id, when given, is ignored in favour of the forward's own host",
        "control",
        "{forward_id, host_id?}",
    ),
    spec(
        "host.copy_to",
        "Resumable verified upload (sha256, atomic rename); never overwrites unless asked. remote_path may start with ~/ (the remote home). A file over the remote.transfer_max_bytes setting is refused (too_large). Progress arrives as host.transfer events; transfer_id lets host.copy_cancel stop it, leaving the channel-specific resumable partial file",
        "control",
        "{host_id, local_path, remote_path, overwrite?, max_bytes?, timeout_ms?, transfer_id?, local_confirmed?}",
    ),
    spec(
        "host.copy_from",
        "Resumable verified download (sha256, atomic rename); never overwrites unless asked. remote_path may start with ~/. Give local_path, or folder to keep the name the file has on the host. Same size limit, progress and cancel as host.copy_to. local_confirmed:true (the person's own app only; a token, approved call or limited caller is denied) treats the folder of local_path as authorized for this one call",
        "control",
        "{host_id, remote_path, local_path?, folder?, overwrite?, max_bytes?, timeout_ms?, transfer_id?, local_confirmed?}",
    ),
    spec(
        "host.copy_cancel",
        "Stop a running host.copy_to or host.copy_from by its transfer_id after the chunk in flight; the partial file stays and a repeat of the copy resumes it. Runs nothing on a remote machine",
        "control",
        "{host_id, transfer_id}",
    ),
    spec(
        "core.hello",
        "Negotiate protocol version and required features; incompatibility is an explicit error",
        "read",
        "{protocol, min_protocol?=1, require?:[string]}",
    ),
    spec(
        "core.auth",
        "Present a scoped token; this connection is narrowed to its scopes, actions and targets (never widened). A single-use token is consumed; subject, when given, must match the grant's",
        "read",
        "{token, subject?}",
    ),
    spec(
        "token.issue",
        "Issue a scoped, expiring device/agent token (secret shown once, stored hashed). With profile (mcp|agent_hook|plugin) the grant is limited to the profile's resolved actions, and without confirm:true only previews them. protected:true lets it send input to and run commands on protected targets (CONN-004); without it those are refused with protected_target. kube_contexts names Kubernetes contexts the grant may reach; families limits which action families it may run on hosts and contexts (none given: all). An action outside them is refused with missing_scope",
        "approve",
        "{label, kind:'device'|'agent', subject, scopes?:[read|input|task|control], sessions?:[id], panes?:[id], hosts?:[id], ttl_secs, profile?:mcp|agent_hook|plugin, actions?:[remote.open_session], single_use?:bool, confirm?:bool, digest?, clipboard?:[read|write], protected?:bool, kube_contexts?:[name], families?:[exec|open_pane|forward|copy|kube.read|kube.exec|protected]}",
    ),
    spec("token.list", "Tokens (no secrets)", "approve", "{}"),
    // OpenSSH config import and export (#447).
    spec(
        "host.import_ssh_config",
        "List the concrete Host aliases of an OpenSSH client config (default ~/.ssh/config or the remote.ssh_config_path setting) with each one's effective settings from the local ssh -G, and their status: new, already_saved, conflict or skipped. A dry run unless confirm:true with select; imported hosts keep the alias so your config keeps applying, and a saved host is never overwritten. No SSH connection is made, but ssh -G runs your config's Match exec commands. With confirm:true, group puts every imported host in that group, and the reply is the result only: {dry_run:false, imported, not_imported, limit}. Without confirm, select lists and asks ssh about those aliases only. names_only:true (with path, after, stamp and limit only; after is the alias `next` gave, with that page's stamp, and changed:true says the files or their saved aliases changed) starts no process: it lists each alias with its file, new or saved, and what its own Host block says literally",
        "control",
        "{path?, select?:[alias], confirm?:bool, group?, compact?:bool, after?, stamp?, limit?, names_only?:bool}",
    ),
    spec(
        "host.export_ssh_config",
        "Write saved hosts as an OpenSSH config snippet; an imported host's settings come from the local ssh -G for its alias (no SSH connection). Returned as text, or, for a person only, written to a new file (never overwritten, never ~/.ssh/config)",
        "control",
        "{host_ids?:[id], path?}",
    ),
    spec(
        "activity.remote_list",
        "The local record of remote activity, newest first: who asked (person or agent grant), host, the exact command, API method or transfer paths (credentials masked), outcome, bytes and idempotency key. Never output or pane input. Reports unreadable lines as damaged",
        "read",
        "{host_id?, caller?:'person'|'agent'|<grant id>, since?:ms, limit?=100}",
    ),
    spec(
        "activity.remote_export",
        "The local record of remote activity as JSON Lines, oldest first, one page per call: pass the reply's next as after for the next page (null when done)",
        "read",
        "{host_id?, caller?:'person'|'agent'|<grant id>, since?:ms, after?:seq}",
    ),
    spec(
        "host.install_key",
        "Install a public key on a saved host, command shown first. Without confirm it only returns the exact command, host and the key's fingerprint and runs nothing on the host. With confirm:true (and pane, placement) it opens a pane running the user's ssh-copy-id, or one POSIX sh command through ssh when ssh-copy-id is not found; the host's login prompt appears in that pane. The key is added only if its line is not there yet. Records the command and fingerprint in remote activity with a started outcome because this call does not track the pane command's exit",
        "control",
        "{host_id, public_key_file, confirm?:bool, fingerprint? (required with confirm), pane?, placement?:'split'|'new_tab', dir?:'right'|'down'}",
    ),
    spec("token.revoke", "Revoke a token", "approve", "{token_id}"),
    // ---- SSH keys (CONN-010): local tools only; Seyal never stores or reads a private key.
    spec(
        "sshkey.list",
        "SSH key pairs in the key folder (type, bits, fingerprint, comment, passphrase set or not), the agents that hold them and the saved hosts that offer them (from the local ssh -G). Runs only local tools and no remote command; ssh -G connects to nothing, though a `Match exec` line in your ssh config still runs. usage:false starts no ssh and lists no saved host",
        "read",
        "{usage?:bool}",
    ),
    spec(
        "sshkey.public_key",
        "The public key line and fingerprint of a key that sshkey.list lists, read from its .pub file; the private key is never opened",
        "read",
        "{file}",
    ),
    spec(
        "sshkey.generate",
        "Open a pane running the user's ssh-keygen, where the person types the passphrase. Refuses an existing file; without file, the first free id_<type>[_n] in the key folder",
        "control",
        "{file?, type?:'ed25519'|'ecdsa'|'rsa'=ed25519, bits?, comment?, pane, placement:'split'|'new_tab', dir?:'right'|'down'}",
    ),
    spec(
        "sshkey.add_to_agent",
        "Open a pane running the user's ssh-add for a key file, where the person types the passphrase; keychain:true also stores it in the macOS Keychain",
        "control",
        "{file, keychain?:bool, pane, placement:'split'|'new_tab', dir?:'right'|'down'}",
    ),
];

pub fn handles(m: &str) -> bool {
    SPECS.iter().any(|s| s.name == m)
}
