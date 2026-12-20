---
title: What Seyal protects
description: Which settings only you can change, and what programs running inside Seyal can and cannot do.
---

Seyal runs programs and agents for you under your own account. A few settings change what is recorded, what is shared or what an agent may do, so Seyal keeps them for you alone.

## Settings only you can change

In release 2026.12.16, `mcp.grant` defaults to `false`. Local MCP adapters without a token need you to enable it before they can use the shared profile.

On the development branch, fresh installs enable `mcp.grant` by default and upgrades keep the existing choice. Turn it off under **Settings > Agents > Integrate with installed agents**. (**Not in release 2026.12.16**)

In release 2026.12.16, `settings.set` requires the `approve` scope for `mcp.grant`, `update.auto_check` and `update.release_source`. Agent profiles and issued tokens lack that scope.

The development branch also checks that scope for resets of consent settings, adds `timeline.*` to the protected keys, and holds changes from the config file for your approval. A CLI reset that includes `mcp.grant` enables shared MCP access. See [resetting preferences](/configure/customize/#reset). (**Not in release 2026.12.16**)

Once Seyal has started, editing `config.toml` does not change them. When the file asks for a different value, Seyal keeps the value you approved and asks you: "The config file changes “Screen history” from off to on. Apply this change?" Choose **Apply** or **Keep current** in the window, or answer from a terminal with `seyal --ctl request.answer`. If you keep the current value, Seyal does not ask again until the file value changes. `config.issues` lists held changes (the `config check` command prints only problems with the file itself). (Not in release 2026.12.16)

Seyal remembers the values you approved in its own settings store, not in `config.toml`. After an upgrade it keeps the values it already had stored. A value that only the config file had set is held and asked about once; to approve it without the window, run `seyal --ctl request.list`, then `seyal --ctl request.answer '{"id":"<id from the list>","approve":true}'`. If Seyal's settings store is missing, Seyal starts from the defaults and asks about the file again. If you say **Keep current** and the file changes again, Seyal lists the change as held but asks at most once every 10 minutes. Every other setting applies from the file as before. (Not in release 2026.12.16)

## Programs inside a pane

A program started inside a Seyal pane, or by a job, can read its own pane and type into it. It cannot change settings, approve requests or control other panes, even if it removes its pane token from its environment. A program that presents a valid Seyal token (the pane's own, or one you issued to an agent) can do what that token allows. While you have panes open, a program Seyal cannot identify, for example one whose parent has already exited, is limited to reading. (Not in release 2026.12.16)

Tools started inside a pane, such as an MCP server for an agent, must keep the pane's environment. A pane's shell is given `SEYAL_PANE_TOKEN` (the credential), `SEYAL_PANE`, `SEYAL_SESSION` and `SEYAL_CLI`, but not the socket path: `seyalctl` and `seyal-mcp` find the socket themselves (from `SEYAL_SOCKET` if it is set, otherwise from the usual per-user locations), so the token is what must be inherited. If a tool starts with a cleaned environment it holds only the pane's limits, and the answer says so. If you run a command that needs more, for example `seyal --ctl settings.set`, from a Seyal pane, the answer tells you to run it from a terminal outside Seyal or make the change in the Seyal window. Start Seyal from Finder, the Dock or a terminal outside Seyal: a Seyal window started from inside a Seyal pane is treated like any other program in that pane and cannot change these settings. (Not in release 2026.12.16)

Key bindings run with your own authority when you press the key, so only you can change them (in the window, or with `seyal --ctl` from a terminal outside Seyal): a token or an agent cannot. A key binding, or a `[keys]` line in `config.toml`, for a settings, approval or access action is refused; the config line is listed by `seyal --ctl config check` as not allowed and ignored. (Not in release 2026.12.16)

## What this protects, and what it does not

Protected: edits to these settings in `config.toml` once Seyal has started, and programs running inside a pane or job without a valid token.

Not protected: Seyal runs as you, and so do your other programs. A program that deliberately detaches itself from its pane (its own session and a double fork), a program started by the system or by another login, and malware running as you are not recognised as running inside Seyal. Edits to Seyal's own settings store are not covered either, and a `[keys]` line written into `config.toml` for an ordinary action takes effect when you press that key. Seyal limits agents running in its panes and edits they make to your config file. It is not a defence against code that already controls your account.
