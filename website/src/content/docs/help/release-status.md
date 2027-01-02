---
title: Release status
description: What Seyal 1.0.0 supports, what is experimental, what is not built, and the evidence behind each claim.
---

This page covers release **1.0.0** (tag `v1.0.0`, commit `d6d7ae573`, macOS on Apple Silicon), published on January 1, 2027. It is the first stable release, built from the same commit as 0.0.1-beta.6, so both have the same features. The [releases page](https://github.com/seyal-org/seyal/releases) shows what is published, and [Added after this release](#added-after-this-release) lists what a later release cut from the current source also contains. A feature that exists is not the same as a feature that has been verified, so the tables separate them.

Current releases are signed with an Apple Developer ID and notarized by Apple. Each is published with a checksum, a dependency inventory (SBOM), third-party notices, a verification receipt and signed build provenance. See [how to verify a release](https://github.com/seyal-org/seyal/blob/main/docs/homebrew.md#verify-public-release-evidence).

## Supported

| Capability | What we verified, and the evidence |
| --- | --- |
| Signed and notarized download | The release workflow extracted the final ZIP again and checked its signature, its stapled notarization ticket and the macOS Gatekeeper assessment. The results are in [`RELEASE-VERIFICATION.json`](https://github.com/seyal-org/seyal/releases/tag/v1.0.0). |
| Automated tests on this commit | The Linux and Apple Silicon macOS test workflows passed on the released commit. See [GitHub Actions](https://github.com/seyal-org/seyal/actions). |
| Shells that survive the window | Tests, and a recorded check with a real window: ending the window left its shells running, and reopening it showed the same panes. After the service was stopped, the layout returned with fresh shells. See the [quick start](/start/quick-start/) and [service reference](https://github.com/seyal-org/seyal/blob/v1.0.0/docs/service.md). |
| Workspaces, tabs, splits, Changes panel, settings | Tests of the actions, keys and panels, and rendered scenes. A person has not typed every shortcut on this release. See the [keys](https://github.com/seyal-org/seyal/blob/v1.0.0/docs/term-keys.md) and [panels](https://github.com/seyal-org/seyal/blob/v1.0.0/docs/panels.md) references. |
| CLI, socket API and MCP | Integration tests against the real service, command-line client and MCP adapter. See the [CLI](/reference/cli/) and [MCP](/reference/mcp/) references. |
| Terminal compatibility | Byte-exact input and replies, hostile streams, and real programs. See [compatibility](https://github.com/seyal-org/seyal/blob/v1.0.0/docs/compat.md) and the [macOS results](https://github.com/seyal-org/seyal/blob/v1.0.0/docs/compat-results-macos.md). |
| GPU renderer | Apple M5 Pro on Metal. No other adapter has been measured. See the [baseline](https://github.com/seyal-org/seyal/blob/v1.0.0/docs/baseline-perf.md). |
| Local security boundary | Owner-only local socket, scoped tokens that expire and can be revoked, and approvals bound to one exact call. See [security](https://github.com/seyal-org/seyal/blob/v1.0.0/docs/security.md) and [MCP permissions](https://github.com/seyal-org/seyal/blob/v1.0.0/docs/mcp-permissions.md). |

## Experimental

Present in the release, with limited verification. Check the result yourself before you depend on them.

| Capability | Limit |
| --- | --- |
| Coding-agent integrations | Live runs with Claude Code, Codex and OpenCode on one Mac, on builds from December 28, before this release was cut. They covered prompts, delegation to two workers, follow-ups and refused permissions. Other agents, including IBM Bob Shell, have not been run live. A status can be wrong: check the pane. See the [recorded runs](https://github.com/seyal-org/seyal/blob/v1.0.0/docs/design/agent-recording.md). |
| Agent orchestration | Tasks, isolated workers, dependencies, verification and run history are tested with stand-in agents and in the live runs above. In a series of ten scheduled live runs, nine passed at the first attempt and one passed when repeated. Interrupting a worker is not always confirmed. |
| Structured agents (ACP) | Checked with a Codex adapter and OpenCode. The built-in profiles declare an ACP command only for IBM Bob Shell, which has not been run live. Other agents need an ACP command in a profile of your own. |
| SSH hosts | Saved hosts, forwards, keys, file copy and recovery are tested with a local SSH server or a stand-in `ssh`. Real remote machines have not been qualified. Quick Connect and the Connections view have been rendered on Linux only. |
| Kubernetes | Contexts, pods, logs and port forwards are tested with a stand-in `kubectl`. No real cluster has been qualified. |
| Agent browser | Verified headless on Linux. Headed mode and macOS have not been verified. |
| Plugins and marketplace | Automated tests only. Not exercised by hand on this release. |
| Accessibility | An accessibility tree exists and has unit tests. No screen reader, zoom, or contrast run has happened. |
| Performance | One recorded baseline on one machine. No comparison with other terminals exists. |

## Not in this release

| Item | Status |
| --- | --- |
| Intel Mac, Linux desktop, Windows | No supported desktop build. Linux core and compatibility tests ran in a container only. |
| Remote network transport | None. The service listens on a local socket only. |
| In-app installer | None. Seyal can check for a newer release, and you install it with Homebrew or a new archive. |
| Cloud accounts, or one command on many hosts | Not built. |

## Added after this release

These are in the source after 1.0.0. They are not in that release, and the guides mark them **Not in release 1.0.0**.

| Change | Where to read about it |
| --- | --- |
| Undo and redo for pane and tab moves and closes, renames, saved layouts and settings, and **Recently Closed** to bring back a closed pane or tab | [Session state](/terminal/session-state/#undo-a-workspace-edit) |
| Choose a layout from a preview, move a pane or tab to any place from one list, and a key table that adds keys such as focus above and below | [Layouts and panes](/terminal/layout/#choose-a-layout-scheme) and [Keyboard shortcuts](/start/keyboard/) |
| One distinct mark per agent state, the same in the sidebar, tabs, rail and pane header, with a short title for each agent's work | [Place the tabs](/terminal/layout/#place-the-tabs) |
| Comment on a diff, send the comments to an agent, see what changed since, and undo one block | [Worktrees and diffs](/terminal/git-review/#comment-on-a-diff-and-send-it-to-an-agent) |
| Reopen a closed tab with its shells | [Session state](/terminal/session-state/) |
| Open supported documents and `file:line` links from terminal output | [Everyday workflows](/terminal/workflows/#follow-links-in-terminal-output) |
| A run Summary in Activity, and clearer process rows | [Notifications and activity](/terminal/notifications/#activity-rows-and-the-run-summary) |
| Antigravity CLI, and hooks, resume and tool registration for more agents. What was tested differs per agent | [Agent integrations](/agents/integrations/) and the [agent support matrix](https://github.com/seyal-org/seyal/blob/main/docs/agent-matrix.md) |
| Use Option as Alt on macOS, and text editing keys in forms | [Keyboard shortcuts](/start/keyboard/) |
| Pane colors in the diagnostics report, and colors and input modes kept across a live handoff | [Support](/help/support/#report-wrong-terminal-colors) and [updates](/help/updates/#before-restarting-the-service) |
| First steps on a new profile, a card that lists what happened while you were away (`ui.away_minutes`), and **Try Again** and **Start Now** for tasks that failed or wait | [Quick start](/start/quick-start/) and [Notifications and activity](/terminal/notifications/) |
| Copy the output of a command with one click or key, **Give to Agent…** to pass output to an agent, and messages that wait for a busy agent, which you can edit, send now or remove | [Terminal output](/terminal/terminal-output/) |
| Search that starts with what fits where you are, and the same **Cmd+K** and right-click items for tabs, panes and workspaces. Deleting a saved layout no longer asks and offers **Undo** | [Keyboard shortcuts](/start/keyboard/#use-the-command-palette) |
| The agents of one request keep two readable panes with arrows such as "2 of 5". Agents without a pane keep working, come back after a restart and open what they start as background tabs | [Agents of one request](/terminal/layout/#agents-of-one-request) |
| Text at least 12 points everywhere, a text size that grows the whole window, and small windows that keep the terminal. A size you saved before updating changes nothing by itself | [Keyboard shortcuts](/start/keyboard/) and [Layouts and panes](/terminal/layout/) |
| Connections page tabs, host overview and settings, Kubernetes namespace selection, on-page forwards, and SSH key details | [Connections](#connections) |

### Connections

Open [the Connections view](/terminal/connecting-machines/#the-connections-view) with **Cmd+Option+Shift+K** (**Ctrl+Alt+Shift+K** on Linux).

**Not in release 1.0.0.** Connections is a tab of the window, **Cmd+W** closes it and there is no **Done** button. Review is a tab too, one for each project. See [the Connections view](/terminal/connecting-machines/#the-connections-view) and [Review in the wide view](/terminal/git-review/#review-in-the-wide-view).

**Not in release 1.0.0.** **Hosts**, **Kubernetes**, **Forwards**, **Keys**, **Activity** and **Agent Access** are in one row. It sits beside the title in a wide window and has a line of its own in a narrower one. **Tab** reaches the row as one stop, and **Left** and **Right** move along it. The host list menu contains **All Hosts**, **Favorites**, **Recent**, **Open Now** and your groups.

**Not in release 1.0.0.** On **All Hosts**, servers with an open pane or forward appear once at the top under **Open now**. Each row gives the number of panes. Opening or closing a pane updates the count and moves its server to or from the top as needed.

**Not in release 1.0.0.** A host opens on **Overview**, with its open panes, forwards and agent access. **Return** opens a new pane or goes to an existing one. **Option+Return** (**Alt+Return** on Linux) opens a split. **Copy Files…** needs an open pane on the host. The last tab is **Settings**, where the host fields are now kept.

#### Host settings

**Not in release 1.0.0.** Under **Settings**, help below **Connect through** explains the order of jump hosts. **Key** is the key SSH uses to sign in, and **Label** follows the group unless you set one on the host.

**Not in release 1.0.0.** When **Settings** offers undo after a save, **Cmd+Z** (**Ctrl+Z** on Linux) restores the previous value, but only while nothing newer has changed, here or in another window; otherwise Seyal says it was not undone. Switching on agent forwarding offers no undo. If you enter a port outside 1 to 65535, the field explains why and the host keeps its previous port.

**Not in release 1.0.0.** **Test Connection** gives a one-sentence result. It says when sign-in succeeded and the host is ready, or names the host that gave no answer. A host-key or system-check failure has its own result.

#### Kubernetes

**Not in release 1.0.0.** Choose a context on **Kubernetes**, then click the **Namespace** arrow or press **Down** in the field. Nothing contacts the cluster until you choose **Look Up Namespaces**, which is the only step that asks it for the list. Use **Up** and **Down** to move through the list and **Return** to choose. If the cluster refuses the list, Seyal says **Not allowed to list namespaces. You can type a namespace.** The field still accepts typing.

**Not in release 1.0.0.** The pod list uses **Keeps crashing** for `CrashLoopBackOff`, **Starting** for `ContainerCreating` and **Finished** for `Completed`. **Problems** shows only pods in trouble, and **All** restores the full list.

**Not in release 1.0.0.** Choose a pod to use its **Shell**, **Logs** or **Forward…** buttons. With the pod list focused, press **S**, **L** or **F** for the same actions.

#### Forwards

**Not in release 1.0.0.** A rule reads as a sentence such as `localhost:8080 opens port 80 on staging-web`. Use its switch to turn it on and off or to reconnect after **Lost connection**. If a program already holds the port, Seyal names it and offers the next free port with a button such as **Use 8081**.

**Not in release 1.0.0.** In **New forward** on the **Forwards** page, pick a host and enter the port to reach. You can set a different listening port. The sentence shows the address you’ll use. Seyal checks a local listening port as you edit. Choose the reverse direction to let the server reach a port on this computer. **Open** starts the forward in place. **Find a forward** searches the page, and an open local forward has **Copy Address** in its menu.

#### Keys

**Not in release 1.0.0.** Choose a key to see whether your SSH agent has it. Select **Check Server Settings** to see which saved servers may be offered each key, from what your SSH configuration names. The details also show when none does. **Copy Public Key** uses only the key’s public file, including for keys protected by a passphrase. If Seyal cannot copy it, the details explain why. Your SSH tools handle private keys and passphrases.

## Planned

Designed but not built: shareable agent teams and workflows. The repository’s [status page](https://github.com/seyal-org/seyal/blob/main/docs/status.md) tracks open work.
