---
title: "Layouts and panes"
description: "Arrange, resize, and move terminals between tabs and workspaces."
---

## Arrange your work

Keep an editor or coding agent in one pane and tests or logs in another. Click a pane to focus it, drag a divider to resize it, or double-click a pane header to zoom and restore it. Drag a pane by its header to move it.


## Switch the sidebar view

Open the action palette with **Cmd+Shift+P** on macOS or **Ctrl+Shift+P** on Linux. Search for **Sidebar** and choose a view.

| Palette command | Sidebar contents |
| --- | --- |
| **Sidebar: Workspaces Only** | Workspace swatches and multiline summaries. The summaries use the directory, Git branch, and verified agent status when available. |
| **Sidebar: Workspaces and Tabs** | Expand a workspace to see its tab names. |
| **Sidebar: Workspaces, Tabs and Panes** | Expand a tab to see each pane's name or directory and its foreground process when available. This is the default view. |

Use the disclosure arrows to expand or collapse a branch. In the panes view, the sidebar scrolls to and highlights the focused pane when its branch is expanded. To adjust the width, drag the sidebar’s right edge. Hover over a pane whose path is truncated to read the full directory. Agent status shows as a chip and dot on the tab row; agents and background work are listed in the bell's inbox, not under the tabs.

Right-click a workspace, tab, or pane to rename it. The default shortcuts for the focused items are **Ctrl+Shift+F4** for the workspace, **Ctrl+Shift+F3** for the tab, and **Ctrl+Shift+F2** for the pane. Right-click a workspace and choose **Change Color…**. Enter a hex color such as `#439288` to set the swatch, tab accent, and pane outline. Clear the color field and apply it to restore the default.

## Place the tabs (Not in release 2026.12.16)

**Not in release 2026.12.16.** The development branch changes where tabs live. The sidebar lists the tabs of the active workspace under a **Tabs** header. Each row has a coloured tile with a glyph for the program running in the tab, the tab name, `path · program`, and the agent state in words when Seyal has verified one. The tab you are in is raised. When there are more tabs than fit, the list scrolls with the wheel and shows a thin scroll cue at the edge that has more; it uses all the room down to **Agents & processes**. A tab with several panes lists them nested under it; a tab with one pane has nothing to expand. Click **+** in the header for a new tab. Workspaces are in the dropdown at the left of the title bar; right-click a workspace there to rename, recolour, or close it.

The **Sidebar depth** setting (Settings, Interface) chooses what the sidebar lists: **Tabs only**, **Tabs and panes** (the default), or **Workspaces & tabs**. The palette has the same three as **Sidebar: Tabs Only**, **Sidebar: Tabs and Panes** and **Sidebar: Workspaces and Tabs**. With **Workspaces & tabs** the header reads **Workspaces** and every workspace is listed with its colour, name, tab count and an orange count of the tabs that need you, and its tabs are nested under it (panes are not). The workspace you are in is open, with your tab raised. Click a workspace to switch to it, or click a tab to go to it. Click the arrow at the right of a workspace, or the workspace you are in, to fold or open its tabs; with the sidebar focused, Left and Right do the same. The dropdown in the title bar stays. The setting applies when the tabs are in the sidebar; the rail always shows the tabs of the workspace you are in.

The title bar has a **Jump to anything** field before the bell: click it to open the action palette, the same as **Cmd+Shift+P** (**Ctrl+Shift+P** on Linux); it shows that shortcut. It hides when the bar is too narrow for it, and tabs in the title bar keep their room before it does.

Choose **Tabs: In the Title Bar** in the action palette to put the tabs in the title bar as a row of capsules instead (setting `ui.tabs`). The tabs are there too when the sidebar is hidden or has given way to the right panel in a narrow window. Capsules are as wide as their names and show only the tile, name, status and a close button; the folder is in the pane header and the hover card. As tabs are added they share the bar and narrow together, down to a minimum width where a name still reads. Past that the strip scrolls sideways with the wheel or trackpad, fades at an edge that hides tabs, and always scrolls the tab you choose into view, including with **Cmd+1** to **9**. Drag a capsule to reorder tabs. The **⋯** button after **+** also opens a dropdown under it with a filter, one two-line row per tab (`~/folder · program` and its state or number key) and **New Tab** at the bottom; it scrolls, and **Esc** closes it. In every placement the panes start right under the title bar.

The bottom of the sidebar is a pinned **Agents & processes** section. Each agent shows its state (needs you, working, done or failed), its tab and folder, and a **Show** action that takes you to it; programs that are running are listed under the agents, both the one in front of a pane (for example `sleep 120`) and any left running behind a prompt. Each shows a green **Running** chip, its tab and folder, and how long it has run, and a click goes to its pane. A program is listed once it has run two seconds (`activity.min_age_secs`); `activity.ignore` hides programs you do not want listed. Drag the divider above the section to resize it, or click its header to fold it; it is always there. The section is as tall as its content, up to the room the tab list leaves free; a longer list scrolls and ends in an "N more" line. With the tabs in the title bar the sidebar shows only this section. On the rail the agents and then the processes are small tiles with a status dot (with nothing running, a quiet ring tile says "No agents or processes running" when you rest on it, and the tile at the bottom opens hosts and connections), and a "+N" tile counts any that do not fit; the rail's tab list ends the same way when it has more tabs than fit, and the wheel scrolls it. In a narrow window with the right panel open, the full sidebar becomes this rail when the rail, the panel and the terminal all fit, so agents and processes stay reachable; if they do not, the panel you opened last keeps its room.

Press **Cmd+Backslash** to switch the sidebar between full and the rail; **Cmd+Option+Backslash** hides or shows it. Double-click a tab, pane or workspace name to rename it in place. Right-click a tab, an empty part of the sidebar, the tab tray in the title bar, or a workspace for its menu, which includes moving the tabs between the sidebar and the title bar and a row of colour swatches for the workspace.

**Not in release 2026.12.16.** A tab you have not renamed shows the project its focused pane is in, such as `api`: the nearest folder above the shell that holds a marker such as `.git` (`ui.project_markers` lists them), so `cd docs` inside `api` keeps the tab called `api`. Outside a project it shows the folder the pane is in and follows it as you `cd`; once you rename a tab, the name stays. Paths in headers, rows and cards write your home folder as `~`. Rest the pointer on the program tile at the left of a pane header and it becomes a four-arrow handle (an open hand): drag the header there, or anywhere on it, to move the pane. A new workspace takes the next free quick slot, so **Cmd+Option+1** to **9** work without setting one (`workspace.slot` still changes it). Hold **Cmd** on its own for about half a second and a small badge shows the shortcut on each tab, on the toolbar buttons and on the workspace button; pressing any other key, clicking, or leaving the window hides them again. The badges are read from your key bindings. Rest the pointer on a title-bar button for a tooltip with its name and shortcut, and on a tab for about 0.6 seconds for a card listing its panes with their folder and state. `ui.shortcut_hints`, `ui.shortcut_hints_delay_ms` and `ui.tab_hover_delay_ms` change or turn these off. Each pane header keeps its title whole and shortens the path first, then the status word (it becomes a coloured dot); the split, expand and close buttons stay in one row and a narrow header shows fewer of them. The hold-Cmd badges on sidebar rows sit over the tab's tile so they never cover its name or state. The Agents & processes section remembers a height you drag it to (until then it follows its content) and whether it is folded (`ui.agents_height`, `ui.agents_collapsed`).

Drag the sidebar's right edge to resize it. Narrower than about 210 pt it becomes a rail of tiles with a short label under each; drag the rail's edge out to bring the full sidebar back, or double-click the edge to return to the default width. The tile says what the tab does: git, cargo, a pager, a benchmark, kubectl, an editor, a database client, an agent and so on. A shell waiting at its prompt shows the tile of its project (Rust, Node, Python, Go, Ruby, Java, container, cloud or git) found from files such as `Cargo.toml` or `package.json` in its folder or the ones above it, and a launcher such as `uv run pytest` or `sudo vim` shows the tile of the program it runs. The subtitle stays the folder and the program, for example `~/code/api · zsh`. A program Seyal does not know gets a run glyph whose colour comes from its name, so the same program always has the same colour and different programs differ. Set `ui.process_icons_context` to `false` to keep the plain shell tile at a prompt, or `ui.show_process_icon` to `false` to make every tile grey. The lists are data you can extend with `ui.process_icons`.

## Adjust pane headers

Search the action palette for **Pane Headers** and choose **Pane Headers: Folder**, **Pane Headers: Program**, or **Pane Headers: Folder and Program**. Each is one header row: after the title it shows the folder (the default), the running program, or both (for example `~ · zsh`), and the extra detail is the first thing shortened in a narrow pane. Use **Show Pane Headers** and **Hide Pane Headers** to toggle their visibility. The `ui.pane_gap` setting sets the distance between split panes. See [configuration](/configure/configuration/#back-up-and-share-preferences) for saving and sharing these preferences.

## Move a running terminal

Drag the pane header onto another pane's edge to split there, or onto its center to swap. Drop it on a tab to move it into that tab. Drag a tab along the tab strip to reorder it. These moves preserve the underlying shell.

## Pop a pane out

When a tab has more than one pane, each pane header has a **Pop Out** button (two overlapping squares), also **Cmd+Option+O** (Ctrl+Alt+O elsewhere). The pane lifts out of the tiling and floats above the other panes as a card. Drag its header to move it, or drag an edge or corner to resize it; it stays inside the tab and keeps a usable minimum size. Press the same button (now **Pop In**) or the same shortcut to return it to its place in the tiling. The shell keeps running the whole time. There is one floating pane per tab, and the button is hidden when a tab has a single pane. The palette's **Pop Out Pane** does the same.

## Choose a layout scheme

Use the palette to look for columns, master stack, balance, or rotate. Columns arrange panes side by side, while master stack gives one pane more space and groups the others beside it. Use the palette's resize action or drag a divider to change how space is shared.

## Restore or reuse a layout

Use the action palette to find layout options and templates. A saved layout describes where panes go. See [session state and restore](/terminal/session-state/) to understand what happens to the programs inside them.

See [keyboard shortcuts](/start/keyboard/) for focus, zoom, and split controls.
