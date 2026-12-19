---
title: Menu bar and menu-bar icon
description: The macOS menu bar, the Seyal icon in it, and Keep Mac Awake.
---

**Not in release 2026.12.16.** This page describes the development branch, on macOS only.

## The menu bar

Every menu item does something Seyal already does elsewhere, so the menus never offer anything the palette cannot.

| Menu | What it holds |
|---|---|
| Seyal | About, **Settings…**, **Keep Mac Awake**, Services, Hide, Hide Others, Show All, Quit |
| File | New workspace and tab, split pane, command palette, go to workspace, close pane, tab, other tabs, workspace or window |
| Edit | Copy, Paste, Find |
| View | Sidebar, changed files, folder, activity (agents and background work), next and previous tab and pane, text size (Enter Full Screen is macOS's own item) |
| Notifications | Show notifications, jump to the agent that needs you, mark all as read, clear all notices |
| History | Reopen the last closed pane |
| Window | Minimize, Zoom, Bring All to Front and the list of windows |
| Help | Getting started, configuration and keyboard shortcuts on this site |

Items that cannot apply right now are greyed out: there is nothing to copy without a pane, no other tab to close with one tab, nothing to mark as read when you have seen everything.

Seyal adds no shortcuts to its menus: none of its items shows or registers one, Hide, Hide Others, Minimize and Quit included. macOS may add a few items of its own, such as Enter Full Screen in View or Start Dictation and Emoji & Symbols in Edit, which carry the system's shortcuts. Seyal's own items can never take a key away from your terminal or run a command twice.

One exception comes from macOS, not Seyal. macOS adds Enter Full Screen (⌃⌘F) to the View menu, and Emoji & Symbols (⌃⌘Space) and Start Dictation to the Edit menu, and the menu receives a key press before Seyal's own key bindings do. By default nothing changes (⌃⌘F is already Seyal's full-screen key and does the same thing), but if you bind ⌃⌘F or ⌃⌘Space to something else in `[keys]`, macOS takes that chord first and your binding will not run. Pick another chord for those. Whether Start Dictation and Emoji & Symbols work with Seyal's text input has not been verified. Your keys are listed in [Keyboard shortcuts](/start/keyboard/).

**Settings…** shows no key in the menu, like every Seyal menu item, but **Cmd+,** (**Ctrl+,** on Linux) opens it. (**Not in release 2026.12.16**) In the release no key opens Settings.

## The menu-bar icon

With **Show Seyal in the menu bar** on (Settings, Agents; on by default), an icon in the menu bar lists your agents and notices so you can reach the terminal while the window is minimised, on another desktop or behind other apps. A number beside the icon counts the agents that need you.

Its menu shows how many agents need you, the agents with their workspace and state (needs you, working, idle), the latest notices and Show Notifications, Jump to the Agent That Needs You, Mark All as Read, Clear All Notices, Keep Mac Awake, New Workspace, Open Seyal, Settings… and Quit. Choosing an agent brings the window forward and shows its pane.

The icon belongs to the window: when you close the window and choose to keep Seyal running in the background, only the service stays, and the icon goes with the window.

## Keep Mac Awake

**Keep Mac Awake** stops your Mac from going to sleep on its own while Seyal's service runs, for example during a long agent run. It is off every time Seyal starts, is released when the service ends, and keeps the display's own sleep setting. It uses battery, so turn it off when the work is done. Turn it on or off from the Seyal menu, the menu-bar icon or the palette (**Keep Mac Awake**), or run `seyalctl power.keep_awake '{"on":true}'` and `seyalctl power.status`. An agent connected through MCP cannot turn it on.
