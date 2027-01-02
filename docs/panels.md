# Information panels

A sidebar on the left, a panel on the right and a bell in the top bar. They sit inside the window
around the pane grid and shrink it; they never float. Every effect is a Core action, so a script
or agent can do the same (`crates/seyal-term/src/panels.rs` is the layout and drawing, `panel_ctl.rs` the
window side; both have tests).

| What | Core action | Default key (macOS / Linux) |
|---|---|---|
| Sidebar: with tabs placed in the sidebar, the default view lists the active workspace’s tabs. Expand any multi-pane tab to see its panes. Click **+** in the header to open a new tab. | `layout.get`, `panel.state`, `tab.create`, `tab.activate`, `workspace.collapse`, `pane.reveal` | ⌘\ / Ctrl+Shift+\ |
| Host chip in the sidebar footer (a tile on the rail): names this Mac or the focused pane's location and opens the Connections tab. ⇧⌘K opens Quick Connect. The right panel is unchanged (Changes, Files, Activity). A pane's own host chip opens a short menu for a saved or typed host, and a saved-host pane whose ssh failed shows a card under its output. Opening either surface contacts no machine. | `connections.show`, `host.list`, `host.typed_list`, `remote.open_session`, `remote.open_typed`, `remote.reopen_session`, `kube.contexts`, `kube.open_pane`, `panel.state` | ⌘⇧K Quick Connect, ⌘⌥⇧K Connections / Ctrl+Shift+K, Ctrl+Alt+Shift+K |
| Right panel, Changes: one thing at a time. Several changed files list under folder headings with +/− line counts (none when the diff is cut or the file is binary) and comment counts; a file fills the panel with ‹ All files, previous/next, Expand and its folder, and is kept by path across refreshes; a single changed file opens directly. Diff text is bounded, printable only, added/removed tinted. **O** opens the diff in a **new pane** that pages it (`q` closes it); Enter opens the file in the panel (in release 0.0.1-beta.6, Enter or a second click opens the pane; **the split view is not in release 0.0.1-beta.6**). A retained run's and an agent's repositories keep their list over diff. | `changes.get`, `diff.view` | ⌘⇧G / Ctrl+Shift+G; Enter, [ ], O, Esc |
| Changes, review comments: drag over diff lines (from a line number, the `+` or the code; Esc cancels), or click a `+` or number for one line; a box opens under the lines (Cmd/Ctrl+Enter adds, Esc keeps a draft per checkout, Cancel drops it). Comments show in full under their lines with a chip only when the code moved or changed, it was sent or it was fixed; Edit / Resolve / Delete on hover, selection or keyboard. Footer: the count (opens all comments across files; a click goes there) and **Send N…**, a sheet with agent, message, Cancel, Send; the agent is preselected only when it is the run last sent to (and it can take them) or the only agent still running in the checkout (by Core's home repository, else its folder); never while the last one waits for an approval. One send per checkout is in flight and the buttons say Sending…; after a failed send nothing is sent again until the comments were read anew, and a send never repeats a comment already typed (`unsent_only`). A request card that has not taken the keys leaves the panel in use around it. A file whose name cannot be given back to Core shows escaped and is read only: no comment, undo or pane. The box and the sheet own keys, paste, IME and pointer while focused. No timers or animation. Not offered in an agent's repositories view; a retained run's recorded diff takes no new comments. (**Not in release 0.0.1-beta.6**) | `review.comment`, `review.list`, `review.edit`, `review.resolve`, `review.delete`, `review.send`, `agent.list` | M, then L / S (**Not in release 0.0.1-beta.6**) |
| Changes, review round 2: **All changes** / **New since I sent** once something was sent; **⤢** in an open file's head; block headings read as lines and function ("Lines 8–12 · fn mean"), with **Undo change** on a hovered or cursor heading of a modified file, asked first; an Undo in the footer after an undo. (**Not in release 0.0.1-beta.6**) | `changes.get` (`begin`), `review.list` (`since`), `changes.revert_hunk` | W, R, Z in the line cursor (**Not in release 0.0.1-beta.6**) |
| Review tab (one for each project; in the list of tabs, with no close button in the page): over the panes and the right panel, right of the sidebar; file list, unified or side-by-side diff (side by side from 760 pt of diff width), the same comment cards, comment box and send sheet. It takes the keyboard, paste and composed text whole and never changes a pane's size. Comments on no line of the diff are grouped at the top. No syntax highlighting; long lines are cut. No timers or animation. (**Not in release 0.0.1-beta.6**) | as above, plus `review.*`, `agent.list` | palette **Review Changes** / **Send Review Comments** (**Not in release 0.0.1-beta.6**) |
| Right panel, Activity: background work across the runtime, including jobs without a pane, and agent runs. The sidebar lists agents. Select a process with a pane to jump there, or a run to open its details. Back to Activity or Esc returns to the list. | `panel.state`, `pane.reveal`, `run.list`, `run.get` | ⌘⌥0 / Ctrl+Alt+0 |
| Right panel, Files: the pane's folder; Enter opens a folder or **types the file's quoted name** into the terminal (never runs it); Backspace/← goes up | `files.list`, `session.insert_path` | ⌘⇧O / Ctrl+Shift+O |
| Show or hide panels | `panel.toggle {panel: sidebar\|right\|changes\|files\|activity\|compact, on?}`. The `ui.right_panel_width` setting sets the right panel width. | the keys above; the top-bar buttons; × in the panel |
| Bell: click it to open the inbox. It offers Review and Reject on approvals, Answer on questions, Show on blocked agent rows, and Show, Snooze and Clear on a finished or failed agent whose outcome can be cleared (see below). Click an agent row or press Enter on it to jump to its pane when there is one. | `agent.list`, `agent.focus`, `request.list`, `request.answer` | ⌘J jumps to the next blocked agent or pane with a pending request (`attention.jump`). |
| The palette lists tabs from every workspace and offers entries to focus agents. | `tab.activate`, `agent.focus` | ⌘⇧P / Ctrl+Shift+P |

- **Sidebar.** It lists the tabs of the active workspace under a **Tabs** header with their count; the
  workspaces themselves are in the title-bar dropdown (right-click a workspace there to rename it, change
  its colour, close it, copy its ID or reveal its folder). Each tab row has a process tile, the tab name,
  `program · branch · folder` (the branch and folder when known) and, for a verified
  agent state, a status badge. Hover a tab to read its panes’ states. The active tab is the raised lens.
  A tab with more than
  one pane shows a disclosure chevron and its panes nested below it as small rows, the focused pane
  carrying the lens (`ui.sidebar_mode = panes`; `tabs` lists only tabs); a tab with one pane has no
  chevron and no rows. With `ui.sidebar_mode = workspaces` (Settings: **Workspaces & tabs**) the header
  reads **Workspaces** and every workspace is a 32 pt group header (its orb, name, a needs-you pip
  counting the tabs that wait for you or a dot for the most urgent other state, its tab count and a
  chevron), with its tabs nested under it, inset 12 pt; panes are not nested at this depth. The active
  workspace's group is open and its active tab carries the lens. Clicking a header switches to that
  workspace (`workspace.activate`) and opens its group; clicking the active workspace's header, its
  chevron, or Left and Right with sidebar focus fold and open a group (`workspace.collapse`) without
  switching. Clicking a nested tab activates it (`tab.activate`). A scrolled list pins the header of the
  group its first row belongs to, and the hold-key badge on a header is its quick-slot chord. The
  title-bar dropdown stays; the rail and title-bar tabs are unchanged. The tile is a rounded glossy square with a white glyph that says what the tab does: git, folder, build, test, logs, bench, agent, node, python, go, ruby, java, k8s, editor, db, monitor, cloud, container, remote, vm or the shell prompt. Which glyph and colour stand for which
  program is data: `crates/seyal-term/src/process_icons.txt`, extended by `ui.process_icons`. A shell at its prompt takes the tile of its project, found from marker files in its folder or the ones above it (`@marker` lines; `ui.process_icons_context`), and a launcher such as `uv run pytest` or `sudo vim` takes the tile of the program it runs (`@launcher` lines). A program no entry names gets a run glyph in a hue taken from its name. The subtitle stays the folder and the program Core reports (`~/path · zsh`). `ui.show_process_icon = false`
  makes every tile neutral. The status dot sits on the tile's corner.
  Click a tab row to select it and, if it has several panes, open them; click the selected tab again to
  fold them. Use the chevron on any multi-pane tab to toggle its panes without changing the selection. Click a pane row to focus that pane. With
  sidebar focus, use Left and Right to fold and unfold, and Left on a pane to select its tab.
  A list longer than the room scrolls with the wheel (by whole rows), fills the space down to Agents and shows a scroll cue (a fade and a thin thumb) at the edge that has more; a pane row
  scrolled into view brings its tab row with it, so panes never appear without their tab.
  A fresh session starts in **Workspace**. A new workspace made without a name, from the dropdown, ⇧⌘N or
  `workspace.create`, gets a generated name such as **quiet-harbor** (word lists in
  `workspace.name_adjectives` and `workspace.name_nouns`). **Create** in the dropdown keeps the name you typed. Right-click a tab or pane in the sidebar (or a tab in the title bar) to
  rename it. In the workspace dropdown, right-click a workspace: the menu offers swatches and **Custom Color…**, and the chosen colour shows on
  the workspace orb. For a custom colour, enter a
  hex colour such as `#0f887b` and click **Apply**. Clear the field and apply to restore the palette colour.
  The default shortcuts are
  Ctrl+Shift+F2 for a pane, Ctrl+Shift+F3 for a tab and Ctrl+Shift+F4 for a workspace. Sidebar closes
  use the same [confirmation rules](term-keys.md) as keyboard closes.
  Closing the last pane in a tab removes the tab when the workspace has another tab.
  `confirm.pane` controls confirmation for a pane listed as running. A pane running only background commands
  matched by `activity.ignore` still triggers confirmation. A pending request from an agent in the pane or a close
  that would also close the workspace still prompts. When confirmation is needed, Seyal asks inside the pane
  if it is visible and its details are available.
  The window passes
  `close_empty_workspace: true` to `pane.close`/`pane.terminate`, and Core then also closes that
  pane's own workspace when it becomes empty and another workspace remains: only that workspace,
  never other empty ones, and never the last workspace. Other unrestricted callers (CLI, MCP) get the
  same behaviour by passing the parameter; callers limited to panes or sessions, and pane tokens,
  may not pass it (denied); without it an empty tab stays. A workspace closed this
  way cannot be reopened (a closed tab can): the toast says so and `pane.reopen` does not bring it back. Closing the
  last pane anywhere closes the window. `tab.close` keeps following `mux.last_tab_behavior`.
- **Sidebar depth and placement.** Press Cmd+Shift+P on macOS or Ctrl+Shift+P on Linux and search for
  **Sidebar: Tabs Only** or **Sidebar: Tabs and Panes**, and **Tabs: In the Sidebar** or **Tabs: In the
  Title Bar** (`ui.tabs`). With the tabs in the title bar they are capsules in a tray after the
  workspace button; the active one is raised. The tabs are in the title bar too whenever the sidebar is
  hidden or has given way to the right panel in a narrow window. Either way the pane grid starts right under the title bar.
- **Agents.** The visible sidebar lists every agent in every workspace and tab (up to `activity.max_items`, 100 by default, needing-you first),
  including agents started by another agent and agents Seyal only observes, in any state. An agent row shows its task name followed by its agent kind, workspace, branch and folder when known. Hover the row for the full title, state in words, agent identity, workspace, tab, pane, and working location, plus available program, branch, subagent and reported details. Click the row to open its workspace, tab and pane. The agent in the focused pane sits in the same raised card as the active tab, in the list and on the rail; when several agents share the pane, only the one the pane row names is raised (by name, falling back to the pane when it names none or an unlisted one). Tab rows in the sidebar show the tab's state in words at the right end of their first line, then program, branch and last folder; the word stays in the accessible name. An agent's own spinner mark at the start of its terminal title (such as `◐` or `✳`) is not shown. The rail and title-bar tabs show the state as a dot and include its wording in the accessible name. Accessible names say "Needs you" for approvals and questions. Background waits include the count when known. A row is
  named by the agent's own name, else the title of its pane. An agent that another agent started
  is indented under it (by the real parent link, never by name) and stays a row of its own.
  Subagents reported through an agent's hooks appear as a count on that agent's row.
  Select a row with a pane to jump there. With tabs in the full sidebar, click the section header
  to fold it and drag the divider above the open section to resize it. Seyal remembers the height
  (`ui.agents_height`) and folded state. With `ui.tabs = titlebar`, the section fills the sidebar.
  On the rail, agents are small tiles and **+N** counts agents that do not fit.
  Open the right-side **Activity** panel with Cmd+Option+0 on macOS or Ctrl+Alt+0 on Linux.
  Its **Processes & jobs** section lists running
  terminal work and managed jobs. It shows the agent's name for processes Core attributes to an
  agent and can jump to the associated pane. The Activity shortcut also works with the sidebar
  collapsed or hidden.
- **Modes.** The sidebar is full, the rail (`ui.sidebar = collapsed`) or hidden. Cmd+\ switches
  full and rail (`panel.toggle {panel: compact}`); Cmd+Option+\ shows or hides it. The sidebar's
  context menu has Collapse to Rail or Expand Sidebar. Settings and the menus call the stored value `collapsed` Rail.
- **Rename in place.** Double-click a tab or pane row in the full sidebar, a title-bar tab capsule, or
  the workspace button in the title bar. Enter or a click elsewhere keeps the name, and Escape cancels.
  Or use Rename in the workspace row’s menu.
- **Context menus.** A tab or empty sidebar offers to move tabs to the other placement. The title-bar tab tray offers **Move Tabs to Sidebar**. The empty sidebar also offers **New Tab** and either **Collapse to Rail** or **Expand Sidebar**. A pane row offers rename. The workspace button and workspace rows offer rename, copy ID, colour swatches and close. A workspace with an absolute folder also offers **Show in Finder** on macOS or **Show in File Manager** on other Unix systems.
- **Pane headers** keep one row. The title is never cut while it fits; the path gives way first (its start
  is elided), then the status chip drops its word and becomes a coloured dot. The controls (pop out, split, expand,
  close) show on the focused pane and the one under the pointer, in one row at the right; a narrow header has
  fewer of them (close and expand first) rather than a second row, and a pane that does not show them gives
  their room to the title and path.
- **Floating pane.** With more than one pane in the tab, a header's **Pop Out** control (`pane.float_toggle`; ⌘⌥O / Ctrl+Alt+O) lifts that pane out of the tiling to float above it as a card with the floating elevation and the focus ring. Core stores one floating pane per tab and its rectangle as fractions of the tab area (`pane.float_rect`), so it survives window resizes and a restart; the pane keeps its place in the split tree, so **Pop In** (`pane.dock`) returns it exactly where it was. Closing the other tiles docks it. A pop-out or pop-in glides over `fast` like any layout change and is instant under reduced motion; dragging the header or an edge draws only while the pointer moves. A tab with one pane has nothing to pop out of: the control is absent and the action is refused.
- **Hold-key hints.** Hold Cmd on macOS or Ctrl+Shift elsewhere for badges. In the sidebar, the badges
  sit over the tiles of visible tabs 1–9 in the active workspace. Workspace rows need a quick slot to show a badge.
  The toolbar shows badges for Sidebar, Changes, Notifications and New Tab when those controls are visible.
  The bell’s badge stops short of its count, and the right-panel badge moves below its button if it needs space.
- **Jump to anything.** The title bar has a 190 x 32 pt field (tray fill, search glyph, the palette chord at
  its right) before the bell. A click runs the same open-palette action as the shortcut and the menu. It
  hides when the bar lacks room beside the workspace button, and tabs in the title bar keep their room
  before it does.
- **Rail overflow.** When the rail has more tabs than its share of the height, the list ends in a "+N" tile
  (the wheel scrolls it) and the agents keep their own share, with their own "+N" tile.
- **Scroll cues.** A scrolling tab list draws its thumb in the sidebar's margin beside the rows, never over a
  row's content or selection.
- **Rail and width.** `ui.sidebar = collapsed` is a rail about 80 pt wide: one process tile per tab with a
  short label under it, the status dot on the tile and the active tab on the lens. Click selects a tab;
  right-click opens its menu. Drag the sidebar's right edge to resize it; narrower than about 210 pt it
  snaps to the rail, and dragging the rail's edge out past that expands it. Double-click the edge to return
  to the default width (`ui.sidebar_width`, 41 cells, about 256 pt).
- **Tab labels.** An unnamed tab uses the focused pane’s project or, when no project is
  known, its folder. Custom names persist across restarts. Drag a title-bar tab capsule to reorder tabs.
- **Attention classes.** Each `panel.state` row also carries `attention: {class, inferred, source, text}`, one word for what the pane wants from the person: `running`, `needs_input`, `needs_approval`, `success`, `failed`, `exited`, `idle`, `unknown` or `stale`. `success` is only said for an agent's fresh `done` report or a shell exit mark of zero. A process that merely ended is `exited`, a lapsed report with nothing newer is `stale`, and a state read from terminal text is `inferred: true` and is never `success` or `failed`. The class comes from the current evidence, so a client that reconnects and asks again sees the present state. The header shows **Exited** and **Out of date** for agents. A pane with no agent gets words only for a stated failed or exited outcome, which the pane already marks: **Failed (exit 2)** or **Exited**, also in the tooltip and spoken label. Running and idle plain panes get no chip, and clearing or snoozing the outcome removes the words. A guessed state gets no chip and is named a guess in the header tooltip and the spoken label.
- **Clearing and snoozing outcomes.** A `failed`, `exited` or `success` class with stated evidence also has `code` (the exit code, when stated), `key` and `hidden`. The key names this one occurrence (the shell's finished command, the agent's report, or the session's exit). An agent reporting the same state again in the same turn keeps its key. The outcome is also an `inbox.list` item of kind `pane`, except a shell command that succeeded: it is keyed but not listed. **Clear** is `inbox.dismiss`, **Snooze** is `inbox.snooze` (without `snooze_ms` it lasts `ui.attention_snooze_minutes`, default 60), and **Show Status Again** is `inbox.restore`. Find these on the bell row, or right-click the pane's header or its sidebar row; the menu offers them only for an outcome the pane shows. A hidden outcome leaves the inbox and stops marking the pane's edge and ring. An agent's header still states it. It raises no pop-up. New evidence has a new key, so it shows again at once. A snooze that runs out returns quietly, with no new pop-up. Approvals, questions and anything else that needs you are never cleared or snoozed. A class with no stable occurrence has no key.
- **Pane identity.** Each `panel.state` row carries an `identity` object so every client says the same thing: `name` and `name_source`, `cwd` and `cwd_source` (`process` when the process table vouches for it, `shell_report` when only the shell said so), `program` and `program_source` (`process_table`; absent at a prompt), `connection` (`local`, `remote` or `unknown`) with `connection_basis` and `confidence`, `host` for a `remote.session` pane, and `stale` once the pane's process exited. A row whose location Core does not know (a live handoff from a build that could not say) carries `endpoint: "unknown"`: no local folder, process, exit or repository is read for it, and clients never show it as this machine; `session.list` reports `endpoint` (`local`, `remote` or `unknown`) for every session, and `pane.broadcast_text` adds the reason `unknown_location`. A pane is `remote` with `high` confidence when opened with `remote.session`, and with `medium` confidence when a program listed in `ui.remote_programs` is in front of its shell (by name only). With `processes:false`, or when no program could be named, `connection` is `unknown` with confidence `none`. Each pane gets its own directory and program, also within one tab.
- **Kubernetes context.** A `panel.state` row carries `kube: {context, namespace}` for a pane that `kube.open_pane` started (`kube: {changed: true}` once kubectl has rewritten the pane's front kubeconfig; the row then adds `place: {context, namespace}` from that file, which the header, the tab name and the label follow, and is shown as `unknown` only when no `place` is there, with `protected_until_known: true`), and `kube_tool: true` while a program from `kube.tools` holds the pane's terminal (not with `processes:false`). A client asks `kube.pane_context` only for a row with `kube_tool`. The pane header shows the context after the title: the launch record, or, while a tool is in front, Core's answer for that pane, asked once per program; `unknown` when Core cannot tell. A pane opened by `kube.exec_pane`, `kube.logs_pane` or `kube.port_forward` carries `kube: {context, namespace}` and `kube_job` (`exec`, `logs`, `port_forward`) and so shows its context too. No other pane has a badge.
- **Pane labels.** The first line shows the pane's name or path. The second line shows the
  foreground executable, such as `zsh` or `node`. With `ui.show_pane_cwd` on, hover over a pane row for its working directory when known.
  When an agent reports a state, the pane's status text and dot reflect it. Amber means
  **Needs you** for an approval or question. Blue means **Working**, green means **Done**,
  and red means **Failed**. Grey is used for **Waiting**, **On hold** and **Lost**.
  Waiting alone does not light the workspace dot. A dotted, muted ring means the turn is over
  but work it started is still running ("Waiting on background (2)"); the detail drops first in
  narrow spaces. Background work does not count as needing you and does not tint or glow the
  pane. A status line such as "since 14:05" shows the time in UTC. The row's `process_status`
  is `approval` for an agent-reported approval, `awaiting_input` for other blocked reports, `failed` for a failed agent (a cross, accessibility
  label "Failed", in the pane header, tab and the Agents list; it is not counted as
  needing you and does not tint the pane as a request, but keeps the Quiet and Full failed edge),
  and `idle` when the agent is idle, with or without background work (the row's agent `wait` says
  which; see [agent waiting](agent-waiting.md)). Unknown states have no dot. The runtime still
  records shell prompt and command exit states. **Idle** means the shell reached its prompt,
  and **Succeeded** means the preceding command exited with zero. Those states stay out of
  ordinary shell and tool labels. Agents and Processes & jobs remain global.
- **Right panel.** It has Changes, Files and Activity, and stays closed until you open it (`ui.right_panel = hidden`, the default). Drag its left edge
  to resize (`ui.right_panel_width`, double-click resets). Changes and Files rows
  are 30 pt with a status or kind tile; the diff shows hunks and lines only. Empty states say what is
  missing: no repository, no changes, no folder, no agent activity.
  Opening a past run in **Activity** shows its views under a **‹ Back to Activity** row (Esc). A segment row,
  **Summary · Timeline · Changes · Reply · Tasks**, is on every view: the current one is raised, a view
  with nothing recorded is dimmed, and **Tasks** carries a count of open tasks and pending approvals.
  Click a segment, press N, T, C, V or K, or press Left or Right in Summary, Timeline and Tasks (Reply
  and Changes keep Left and Right for turns and worktrees). The **Summary** (the `N` view) has the agent
  name and a state pill in plain words (**Needs you**, **Working**, **Done · 4m ago**,
  **Failed**, **Ended** (closed without a recorded outcome), **Ended at restart**, **Stalled**, **State unknown**), one line of known facts, a
  **Needs you** card when an approval or question is pending. If the card offers review, click it
  or press K to open Tasks. The summary then lists rows
  (**Changed**, **Last reply** once the reply was loaded and only while Reply shows the newest turn, **Tasks**, **Activity**, **Usage**).
  **Changed**, **Last reply** and **Tasks** open their view on Enter or click; **Activity** and **Usage** are plain rows. A run with no turns, tools, file changes or tasks gets one sentence
  instead of rows of zeros. **Details** is collapsed by default (Enter or click; not remembered) and holds the
  low-level lines: run id, state words, lineage, driver, worktree and link, run home, adapter health, reported
  plan and activity, known files, subagents and the stalled note. The segments, state pill, card, rows and
  the Back row are in the accessibility tree.
- **Auto-show.** `ui.right_panel = auto` shows the right panel while the focused pane has an
  agent or its repository has changes.
- **Narrow windows** never ignore a request. The terminal card keeps at least 320 pt after the gaps and margins around it. When both panels do not
  fit, they shrink toward their minimums first (the sidebar to 210 pt, where its rows, chips and footer stay readable, the right panel to 240 pt); then the
  full sidebar becomes the rail, with its agent tiles, when the rail, the right panel at its
  minimum and the terminal all fit; otherwise the panel you asked for last keeps its room and the other one
  steps aside (its setting is kept, and it returns when there is room or the other closes). Only the layout
  adapts; `ui.sidebar`, `ui.sidebar_width` and `ui.right_panel` are never rewritten.
- **Workspace switch.** The old workspace's tabs (title-bar capsules or sidebar rows) slide and fade out and
  the new ones slide in, toward the side the workspace sits on, over 260 ms; instant when animations are
  off or reduced motion is on.
- **Keyboard.** A panel takes the keyboard only when you opened it with its key or clicked in it. Up/Down
  select, Enter acts, PageUp/PageDown scroll the diff, Tab moves between the panels, Esc gives the
  keyboard back to the terminal. Rows have accessible names ("Modified src/main.rs", "Panes: seyal, branch
  main, agent claude working, observed").
- **Folders you may browse.** `files.*` only reads inside the roots set with `files.roots` (empty by
  default). Opening the Files panel on a pane that runs on this machine, whose folder the process
  table vouches for, adds that pane's own folder (and its repository); a folder reported only by the
  shell (OSC 7), or one that belongs to a pane on another machine, is never added on its own. A
  folder outside the roots shows "not allowed for browsing"; Enter adds exactly that folder.
- **Cost.** Everything is read when something changes (focus, layout, agent state) and otherwise every
  3 s while the panels are on screen and the window is focused (10 s while the right panel is hidden).
  Changes are read off the UI thread, and only when the focused terminal printed something since the last
  read (or after 60 s). Idle with the window in the background does nothing.
- **Branch** is read from `.git/HEAD` (also for linked worktrees): no git process, nothing the repository
  defines is run. The folder is what the shell reported (OSC 7), else the process's own directory.
