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

Use the disclosure arrows to expand or collapse a branch. In the panes view, the sidebar scrolls to and highlights the focused pane when its branch is expanded. To adjust the width, drag the sidebar’s right edge. Hover over a pane whose path is truncated to read the full directory. Agent summaries can show recent reported activity or working context when available.

Right-click a workspace, tab, or pane to rename it. The default shortcuts for the focused items are **Ctrl+Shift+F4** for the workspace, **Ctrl+Shift+F3** for the tab, and **Ctrl+Shift+F2** for the pane. Right-click a workspace and choose **Change Color…**. Enter a hex color such as `#439288` to set the swatch, tab accent, and pane outline. Clear the color field and apply it to restore the default.

## Adjust pane headers

Search the action palette for **Pane Headers** and choose **Pane Headers: Single Line**, **Pane Headers: Two Lines**, or **Pane Headers: Three Lines**. Single Line is the default. Use **Show Pane Headers** and **Hide Pane Headers** to toggle their visibility. The `ui.pane_gap` setting sets the distance between split panes. See [configuration](/configure/configuration/#back-up-and-share-preferences) for saving and sharing these preferences.

## Move a running terminal

Drag the pane header onto another pane's edge to split there, or onto its center to swap. Drop it on a tab to move it into that tab. Drag a tab along the tab strip to reorder it. These moves preserve the underlying shell.

## Choose a layout scheme

Use the palette to look for columns, master stack, balance, or rotate. Columns arrange panes side by side, while master stack gives one pane more space and groups the others beside it. Use the palette's resize action or drag a divider to change how space is shared.

## Restore or reuse a layout

Use the action palette to find layout options and templates. A saved layout describes where panes go. See [session state and restore](/terminal/session-state/) to understand what happens to the programs inside them.

See [keyboard shortcuts](/start/keyboard/) for focus, zoom, and split controls.
