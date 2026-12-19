---
title: Notifications and activity
description: Find blocked agents, finished work, and recent changes.
---

## Check the bell

**Not in release 2026.12.16.** In the release the bell opens a list of agents that need input or have finished, and **Cmd+J** cycles through blocked agents only. The inbox below is on the development branch.

Click the bell, or press **Cmd+Shift+B** (**Ctrl+Shift+B** on Linux and Windows), to open the inbox. The number on the bell is how many entries need you. The inbox has three groups:

- **Needs you** lists requests, agents waiting for input and problems. A request has **Review**, which opens the full request where you can allow it, and **Reject**, which answers no at once. An agent has **Show**.
- **Working** lists agents at work and the background work they started. A plain program running in a terminal is not listed here; find it under Agents & processes in the sidebar, or in the right panel's Activity.
- **Done** lists agents that finished a turn, finished or failed. Finishing a turn needs a hook or a few seconds of observed work; see [how agent status works](/agents/).

A long list scrolls by whole entries, and an empty inbox says "You're all caught up".

Nothing is highlighted when the inbox opens. Entries read as the message itself (for an approval, `Approve: ...`), `Finished: ...` or `Failed: ...`. Use the arrow keys to move between entries and between the buttons of one, **Enter** to press a button and **Esc** to close. Press **Cmd+J** to go to the next agent that is blocked, or the next pane with a pending request; it switches to that tab. If nothing is waiting, Seyal shows a brief notice that is not kept in the inbox. When an agent begins to wait or fails, a toast names its workspace and tab and offers **Jump**, which goes to that toast's own agent, and **Later**.

![Seyal 2026.12.16 activity view with one agent blocked, one working, and one finished](/images/release-2026-12-16/agent-activity.png)

*Rendered offscreen by release 2026.12.16 from its test scene with synthetic agents. It shows the interface, not a live agent.*

## Receive system notifications

Seyal decides once who should be told, then shows it where `notify.channel` says. With the default `in_app`, the window shows a toast. With `system`, the background service sends a system notification when an agent needs you, fails or finishes, after `notify.delay_ms`, and drops it if you looked at the agent meanwhile. If the focused window already shows that agent, Seyal sends nothing. Check the agent's pane and macOS notification settings if an expected alert is missing.

## Answer a request or approval

**Not in release 2026.12.16.** The cards below are on the development branch; the released window shows a smaller approval box.

Press **Cmd+Shift+A** to open pending requests. A card hangs below the toolbar and says who asked, what will change, which pane or item it touches, how risky it is, and how long is left. What the agent wrote is shown separately and is not checked by Seyal. If the card is taller than the window, scroll it with the arrow keys, **Page Up** and **Page Down**, or the wheel.

- **Allow once** (or **Allow schedule**) and **Don't allow** answer it. **Don't allow** is selected first. With keyboard focus on the card, press **Y** to allow (only while **Allow** is available) or **N** to deny.
- Seyal withholds **Allow** when it has no safety review for the request, rates it as unrated, could only show part of the details, or you have not yet scrolled to the end of a long card. You can still choose **Open pane** or **Don't allow**.
- **Esc** or **Not now** sets a request aside without answering. It stays in the inbox, so you can come back to it.
- A question can ask you to pick one option, tick several, or type text. Seyal tells you when a choice or a text does not fit what was asked.

An action approval covers the specific action and parameters presented to you.

## Control pop-ups

**Not in release 2026.12.16.**

Errors stay on screen until you dismiss them. Press **Cmd+Shift+Backspace** (**Ctrl+Shift+Backspace** on Linux and Windows) to dismiss the newest one, or click **Dismiss**. Choose **Details** for the technical reason. Problems stay listed in the inbox afterwards.

Set `ui.toasts` to choose what interrupts you: `important` (default) shows errors, agents that need you or fail, and brief feedback for what you just did, `all` also shows agents that finish, and `off` shows no pop-ups, no sound and no system notifications, and does not open requests by itself. Requests still wait in the inbox with a count.

A paste that could run commands (several lines or control characters) asks first. **Cancel** is selected; press **Y** or choose **Paste** to send it. Opening anything else cancels the paste.

For scripts and headless clients, `attention.list` shows blocked agents and pending requests. Use `request.list` for request details. An agent can ask a question or offer a choice through `request.create`. It uses `approval.request` when it needs authorization for an exact runtime action. A message in an agent’s terminal is separate from either tool.

## Review activity and changes

Press **Cmd+Option+0** to open the Activity view of the right panel: your agents (needs input, working, done, failed) and background work, each with a status chip. (**Not in release 2026.12.16**) In the release, **Cmd+Option+0** opens background activity, changes and review views. Click a row, or select it with the arrow keys and press **Enter**, to jump to its pane. Press the shortcut again to close it. Use the Changes view for the diff. Use the pane and repository output to verify a completed task before relying on its results.

See [how agent status works](/agents/).

On macOS the **Notifications** menu and the menu-bar icon reach the same list; see [Menu bar](/terminal/menu-bar/).
