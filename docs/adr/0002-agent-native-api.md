# ADR-0002: One action registry, many clients (agents, terminal, mobile)

Status: accepted. Local agent routing clarified by #746 (2026-12-29).

## Decision
- Every product capability (panes, sessions, input, output waits, popovers, settings, agents,
  worktrees, checkpoints, approvals, remote hosts) is a typed **action** in `seyal-core`'s registry
  with schema, description, permission scope and structured result/error.
- CLI, MCP tools, the client protocol and the terminal's command palette/keybindings use the same
  typed action registry. MCP exposes curated wrappers and the full action surface through that
  registry. A feature without an action does not exist. No UI-only behavior.
- For actions issued inside an agent pane, use the verified pane CLI route over the local Unix
  socket first. It resolves to the owning Seyal service, including named and resumed sessions.
  Verify the socket and peer before passing the pane credential.
- Use configured MCP access to that same owning service only when the local CLI/socket route is
  unavailable before dispatch. A permission denial or action refusal never triggers a second route.
  If delivery may have occurred but the result is unknown, inspect action state before retrying.
- Term is one client; mobile is a future client; agents are clients. All use the same versioned protocol.
- Protocol is transport-agnostic: request/response + event stream with sequence numbers, resumable
  after disconnect (snapshot + replay from seq), bounded queues with backpressure.
  Local: Unix socket. Remote (later): authenticated, encrypted transport added without changing messages.
- Screens sync as structured state (cell snapshot + diffs, scrollback ranges), never pixels, so a
  phone renders natively and agents read text.
- Security at the core boundary: per-client identity, capability tokens scoped by action and
  session; approvals for sensitive actions; audit log. Core remains the authority for action and
  grant decisions. Same-service MCP does not widen grants, bypass refusals or authorize cross-service
  routing. Term gets no extra privileges.
- Human-facing prompts (approvals, pickers) are core-owned requests that any client can answer.

## Deferred
Mobile app, remote network transport and pairing UX (M08/M09). Only the seams above are built now.
Named-service pane routing and local-first MCP fallback are implemented and verified by #746.
MCP remains an explicitly configured route; this decision does not authorize fallback after
denial or uncertain dispatch. See [agent lifecycle actions](../agent-lifecycle-actions.md),
[service and trust boundaries](../service.md), and [ADR-0007](0007-agent-runs-and-orchestration.md).
