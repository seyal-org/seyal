---
title: What Seyal protects
description: Which changes require approval, and what programs running inside Seyal can do.
---

Seyal runs programs and agents under your own account. Some settings that affect recording, sharing, or agent access have extra checks.

## Settings that require approval

In release 2026.12.16, `mcp.grant` defaults to `false`. Local MCP adapters without a token need you to enable it before they can use the shared profile.

On the development branch, fresh installs enable `mcp.grant` by default and upgrades keep the existing choice. Turn it off under **Settings > Agents > Integrate with installed agents**. (**Not in release 2026.12.16**)

In release 2026.12.16, `settings.set` requires the `approve` scope for `mcp.grant`, `update.auto_check` and `update.release_source`. Agent profiles and issued tokens lack that scope.

In release 2026.12.16, a shared CLI reset of `mcp.grant` turns access off and can immediately stop work owned by the shared grant. The development branch checks the `approve` scope for resets of consent settings, adds `timeline.*` to the protected keys, and holds changes from the config file for your approval. A shared CLI reset of `mcp.grant` enables access on that branch. (**Not in release 2026.12.16** applies to the development rules.) See [resetting preferences](/configure/customize/#reset).

When the configuration file asks for a different value, Seyal keeps the approved value and raises a request. Choose **Allow once** when the [approval card](/terminal/notifications/#answer-a-request-or-approval) offers it to apply and save the new value, or **Don't allow** to keep the approved value. You can also answer from the CLI using the request ID. After a denial, Seyal waits for the file to ask for a different value. `config.issues` and the `config check` command list held changes. (**Not in release 2026.12.16**)

Seyal keeps approved values in its settings store across upgrades. If the store is missing or damaged, most consent settings use their defaults. For `mcp.grant`, surviving state such as a saved layout identifies an existing installation, so the grant starts off. A file value can prompt for approval only if it differs from the effective approved value. To approve it without the window, run `seyal --ctl request.list`, then `seyal --ctl request.answer '{"id":"<id from the list>","approve":true}'`. After a denial, a different file value is listed as held and Seyal asks at most once every 10 minutes per setting. (**Not in release 2026.12.16**)

## Programs inside a pane

Without a valid token, a program identified as running inside a pane gets read and input scope restricted to its own session and pane. A program that a pane's shell left running, for example with `nohup`, keeps those limits after the shell exits or the pane is closed, until the program exits. A tokenless program identified inside a managed job gets read scope only. While panes or jobs are open, or such a program is still running, a tokenless program Seyal cannot identify, for example one whose parent has already exited, is limited to read scope. After successful authentication, the token's granted scopes and targets apply instead; an origin-restricted connection cannot use `approve`. (Not in release 2026.12.16)

Tools started inside an ordinary pane, such as an MCP server for an agent, must keep the pane's environment. A pane's shell is given `SEYAL_PANE_TOKEN` (the credential), `SEYAL_PANE`, `SEYAL_SESSION` and `SEYAL_CLI`, but not the socket path: `seyalctl` and `seyal-mcp` find the socket themselves (from `SEYAL_SOCKET` if it is set, otherwise from the usual per-user locations), so the token is what must be inherited. A resumed session gets the current `SEYAL_SESSION` and `SEYAL_CLI` but no token or stale pane identity; a saved-host SSH pane gets no Seyal runtime variables. If a tool starts with a cleaned environment and has no token, it holds only the tokenless pane limits, and the answer says so. If you run a command that needs more, for example a `settings.set` call, from a Seyal pane, the answer tells you to run it from a terminal outside Seyal or make the change in the Seyal window. Start Seyal from Finder, the Dock or a terminal outside Seyal: a Seyal window started from inside a Seyal pane is treated like any other program in that pane and cannot change these settings. (Not in release 2026.12.16)

`token.list` can contain up to 256 authenticatable grants, including pane credentials. It also retains up to 256 inactive history rows through the expiry grace period and keeps ambiguous legacy rows separately for inspection. (**Not in release 2026.12.16**)

Key bindings run with your own authority when you press the key, so only you can change them (in the window, or with `seyal --ctl` from a terminal outside Seyal): a token or an agent cannot. A key binding, or a `[keys]` line in the configuration file, for a settings, approval or access action is refused; the config line is listed by `seyal --ctl config check` as not allowed and ignored. A binding saved by an earlier version for such an action is ignored too, and `seyal --ctl keys.doctor` lists it. (Not in release 2026.12.16)

## Protected targets

On the development branch, panes and hosts with a protected environment label (only `prod` by default) need more than an ordinary grant. A token or agent can send input to them, or run commands on them, only when you issued its grant with `"protected":true`; otherwise the call is refused with `protected_target`. A grant of another machine never can. You are asked before a paste of several lines, broadcast input or a broadcast reaches such a pane. Only labelled panes are protected: running `ssh` yourself in a local shell does not label that pane, so open protected machines from their saved host. One switch, `connections.protection`, turns this off. See [Environment labels](/terminal/connecting-machines/#environment-labels-and-protected-targets). (**Not in release 2026.12.16**)

## Where these checks apply

- Release 2026.12.16 checks the `approve` scope on direct `settings.set` calls for the three keys above. Reload applies valid configuration values for those keys without an approval request.
- On the development branch, Seyal also holds file changes to consent settings for approval and limits what tokenless programs can do from a pane or managed job. (**Not in release 2026.12.16**)

Seyal runs as you, and so do your other programs. For tokenless processes, the pane and job restrictions apply only when Seyal identifies them as running inside it. A `[keys]` entry for an ordinary action can still take effect when you press the key. Code running under your account can edit your configuration and state files directly.
