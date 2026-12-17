---
title: What Seyal protects
description: Which settings only you can change, and what programs running inside Seyal can and cannot do.
---

Seyal runs programs and agents for you under your own account. A few settings change what is recorded, what is shared or what an agent may do, so Seyal keeps them for you alone.

## Settings only you can change

These settings are `mcp.grant`, `update.auto_check`, `update.release_source`, and every `timeline.*` setting. Agents, tokens and programs started in a pane cannot change them.

Editing `config.toml` does not change them by itself either. When the file asks for a different value, Seyal keeps the value you approved and asks you: "The config file changes “Screen history” from off to on. Apply this change?" Choose **Apply** or **Keep current** in the window, or answer from a terminal with `seyalctl request.answer`. If you keep the current value, Seyal does not ask again until the file value changes. `seyalctl config check` lists held changes.

The first start after upgrading adopts the values you already use, so nothing is asked about them. Every other setting applies from the file as before.

## Programs inside a pane

A program started inside a Seyal pane, or by a job, can read its own pane and type into it. It cannot change settings, approve requests or control other panes, even if it removes its pane token from its environment. A program that presents a valid Seyal token (the pane's own, or one you issued to an agent) can do what that token allows, as before. If you run a command that needs more, for example `seyalctl settings.set`, from a Seyal pane, the answer tells you to run it from a terminal outside Seyal or make the change in the Seyal window. Start Seyal from Finder, the Dock or a terminal outside Seyal: a Seyal window started from inside a Seyal pane is treated like any other program in that pane and cannot change these settings.

## What this does not protect

Seyal runs as you, and so do your other programs. A program that deliberately leaves the pane (starts its own session, or is launched by the system, another login or another user) is not recognised as running inside Seyal. Malware running as you can still reach Seyal. Seyal limits agents running in its panes and edits they make to your config file. It is not a defence against code that already controls your account.
