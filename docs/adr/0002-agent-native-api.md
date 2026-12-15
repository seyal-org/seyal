# ADR-0002: One action registry, many clients (agents, terminal, mobile)

Status: accepted

## Decision
- Every product capability (panes, sessions, input, output waits, popovers, settings, agents,
  worktrees, checkpoints, approvals, remote hosts) is a typed **action** in `seyal-core`'s registry
  with schema, description, permission scope and structured result/error.
- CLI, MCP tools, the client protocol and the terminal's command palette/keybindings are generated
  from that registry. A feature without an action does not exist. No UI-only behavior.
- Term is one client; mobile is a future client; agents are clients. All use the same versioned protocol.
- Protocol is transport-agnostic: request/response + event stream with sequence numbers, resumable
  after disconnect (snapshot + replay from seq), bounded queues with backpressure.
  Local: Unix socket. Remote (later): authenticated, encrypted transport added without changing messages.
- Screens sync as structured state (cell snapshot + diffs, scrollback ranges), never pixels, so a
  phone renders natively and agents read text.
- Security at the core boundary: per-client identity, pairing, capability tokens scoped by action
  and session; approvals for sensitive actions; audit log. Term gets no extra privileges.
- Human-facing prompts (approvals, pickers) are core-owned requests that any client can answer.

## Deferred
Mobile app, remote network transport and pairing UX (M08/M09). Only the seams above are built now.
