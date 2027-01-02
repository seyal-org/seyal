---
title: Support and privacy
description: Get help, report vulnerabilities, and find Seyal's local data.
---

## Report an issue

[Report a problem](https://github.com/seyal-org/seyal/issues/new/choose) opens a short form. It asks what happened, how to make it happen again, your Seyal version (`seyal --version`), and your macOS version. A screenshot helps.

Reports are public. Remove tokens, terminal contents, project paths, and customer data first.

To ask how to do something, use [Discussions](https://github.com/seyal-org/seyal/discussions).

For a vulnerability, use the [private reporting instructions](https://github.com/seyal-org/seyal/blob/v1.0.0/SECURITY.md).

## Report wrong terminal colors

The color details in this report are **Not in release 1.0.0**. On that release, attach a screenshot of the pane instead.

If a pane turns black or stops matching your theme, collect a report while it still looks wrong. You do not need to restart Seyal or reproduce the problem. Keep a new pane with the right colors open for comparison, then run this from any shell:

```sh
seyal --ctl app.diagnostics > seyal-diagnostics.json
```

The report stays on your computer. Read it, remove anything you do not want to share, and attach it to your issue. These parts describe the colors:

- `core.theme` has the theme a new pane would start with and where it comes from.
- `core.terminals` has one entry per pane: the colors drawn, the theme's colors, whether the program set its own, and the last eight changes with their time and cause. It also says whether the program has the mouse and whether a selection is highlighted, which helps with selection problems.
- `client.windows` has the colors each window gives its panes.

These parts hold no terminal text, commands or environment variables. Panes appear by session ID. Other parts of the report include settings you changed, agent names and the evidence used to detect agent status, which can quote a few lines of an agent's screen.

## Local data and privacy

The default runtime state directory is `~/.local/state/seyal-next`. The default configuration file is `~/.config/seyal/config.toml`.

Each [channel](/start/install/#run-channels-side-by-side) has its own paths. Beta uses
`~/.local/state/seyal-beta-next` and `~/.config/seyal-beta/config.toml`. Dev uses
`~/.local/state/seyal-dev-next` and `~/.config/seyal-dev/config.toml`. On macOS, each
channel’s default socket is at `~/Library/Application Support/<channel>/core.sock`,
with `seyal`, `seyal-beta` or `seyal-dev` as the directory name.

The app collects no telemetry or analytics and makes no background network calls except the update check, which runs only when you ask for it or turn on `update.auto_check` (off by default; then at most once a day at startup). It is one HTTPS GET with a generic User-Agent and no other identifier. The website has its own privacy page, `/privacy/`, which says separately from the app whether and how the website counts visits. A window update check uses `update.release_source` or the project’s GitHub address. A CLI check uses the built-in GitHub address unless you pass a `source` argument. See [Update Seyal](/help/updates/). Commands, agents, plugins, hooks, browser sessions, and configured integrations can make network requests. See the [security and data reference](https://github.com/seyal-org/seyal/blob/v1.0.0/docs/security.md).

Check [troubleshooting](/help/troubleshooting/) and [updates](/help/updates/) for recovery steps.

`app.diagnostics` applies built-in secret masking and configured `privacy.config` literals to crash records and reported GPU details. Crash records shorten home paths. Processes without a loaded privacy configuration omit panic payloads. Review the locally generated report before sharing it.

The diagnostics report returned inline lists only the settings you changed and shortens long lists and values, marking each cut. `diagnostics.bundle` with an absolute `path` and `confirm: true` writes the full report to that file instead.

**Not in release 1.0.0.** `privacy.delete` of `layout` also erases **Recently Closed** (the names, folders, host labels and conversation ids of closed items, its set-aside copies) and the undo and redo entries that hold such names; an open **Recently Closed** list refreshes.

Saved terminal history is off by default. When enabled, it keeps bounded, redacted logical lines from scrollback and screen; soft-wrapped display rows are joined before secret masking. `privacy.delete` removes saved history and suppresses automatic saves for sessions that already existed at deletion time, including across a live service handoff. `history.clear` does the same for the sessions it names, and **Reconnect** shows none of their lines. A deliberate `history.save` can create a new snapshot for such a session, holding what is on its screen. A snapshot holds only the session's own lines, not old output put there by **Reconnect** or `history.restore` from another session.

The service tracks up to 4,096 separate ranges of consecutive session IDs cleared individually. A clear that would need another range returns `too_large` and leaves the session’s saved history available.
