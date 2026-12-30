# Reading an agent's transcript (`thread.transcript`)

**Not in release 2026.12.16.** Status: implemented on the #388/#134 branch; owner decision (e) of 2026-12-19 (turn results use both a hook reply field and a bounded on-demand transcript read; pane agents may read their own results and their descendants’ results).

This note records a change to **read authority**: for the first time Core opens a file the provider wrote, outside Seyal's own state, on behalf of an agent in a pane. It says what is read, who may ask, what is checked on every read, what is bounded, and what is deliberately not built.

## What it is

`thread.transcript {agent, limit?}` returns the newest assistant messages (`limit` 1 to 20, default 1) from the provider's own transcript file or command export for that agent:

```json
{"agent": "kid", "available": true, "entries": [{"text": "..."}], "truncated": false,
 "source": "transcript", "note": "a claim from the provider's file"}
```

or `{"agent": "kid", "available": false, "reason": "..."}`. It is a read-scope, observe-effect, content-sensitivity action in the registry like `thread.get`; the CLI, MCP (`seyal_call`) and protocol derive from the same entry. The text is what the provider's file says the agent said: a claim, never Seyal's own record, and not proof the work is correct.

## Why it exists

The `reply` a hook carries (`last_assistant_message`) is cut to 8 KiB and exists only for agents whose hook sends it. A parent that wants a child's last few messages otherwise has to parse screen text. The file is the provider's own account of the turn.

## Authority

Who may name which agent is the `thread.get` lineage rule in `agents/spawn.rs`, extended to this action and no further:

| Caller | May read |
| --- | --- |
| an agent | itself, and any descendant (any `limit`) |
| anyone else | nothing: ancestors, siblings, cousins and unrelated agents are denied **(Not in release 2026.12.16)** |

**Not in release 2026.12.16.** The live pane spawn tree determines descendants for both `thread.get` and `thread.transcript`. Callers that are not pane tokens (the embedder, an admin or `read`-scoped token) are limited only by scope, as for `thread.get`.

## Threat model

The new capability is "make Core open a file and return part of it". The attacks that matter, and what stops each:

- **A caller names the file.** Nobody can. The path is not a parameter of `thread.transcript`, and no reply, listing, event or log carries it.
- **A pane's program names a file it should not read** (`/etc/shadow`, a key, another user's file). The only way a path reaches Core is the agent's own hook through the pane's authenticated `pane.report` (below); the program in a pane can already say anything about itself, so the path is treated as hostile. Confinement below makes it harmless: only files under the roots the manifest names, only `.jsonl`, only regular files this user owns.
- **A link or a swap** redirects a checked path to another file. Links are not followed (below) and what is opened must be what was checked.
- **A FIFO or device** blocks the reader. It is refused by `symlink_metadata` before any open, and the open is non-blocking.
- **A huge or hostile file** exhausts memory or time. Only the last 1 MiB is read; long lines are skipped.
- **Content smuggles a secret or an instruction.** Output is masked with the session's secret literals and the built-in credential shapes, bounded, and labelled a claim. A reader must treat it as untrusted text, like any agent output.

Same-user processes are not isolated from each other on this machine (see [security](../security.md)); this feature adds no authority a same-user process lacked, but it does widen what a pane token can make **Core** read, so the checks sit in Core.

## Where the path comes from

Only a hook field named by the agent kind's `hooks.transcript_field` (built in: `transcript_path` for `claude` and `codex`) supplies a path. It arrives in the bounded `pane.report {hook:{kind, event, fields}}` payload through the pane's authenticated report channel. `pane.report` rejects a top-level `transcript` parameter.

**Not in release 2026.12.16.** The path is stored privately only when `pane.report` applies to the current occupant, the hook kind matches the occupant's registered kind, and the filename identifies the provider session already associated by an unscoped control caller using `agent.report {agent, state, provider_session}`. The filename stem must match the session ID, with a dated rollout prefix allowed for UUID session IDs. Stale, unmapped and rejected reports leave the path alone. It is cleared when the occupant leaves, the record is replaced or removed, or the provider session changes.

## Confinement, re-checked at every read

**Not in release 2026.12.16.** The absolute `.jsonl` path is limited to 4 KiB, has no `..` component and must be under a configured root. Core expands `~/` from `HOME` and opens each directory relative to the preceding directory descriptor with `O_NOFOLLOW`, including the configured root. The file is opened read-only with `O_NOFOLLOW | O_NONBLOCK`. Descriptor metadata must identify a regular file owned by Core's effective uid and determines the bounded tail offset. A failure returns `available:false` without revealing the path.

Roots are manifest data: built in `~/.claude/projects` (claude) and `~/.codex/sessions` (codex); a user manifest may override them, is validated like other manifest fields (1 to 4 absolute or `~/` directories, no `..`, no control characters), and a change to `transcript` or `hooks.transcript_field` for an existing kind counts as an execution change (`exec_differs`), so loading it needs `approve` scope, as for launch and hook commands.

## Bounds

- Only the last **1 MiB** of the file is read; the partial first line of that tail is dropped.
- Lines over **256 KiB** and lines that do not parse as JSON are skipped.
- A line is selected by manifest data `transcript.select {path, equals}` (claude-like: `message.role` equals `assistant`; codex-like: `payload.role`), and its text taken by `transcript.text {path, item_types, field}` (claude-like: items of type `text`; codex-like: `output_text`). Tool input and output, thinking and other item types are never read.
- Each message is masked (`redact::scrub` with the runtime's secret literals), then cut to **8 KiB**; all messages together to **64 KiB**, newest first. `truncated` says that a message or a whole message was left out for size.
- The reply is in the screen frame class (4 MiB limit) by name, far under it by construction.

## Command exports

An approved transcript profile can supply argv for the kind’s launch executable with a final whole `{session}` argument. Only a matching authenticated pane hook can supply the session ID. Core validates it before spawning the executable in the verified local pane directory, with stdin closed and Seyal routing variables removed. No shell interpolates the arguments. A read may contact the provider’s service using the CLI’s existing sign-in.

Only `thread.transcript` starts an export. Core admits two concurrent exports, caps each output stream at 4 MiB and kills the process group at the 10-second deadline. A profile selects the message array within a JSON document or accepts JSONL, and can require an exact session ID in the document or first record. Assistant selection and redaction are shared with the file reader. Core rechecks the occupant, active profile, session binding and directory before returning data. Command output cannot contribute a managed turn reply.

## Deliberately not built

- The **raw or whole transcript**, or a way to page through it.
- **Tool calls, tool results and thinking**, in any form.
- A **caller-supplied path**, a path from `agent.report`, or a path from any non-hook source.
- **Reads of ancestors, siblings, cousins and unrelated agents.** **Not in release 2026.12.16.**
- **Not in release 2026.12.16.** If a resume changes the provider session ID, an unscoped control caller must update the association before the next hook can replace the path.
- **Live tailing**, subscription or push of new messages: each call is one bounded read.
- **Persisting the extracted text** anywhere (no thread entry, no event, no store); the path is not persisted either and does not survive a restart.
- A **native adapter** reading the provider's session API.

## Evidence and limits

The built-in claude and codex profiles are checked against synthetic fixtures of the shapes above (`agents/transcript.rs` unit tests, `tests/agent_transcript.rs`, `tests/agent_lineage.rs`), not against a live provider; neither provider's file format is a stable interface, so a change in it makes `thread.transcript` return nothing (never wrong text from another field) until the manifest data is updated. The codex `transcript_path` hook field is taken from the profile notes in [agent profiles](agent-profiles.md) and is unqualified until exercised. Customer docs: [coordinate agents](../../website/src/content/docs/agents/coordination.md) and [hooks and integrations](../../website/src/content/docs/agents/integrations.md).
