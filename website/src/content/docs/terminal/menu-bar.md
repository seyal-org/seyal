---
title: Menu bar and menu-bar icon
description: The macOS menu bar, the Seyal icon in it, and Keep Mac Awake.
---

Choosing **Quit** from the macOS app menu exits the app and leaves the background service running.

## The menu bar

The menu bar includes Seyal’s workspace, pane and notification commands alongside the standard macOS app and window controls.

| Menu | What it holds |
|---|---|
| Seyal | About, **Settings…**, **Keep Mac Awake**, Services, Hide, Hide Others, Show All, Quit |
| File | New workspace, tab and agent task, split pane, command palette, go to workspace, close pane, tab, other tabs, workspace or window |
| Edit | Copy, Paste, Find. **Not in release 1.0.0**: **Copy Command Output**, **Copy Command and Output**, **Open Command Output** (opens the Output tab of the window), **Give to Agent…**, and **Undo** and **Redo**, which name the edit they would reverse, such as **Undo Delete Layout** |
| View | Sidebar, changed files, folder, activity (agents and background work), Quick Connect, Connections, next and previous tab and pane, text size. **Not in release 1.0.0**: **Arrange Panes**, **Choose Layout…** and **Move Pane…** (Enter Full Screen is macOS's own item) |
| Notifications | Show Notifications, Jump to Agent That Needs You, Mark All as Read, Clear All Notices |
| History | [**Reopen Last Closed**](/terminal/session-state/), the new name of **Reopen Closed Pane**, which now also brings back a closed tab (**Not in release 1.0.0**). **Recently Closed…** lists closed panes and tabs (**Not in release 1.0.0**) |
| Window | Minimize, Zoom, Bring All to Front and the list of windows |
| Help | Getting started, configuration and keyboard shortcuts on this site |

**Not in release 1.0.0.** In the **View** menu, [**Choose Layout…**](/terminal/layout/#choose-a-layout-scheme) previews an arrangement for the current tab.

Some items are greyed out when unavailable: there is nothing to copy without a pane, no other tab to close with one tab, nothing to mark as read when you have seen everything.

Seyal’s menu items register no shortcuts, including Hide, Hide Others, Minimize and Quit. **Not in release 1.0.0.** Where an item has a shortcut, its effective key appears after the name as plain text, so it follows your own bindings. macOS adds Enter Full Screen (⌃⌘F) to the View menu, and Emoji & Symbols (⌃⌘Space) and Start Dictation to the Edit menu. If you bind ⌃⌘F or ⌃⌘Space in `[keys]`, macOS receives the chord first. By default ⌃⌘F already toggles full screen. Whether Start Dictation and Emoji & Symbols work with Seyal's text input has not been verified. See [Keyboard shortcuts](/start/keyboard/).

**Cmd+,** opens **Settings…** even though its menu item has no shortcut label.

**Cmd+Q** follows `quit.behavior`. With `"ask"`, it keeps the service running quietly when the running list is empty and asks what to do when work is active. **Quit Seyal** from the menu-bar icon also exits the app and leaves the service running. See [session state](/terminal/session-state/).

## The menu-bar icon

With **Show Seyal in the menu bar** on (Settings > General > Menu bar, on by default), an icon in the menu bar lists your agents and notices so you can reach the terminal while the window is minimised, on another desktop or behind other apps. The badge appears when the **Needs you** count is above zero, for blocked agents, pending requests or uncleared problems.

The menu lists agents, their state and workspace when known, and recent notices. **Jump to Agent That Needs You** is enabled when a blocked agent has a pane. **Mark All as Read** needs unread notices, and **Clear All Notices** needs at least one notice. Choosing an agent brings the window forward and shows its pane when it has one. The menu also includes Show Notifications, Keep Mac Awake, New Workspace, Open Seyal, Settings… and Quit.

With [channel isolation](/start/install/#run-channels-side-by-side), opening, hiding and quitting name the running app, including Seyal Beta and Seyal Dev.

The icon belongs to the window: when you close the window and choose to keep Seyal running in the background, only the service stays, and the icon goes with the window.

## Keep Mac Awake

**Keep Mac Awake** stops your Mac from going to sleep on its own while Seyal's service runs, for example during a long agent run. It starts off whenever the service starts and is released when the service ends. Reopening the window against the same service keeps the current hold. The display keeps its own sleep setting. It uses battery, so turn it off when the work is done. Toggle it from the Seyal menu or menu-bar icon when the service reports its state. In the palette, choose **Keep Mac Awake**, set **On**, and submit. You can also run `seyal --ctl power.keep_awake '{"on":true}'` and check it with `seyal --ctl power.status`. An agent connected through MCP cannot turn it on.
