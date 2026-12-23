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
        "{label, host, user?, port?, identity_file?, proxy_jump?, forward_agent?=false, keepalive_secs?=15|null, managed_control?=true, group?, tags?:[string], favorite?=false, environment?, upload_dir?}",
    ),
    spec(
        "host.edit",
        "Edit a profile; a live connection is dropped if connection fields change",
        "control",
        "{host_id, label?, host?, user?, port?, identity_file?, proxy_jump?, forward_agent?, keepalive_secs?, managed_control?, group?|null, tags?:[string], favorite?, environment?|null, upload_dir?|null}",
    ),
    spec(
        "host.remove",
        "Disconnect and delete a profile",
        "control",
        "{host_id}",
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
        "Host setup check: reachability, authentication, host trust, remote seyald and protocol compatibility. Installs nothing",
        "read",
        "{host_id, timeout_ms?}",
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
        "Listening TCP ports on a host (ss or lsof); says when neither tool exists",
        "read",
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
        "Open a local (-L) or reverse (-R) forward over the host connection; loopback unless expose:true",
        "control",
        "{host_id, direction:'local'|'reverse', listen_port, target_port, target_host?='127.0.0.1', expose?=false}",
    ),
    spec(
        "forward.socket",
        "Forward a remote seyald unix socket to a private local socket. Use host.api with forward_id: that call is narrowed to your scopes. The socket path itself (a connection to it holds the remote daemon's full scope) is shown only to a caller that holds every scope",
        "control",
        "{host_id, remote_socket}",
    ),
    spec(
        "forward.list",
        "Open forwards with owner and exposure",
        "read",
        "{host_id?}",
    ),
    spec(
        "forward.close",
        "Close one forward",
        "control",
        "{forward_id}",
    ),
    spec(
        "host.copy_to",
        "Resumable verified upload (sha256, atomic rename); never overwrites unless asked. remote_path may start with ~/ (the remote home). A file over the remote.transfer_max_bytes setting is refused (too_large). Progress arrives as host.transfer events; transfer_id lets host.copy_cancel stop it, leaving the resumable .seyal-part file",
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
        "Issue a scoped, expiring device/agent token (secret shown once, stored hashed). With profile (mcp|agent_hook|plugin) the grant is limited to the profile's resolved actions, and without confirm:true only previews them. protected:true lets it send input to and run commands on protected targets (CONN-004); without it those are refused with protected_target",
        "approve",
        "{label, kind:'device'|'agent', subject, scopes?:[read|input|task|control], sessions?:[id], panes?:[id], hosts?:[id], ttl_secs, profile?:mcp|agent_hook|plugin, actions?:[remote.open_session], single_use?:bool, confirm?:bool, digest?, clipboard?:[read|write], protected?:bool}",
    ),
    spec("token.list", "Tokens (no secrets)", "approve", "{}"),
    // OpenSSH config import and export (#447).
    spec(
        "host.import_ssh_config",
        "List the concrete Host aliases of an OpenSSH client config (default ~/.ssh/config or the remote.ssh_config_path setting) with each one's effective settings from the local ssh -G, and their status: new, already_saved, conflict or skipped. A dry run unless confirm:true with select; imported hosts keep the alias so your config keeps applying, and a saved host is never overwritten. No SSH connection is made, but ssh -G runs your config's Match exec commands",
        "control",
        "{path?, select?:[alias], confirm?:bool}",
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
    spec("token.revoke", "Revoke a token", "approve", "{token_id}"),
];

pub fn handles(m: &str) -> bool {
    SPECS.iter().any(|s| s.name == m)
}
