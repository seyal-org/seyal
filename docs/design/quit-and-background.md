# Closing, quitting and background work (MUX-049, MUX-050)

> **Superseded in part.** On the development branch, the setting is `quit.behavior` (`ask` | `keep` |
> `stop`), the list of what would be lost comes from `session.running`, and the one-time notice
> is recorded by `notice.claim` in the state directory (no `app.on_close`, `app.quit_impact` or
> `app.background_notice_secs`). Cmd+Q and the window close button use that setting. The running
> confirmation checks include background commands matched by `activity.ignore`. An empty list
> makes Cmd+Q leave the service running quietly under `ask`. If the running state cannot be read,
> the window asks for explicit stop confirmation. Use `keep` to leave work running when quitting. The palette’s
> **Quit Seyal and End All Shells** runs `core.stop` after confirmation even when the running list is empty.
> (**Not in release 2026.12.16**) Stopping the service withdraws every waiting agent request
> (`requests_withdrawn` in the `core.stop` answer).
>
> The macOS app menu’s Quit item leaves the background service running in both versions. In release
> 2026.12.16, Cmd+Q invokes that same item. See [keyboard controls](../term-keys.md).

**Problem.** The service keeps every shell, server and agent running when the window closes (MUX-001,
like a tmux server). That is the point of the design, but today it is invisible: closing the window
looks like stopping. In release 2026.12.16, users can end everything by confirming `app.quit_all`
in the palette or running `seyal-term --stop-all`. Some people expect a quit to stop
everything (battery, a laptop going home, agents spending money in the background); others expect
their dev server and agents to keep going. Both are legitimate, so it is a choice, made visibly.

## Options
1. Keep running silently (today). Rejected: work and cost continue unseen; no window-less way to stop.
2. Always end everything on quit (plain terminal behaviour). Rejected: loses the multiplexer value
   and kills long agent runs by accident.
3. **Explicit verbs + a remembered choice + a visible background indicator.** Chosen.

## Decision
- **Two verbs everywhere** (app menu, palette, status item): **Close Window** (work keeps running)
  and **Quit Seyal and End All…** (existing `app.quit_all` confirm card). Plus `seyalctl`/CLI.
- **Setting `app.on_close`**: `ask` (default) | `keep_running` | `end_all`. It applies when the last
  window closes and on the platform's quit (macOS ⌘Q, the window close button elsewhere).
  `ask` shows a card only when something would keep running; otherwise the window just closes:
  "3 agents (2 working, 1 waiting for you) and 2 programs keep running" with the list, buttons
  **Keep running** (default) and **Quit and end all**, and "Remember my choice" (writes the setting).
  `end_all` still shows the existing confirm card when agents are working (it ends paid work).
- **Background notice**: after closing with work running, one system notification "Seyal is still
  running 3 agents and 2 programs" (click opens Seyal); not repeated within
  `app.background_notice_secs` (3600).
- **Status item** (menu bar on macOS, tray where the desktop supports one): shown while the service
  runs without a window (`app.status_item`: `when_background` default | `always` | `never`). Icon
  carries agent counts as text in the menu (blocked first); menu: Open Seyal, the agents (click
  focuses), programs count, Quit Seyal and End All…. Where no tray exists, notifications are the
  fallback and the docs say so.
- **One source of truth**: Core action `app.quit_impact` returns agents by state (with usage when
  reported), running programs per pane (foreground non-shell and background processes, from
  `activity.state`), managed jobs; the card, notice, status item and `app.quit_all` card all use it.
- **Platform**: pure Rust. macOS status item and app menu through objc2 AppKit bindings; Linux
  StatusNotifierItem over D-Bus only if a small, licence-checked crate fits, else notification
  fallback; Windows later with the Windows adapter. The design task measures dependency cost first.

## System restart (no change of principle, made explicit in the UI)
A reboot ends every process: the kernel stops them, for tmux too. Seyal does not start
at login unless the person opts in (`seyald --print-unit systemd|launchd` prints a unit today;
an opt-in "Start at login" toggle belongs to ACT-025). When Seyal next starts:
- the layout returns with fresh login shells in the saved folders, each pane labelled "restored;
  original process ended" (STATE-004); commands are never re-run silently (proposed [ADR-03](../adr/proposed.md));
- programs the person allowlisted can be re-run in restored panes (STATE-006/007 resume rules,
  e.g. a dev server);
- agents are offered to resume their conversations (AGT-076): the startup card asks when
  `core.restore_card` is on, and only an explicit `resume.run` starts one; nothing resumes on its
  own;
- saved scrollback is shown only if history saving was turned on (STATE-003, off by default);
- run records, timelines and pinned git evidence are intact (AGT-055..057); open orchestration
  tasks continue on resumed agents or end `orphaned`.
The startup card summarises this once: "Restored 4 tabs. 2 programs can be resumed.". **Built (#147):**
one confirm card per resumable program (Resume runs `resume.run` for exactly that record; Cancel
runs nothing and ends the questions; asked once per open window; the person typing in the pane
ends the offer in every window, closing a card already open for it at the next poll; the card says
Resume replaces the shell now in the pane), `core.restore_card` turns it off, and each restored
pane carries a window strip (not written into the pane's stream) until the first input or Dismiss.
Not built: a single card with per-item buttons. There is no automatic resume: a setting that
resumed on its own would re-run programs without a request, so only the explicit
`session.resume`/`resume.run` paths exist.

## Tests
Core: `app.quit_impact` counts with stand-in agents, programs and jobs. Term: card shown only when
something runs; each setting value; remember choice; notice rate limit; status item model (counts,
blocked first, actions call the same Core actions); restart summary model from a restored
snapshot. Live: macOS menu bar item and ⌘Q path on the owner's machine; Linux tray where available.
