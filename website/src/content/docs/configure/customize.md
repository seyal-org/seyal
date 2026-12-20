---
title: Customize Seyal
description: What you can change in the Settings window, what only the config file can do, and how to check, reload and reset it.
---

Seyal has two ways to change how it looks and behaves. The **Settings window** has the options most people want, with search, plain labels and an undo. The **config file** is a single text file that can change everything, including a few things the window cannot. Both change the same settings, so you can mix them.

Rows and steps marked **Not in release 2026.12.16** are on the development branch only.

## The Settings window (Not in release 2026.12.16)

Choose **Seyal > Settings…** in the app menu (macOS), or open the palette (**Cmd+Shift+P** on macOS, **Ctrl+Shift+P** on Linux) and choose **Settings…**. The window is a sheet that floats over the dimmed workspace, with the pages on the left and the settings beside them. **Esc**, the close button or a click outside the sheet closes it; it fades in and out unless you turned animations off. On the Interface page the Tabs settings come first, then Motion. Changes apply at once. A line at the bottom of each page says where settings are saved: visual settings (looks, fonts, themes, the cursor) are written into your config file, so they follow the file if you back it up; the rest are kept in Seyal's app data and are not in your file, though you can still put them in the file yourself. If the window cannot write the file, the line says changes apply to this session only. A description wraps to two lines; the note at the bottom wraps too, and neither is cut short. Tab placement is one control with three choices: Sidebar, Rail or Title bar. A setting that does not apply now, such as Sidebar depth while tabs are in the title bar, is hidden.

The window has ten pages: General, Interface, Themes, Terminal, Workspaces, Shortcuts, Agents, Notifications, Privacy and Advanced. Search sits at the top of the sidebar. Turn on **Setting names** (bottom right of the page) to see each setting's config-file key. A setting changed from its default shows a small dot; point at the row, or tab to it, to reveal **Reset** and a copy button. Settings that only make sense as text (such as `term.title_template`) are in Advanced under **Configuration file only**, with a **Copy TOML** button. The [settings reference](/configure/config-reference/) lists every setting, its default and what it does.

## What only the config file can do

The window cannot do these. Each is a table in the file.

| In the file | What it does |
| --- | --- |
| `[keys]` | Bind a shortcut to any action, switch a default off with `"none"`, or set key sequences such as `"ctrl+b d"`. Use **Cmd+?** to check the result. |
| `[actions."pane.split"]` (**Not in release 2026.12.16**) | Rename a command in the palette, hide or show it, add search words, and set how its form asks for details. |
| `[workspace_colors]` | Give a workspace a color by its exact name. Right-click a workspace and choose **Change Color…** to write it for you. |
| Test runners (**Not in release 2026.12.16**) | Programs such as `cargo test`, `go test`, `npm test`, `pytest`, `jest` and `vitest` get a flask tile, and the sidebar names `cargo test` rather than `cargo`. Add your own in `ui.process_icons`, for example `test #2fa36b make+check` (a `+` joins a program and its subcommand). |
| Settings that suit text (**Not in release 2026.12.16**) | `update.release_source`, `ui.sidebar_row`, `term.title_template`, `ui.process_icons`, `workspace.name_adjectives`, `workspace.name_nouns`, `mux.column_presets`, `term.font_fallback`, `ui.project_markers`, `agents.wrappers`, `activity.ignore`, `mcp.tools_allow`, `mcp.tools_deny`, `browser.extra_args`, `browser.allowed_schemes`, `term.theme_mode`, `term.theme_light` and `term.theme_dark`. The window shows each value under Advanced > **Configuration file only** and copies the TOML line for you, except `ui.sidebar_row`, which only other clients use and the window does not list. |

Every other setting is in the window and can also be written in the file. A setting's table name is the first part of its name in the [settings reference](/configure/config-reference/): `confirm.pane` is `pane` in the `[confirm]` table.

## Limits (Not in release 2026.12.16)

The Settings window shows these limits as sliders or dropdowns of preset sizes. You can also set them in the config file. Each has a safe default; change one only when you have a reason. Sizes are in bytes, times in seconds or milliseconds as the name says.

| Setting | What it limits | At the limit | Default |
| --- | --- | --- | --- |
| `term.scrollback_bytes` | Earlier output each pane keeps for scrolling back | The oldest lines are dropped | 10,000,000 bytes |
| `timeline.pane_bytes` (**Not in release 2026.12.16**) | Memory for one pane's saved history | That pane's oldest saved screens go first | 4,194,304 bytes (4 MiB) |
| `timeline.total_bytes` (**Not in release 2026.12.16**) | Memory for saved history across all panes | The oldest screens go first, then older state changes; each pane keeps its latest | 33,554,432 bytes (32 MiB) |
| `timeline.snapshot_interval_secs` (**Not in release 2026.12.16**) | Shortest time between two saved screens of one pane | A changing screen is saved at most this often | 10 seconds |
| `mux.minimum_pane_cells` | Smallest width and height a resize may give a pane | A resize does not go below it | 8 cells |
| `activity.min_age_secs` | Seconds a program runs before it is listed as running | A shorter command never appears in Agents & processes | 2 seconds |
| `activity.max_items` | Agents and background programs listed at once | Seyal reports no more than this | 100 |
| `browser.max_instances` | Agent browsers open together | A new one is refused until one closes | 4 |
| `agents.detect_interval_ms` | How often Seyal looks for newly started agents | 0 turns automatic detection off | 1000 ms |
| `agent.report_ttl_secs` | How long what an agent reports about itself outranks what Seyal sees | Seyal's own observation takes over again | 120 seconds |
| `agent.settle_ms` (**Not in release 2026.12.16**) | How long an agent's screen must stop changing, when it shows no text Seyal recognises, before it counts as idle; until then its state is unknown | A quiet screen waits this long before Seyal treats the agent as idle | 1500 ms |
| `agent.wait_max_secs` (**Not in release 2026.12.16**) | How long an unanswered approval or question keeps an agent shown as waiting | Seyal stops showing it as waiting | 900 seconds |
| `jobs.retention_secs` | How long a finished job and its log are kept | They are deleted (a job can set its own time) | 3600 seconds |
| `remote.stale_secs` | How long a remote host may stay silent | It is shown as stale | 60 seconds |
| `term.bell_min_interval_ms` | Time between bell announcements in one session | Extra bells are not announced | 1000 ms |

The limits on what a tool inside a pane may start, `agents.spawn_max_children` (4) and `agents.spawn_max_depth` (2), are in the window. The `timeline.` settings also record what is on your screens: see [Agents and configuration](/agents/configuration/).

## Why the file is TOML

The config file is data, not a program. A person or an agent can read it, check it and change it without running anything, so nothing in it can surprise you when it loads. Every entry is a typed setting with a range or a list of choices, so Seyal can say exactly which line is wrong and keep the rest. One format serves people and agents alike. Behavior that needs logic is meant to live in declarative manifests and hooks, not in this file.

## Where the file is

The file is `~/.config/seyal/config.toml`. If `XDG_CONFIG_HOME` is set, it is under that folder instead, and `SEYAL_CONFIG` (an absolute path) overrides both. Ask Seyal where it is:

```sh
seyal --ctl config path
```

There is no command that opens the file in an editor. Open the path it prints in your own editor. To create a starter file that lists every setting commented out at its default, run `seyal --ctl config init`. It never overwrites an existing file. If the file is a symlink into your dotfiles, Seyal edits the real file and keeps the link.

Keep the file under 64 KiB. Start it with `version = 1`.

## How changes apply

Seyal checks the file every couple of seconds and applies it when it changes. To apply it at once, run the **Reload Configuration File** command in the palette (**Not in release 2026.12.16**; the action `config.reload` is in the release), or:

```sh
seyal --ctl config reload
```

Most settings take effect at once. A few apply later: `terminal.shell_integration` affects shells started afterwards, `integrations.auto_register` runs when Seyal starts, `core.restore` applies when the background service starts, and a change to `agent.hook_post_tool` needs the agent hooks installed again with `seyal --ctl hook install claude --yes` (or `codex`). (**Not in release 2026.12.16**)

A mistake never stops Seyal. A wrong value or unknown name is reported with its line, and that one setting keeps the value it has now (the default, unless you set something else while Seyal was running) while the rest apply. A syntax error applies nothing and the last good settings stay active.

Order of precedence, lowest first: built-in default, the file, then a change made while Seyal runs (the Settings window or `settings.set`). A change made while running lasts until the service restarts or the file changes. After either, every setting the file lists is applied again, so remove a setting from the file if you want to keep changing it in the window.

## Check your file

```sh
seyal --ctl config check
```

It prints the file path and `ok`, or one line per problem as `path:line: setting: message`, and exits 1 when there are problems. With no file it says that every default applies. `seyal --ctl config print --changed` shows only the settings that differ from the defaults and where each came from.

## Reset

- One setting: delete its line from the file, or comment it out. Seyal returns to the default when the file is next applied.
- One setting at runtime: `seyal --ctl settings.reset '{"key":"term.font_size"}'`.
- Everything: delete the file or restore a backup. Resetting every runtime value needs `confirm`: `seyal --ctl settings.reset '{"all":true,"confirm":true}'`.

## Fonts, themes and your terminal config

The terminal uses the app theme (`term.theme = "app"`, the default). `term.theme = "terminal_config"` follows the theme in your existing Ghostty config instead when you have one, and otherwise the system light or dark appearance. Older versions wrote `auto`, `dark` or `light` here; those now follow the app theme too. `term.font_family` set to `"monospace"` does the same for fonts. The command `seyal --ctl font.resolve` shows which font and size are in use and where each came from. Set `term.theme_file` to a color file, or run `seyal --ctl theme.import` to turn one into a named theme (saved themes live in Seyal's app data, not the file).

## What is never in the file

The file holds preferences only. Your layout, sessions, saved themes, access tokens, redaction patterns, history and the settings Seyal keeps in its app data are stored separately in the state folder, and no action lets a program read or write those files directly.

Keep Mac Awake is not a setting. It is off every time Seyal starts and is not saved; turn it on from the Seyal menu or with the action `power.keep_awake` (**Not in release 2026.12.16**). The menu-bar icon is the setting `ui.status_item` (**Not in release 2026.12.16**).

## Who can change what

A few settings are your choice alone: `mcp.grant`, `update.auto_check`, `update.release_source` and the `timeline.` settings. (**Not in release 2026.12.16**: before it, a change in the file applied by itself.) Editing the file does not change them by itself. When the file asks for a different value, Seyal keeps the value you approved, asks you to apply the change, and lists it as held for approval in `seyal --ctl config.issues`. Only you can answer: in the window, or with `seyal --ctl request.list` and `request.answer` from a terminal outside Seyal. Agents and tokens can never answer. If you say no, Seyal does not ask again for the same file content, and asks again at most every 10 minutes if the file keeps changing.

After an upgrade, Seyal adopts the values it had already stored, and a value that only the config file had set is asked about once. (Not in release 2026.12.16)

Programs started inside a Seyal pane, or by a job, can read and type in their own pane but cannot change settings or key bindings. To change settings yourself, use the Settings window, or run `seyal --ctl` in a terminal outside Seyal. Start Seyal from Finder, the Dock or a terminal outside Seyal: a window started from a pane is limited too. Tools an agent starts in a pane, such as an MCP server, must inherit the pane's environment. (Not in release 2026.12.16)

Key bindings in the file are checked too: a `[keys]` entry for an action that approves, administers, or changes settings or access is ignored and listed by `config check` and `config.issues` as not allowed in the config file. (Not in release 2026.12.16)

Not covered: Seyal runs as you, and so do your other programs. A program that deliberately detaches from its pane, another login or system job, malware running as you, and edits to Seyal's own state files are outside this protection. Treat an agent with shell access carefully and review changes to your config file. Details: [What Seyal protects](/configure/security/) and [Agents and configuration](/agents/configuration/).
