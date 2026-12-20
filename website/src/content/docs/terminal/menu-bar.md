---
title: Menu bar and menu-bar icon
description: The macOS menu bar, the Seyal icon in it, and Keep Mac Awake.
---

**Not in release 2026.12.16.** This page describes the development branch, on macOS only.

## The menu bar

The menu bar includes Seyal’s workspace, pane and notification commands alongside the standard macOS app and window controls.

| Menu | What it holds |
|---|---|
| Seyal | About, **Settings…**, **Keep Mac Awake**, Services, Hide, Hide Others, Show All, Quit |
| File | New workspace and tab, split pane, command palette, go to workspace, close pane, tab, other tabs, workspace or window |
| Edit | Copy, Paste, Find |
| View | Sidebar, changed files, folder, activity (agents and background work), next and previous tab and pane, text size (Enter Full Screen is macOS's own item) |
| Notifications | Show Notifications, Jump to Agent That Needs You, Mark All as Read, Clear All Notices |
| History | [Undo a pane close](/terminal/session-state/) |
| Window | Minimize, Zoom, Bring All to Front and the list of windows |
| Help | Getting started, configuration and keyboard shortcuts on this site |

Some items are greyed out when unavailable: there is nothing to copy without a pane, no other tab to close with one tab, nothing to mark as read when you have seen everything.

Seyal adds no shortcuts to its menus: none of its items shows or registers one, Hide, Hide Others, Minimize and Quit included. macOS may add a few items of its own, such as Enter Full Screen in View or Start Dictation and Emoji & Symbols in Edit, which carry the system's shortcuts. Seyal's own items can never take a key away from your terminal or run a command twice.

One exception comes from macOS, not Seyal. macOS adds Enter Full Screen (⌃⌘F) to the View menu, and Emoji & Symbols (⌃⌘Space) and Start Dictation to the Edit menu, and the menu receives a key press before Seyal's own key bindings do. By default nothing changes (⌃⌘F is already Seyal's full-screen key and does the same thing), but if you bind ⌃⌘F or ⌃⌘Space to something else in `[keys]`, macOS takes that chord first and your binding will not run. Pick another chord for those. Whether Start Dictation and Emoji & Symbols work with Seyal's text input has not been verified. Your keys are listed in [Keyboard shortcuts](/start/keyboard/).

**Cmd+,** opens **Settings…** even though its menu item has no shortcut label. (**Not in release 2026.12.16**)

**Quit Seyal** in the Seyal menu or the menu-bar icon exits the window and leaves the background service running. **Cmd+Q** follows `quit.behavior`. With `"ask"`, it stops the service without a dialog when the running list is empty, even if a background command was filtered out by `activity.ignore`. Use `"keep"` to leave work running when you quit. (**Not in release 2026.12.16**) See [session state](/terminal/session-state/).

## The menu-bar icon

With **Show Seyal in the menu bar** on (Settings > General > Menu bar, on by default), an icon in the menu bar lists your agents and notices so you can reach the terminal while the window is minimised, on another desktop or behind other apps. The badge appears when the **Needs you** count is above zero, for blocked agents, pending requests or uncleared problems. (**Not in release 2026.12.16**)

The menu lists agents, their state and workspace when known, and recent notices. **Jump to Agent That Needs You** is enabled when a blocked agent has a pane. **Mark All as Read** needs unread notices, and **Clear All Notices** needs at least one notice. Choosing an agent brings the window forward and shows its pane when it has one. The menu also includes Show Notifications, Keep Mac Awake, New Workspace, Open Seyal, Settings… and Quit.

The icon belongs to the window: when you close the window and choose to keep Seyal running in the background, only the service stays, and the icon goes with the window.

## Keep Mac Awake

**Keep Mac Awake** stops your Mac from going to sleep on its own while Seyal's service runs, for example during a long agent run. It starts off whenever the service starts and is released when the service ends. Reopening the window against the same service keeps the current hold. The display keeps its own sleep setting. It uses battery, so turn it off when the work is done. Toggle it from the Seyal menu or menu-bar icon when the service reports its state. In the palette, choose **Keep Mac Awake**, set **On**, and submit. You can also run `seyalctl power.keep_awake '{"on":true}'` and check it with `seyalctl power.status`. An agent connected through MCP cannot turn it on. (**Not in release 2026.12.16**)
