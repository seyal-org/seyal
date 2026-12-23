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
        "{label, host, user?, port?, identity_file?, proxy_jump?, forward_agent?=false, keepalive_secs?=15|null, managed_control?=true, group?, tags?:[string], favorite?=false, identities_only?=false}",
    ),
    spec(
        "host.edit",
        "Edit a profile; a live connection is dropped if connection fields change",
        "control",
        "{host_id, label?, host?, user?, port?, identity_file?, proxy_jump?, forward_agent?, keepalive_secs?, managed_control?, group?|null, tags?:[string], favorite?, identities_only?}",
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
        "Resumable verified upload (sha256, atomic rename); never overwrites unless asked",
        "control",
        "{host_id, local_path, remote_path, overwrite?, max_bytes?, timeout_ms?}",
    ),
    spec(
        "host.copy_from",
        "Resumable verified download (sha256, atomic rename); never overwrites unless asked",
        "control",
        "{host_id, remote_path, local_path, overwrite?, max_bytes?, timeout_ms?}",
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
        "Issue a scoped, expiring device/agent token (secret shown once, stored hashed). With profile (mcp|agent_hook|plugin) the grant is limited to the profile's resolved actions, and without confirm:true only previews them",
        "approve",
        "{label, kind:'device'|'agent', subject, scopes?:[read|input|task|control], sessions?:[id], panes?:[id], hosts?:[id], ttl_secs, profile?:mcp|agent_hook|plugin, actions?:[remote.open_session], single_use?:bool, confirm?:bool, digest?, clipboard?:[read|write]}",
    ),
    spec("token.list", "Tokens (no secrets)", "approve", "{}"),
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
        "Install a public key on a saved host, command shown first. Without confirm it only returns the exact command, host and the key's fingerprint and runs nothing on the host. With confirm:true (and pane, placement) it opens a pane running the user's ssh-copy-id, or one POSIX sh command through ssh when ssh-copy-id is not found; the host's login prompt appears in that pane. The key is added only if its line is not there yet. Records the command and fingerprint in the remote activity",
        "control",
        "{host_id, public_key_file, confirm?:bool, fingerprint? (required with confirm), pane?, placement?:'split'|'new_tab', dir?:'right'|'down'}",
    ),
    spec("token.revoke", "Revoke a token", "approve", "{token_id}"),
    // ---- SSH keys (CONN-010): local tools only; Seyal never stores or reads a private key.
    spec(
        "sshkey.list",
        "SSH key pairs in the key folder (type, bits, fingerprint, comment, passphrase set or not), the agents that hold them and the saved hosts that offer them (from the local ssh -G). Runs only local tools and no remote command; ssh -G connects to nothing, though a `Match exec` line in your ssh config still runs",
        "read",
        "{}",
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
