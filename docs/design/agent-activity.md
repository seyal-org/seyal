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
  agent's hooks would report them through the proposed `agent.subagent {event: start|stop, id, kind?}` (**Not in release 2026.12.16**) (`seyalctl agent subagent
  start|stop` reads the hook's JSON on stdin; `hooks.install` adds the entries). A claim, shown as such,
  bounded per agent (64) and dropped when the agent's session ends.
- **Background:** (a) managed jobs, `job.list` state `running`, labelled with `started_by` (client and origin, and, additively, the `session` and `pane` the request acted for when it was narrowed to one pane or came from a program running in one; the job row then names that pane's `agent`, `tab` and `workspace`; work receipts' `started_by` and `ended_by` carry the same two fields);
  (b) the foreground program of each pane (`foreground:true`): the leader of the terminal's
  foreground group when it is not the shell, not an interactive shell, not ignored, and has run
  `activity.min_age_secs` (default 2, **Not in release 2026.12.16**) so instant commands never flicker; a pane whose own command is
  the program counts too. A pane with an agent lists the agent instead; (c) processes of a session's tree: live descendants of the session's shell that lead their own
  process group and are not the foreground group (a `cmd &`, a dev server an agent started). One `ps`
  snapshot per call, bounded (`activity.max_items`, default 100).
- **Noise control is data:** `activity.ignore` (comma list of program names, default empty) hides
  matching background processes in release 2026.12.16. The development branch also filters foreground
  programs in **Agents & processes** and **Activity**. The development [quit](quit-and-background.md) and
  [pane-close](../term-keys.md) checks apply the filter only to background processes. (**Not in release 2026.12.16** applies to the development rules.) No program name is built in.

## Cost
Read on the sidebar's existing refresh (focus, layout, agent change, 3 s while visible). The process
scan runs only when the sidebar is shown and a call asks for it (`processes` flag, true for the sidebar).

## Limits
Processes that share the foreground group beyond its leader (agent children that never `setsid`) are not listed;
subagents appear only for agents whose hooks are installed.

## News about an agent (inbox and toasts)
The inbox and the toasts are fed by one path: Core's alerts (`alert.new`), not by the window comparing
agent lists. An alert is raised for an agent that needs a person, fails, exits, or finishes a turn
(working to idle after a reported Stop or at least three seconds of observed work; for a submitted prompt, the first settled observed idle the lifecycle accepts for that submission after Seyal recognised work or a question for it; `turn_finished` on the
`agent.state` event, and the agent's state does not change). A focused development window reports
the tab it shows with `alert.focus`. Core suppresses alerts for that tab even when a different pane
has keyboard focus. The window shows a toast when `notify.channel = in_app` and lists unread finished
turns under Done. The service sends eligible alerts when the channel is `system`.
(**Not in release 2026.12.16** applies to the development window and notification routing.)

Action feedback is a transient notice that never enters the inbox. The release jump key
(`attention.jump`) goes to the next blocked agent.
The development branch also visits panes with pending requests and reveals their tabs. (**Not in release 2026.12.16** applies to the added targets.)
