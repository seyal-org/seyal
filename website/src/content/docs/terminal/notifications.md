---
title: Notifications and activity
description: Find blocked agents, finished work, and recent changes.
---

## Check the bell

Click the bell to see agents that need input or have finished across your workspaces. Select an entry to open its pane. Press **Cmd+J** to cycle through blocked agents. If nothing is waiting, Seyal shows a notice.

![Seyal 2026.12.16 activity view with one agent blocked, one working, and one finished](/images/release-2026-12-16/agent-activity.png)

*Rendered offscreen by release 2026.12.16 from its test scene with synthetic agents. It shows the interface, not a live agent.*

## Receive system notifications

The background service can notify you when an agent first becomes blocked or done. If the focused window already shows that agent, Seyal suppresses the duplicate system alert. Check the agent's pane and macOS notification settings if an expected alert is missing.

## Answer a request or approval

Press **Cmd+Shift+A** to open pending approvals. Check the action, target, and proposed input. Press **Y** to approve or **N** to deny when the approval is focused. An action approval covers the specific action and parameters presented to you.

For scripts and headless clients, `attention.list` shows blocked agents and pending requests. Use `request.list` for request details. An agent can ask a question or offer a choice through `request.create`. It uses `approval.request` when it needs authorization for an exact runtime action. A message in an agent’s terminal is separate from either tool.

## Review activity and changes

Press **Cmd+Option+0** to open background activity, changes, and review views. Use the arrow keys to switch views. From Changes, press **Enter** to open the diff. Use the pane and repository output to verify a completed task before relying on its results.

See [how agent status works](/agents/).
