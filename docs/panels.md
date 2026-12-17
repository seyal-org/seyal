# Information panels

A sidebar on the left, a panel on the right and a bell in the top bar. They sit inside the window
around the pane grid and shrink it; they never float. Every effect is a Core action, so a script
or agent can do the same (`crates/seyal-term/src/panels.rs` is the layout and drawing, `panel_ctl.rs` the
window side; both have tests).

| What | Core action | Default key (macOS / Linux) |
|---|---|---|
| Sidebar: expand or collapse a workspace and reveal its panes. Click **+** to open a new workspace and terminal immediately. | `layout.get`, `panel.state`, `workspace.create`, `workspace.collapse`, `pane.reveal` | ⌘\ / Ctrl+Shift+\ |
| Right panel, Changes: status letters (A M D R), the selected file's diff (bounded, printable text only, added/removed lines tinted); Enter or a second click opens the diff in a **new pane** that pages it (`q` closes it) | `changes.get`, `diff.view` | ⌘⇧G / Ctrl+Shift+G |
| Right panel, Files: the pane's folder; Enter opens a folder or **types the file's quoted name** into the terminal (never runs it); Backspace/← goes up | `files.list`, `session.insert_path` | ⌘⇧O / Ctrl+Shift+O |
| Show or hide any of them | `panel.toggle {panel: sidebar\|right\|changes\|files, on?}` (settings `ui.sidebar`, `ui.right_panel`) | the keys above; the top-bar buttons; × in the panel |
| Bell: agents that need input or finished, across every workspace, with a count; click or Enter jumps there | `agent.list`, `agent.focus` | ⌘J jumps to the next blocked agent (`attention.jump`) |
| Palette also lists your tabs and agents | `tab.activate`, `agent.focus` | ⌘⇧P / Ctrl+Shift+P |

- **Workspace tree.** `ui.sidebar_mode` selects workspaces, tabs, or panes. By default the active
  workspace and its active tab expand. The chevron leads every row that has children (workspace rows outside workspaces-only mode, and tab rows in panes mode), before its icon. The dots on a workspace row are also named in its accessibility label.
  Click anywhere on a workspace row, or on a tab row in panes mode, to select it and open its
  branch; click the selected row again to fold it, and again to open it. The chevron toggles the
  branch without changing the selection. Click a pane row to focus that pane. With sidebar focus, use Left and
  Right to fold and unfold branches, and Left on a pane to select its tab.
  A fresh session starts in **Workspace**. New workspaces use the first available default name,
  such as **Workspace 2**. Right-click a workspace to rename or close it, copy its ID, reveal its configured local folder, or choose **Change Color…**. Enter a hex colour such as `#0f887b` and choose **Apply**. Clear the field and apply to restore the palette colour. Seyal saves the override and uses it on the workspace folder icon and the active tab stripe (pane edges never carry it). Right-click a tab or pane to rename it. The default shortcuts are
  Ctrl+Shift+F2 for a pane, Ctrl+Shift+F3 for a tab and Ctrl+Shift+F4 for a workspace. Closing uses
  the existing confirmation with the affected workspace and shell count.
  Closing a tab's last pane closes the tab (one confirmation shown as the pane's inline strip when a program is running, which `confirm.pane` turns off; an idle pane closes at once). The window passes
  `close_empty_workspace: true` to `pane.close`/`pane.terminate`, and Core then also closes that
  pane's own workspace when it becomes empty and another workspace remains: only that workspace,
  never other empty ones, and never the last workspace. Other unrestricted callers (CLI, MCP) get the
  same behaviour by passing the parameter; callers limited to panes or sessions, and pane tokens,
  may not pass it (denied); without it an empty tab stays. A workspace closed this
  way cannot be reopened: the toast says so and `pane.reopen` does not bring it back. Closing the
  last pane anywhere closes the window. `tab.close` keeps following `mux.last_tab_behavior`.
- **Sidebar depth.** Press Cmd+Shift+P on macOS or Ctrl+Shift+P on Linux and search for
  **Sidebar: Workspaces Only**, **Sidebar: Workspaces and Tabs**, or **Sidebar: Workspaces, Tabs and Panes**.
  Workspaces-only rows show the directory, branch and verified agent status where available.
  Drag the sidebar's right edge to resize it.
- **Tab labels.** Automatic names use **Terminal 1**, **Terminal 2**, and so on in workspace order.
  Custom names persist across restarts. Directory details belong to panes. Drag the upper tab
  strip to reorder tabs.
- **Pane labels.** The first line shows the pane's name or path. The second line shows the
  foreground executable, such as `zsh` or `node`. Hover over a pane row for the full directory.
  When an agent reports a state, the pane's status text and dot reflect it. Amber means the
  agent needs you: a `!` mark is an approval ("Awaiting approval") and a `?` mark is a
  question ("Needs input"). Blue means working, green means success, red means failure, and
  grey means the agent reported idle. A dotted, muted ring means the turn is over but background
  tasks it started are still running ("Waiting on background (2)"); the word drops first in
  narrow spaces. Background work does not count as needing you and does not tint or glow the
  pane. A status line such as "since 14:05" shows the time in UTC. The row's `process_status`
  is `approval` for an agent-reported approval, `awaiting_input` for other blocked reports, `failed` for a failed agent (a cross, accessibility
  label "Failed", in the pane header, tab, workspace marks and the Agents list; it is not counted as
  needing you and does not tint the pane as a request, but keeps the Quiet and Full failed edge),
  and `idle` when the agent is idle, with or without background work (the row's agent `wait` says
  which; see [agent waiting](agent-waiting.md)). Unknown states have no dot. The runtime still
  records shell prompt and command exit states. **Idle** means the shell reached its prompt,
  and **Succeeded** means the preceding command exited with zero. Those states stay out of
  ordinary shell and tool labels. Agents and Background remain global.
- **Auto-show.** `ui.right_panel = auto` (default) shows the right panel while the focused pane has an
  agent or its repository has changes. `hidden` / `changes` / `files` pin it.
- **Narrow windows** have no sidebar (under 700 px) and no right panel (under 980 px).
- **Keyboard.** A panel takes the keyboard only when you opened it with its key or clicked in it. Up/Down
  select, Enter acts, PageUp/PageDown scroll the diff, Tab moves between the panels, Esc gives the
  keyboard back to the terminal. Rows have accessible names ("Modified src/main.rs", "Panes: seyal, branch
  main, agent claude working, observed").
- **Folders you may browse.** `files.*` only reads inside the roots set with `files.roots` (empty by
  default). A folder outside them shows "not allowed for browsing"; Enter adds exactly that folder.
- **Cost.** Everything is read when something changes (focus, layout, agent state) and otherwise every
  3 s while the panels are on screen and the window is focused (10 s while the right panel is hidden).
  Changes are read off the UI thread, and only when the focused terminal printed something since the last
  read (or after 60 s). Idle with the window in the background does nothing.
- **Branch** is read from `.git/HEAD` (also for linked worktrees): no git process, nothing the repository
  defines is run. The folder is what the shell reported (OSC 7), else the process's own directory.
