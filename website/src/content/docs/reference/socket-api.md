---
title: Socket API
description: Connect directly to the Seyal runtime over its local socket, negotiate a version, and resume events.
---

The Unix socket API exposes the runtime's typed actions. Use the [CLI](/reference/cli/) for shell scripts and the [MCP server](/reference/mcp/) for MCP clients. Direct clients can use the repository's Rust `seyal-client` and `seyal-protocol` crates for discovery, framing, and subscriptions.

## Find the socket

The service uses an owner-only Unix socket. Use the socket path configured for the service you mean to reach. Default discovery checks `SEYAL_SOCKET`, then the per-user runtime directory, then a per-user data directory. These are the common socket paths.

Each local app checks the channel reported by the service before using it. A custom socket
must reach a service reporting the same channel. Legacy services without a channel field are
accepted at their channel’s usual socket paths on builds with channel isolation.

| Context | Candidate |
| --- | --- |
| Runtime directory | `$XDG_RUNTIME_DIR/seyal/core.sock` |
| Linux login without `XDG_RUNTIME_DIR` | `/run/user/<uid>/seyal/core.sock`, when the user directory exists |
| macOS data directory | `~/Library/Application Support/seyal/core.sock` |
| Linux data directory | `$XDG_DATA_HOME/seyal/core.sock` or `~/.local/share/seyal/core.sock` |

Named desktop services have distinct sockets, such as `core-work.sock`. The order of the data-directory candidates depends on the platform. Clients should verify the server's local user identity before sending credentials.

## Frame a request

Prefix the UTF-8 JSON body with its byte length as a four-byte unsigned big-endian integer. Requests have a numeric `id`, an action name in `method`, and optional `params`. Replies repeat the ID, set `ok`, and carry a `result` or an `error` with a stable `code` and a human-readable `message`.

Begin with version negotiation. This request asks for protocol major 1.

```json
{"id":1,"method":"core.hello","params":{"protocol":1}}
```

Inspect `result.negotiated`. A client that implements several major versions can specify its minimum as `min_protocol`. Use `require` for named capabilities your client needs. Handle `incompatible_protocol` and `missing_feature` before sending dependent requests.

After negotiation, you can call an action such as `session.list`.

```json
{"id":2,"method":"session.list","params":{}}
```

Use `actions.list` for action names and scopes and `api.schema` for the machine-readable schema. The schema types the inputs; every result is declared as plain JSON, so check the fields you read. Control requests have a 64 KiB body limit. Reply limits vary by action, including up to 512 KiB for metadata and 4 MiB for screen data. Use bounded reads and the service's pagination or chunking support when available.

## Limit the caller

The socket is local to the operating-system account. To bind a connection to an issued grant, call `core.auth` with the token in `params.token`. Use one grant per connection and stop on authentication failure. `core.restrict` can further narrow a connection to scopes, actions, or targets. Its optional `grant`, which Seyal sends when a call comes from a grant on another machine, is an object `{id, ttl_secs?, approved?}`; any other non-null value is refused and leaves the connection with no permissions. (**Not in release 2026.12.16**) These controls govern Seyal access within the same OS user account.

## Follow changes

Call `events.poll` with the latest event sequence in `after` and the saved service boot ID in `boot` when resuming. Use `timeout_ms` for a bounded long poll. Save the updated cursor once you have applied the batch. On `gap`, read fresh snapshots before consuming more changes. A service restart or old cursor can prevent replay.

Handle `denied` by checking the grant and target. Treat a disconnected or timed-out write as potentially applied, and inspect the target before retrying. Use a separate connection for a long poll if your client needs to issue other requests while waiting.
