# Agent activity in the sidebar

**Goal.** Below the session list, two collapsible sections with counts: **Agents (n)** — every running
agent in every workspace, each with its subagents nested — and **Background (n)** — work that runs
without being the thing you look at: managed jobs and processes left running by a terminal or an agent.

## Options
1. Term derives it by calling `agent.list`, `job.list`, … itself. Rejected: ADR-0002 (no UI-only logic),
   and a process scan belongs in Core.
2. One Core read action `activity.state`, also embedded in `panel.state` so the sidebar still makes one
   call. **Chosen.** CLI, MCP and the window show the same data.

## Sources (all observed or reported, none invented)
- **Agents:** `agent.list`, grouped by `parent` (agents started by another agent).
- **Subagents:** an agent's own subagents (e.g. Claude Code's Task tool) are not processes, so the
  agent's hooks report them: `agent.subagent {event: start|stop, id, kind?}` (`seyalctl agent subagent
  start|stop` reads the hook's JSON on stdin; `hooks.install` adds the entries). A claim, shown as such,
  bounded per agent (64) and dropped when the agent's session ends.
- **Background:** (a) managed jobs, `job.list` state `running`, labelled with `started_by`;
  (b) processes of a session's tree: live descendants of the session's shell that lead their own
  process group and are not the foreground group (a `cmd &`, a dev server an agent started). One `ps`
  snapshot per call, bounded (`activity.max_items`, default 100).
- **Noise control is data:** `activity.ignore` (comma list of program names, default empty) hides
  helper processes a user does not care about. No program name is built in.

## Cost
Read on the sidebar's existing refresh (focus, layout, agent change, 3 s while visible). The process
scan runs only when the sidebar is shown and a call asks for it (`processes` flag, true for the sidebar).

## Limits
Processes that share the foreground group (agent children that never `setsid`) are not listed;
subagents appear only for agents whose hooks are installed.
