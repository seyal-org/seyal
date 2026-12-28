# Agent access scoped to saved hosts and Kubernetes contexts (#457)

Status: design note, written before the code. It changes authority, so it records what a grant
may do, how it is stored and what an older build does with it.

## Model

A grant already limits `sessions`, `panes` and `hosts` (saved-host ids). This adds two things:

- **`kube_contexts`**: an optional list of Kubernetes context names, same rules as `hosts`
  (`None` = no context limit, `Some` = only these; an action that names a context outside the list is
  refused).
- **`families`**: an optional list that narrows which kind of action the grant may run on a host
  or context target: `exec`, `open_pane`, `forward`, `copy`, `kube.read`, `kube.exec`, `protected`.
  `None` is every family, which is what every existing grant means, so nothing changes for them.
  `protected` is the CONN-004 permission under its family name: `families` containing it is the
  same as `protected: true`, and `token.issue` accepts either.

The action to family table is data in `policy_table.rs` (`FAMILIES`) and part of the policy
snapshot, so a change to it bumps `POLICY_REVISION`. First mapping:

| Family | Actions |
|---|---|
| `exec` | `host.exec`, `host.api`, `remote.exec`, `remote.read_file`, `remote.write_file` |
| `open_pane` | `remote.open_session`, `remote.session`, `kube.open_pane` |
| `forward` | `forward.open`, `forward.socket`, `host.ports` |
| `copy` | `host.copy_to`, `host.copy_from`, `host.copy_cancel`, `remote.fetch_open` |
| `kube.read` | `kube.pods`, `kube.logs_pane` |
| `kube.exec` | `kube.exec_pane`, `kube.port_forward` |

Status-like actions (`host.status`, `host.check`, `host.connect`, `host.disconnect`,
`forward.list`) need any family on the target. Actions that change saved data (`host.edit`,
`host.remove`, `forward.rule_*`) have no family: a grant with `families` set is refused them.

## Checks and typed errors

`Caller::authorize` runs the family check, then the existing target check. A refusal is
`missing_scope` (a new typed code) with a message naming what is missing, for example
`host.exec: this grant's families are ["copy"]; it needs exec`, or `this grant does not include host h2`. A grant's `protected` check (CONN-004) is
unchanged and runs after.

## Requests for missing targets

The existing approval flow is the only way past a refusal. `approval.request` for the refused
action already narrows the approved call to exactly the targets in its params
(`Caller::approved`); `kube_contexts` joins that narrowing. The approval card shows the action,
target, family and duration. Nothing widens the grant itself: a person who wants a standing
change issues a new grant.

## Storage and versioning

`tokens.json` goes from store schema 2 to 3. The new fields are `serde(default)`, so the migration
is the identity. The envelope already makes a build that does not know schema 3 run with an empty,
frozen, read-only token table and never overwrite the file (`store_schema.rs`), so an older build
refuses safely and deletes nothing. The token store's rollback stays fenced, so a downgrade means no grants work on the older build until the person upgrades again. A test covers: an old
file loads with every family, a file with families round-trips, and a schema-2 reader leaves a
schema-3 file untouched.

`POLICY_REVISION` bumps with the table and the new params, so revision-pinned grants stop
authenticating once, as with every bump (upgrade note).

## Revoke

Revoking a grant already closes the forwards it opened (`opened_by`, #450) and the sessions it
started, through `stop_work_of`. This changes one thing: a session that is a pane on a saved host,
an ssh destination or a Kubernetes context (its session metadata has `saved_host_id`, `host` or
`kube`) is kept unless the setting `connections.revoke_close_panes` is on, because the person may
be working in one. The reply lists what was kept as `panes_kept`. Forwards are always closed; the
port-forward panes of #454 will be forwards owned by the grant and close the same way. Everything
runs from the existing revoke and sweep paths, so there is no new timer or thread. Revoke ends the
forwards before it returns, which is what the one-second census test measures.

## Term

The Connections view's **Agent Access** page and a host's **Agents** tab show the live grants that reach a host
with a **Stop Access** button that asks first and calls `token.revoke` (this note first placed them in the
Connections popover, which the owner replaced on 2026-12-25). Term reads `token.list`
through the client interface and holds no grant data of its own.

## Out of scope

Team policies (#57, #61), remote device tokens (#299) and the Kubernetes actions themselves (#454).
