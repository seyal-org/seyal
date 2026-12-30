# Agent activity in the sidebar

**Goal.** The sidebar lists tracked agents across workspaces and indents child agents under their
recorded parent. **View activity** opens the right panel, where **Processes & jobs** lists running
terminal work and managed jobs.

## Options
1. Term derives it by calling `agent.list`, `job.list`, … itself. Rejected: ADR-0002 (no UI-only logic),
   and a process scan belongs in Core.
2. One Core read action `activity.state`, also embedded in `panel.state` so the sidebar still makes one
   call. **Chosen.** CLI, MCP and the window show the same data.

## Sources (all observed or reported, none invented)
- **Agents:** `agent.list`, grouped by `parent` (agents started by another agent).
- **Subagents:** an agent's own subagents (e.g. Claude Code's Task tool) are not processes, so the
  agent's hooks would report them through the proposed `agent.subagent {event: start|stop, id, kind?}` (`seyalctl agent subagent
  start|stop` reads the hook's JSON on stdin; `hooks.install` adds the entries). A claim, shown as such,
  shown as a count on the agent's row, bounded per agent (64) and dropped when its session ends.
- **Background:** (a) managed jobs, `job.list` state `running`, labelled with `started_by`;
  (b) the foreground program of each pane (`foreground:true`): the leader of the terminal's
  foreground group when it is not the shell, not an interactive shell, not ignored, and has run
  `activity.min_age_secs` (default 2) so instant commands never flicker; a pane whose own command is
  the program counts too. A pane with an agent lists the agent instead; (c) processes of a session's tree: live descendants of the session's shell that lead their own
  process group and are not the foreground group (a `cmd &`, a dev server an agent started). One `ps`
  snapshot per call, bounded (`activity.max_items`, default 100).
- **Noise control is data:** `activity.ignore` (comma list of program names; the default lists standalone language-server binaries, matched by the program's own name, and a set value replaces it) hides
  matching background processes and foreground
  programs in **Activity**. The [quit](quit-and-background.md) and
  [pane-close](../term-keys.md) checks apply the filter only to background processes. No program name is built into the logic: the default is the setting's data.

## Run Summary
Opening a run from Activity lands on its Summary, a Term-only view of one `run.get` read (no Core
or protocol change). The pill words come from the run's `state`, `disposition`, `stalled`, pending
approvals and `needs_attention`, never from a guess: an unrecorded state reads **State unknown** in the
idle colour. Colour is never the only signal; the words carry the state. Colours are the status set
(working, needs input, success, failure, idle). Rows show only recorded facts: **Changed** needs Git
evidence (its file count is `files_touched`; the branch is not in the run record, so it is not shown),
**Last reply** needs the reply text to have been loaded (open Reply once), **Tasks** reads "N open of M",
**Usage** only when the adapter reports it. When nothing is recorded, one sentence replaces the rows, and
it only names what the record says is absent. Details holds the old low-level lines unchanged.
Keys: Up and Down move through the rows, Enter opens a linked row or toggles Details, N, T, C, V and K
switch views, Left and Right step between segments where the view does not use them itself, E, Space and
Delete act on the run. Views with nothing recorded are dimmed but still open by key and say what is missing.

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

Action feedback is a transient notice that never enters the inbox. The release jump key
(`attention.jump`) goes to the next blocked agent.
It also visits panes with pending requests and reveals their tabs.
