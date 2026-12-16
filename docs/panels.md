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

- **Workspace tree.** Each expanded workspace shows its panes directly, including panes in other
  tabs. Click a workspace heading to expand or collapse it. Click a pane to open its workspace and
  tab and focus the pane. The entire workspace heading toggles its branch. With sidebar focus,
  use Left and Right to fold and unfold a workspace, and Left on a pane to select its heading.
  A fresh session starts in **Workspace**. New workspaces use the first available default name,
  such as **Workspace 2**. Right-click a heading to rename or close the workspace, copy its ID, or reveal its configured local folder. Right-click a pane to rename it. Closing uses
  the existing confirmation with the affected workspace and shell count.
- **Sidebar details.** A workspace shows its configured directory when available. The active
  workspace shows the focused pane's folder and Git branch when known. Agent rows show their state
  and workspace beneath the agent name. Agents and Background remain global.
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
