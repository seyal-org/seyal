---
title: "Layouts and panes"
description: "Arrange, resize, and move terminals between tabs and workspaces."
---

## Arrange your work

Keep an editor or coding agent in one pane and tests or logs in another. Click a pane to focus it, drag a divider to resize it, or double-click a clear area of the pane header to zoom and restore it. To move a pane, drag its program tile or another clear part of the header. Pressing a header button runs its action.

**Not in release 1.0.0.** With tabs in the expanded sidebar, the panes start 8 points from the top of the window. Drag an empty part of the strip above the workspace name to move the window. **Search**, **Bell** and **Right panel** are icon buttons. Rest the pointer over a button to see its name and shortcut. Search opens the action palette, as does **Cmd+Shift+P** on macOS or **Ctrl+Shift+P** on Linux.

Keep a short note of what a pane is for using **Note What This Pane Is For…** in the action palette or a pane’s menu. **Show What It Is For** reads it and **Clear the Note** removes it. Searching “objective” still finds them. Notes stay with their pane through layout changes and remain available after scrollback is gone. Setting an objective saves up to 1,024 UTF-8 bytes locally, with configured secrets masked. Broad layout and privacy exports omit it. A grant needs both the specific pane and the objective action. The local operator’s Jump search uses retained pane metadata and shows up to eight matching panes alongside command matches. When one objective matches and no command does, Enter opens that pane directly. The search does not read terminal snapshots. After a cold restore the objective is marked historical. A pane’s objective is separate from its title and does not change what runs in the terminal. When you have no pinned objective, **View Objective** and local Jump can show the short assignment label of one unambiguous active task. A pin takes precedence. Clearing it reveals the current assignment again. A pane grant for a pinned objective does not grant access to assignment text. The accessible pane description identifies the task, its sender, a preceding task when present, and any reported attention.

From a managed agent’s pane menu, choose **Pass This Task to Another Agent…** to start a receiver in another folder. Pick an installed profile and an existing folder. Edit the **Brief** and add only the notes you want to share under **Selected content**. Choose **Review Handoff** to check the destination, agent and text. **Hand Off** starts the receiver in a new tab. [Read how the preview and folder checks work](/agents/coordination/#review-a-handoff-to-another-folder).

## Switch the sidebar view

Open the action palette with **Cmd+Shift+P** on macOS or **Ctrl+Shift+P** on Linux. Search for **Sidebar** and choose a view. The three views are described in [Place the tabs](#place-the-tabs).

Use the disclosure arrows to expand or collapse a branch. In the panes view, the sidebar scrolls to and highlights the focused pane when its branch is expanded. To adjust the width, drag the sidebar’s right edge. With `ui.show_pane_cwd` on, hover over a pane row to see its working directory when known. Use **Cmd+Option+0** for background activity; its filters are described below. [Check the bell](/terminal/notifications/#check-the-bell) for requests and agent status.

Right-click a workspace, tab, or pane to rename it. The default shortcuts for the focused items are **Ctrl+Shift+F4** for the workspace, **Ctrl+Shift+F3** for the tab, and **Ctrl+Shift+F2** for the pane. Right-click a workspace and choose a swatch or **Custom Color…**. For a custom colour, enter a hex value such as `#439288`. Clear the color field and apply it to restore the default. The colour appears on the workspace button, in its dropdown, and on workspace rows in the sidebar. The focused pane uses the app accent.

**Not in release 1.0.0.** Click **N more** when title-bar tabs overflow to open the tab switcher. **Cmd+Shift+S** on macOS or **Ctrl+Shift+S** on Linux also opens it.

## Place the tabs

**Not in release 1.0.0.** Reported agent states use the same shape in the sidebar, title-bar tab, agent list, rail, pane header and menu. Needs you (!), Failed (×), On hold (pause), Working (open arc), Waiting (clock), Done (check) and Lost (returning ring) have different silhouettes. A tab shows the highest-priority reported state among its panes. No report, Idle or Stale leaves the mark empty, not “Unknown”; ordinary program Running, Exited and Succeeded keep their own indicators rather than borrowing an agent mark. Open the pane or hover its row for detail. List rows reserve the mark instead of shortening the name for a state word. Long top-tab titles shorten at the end, after a whole word when it fits; folders and branches retain both ends. A protected environment on a crowded top tab reduces to its lock before the label takes space from the title. The pane and adjacent detail card retain the state word.

When tabs are placed in the sidebar, the default view lists the active workspace’s tabs under a **Tabs** header. Each row has a coloured tile with a glyph for the program running in the tab, the tab name, `program · branch · folder` (the branch and folder when known; **Not in release 1.0.0**, which shows `path · program`), and a mark when Seyal has verified an agent state. The tab you are in is raised. When there are more tabs than fit, the list scrolls with the wheel and shows a thin scroll cue at the edge that has more; it uses all the room down to **Agents**. In the default **Tabs and panes** view, use the arrow beside any multi-pane tab to see its panes, even when that tab is inactive. Click **+** in the header for a new tab. Right-click a pane row to rename it. When the pane shows that it failed, exited or finished, the same menu (also on a right-click of the pane's header) has **Clear Status** and **Snooze Status**, or **Show Status Again** after you hide it (see [Check the bell](/terminal/notifications/#check-the-bell)). Workspaces are in the dropdown at the left of the title bar; right-click a workspace there to rename, recolour, or close it. A workspace made without a name (**Cmd+Shift+N** or the dropdown) gets a generated name such as `quiet-harbor`; change the word lists with `workspace.name_adjectives` and `workspace.name_nouns`.

When tabs are placed in the sidebar, **Sidebar depth** (Settings, Interface) chooses what the sidebar lists: **Tabs only**, **Tabs and panes** (the default), or **Workspaces & tabs**. The palette has the same three as **Sidebar: Tabs Only**, **Sidebar: Tabs and Panes** and **Sidebar: Workspaces and Tabs**. With **Workspaces & tabs** the header reads **Workspaces** and every workspace is listed with its colour, name, tab count and an orange count of the tabs that need you, and its tabs are nested under it (panes are not). The workspace you are in is open, with your tab raised. Click a workspace to switch to it, or click a tab to go to it. Click the arrow at the right of a workspace, or the workspace you are in, to fold or open its tabs; with the sidebar focused, Left and Right do the same. The dropdown in the title bar stays. Sidebar depth controls the full sidebar’s list. The rail shows the active workspace’s tabs when tabs are placed in the sidebar.

Choose **Tabs: In the Title Bar** in the action palette to put the tabs in the title bar as a row of capsules instead (setting `ui.tabs`). **Not in release 1.0.0.** In this view, the Agents section fills the sidebar above Connections, even when there are no agents. The tabs are there too when the sidebar is hidden or has given way to the right panel in a narrow window. Capsules show the tile, name and status. Git and Rust use their project logomarks, and SSH sessions show a key. Node, Python, Go, Ruby and Java use pictograms. A close button appears on the active or hovered capsule when it is fully in view. Tabs grow to share spare space, up to 240 logical points each. In a narrow window or as tabs are added, they shrink to a minimum width that keeps the tab recognizable. Past that the strip scrolls sideways with the wheel or trackpad, fades at an edge that hides tabs, and always scrolls the tab you choose into view, including with **Cmd+1** to **9**. Drag a capsule to reorder tabs. When tabs overflow, **N more** opens a dropdown with a filter, one two-line row per tab (`~/folder · program` and its state or number key) and **New Tab** at the bottom; it scrolls, and **Esc** closes it. With tabs on top, the sidebar shows **Agents** and **Connections**. In a compact window the same switcher is available as **⋯** beside **+**. This layout and these overflow controls are **not in release 1.0.0**.

**Agents** lists tracked agents across workspaces and tabs, with those needing attention first. Each tracked agent has one row named for the agent or its pane. When Seyal records that one agent started another tracked agent, the child is indented under its parent and has its own row. Subagents reported by an agent’s hooks appear as a count on that agent’s row. Select a row with a pane to jump there. The list shows up to `activity.max_items` agents (100 by default).

**Not in release 1.0.0.** When Seyal has task records for a lead, its row shows how many retained tasks are done and a segment for each task shown. The row card lists the tasks, their assigned workers and their states. Right-click an agent or press **Shift+F10** on its keyboard-selected row and choose **Open Run Details** when that agent has a recorded run. The focused agent row has an accent fill and outline, and its pane keeps the focus outline in a single-pane tab.

**Not in release 1.0.0.** The agent in the pane you are typing in has the same accent outline as its pane. The tab stays raised in grey. The full sidebar shows two lines per agent: what the work is for and who is doing it. A trailing icon shows the reported state, and the screen reader announces it in words.

**Not in release 1.0.0.** Rest the pointer on an agent row or use **Down** from the last tab row while the sidebar has keyboard focus. The card beside the row shows the full title, state, how long it has been in that state, and the location and report details Core makes available. Move to another agent row to see its card. Press **Enter** to go to the selected agent's pane. Hover over a tab row to read the states of its panes.

Press **Cmd+Option+0** on macOS or **Ctrl+Alt+0** on Linux. The right-hand **Activity** panel lists terminal programs and managed jobs under **Processes & jobs**. Select a row with a pane to jump there. The two-second age filter (`activity.min_age_secs`) applies to foreground programs. Background programs skip that filter. Use `activity.ignore` to hide matching foreground and background programs from Activity. The [quit and pane-close checks](/terminal/session-state/) still account for background work hidden from Activity.

**Not in release 1.0.0.** Live agents are listed in the sidebar only. The right panel lists processes, jobs and agent runs. The process row shows its owner or pane first. The default `activity.ignore` hides standalone language-server binaries by name. A value you set replaces that list.

**Not in release 1.0.0.** When there are no agents, **Agents** takes one heading row. With tabs in the full sidebar, drag the divider to resize the populated section or click its header to fold it. With tabs in the title bar, a populated section fills the sidebar. On the rail, agents appear as tiles and **+N** counts agents that do not fit. In a narrow window, the sidebar can shrink to the rail to let the right panel fit. If both still cannot fit, the panel opened last takes precedence.

**Cmd+Backslash** switches the sidebar between full and rail, and **Cmd+Option+Backslash** shows or hides it.

Double-click a tab or pane row in the full sidebar, a title-bar tab capsule, or the workspace button in the title bar to rename it in place. Right-click a tab, empty sidebar space or the title-bar tab tray to move tabs between the sidebar and title bar. Open a workspace’s menu to choose its colour.

**Not in release 1.0.0.** A tab you have not renamed can use the focused pane’s agent title or reported connection destination. Otherwise it takes the project name of its focused pane, using the nearest folder that contains a marker from `ui.project_markers`, such as `.git`. Outside a project, the tab follows the working directory. Paths use `~` for your home folder. The program tile becomes a move handle on hover. Drag the handle or a clear part of the header, away from its buttons. A new workspace takes the next free quick slot for **Cmd+Option+1** to **9**. Use `workspace.slot` to change it.

Hold **Cmd** on macOS or **Ctrl+Shift** elsewhere for about half a second to show [shortcut badges](/start/keyboard/) for visible tabs 1–9 of the active workspace, workspaces with quick slots, and selected toolbar controls. On sidebar rows the badge sits over the tab’s tile. Another key, a click or leaving the window hides the badges. Hover over a control such as the bell or right-panel toggle for its name and shortcut. Rest on a sidebar tab row or a title-bar capsule in the active workspace for about 0.6 seconds to see up to six pane names and **+N more** when there are additional panes. The card uses each pane’s custom name, then its folder basename, then **Terminal**, with program and status when available and enabled. Adjust the hints with `ui.shortcut_hints`, `ui.shortcut_hints_delay_ms` and `ui.tab_hover_delay_ms`.

In a narrow pane header, the path gives way first, then the status word becomes a dot. The title shortens last if there is still too little room. The buttons stay on one row and fewer appear as the header narrows. With tabs in the full sidebar, **Agents** remembers its resized height and whether it is folded (`ui.agents_height`, `ui.agents_collapsed`).

Drag the sidebar's right edge to resize it. Narrower than about 210 pt it becomes a rail; drag the rail's edge out to bring the full sidebar back, or double-click the edge to return to the default width. When tabs are placed in the sidebar, each rail tab tile shows what runs in that tab: git, cargo, a pager, a benchmark, kubectl, an editor, a database client, an agent and so on. A shell waiting at its prompt shows the tile of its project (Rust, Node, Python, Go, Ruby, Java, container, cloud or git) found from files such as `Cargo.toml` or `package.json` in its folder or the ones above it, and a launcher such as `uv run pytest` or `sudo vim` shows the tile of the program it runs. The subtitle stays the folder and the program, for example `~/code/api · zsh`. An unrecognized program gets a run glyph with one of eight colours selected by its name. Set `ui.process_icons_context` to `false` to keep the plain shell tile at a prompt, or `ui.show_process_icon` to `false` to make every tile grey. Extend the list with `ui.process_icons`.

## Adjust pane headers

Search the action palette for **Pane Headers**. The presets are **Pane Headers: Folder**, **Pane Headers: Program** and **Pane Headers: Folder and Program**. Each uses one row, with the folder, program or both after the title. **Folder** is the default. Use **Show Pane Headers** and **Hide Pane Headers** to toggle visibility. For more rows, set `pane_header_lines` under `[ui]` in the config file. `2` moves the folder or program to a second row. `3` puts the folder on the second row, and the program and status on the third. They move up a row when there is no folder to show, so no row is left blank in the middle. The header buttons stay on the first row, and the terminal starts below the last.

The header also says what Seyal could not confirm. A pane running a program such as `ssh` shows **likely remote** after the program name, because Seyal judges that from the name alone; edit the list in `ui.remote_programs` for your own tools. Hover the header for a plain-words note when the folder came only from the shell, the process has exited, or an agent's state is a guess from the terminal text. An agent that has ended shows **Exited**, and one whose last report has lapsed shows **Out of date**. A pane with no agent shows a word only when its shell reported a failed command, or its program ended: **Failed (exit 2)** or **Exited**. A running or idle shell shows none. Clearing or snoozing that status removes the word. These are words, not only colours.

Use `ui.pane_gap` to set the distance between split panes. See [configuration](/configure/configuration/#back-up-and-share-preferences) for saving and sharing these preferences.

## Move a running terminal

Drag from the program tile or a clear part of the header onto another pane’s edge to split there, or onto its center to swap. These moves preserve the shell.

**Not in release 1.0.0.** Press **Cmd+I** on macOS or **Ctrl+Shift+I** on Linux, or choose **Move Pane…** from the pane's right-click menu, the macOS **View** menu or the palette, to open one list of places: a **New tab**, **In this tab** (right of, below, left of or above another pane), **Another tab**, or a **New workspace**. Type to narrow the list, use the arrow keys and **Enter** to move, or **Esc** to leave the pane where it is. The same list opens for a tab from its right-click menu (**Move into Another Tab…**) or the palette (**Move Tab…**), with the workspaces as places too. The shell and scrollback keep running throughout. The moved pane has the keys, and a notice offers **Undo** with its shortcut (**Cmd+Z**, **Ctrl+Shift+Z** on Linux); it puts the pane back at the same size and place.

You can also drag. Drag a pane's header onto another pane's edge to split there, onto its center to swap, onto a tab to join it, between two tabs to make a new tab there, or onto the empty title bar for a tab at the end. With tabs in the sidebar, the same drops work on its tab rows. Drag a tab's row in the sidebar onto the edge of a pane to bring the whole tab beside that pane, or onto another tab to join it. A line shows where it will land. **Esc** or a release outside any target changes nothing. A tab that loses its only pane closes; the programs in it never stop. To reorder title-bar tabs, drag their capsules.

Right-click in a terminal to get **Copy**, **Paste**, **Find…**, **Split Right**, **Split Down**, **Move Pane…**, **Make Pane Large** and **Close Pane**, each with its shortcut. A program that asked for the mouse keeps getting the right-click; hold **Option** or **Shift** to open Seyal's menu instead. Right-click a tab for **Rename Tab…**, **Move into Another Tab…**, **Close Other Tabs** and **Close Tab**.

## Pop a pane out

In a tab with several panes, focus or hover a pane and choose **Pop out pane** (overlapping squares). You can also use **Cmd+Option+O** (**Ctrl+Alt+O** on Linux) or **Pop Out Pane** in the palette. Use **Pop in pane** or the same shortcut to return the pane to its tile. Narrow headers may hide the button. The shell keeps running throughout.

Drag a clear area of the floating pane’s header to move it, or drag an edge or corner to resize it. It stays within the tab. Seyal saves its bounds relative to the tab, so the card adapts to window resizing and comes back when the layout is restored. Each tab can have one floating pane. Popping out another docks the first one.

## Choose a layout scheme

**Not in release 1.0.0.** Press **Cmd+Shift+L** on macOS or **Ctrl+Alt+Shift+L** on Linux to open **Choose a layout**. You can also select **Choose Layout…** in the action palette or the macOS **View** menu. The arrow keys show an arrangement behind the card. **Enter** keeps it and **Esc** restores the view. Leaving the window also dismisses the preview.

A dimmed picture shows how many letters would fit when a pane would be narrower than 50 columns. You can still choose it. Panes that the arrangement leaves out get their own tabs and keep their shells and scrollback. Undo restores the previous arrangement in the source and spill tabs in one step.

Press **Option+Enter** (**Alt+Enter** on Linux) to open the layout in a new tab with fresh shells. Your existing tab and its programs stay in place.

Under **Yours**, pick a saved layout or choose **Save This Tab as a Layout…** to save the arrangement, including scrolling columns. Use **Tab** to reach **Rename…** and **Delete** for the selected saved layout. **Undo** restores a deleted layout. Applying a saved layout to this tab needs enough panes to fill its slots. You can open it with fresh shells in a new tab. If the tab or selected saved layout changes while the card is open, reopen **Choose a layout** to see the updated choices. Seyal warns when it cannot save an edit to disk.

Open the palette and choose a command below. When a command asks for values, its form starts with the current tab or pane.

| Palette command | What it does |
| --- | --- |
| **Layout: Columns** | Arranges the panes as columns. Give a column width from `0.2` to `1.0`, as a fraction of the available width. |
| **One Big Pane, Others Stacked** | One large pane with the others stacked beside it. Give a main-pane ratio from `0.2` to `0.8`. **Not in release 1.0.0.** The lead agent in the tab gets the large pane, or the first pane if there is no lead in the tab. With automatic balancing on, the rest share the stack equally after you split or close a pane. |
| **Balance Panes** | Makes all panes in the tab the same size. |
| **Rotate Split** | Switches a split between side by side and stacked. |

Drag a divider to resize panes, or search the palette for **Resize Pane…**.

**Not in release 1.0.0.** A pane layout can nest at most 56 levels of splits. If an action would exceed that depth, rearrange panes across tabs or close some splits before trying again.

## Restore or reuse a layout

Choose **Save Layout…** and type a name to save a tab’s arrangement. **Open Saved Layout…** lists your saved layouts in the palette to filter and choose from, with no name to type. The destination needs at least as many tiled panes as the layout has slots. Press **⌘K** (**Ctrl+K** elsewhere) on a layout in that list for its menu: **Replace This Tab** or **Delete Layout**, which asks first and needs no name typed. A saved layout arranges panes. See [session state and restore](/terminal/session-state/) for what happens to the programs inside them.

**Not in release 1.0.0.** **Save Layout…** starts with the current tab’s name in the palette. If the name is already saved, Seyal shows the next unused numbered name. Press **Enter** to save under that name. Use the row actions key (**Cmd+K**, or **Ctrl+K** on Linux) and choose **Replace** to overwrite the original. If a name is taken before the save completes, Seyal leaves the saved layout intact. A configured Save Layout form takes precedence. In **Workspace Colour…**, choose one of the named swatches or **Use Workspace Default** to clear the workspace’s own colour.

## Agents of one request

**Not in release 1.0.0.** The agents that one request starts stay in one tab: the lead on the left and one agent on the right, each at least as wide as `agents.min_pane_columns` (50 columns by default; `agents.min_pane_lines`, 10 lines, is the smallest height for a pane a tool opens). The other agents keep working without a pane. Their programs, screens and sizes are untouched, and nothing restarts.

- **Show one.** Click an agent in the **Agents** list, or use the arrows beside “2 of 5” in the right pane's header. The agent that was there keeps working without a pane. The arrows are buttons for screen readers too. **Show Next Agent** and **Show Previous Agent** in the action palette do the same from the keyboard.
- **Needs you.** **Cmd+J** shows an agent that needs you in the right pane without moving any other pane or taking your keys. If it cannot be shown there, it goes on to the next agent that needs you.
- **Your arrangement stays.** An agent you close or move is not opened again for that request. A tab you split or arranged yourself stays as you arranged it. Clicking an agent that already has a pane, in this or another tab, takes you there and closes nothing. When an agent cannot go beside its lead (you arranged the tab, the lead or its tab is closed, or there is no room), picking it opens it in a tab of its own, in front.
- **Narrow windows.** If the tab is narrower than twice `agents.min_pane_columns` plus one column, Seyal shows one pane and the arrows page through the lead and its agents. A pane you are already using is not resized by this.
- **All at once.** **Choose Layout…**, then **Lead and all agents**, gives every agent of the request its own scrolling column, the ones without a pane included.
- **Done.** When every agent of a request is done, the list shows one row, “6 agents done”. Click it to open the rows again.
- **Without a pane they still work.** An agent without a pane reports what it is doing, asks questions and rings the bell as one with a pane does. It can start helpers of its own, which also run without a pane and appear in the same arrows. What such an agent opens (a split, a new pane or a new tab) comes as a background tab of the lead's workspace, without taking your focus.
- **After a restart** every agent of a request comes back. One that had no pane returns in a tab of its own with its kept lines and the offer to resume. See [session state](/terminal/session-state/#after-a-restart).

See [keyboard shortcuts](/start/keyboard/) for focus, zoom, and split controls.
