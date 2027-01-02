---
title: Notifications and activity
description: Find blocked agents, finished work, and recent changes.
---

## Check the bell

**Not in release 1.0.0.** The inbox opens under the Bell in each tab placement. Click the Bell or press **Cmd+Shift+B** (**Ctrl+Shift+B** on Linux and Windows). The badge and **Needs you** heading count pending requests across tabs, agents waiting for input, problems and [mail that didn’t wake its recipient](/agents/coordination/#read-agent-mail). An input wait with a pending request appears through that request.

Use **Review** to open an approval or **Reject** to decline it. A question has **Answer**. **Show** opens the agent’s pane without acknowledging mail. Clearable agent outcomes appear under **Failed** or **Done**. Follow live work in the sidebar and open **Activity** for background work or run history.

A finished or failed agent row also has **Snooze** and **Clear**. **Clear** hides that outcome until something new happens in the pane. **Snooze** hides it for `ui.attention_snooze_minutes` (default 60), and it returns quietly. A hidden outcome stops marking the pane's edge. An agent's header still shows it. To show it again, right-click the pane's header or its row in the sidebar and choose **Show Status Again**. Waiting agents cannot be snoozed or cleared.

A long list scrolls by whole entries. An empty inbox says “You're all caught up”.

Scroll to reach pending requests below the visible rows. Use Up and Down to move between entries, Left and Right to move between buttons, **Enter** to activate the focused button or a row without buttons, and **Esc** to close. **Cmd+J** visits panes with pending requests, agents waiting for input and recipients of mail that did not wake them. If nothing is waiting, Seyal shows brief feedback. An alert about an agent can offer **Jump** to that agent or **Later** to dismiss the pop-up.

![Seyal activity view with one agent blocked, one working, and one finished](/images/release-1-0-0/agent-activity.png)

*Rendered offscreen at commit 3c2cfb6a8 from a test scene with synthetic agents. It shows the interface, not a live agent.*

## Receive system notifications

Core suppresses an agent’s alerts when a focused window shows its tab, even if another pane in that tab has keyboard focus. This applies before in-app or system delivery.

The default `notify.channel = "in_app"` shows agent pop-ups at the bottom right without waiting for `notify.delay_ms`. On macOS, if no window is attached, the service sends a desktop notification for an approval, a question, or an agent failure. The service waits for the configured delay and only uses the desktop fallback while the alert is unread and no window can show it. If a window shows the alert first, the service skips the fallback. After the fallback, the item stays in the inbox when you reopen the window. With `notify.channel = "system"`, the background service can notify when an agent needs you, fails or finishes. It also skips an emitted alert if the agent’s pane is active in a focused window when the service receives it. The default delay of zero sends eligible alerts immediately. With a positive `notify.delay_ms`, the service waits and sends only if the alert is still unread. A window with its own embedded runtime sends eligible system alerts immediately.

When an open Seyal window is behind another app or minimized, a new alert asking for input or approval can bounce the Dock icon once on macOS or mark the window as urgent on Linux. On Wayland this depends on compositor support for `xdg_activation_v1`. The cue is immediate and leaves focus where it is. Set `notify.channel = "off"` or `ui.toasts = "off"` to silence the cue.

## Notifications that take you there, and go away

**Not in release 1.0.0.** System notifications and the Dock number come from the same place as the bell, so they never disagree.

- A notification is sent only when Seyal is not in front and an agent needs you or failed. Finished agents stay off until you turn them on.
- A question notifies once while it is open, also after you close and reopen the window.
- Answer a question anywhere (in the window, with the command line or in the agent) and its notification goes away, or is recounted when others are still open. Several open questions become one notification, such as “3 agents need you”.
- On macOS the Dock icon shows how many need you. It is the same number as the bell.
- A question’s notification has one button, **Review**. It opens the question; a server command is never allowed from a notification, so answer it in the window after its review. Other notifications have no button.
- Click a notification, or **Review**, and Seyal opens the agent, its tab and the question. It works with the window open, hidden or closed. If the agent has ended, Seyal opens and says so. A click carries only which agent and request it means, never what was typed or a command.
- Turn off **Show the words in notifications** in Settings (`notify.show_words`) before you share your screen. A notification then says only “An agent needs you” and the workspace. It never carries what you typed, secrets or a command line either way.

Clicking and withdrawing work on macOS in the Seyal app, once you allow notifications for Seyal. Seyal asks macOS for that permission when the first notification is about to appear, and the notification is named and drawn as Seyal. A small helper built into the app posts and clicks them, then quits a few seconds later. If you decline, if macOS does not take a notification, or you are on Linux, that notification arrives as before: a click only brings Seyal forward and an answered question’s notification stays until you dismiss it. Each `--session` service keeps its own notifications, and a click opens the agent in the session it came from.

## Answer a request or approval

Press **Cmd+Shift+A** to open pending requests. A card hangs below the toolbar and says who asked, what will change, which pane or item it touches, how risky it is, and how long is left. What the agent wrote is shown separately and is not checked by Seyal. If the card is taller than the window, scroll it with the arrow keys, **Page Up** and **Page Down**, or the wheel.

- **Allow once** (or **Allow schedule**) and **Don't allow** answer it. **Don't allow** is selected first. With keyboard focus on the card, press **Y** to allow (only while **Allow** is available) or **N** to deny.
- Seyal withholds **Allow** when it has no safety review for the request, rates it as unrated, could only show part of the details, or you have not yet scrolled to the end of a long card. You can still choose **Don't allow**. **Open pane** is available if the card can display the request and knows the requesting pane.
- On an **Agent permission prompt**, choose **Open pane** to review and answer the current prompt in the agent’s terminal. Pressing Enter on **Open pane** changes focus and sends no answer. Y and N do nothing on this card. The preview groups repeated separator characters and shows hidden characters as codes. If the prompt is stable and the agent profile defines a deny key, **Don't allow** sends one denial bound to that prompt. Otherwise **Not now** leaves it pending. Check a stale prompt in the agent’s pane.
- Press **Esc** to set a focused request aside without answering. Question cards also offer **Not now**. It stays in the inbox, so you can come back to it.
- A question can ask you to pick one option, tick several, or type text. Seyal tells you when a choice or a text does not fit what was asked.

An action approval covers the specific action and parameters presented to you.

## Control pop-ups

A pop-up appears only when you must act or something you asked for did not happen. A failure is titled with the action (for example **Couldn't paste**), and the same failure again is one pop-up with a count (**×5**), not five. It has no timer. The window shows up to three pop-ups at once. Press **Cmd+Shift+Backspace** (**Ctrl+Shift+Backspace** on Linux and Windows) to dismiss the newest one, or click **Dismiss** on an error pop-up. **Details** appears when the notice has technical details. Problems stay listed in the inbox afterwards.

Some results need no pop-up and get none. Opening a link or revealing a folder is its own confirmation, and so is the broadcast badge on each pane. Closing a pane with only an idle shell in it says nothing. Closing a pane that runs a program raises one pop-up that names it, for example “build closed · npm test keeps running for 10 s, then ends”, with **Undo**. **Edit › Reopen Closed Pane** also stays in the menu.

The close prompt and **Undo** pop-up show the current **Reopen Closed Pane** shortcut when one is available.

A short result you cannot otherwise see (**Copied**, the font size, “No agent is waiting for you”) shows as a brief hint for two seconds plus 60 milliseconds per character, at least five seconds with Reduce Motion on. It is never counted on the bell.

Internal timing problems that you cannot act on, such as a full input queue, are not shown. They are kept in `app.diagnostics` under `client_notes`. If typing was really lost, one hint says “Some keystrokes were not delivered” with the reason (for example, that the session ended).

A problem in the config file or the theme stays on the status line, with the line number, for as long as it exists. It is shown once and is not repeated when the file reloads.

Set `ui.toasts` to choose which pop-ups appear. `important` (default) includes errors, agents that need you or fail, and brief feedback. `all` adds finished-agent pop-ups. `off` hides these pop-ups and prevents the background service from scheduling further agent notifications. An already scheduled service notification can still arrive. Whatever you must act on is never hidden: an agent that needs input still gets its pop-up, and an approval card still opens, though neither takes keyboard focus. Requests remain available in the inbox.

## Confirm a paste

Seyal can ask before pasting multiple lines or control characters. It skips the prompt when the receiving program has bracketed paste on or `term.paste_warning` is `"never"`. The prompt has **Cancel** selected. Press **Y** or choose **Paste** to send it. **Esc** cancels.

For scripts and headless clients, `attention.list` shows blocked agents and pending requests. Use `request.list` for request details. An agent can ask a question or offer a choice through `request.create`. It uses `approval.request` when it needs authorization for an exact runtime action. A message in an agent’s terminal is separate from either tool.

## Review activity and changes

**Cmd+Option+0** (**Ctrl+Alt+0** on Linux) opens or closes **Activity** in the right panel. To jump to a pane, click a row linked to that pane or select it and press **Enter**.

Agent runs are listed after the live rows, grouped by the run that started them, with parents before children. A missing parent stays labelled as not loaded. Select **More run history** to load the next page. If loading fails, the rows you have stay and you can retry.

Select a run and press **Enter** to open its saved details, even when the run has no Git evidence. Then use these keys:

| Key | What it does |
| --- | --- |
| **N** | Show the run’s state and what it recorded |
| **T** | Show the timeline, with the source of each event. **Page Down** loads more events when available. Press **T** again to return to Changes |
| **V** | Request the [run reply](/agents/coordination/#read-an-agents-reply). A saved prompt excerpt appears only when its turn matches and its timeline entry is available. Press **V** again to return to the current state |
| **K** | Show task receipts and pending approvals. Select one and press **Enter** to open its exact record or approval card |
| **C** | Show recorded Git changes. With several recorded worktrees, **Left** and **Right** switch between them |
| **R** | Scan live Git evidence. Seyal never scans it on its own. The view names the recorded worktree and says when evidence may be stale or its writer was not verified |
| **E** | Copy the run’s Markdown export to the clipboard. An incomplete export is not copied |
| **Space** | Pin or unpin the run |
| **Delete** | Preview pruning. Confirm the preview on the card to apply it. Pruning removes retained run records only, not worktrees or branches |

### Activity rows and the run Summary

**Not in release 1.0.0.** The rest of this section describes a newer layout of Activity and run details.

**Processes & jobs** lists each row with its owner (the agent that started it) or its pane first, then where it runs and how long it has run. Standalone language-server binaries (matched by the program's own name) are hidden by default; see `activity.ignore` in the [settings reference](/configure/config-reference/).

**Agent runs** follow, each with one of these labels:

| Label | Meaning |
| --- | --- |
| **Live** | The run is still going |
| **Finished** or **Failed** | The run recorded this outcome |
| **Cancelled** | The run was cancelled |
| **Ended** | It closed without a recorded outcome, so it may have unfinished work |
| **Ended at restart** | The service restarted under it |

Open a live run from its agent row’s **Open Run Details** menu. When the sidebar can’t show the agent list, **Agent runs** also offers the live run directly. A run opens on its **Summary**. It shows the agent’s name, a state such as **Waiting for you** or **Working**, and a line of known facts. A **Needs you** card appears when an approval or question is pending. When the card offers review, click it or press **K**.

When a task failed, the Summary shows a card in that slot with the task's name, the reason Core recorded, and three choices. **Try Again** (key **A**) gives the same text to the same agent as a new task. It is dimmed, with the reason, when Seyal restarted and no longer holds the text, which it keeps in memory only. **Give to Another Agent…** (key **G**) opens the hand-over form with the text filled in. For each task that waited for the failed one, **Start** and the task's name **without it** (key **S**) delivers that task now, even though the failed task would have held it or already stopped it. A task that still waits shows **Next:** and the task's name, who it waits for, and **Start Now** (key **S**). **Not in release 1.0.0.**

### While you were away

**Not in release 1.0.0.** After `ui.away_minutes` minutes (default 30; `0` turns it off) without any input or focus in the window, the next time you move the pointer or return to the window one card lists what needs you, what failed, what finished and what still runs. It is built from the Activity list the window already shows and stores nothing. It appears only when something happened. **Esc** or the first key you type closes it, and it moves to the other half of the window, or waits, rather than cover the line you are typing on. A row's button (**Answer**, **Show**, **Review**) takes you to that agent's place.

Below that are rows for what the run recorded:

- **Changed**, **Last reply** and **Tasks** open their view when you click them or press **Enter**. **Last reply** appears after you have opened the reply, and only while it shows the newest turn.
- **Activity** (turns and tool calls) and **Usage** are plain rows.
- **Details** is collapsed. Press **Enter** on it for the run ID, lineage, driver, worktree, run home, adapter health, plan, known files and subagents.

A run that recorded no turns, tools, file changes or tasks says so in one sentence.

A row of segments sits on every run view: **Summary**, **Timeline**, **Changes**, **Reply** and **Tasks**. Click one, press its key (**N**, **T**, **C**, **V**, **K**), or press **Left** or **Right** in Summary, Timeline and Tasks. A view with nothing recorded is dimmed. **Tasks** shows how many tasks and approvals are open.

Click **‹ Back to Activity** above the segments or press **Esc** to return to the list. A second **Esc** hands the keyboard back to the terminal.

See [how agent status works](/agents/).

On macOS, the **Notifications** menu and the menu-bar icon can open the inbox. See [Menu bar](/terminal/menu-bar/).
