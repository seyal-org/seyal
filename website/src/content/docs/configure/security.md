---
title: What Seyal protects
description: Which settings only you can change, and what programs running inside Seyal can and cannot do.
---

Seyal runs programs and agents for you under your own account. A few settings change what is recorded, what is shared or what an agent may do, so Seyal keeps them for you alone.

## Settings only you can change

These settings are `mcp.grant`, `update.auto_check`, `update.release_source`, and every `timeline.*` setting. Agents, tokens and programs started in a pane cannot change them.

Once Seyal has started, editing `config.toml` does not change them. When the file asks for a different value, Seyal keeps the value you approved and asks you: "The config file changes “Screen history” from off to on. Apply this change?" Choose **Apply** or **Keep current** in the window, or answer from a terminal with `seyalctl request.answer`. If you keep the current value, Seyal does not ask again until the file value changes. `seyalctl config check` lists held changes.

Seyal remembers the values you approved in its own settings store, not in `config.toml`. After an upgrade it keeps the values it already had stored. A value that only the config file had set is held and asked about once; to approve it without the window, run `seyalctl request.list`, then `seyalctl request.answer '{"id":"<id from the list>","approve":true}'`. If Seyal's settings store is missing, Seyal starts from the defaults and asks about the file again. If you say **Keep current** and the file changes again, Seyal lists the change as held but asks at most once every 10 minutes. Every other setting applies from the file as before.

## Programs inside a pane

A program started inside a Seyal pane, or by a job, can read its own pane and type into it. It cannot change settings, approve requests or control other panes, even if it removes its pane token from its environment. A program that presents a valid Seyal token (the pane's own, or one you issued to an agent) can do what that token allows. While you have panes open, a program Seyal cannot identify, for example one whose parent has already exited, is limited to reading.

Tools started inside a pane, such as an MCP server for an agent, must inherit the pane's environment (`SEYAL_PANE_TOKEN` and `SEYAL_SOCKET`). If a tool starts with a cleaned environment it holds only the pane's limits, and the answer says so. If you run a command that needs more, for example `seyalctl settings.set`, from a Seyal pane, the answer tells you to run it from a terminal outside Seyal or make the change in the Seyal window. Start Seyal from Finder, the Dock or a terminal outside Seyal: a Seyal window started from inside a Seyal pane is treated like any other program in that pane and cannot change these settings.

Key bindings cannot run settings, approval or access actions, so a binding cannot be used to make one of them run.

## What this protects, and what it does not

Protected: edits to these settings in `config.toml` once Seyal has started, and programs running inside a pane or job without a valid token.

Not protected: Seyal runs as you, and so do your other programs. A program that deliberately detaches itself from its pane (its own session and a double fork), a program started by the system or by another login, and malware running as you are not recognised as running inside Seyal. Edits to Seyal's own settings store, and an agent you gave a control token, which can set up a key binding that starts a program when you press it, are not covered either. Seyal limits agents running in its panes and edits they make to your config file. It is not a defence against code that already controls your account.
