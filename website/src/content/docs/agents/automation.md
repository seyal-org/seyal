---
title: Agent automation
description: Start, inspect, and wait for agents using Seyal's action interface.
---

The desktop CLI calls the same registry that the terminal and [MCP server](/reference/mcp/) use. In these examples, `seyal --ctl` addresses the desktop service. Use `seyalctl` with the separate headless runtime.

## Find the agent and its pane

Start by checking the current runtime and available actions:

```sh
seyal --ctl actions.list
seyal --ctl agent.list
seyal --ctl layout.get
```

Use the agent's registered name from `agent.list` when calling an `agent.*` action. A pane ID and a terminal session ID identify different targets. With multiple runtimes, add `--session NAME` immediately after `--ctl` to direct the desktop CLI to the intended runtime.

## Start a tracked agent

Choose a `kind` from the [agent support matrix](https://github.com/seyal-org/seyal/blob/main/docs/agent-matrix.md) and check which actions it supports. A kind’s launch, resume, and lifecycle integrations depend on the active profile. (**Not in release 1.0.0**)

From a shell whose current directory is your project, replace `/absolute/path/to/project` with that directory. This example opens a new tab without taking focus. It assumes Claude Code is installed and available to the runtime.

```sh
seyal --ctl agent.start '{"name":"review","kind":"claude","cwd":"/absolute/path/to/project","placement":"tab","focus":false}'
```

Use `kind` for a known launch command or pass an `argv` array specifying the executable and arguments. Copy the returned agent name for later calls. For a split, use `placement: "split"` with the intended pane as `anchor` and choose `dir: "right"` or `"down"`. Inspect `seyal --ctl help agent.start` for the parameters supported by your build.

To start the agent in a new worktree, add `"worktree": {"repo": "/absolute/path/to/project", "name": "fix-login", "branch": "fix-login"}`. Without a `name`, the agent is named after the worktree, with a number added if that name is taken. A name the agent cannot have is refused before anything is made, and if the agent then fails to start, Seyal removes the new worktree and keeps the branch, so the same call can be run again. `agent.start_preset` takes the same `worktree`, and its `name` is optional too.

## Send a prompt and observe the result

Read the target's screen before sending anything. These examples use the agent named `review`:

```sh
seyal --ctl agent.read '{"agent":"review","lines":30}'
seyal --ctl agent.prompt '{"agent":"review","text":"Inspect the current diff and summarize the changes."}'
seyal --ctl agent.wait '{"agents":["review"],"until":["blocked","done","idle"],"timeout_ms":30000}'
seyal --ctl agent.read '{"agent":"review","lines":30}'
```

If a person is typing, let them finish. A blocked agent needs its prompt inspected. Leave any approval decision with the person authorized to make it. While an agent waits for approval, Seyal refuses typed input into its pane from a limited caller (a token, a grant, or a program inside a Seyal pane) with `blocked`; answer with `agent.answer` if you hold the `approve` scope, or leave it to the person in the window. Once Core has accepted an approval report, report expiry alone does not reopen managed input. Seyal releases the guard when fresh PTY output for the same submission shows renewed work after the approval grace period, or when the agent returns to its shell. A direct return to idle also needs a fresh terminal report for the same submission and live evidence that the approval dialog disappeared or that the agent returned to its own idle composer. A command that emitted an approval hook without showing a dialog can release the guard after a fresh pane failure report and a confirmed return to that composer. A failed or changing screen sample keeps the refusal. (**Not in release 1.0.0**) If a pane reports an approval during an ambiguous foreground change, Seyal keeps managed input blocked until that pane session ends. Direct managed `agent.prompt`, `agent.interrupt` and `agent.cancel` calls are held too. The person at the window keeps control. If you receive `already_matched: true`, the state already matched when the wait began. Read the output to determine whether the new work has started or finished. For multiple agents, choose `mode: "any"` to return when one matches or `mode: "all"` to wait for all of them.

Task cancellation and deadlines use the task’s recorded worker session. They leave a pending approval for an authorized person to answer. Each cancellation outcome reports whether Seyal sent an interrupt and whether it confirmed that the same worker became idle or ended.

## Take over and return control

**Not in release 1.0.0.** An agent started for a request need not have a pane. Only one agent at a time is shown beside its lead; the others keep running without a pane, keep their screen and size, and still report, ask questions and can be read, prompted and waited for with `agent.read`, `agent.prompt` and `agent.wait` by name. Use `agent.show` with the agent's name (add `run` to name that exact run, or `step` as `next` or `previous`) to show it beside the lead; the agent it replaces keeps running without a pane. A tool needs a grant for layout control for this, and is refused, with the reason, when the person closed or moved that agent's pane or arranged the tab manually. Helpers an agent without a pane starts run without a pane too. `pane.split`, `pane.new` and `tab.create` called by such an agent open what they make beside its lead when the tab has room, otherwise in a background tab. `all: true` gives every agent of the request a pane and is for a person only. See [agents of one request](/terminal/layout/#agents-of-one-request).

Use `agent.focus` to bring the agent's pane into view in the desktop window. If you're following a saved request, pass both `session` and `pane` from that request with the agent name. Seyal refuses the jump if the agent or pane has changed. Refresh the request before trying again. When calling `pane.focus` or `pane.reveal` directly, use `expected_session` to check the pane still belongs to the session you saw.

Use `agent.attach` with a holder name when you want automation input held back while you work directly, then use `agent.release` with the same holder to let it resume. If you want to end the agent, inspect `agent.close_impact` first for the pane and downstream work affected.

**Not in release 1.0.0.** A successful `agent.close` ends the agent's terminal session even if you detached its pane or reattached it elsewhere. If you had closed the pane and Seyal was keeping it for undo, Reopen Closed Pane skips that pane. Pass `detach:true` to remove the agent record and keep the session running.

When an approval is unresolved, `agent.close` refuses both detach and confirmed close so the PTY cannot keep running without its input guard. Use an authorized `pane.terminate` to end that pane. The guard remains until the session ends.

**Not in release 1.0.0.** A message queued for a busy agent (`agent.queue_reply`) waits in the service and can be listed, edited, removed and sent early with `agent.queue_messages`, `agent.queue_edit`, `agent.queue_remove` and `agent.queue_send_now`. The same messages show under the agent's pane in the window, with **Edit**, **Send Now** and **Remove** (see [copy a command, give output to an agent and waiting messages](/terminal/terminal-output/#copy-one-command-and-its-result)). `agent.queue_send_now` is refused while the agent asks a question, waits for an approval or has ended, and the message stays queued. A caller sees the text of, and changes, only the messages it queued itself. Details are in [coordination](/agents/coordination/).

If an action times out, check the agent and its current output before retrying. Resending a prompt can submit the same work twice.
