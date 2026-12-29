---
title: Customize Seyal
description: What you can change in the Settings window, what only the config file can do, and how to check, reload and reset it.
---

Use the **config file** to set preferences and advanced options. In release 2026.12.16, the title-bar **Settings** button opens the palette with settings actions when there is room for the button. You can also open the palette with **Cmd+Shift+P** and search for `settings.` The development **Settings window** offers search and controls for common settings. (**Not in release 2026.12.16**)

Rows and steps marked **Not in release 2026.12.16** are on the development branch only.

## The Settings window (Not in release 2026.12.16)

Press **Cmd+,** on macOS or **Ctrl+,** on Linux to open **Settings…** (**Not in release 2026.12.16**). You can also choose it in the macOS **Seyal** menu or the command palette (**Not in release 2026.12.16**).

Settings opens over the workspace. Use the close button or click outside the sheet to close it. **Esc** first closes an open picker or clears a search. Changes apply at once. When there is room, the footer tells you where changes are saved. Portable settings such as fonts and colours are saved in your config file when the window can write to it.

Under **Interface > Tabs**, **Tab placement** offers **Sidebar**, **Rail** and **Title bar**. **Sidebar depth** is hidden when `ui.tabs` is set to `titlebar`. (**Not in release 2026.12.16**)

**Not in release 2026.12.16.** Its eleven pages are General, Interface, Themes, Terminal, Workspaces, Shortcuts, Agents, Browser, Notifications, Privacy and Advanced. Search sits at the top of the settings navigator, or above the page when the navigator narrows to a rail. It finds settings and the commands that moved here, so a search for "clear command history", "export" or "keyboard shortcut style" lists that row with its page (for example **Privacy › Your data**); press **Enter** to open the page with that row selected. The heading counts the rows listed. Choices of two to five options are chips (the chosen one is outlined), more than five open a pick list, and on or off is a switch. **Up** and **Down** move between rows, **Left** and **Right** choose a chip, **Space** switches, **Enter** opens and **Esc** steps back; the footer shows these keys. Turn on the **Names** chip (in the page header, beside Back and Forward) to see each setting's config-file key. A setting changed from its default shows a small dot. Hover over a fully visible row or tab to its controls to copy its TOML. Changed settings that you can edit also offer **Reset**. Settings that only make sense as text (such as `term.title_template`) are in Advanced under **Configuration file only**, with a **Copy TOML** button. The [settings reference](/configure/config-reference/) lists every setting, its default and what it does.

Under **Settings > Terminal**, **Window font** offers **Use system font** when `ui.font` overrides the interface font. Changes to cursor shape or blink reach open panes whose program has not chosen its own cursor. A program’s choice stays until the program resets it to the default. (**Not in release 2026.12.16**)

These commands also have a home in Settings (**Not in release 2026.12.16**), and each runs the same action as before:

| Where | What it does |
|---|---|
| **Shortcuts > Shortcut style** | Chips for the key style (Standard, Prefix, Modal); your own bindings stay. |
| **Shortcuts > Reset shortcuts** | Puts every key back to the defaults; **Undo** is offered. |
| **Shortcuts > Bindings > Remove** (or **Backspace** on a binding) | Removes a binding; **Undo** is offered. |
| **Workspaces > Splits > Split style** | How new panes are placed in the open tab. |
| **Agents > Agent status** | One switch adds Seyal's status hook to each installed agent found, or removes it; a chip per agent turns one agent on or off. |
| **Privacy > Your data** | **Export** (asks for a folder and writes a private file), **Clear command history** (asks to confirm) and **Delete stored data** (opens the palette's form, then asks you to type the word). |

**Undo** after a reset or a removal is a convenience of the Settings window: it replays the typed actions (`keys.bind`, `keys.unbind`, `keys.preset`) that put the old keys back. If the keys changed in the meantime (a config reload, a script, another window), Undo does nothing and says so rather than overwrite the newer change. **Clear command history** and **Delete stored data** ask for confirmation in the same card the palette uses, then return to **Privacy** with the result shown there. **Agent status** reads which agents are connected the first time you open the **Agents** page.

The pane-header switch is now called **Show status in pane headers** (`ui.show_pane_status`), and **Keep splits even** is **Keep panes balanced**.

To rebind an existing shortcut, open **Settings > Shortcuts**, select the keys beside the binding and press the new combination. If the combination is in use, press it again to confirm. (**Not in release 2026.12.16**)

## What only the config file can do

Use the config file for custom key sequences, file-based overrides and advanced settings.

| In the file | What it does |
| --- | --- |
| `[keys]` | Add file-based bindings and custom sequences. Release 2026.12.16 includes default sequences for every configured prefix. On the development branch, the [prefix preset](/start/keyboard/#inspect-and-customize) replaces the previous preset and installs sequences for the first prefix. Add explicit bindings for any additional prefixes you use. (**Not in release 2026.12.16** applies to the preset.) Use `"none"` to disable a registry default and **Cmd+?** to check your bindings. |
| `[actions."pane.split"]` (**Not in release 2026.12.16**) | Rename a command in the palette, hide or show it, add search words, and set how its form asks for details. |
| `[workspace_colors]` | Give a workspace a color by its exact name. In the release, right-click a workspace and choose **Change Color…**. On the development branch, use a swatch or **Custom Color…** in the workspace menu (**Not in release 2026.12.16**). |
| Test runners (**Not in release 2026.12.16**) | Programs such as `cargo test`, `go test`, `npm test`, `pytest`, `jest` and `vitest` get a flask tile, and the sidebar names `cargo test` rather than `cargo`. This also works when the pane launches the test command directly. Add your own in `ui.process_icons`, for example `test #2fa36b make+check` (a `+` joins a program and its subcommand). |
| Settings that suit text | `update.release_source`, `ui.sidebar_row`, `term.title_template`, `mux.column_presets`, `term.font_fallback`, `agents.wrappers`, `activity.ignore`, `mcp.tools_allow`, `mcp.tools_deny`, `browser.extra_args`, `browser.allowed_schemes`, `term.theme_mode`, `term.theme_light` and `term.theme_dark`. The development branch adds `state.backup_days`, `env.refused_names`, `ui.process_icons`, `ui.project_markers`, `ui.remote_programs`, `workspace.name_adjectives`, `workspace.name_nouns`, `palette.favorites` and `remote.ssh_config_path`. Its Settings window shows the list under Advanced > **Configuration file only** with a **Copy TOML** button, except `ui.sidebar_row`, which only other clients use. (**Not in release 2026.12.16** applies to the seven added keys and the Settings window.) |

The config file also holds finer settings such as sidebar spacing and the sequence timeout. The first part of a key in the [settings reference](/configure/config-reference/) is its table name. For example, `confirm.pane` is `pane` in the `[confirm]` table.

## Limits

Set these limits in the config file. Settings also shows some limits, such as timeline history size, as sliders or dropdowns (**Not in release 2026.12.16**). Sizes are in bytes. Times are in seconds or milliseconds, as indicated by the key.

| Setting | What it limits | At the limit | Default |
| --- | --- | --- | --- |
| `term.scrollback_bytes` | Earlier output each pane keeps for scrolling back | The oldest lines are dropped | 10,000,000 bytes |
| `timeline.pane_bytes` (**Not in release 2026.12.16**) | Memory for one pane's saved history | That pane's oldest saved screens go first | 4,194,304 bytes (4 MiB) |
| `timeline.total_bytes` (**Not in release 2026.12.16**) | Memory for saved history across all panes | The oldest screens go first, then older state changes; each pane keeps its latest | 33,554,432 bytes (32 MiB) |
| `timeline.snapshot_interval_secs` (**Not in release 2026.12.16**) | Shortest time between two saved screens of one pane | A changing screen is saved at most this often | 10 seconds |
| `mux.minimum_pane_cells` | Smallest width and height a resize may give a pane | A resize does not go below it | 8 cells |
| `activity.min_age_secs` (**Not in release 2026.12.16**) | Minimum runtime for listing a foreground program | Background programs skip this age check | 2 seconds |
| `activity.max_items` | Agents and background programs listed at once | Seyal reports no more than this | 100 |
| `browser.max_instances` | Agent browsers open together | A new one is refused until one closes | 4 |
| `agents.detect_interval_ms` | How often Seyal looks for newly started agents | 0 turns automatic detection off | 1000 ms |
| `agent.report_ttl_secs` | How long what an agent reports about itself outranks what Seyal sees | Seyal's own observation takes over again | 120 seconds |
| `agent.settle_ms` (**Not in release 2026.12.16**) | How long a recognised idle prompt must remain still before the agent reads as idle | Unrecognised output stays unknown | 1500 ms |
| `agent.wait_max_secs` (**Not in release 2026.12.16**) | How long an unanswered approval or question keeps an agent shown as waiting | Seyal stops showing it as waiting | 900 seconds |
| `jobs.retention_secs` | How long a finished job and its log are kept | They are deleted (a job can set its own time) | 3600 seconds |
| `remote.stale_secs` | How long a remote host may stay silent | It is shown as stale | 60 seconds |
| `term.bell_min_interval_ms` | Time between bell announcements in one session | Extra bells are not announced | 1000 ms |

Set the limits on what a tool inside a pane may start with `agents.spawn_max_children` (4) and `agents.spawn_max_depth` (2) in the config file. The `timeline.` settings cover state recording and screen history (**Not in release 2026.12.16**). See [Agents and configuration](/agents/configuration/).

## Why the file is TOML

The config file is data, not a program. A person or an agent can read it, check it and change it without running anything, so nothing in it can surprise you when it loads. Every entry is a typed setting with a range or a list of choices, so Seyal can say exactly which line is wrong and keep the rest. One format serves people and agents alike. Behavior that needs logic is meant to live in declarative manifests and hooks, not in this file.

## Where the file is

The file is `~/.config/seyal/config.toml`. If `XDG_CONFIG_HOME` is set, it is under that folder instead, and `SEYAL_CONFIG` (an absolute path) overrides both. Ask Seyal where it is:

```sh
seyal --ctl config path
```

Open the printed path in your editor. To create a starter file with commented-out defaults for editable settings, run `seyal --ctl config init`. It preserves any existing file. If the path is a dangling symlink, initialization fails and leaves it alone.

Keep the file under 64 KiB. Start it with `version = 1`.

## How changes apply

Seyal checks the file every couple of seconds and applies it when it changes. To apply it at once in release 2026.12.16, choose `config.reload` in the palette, leave the optional path blank, and press **Enter** to reload the active file. The development label is **Reload Configuration File** (**Not in release 2026.12.16**). You can also run:

```sh
seyal --ctl config reload
```

Most settings take effect at once. `terminal.shell_integration` affects new shells. `integrations.auto_register` runs at desktop startup, and `core.restore` applies when the background service starts.

After changing `agent.hook_post_tool`, reinstall the relevant hooks with `seyal --ctl hook install claude --yes` (or `codex`). (**Not in release 2026.12.16**)

Seyal reports invalid values and unknown names with their line numbers and applies the valid entries. If a setting previously applied from the file now has an invalid value, a successful reload treats it as removed and resets it to its default. On the development branch, consent settings keep their approved value until you approve a change. (**Not in release 2026.12.16**) A TOML syntax error leaves the last good settings active without applying the file.

Shared changes made with `settings.set` persist in app data. Overrides sent with a `client` ID last only for the running service. On startup or reload, the file reapplies ordinary settings it lists. The Settings window writes portable changes to the config file when it can save there, following a symlink to its existing target. (**Not in release 2026.12.16** applies to the Settings window.)

## Check your file

```sh
seyal --ctl config check
```

It prints the file path and `ok`, or one line per problem as `path:line: setting: message`, and exits 1 when there are problems. With no file it says so. `seyal --ctl config print --changed` omits settings whose source is the built-in default.

## Reset

- To remove a config override, delete or comment out its line. Reloading the same file resets an ordinary setting that was previously applied from it.
- To reset one preference, run `seyal --ctl settings.reset '{"key":"term.font_size"}'`, replacing `term.font_size` with the key you want. Remove its config-file entry too if you want the default to survive a reload.

**Before resetting all settings.** In release 2026.12.16, a shared CLI reset that includes `mcp.grant` turns off shared MCP access and can immediately stop work started under that grant. On the development branch, the same reset enables shared MCP access, including on upgraded installations that kept it off. (**Not in release 2026.12.16** applies to enabling access.) Use the single-key command above for an unrelated preference.

This command resets all shared settings to their registry defaults.

```sh
seyal --ctl settings.reset '{"all":true,"confirm":true}'
```

This command leaves your config file in place. To immediately reapply ordinary preferences from it, run:

```sh
seyal --ctl config reload
```

In the development Settings window, **Reset all…** under **General > Configuration file** becomes available when an editable setting other than a consent setting differs from its default. It previews the reset and skips consent settings such as `mcp.grant`. (**Not in release 2026.12.16**)

## Fonts, themes and your terminal config

In release 2026.12.16, `term.theme` defaults to `"auto"` and follows your terminal config or system appearance. On the development branch, the default is `"app"`, which uses the app theme for the current appearance. **Settings > Themes > Appearance** chooses **System**, **Light** or **Dark**. System follows the operating system. Light or Dark pins that side, including the native window appearance. Terminal colour overrides still follow later operating-system changes. `"terminal_config"` keeps the release's automatic behaviour, and legacy settings of `"auto"`, `"dark"` and `"light"` all follow the app theme. (**Not in release 2026.12.16**)

The default `term.font_family` of `"monospace"` can pick up the font from your terminal config. The command `seyal --ctl font.resolve` shows which font and size are in use and where each came from. Set `term.theme_file` to a color file, or pass its contents as `text`, a `name`, and `save:true` to `theme.import` to save a named theme in Seyal's app data.

## What is never in the file

The file holds preferences only. Your layout, sessions, saved themes, access tokens, redaction patterns, history and the settings Seyal keeps in its app data are stored separately in the state folder, and no action lets a program read or write those files directly.

Keep Mac Awake starts off whenever the service starts. A window reopened against the same service picks up the current hold. Turn it on from the Seyal menu on macOS or with `power.keep_awake` (**Not in release 2026.12.16**). The menu-bar icon is the setting `ui.status_item` (**Not in release 2026.12.16**).

## Who can change what

In release 2026.12.16, `settings.set` requires the `approve` scope for `mcp.grant`, `update.auto_check` and `update.release_source`. Reload applies valid values from the configuration file for those keys. The development branch also checks that scope for resets of consent settings, adds `timeline.*` to the protected keys, and holds file changes to those settings for approval. (**Not in release 2026.12.16**)

When the file asks for a different value, Seyal keeps the approved value and lists the change in `seyal --ctl config.issues`. Respond in the window or use `seyal --ctl request.list` and `request.answer` from a terminal outside Seyal. If you decline, Seyal remembers the rejected value and asks at most once every 10 minutes if it changes again. (**Not in release 2026.12.16**)

After an upgrade, Seyal adopts the consent values it had already stored. A value found only in the file can prompt when it differs from the effective approved value. For example, a file that sets `mcp.grant = false` matches an existing installation that kept the previous default and needs no prompt. (**Not in release 2026.12.16**)

Without a valid token, a program identified as running inside a pane gets read and input scope restricted to its own session and pane. A program identified inside a managed job gets read scope only. While panes or jobs are open, a program Seyal cannot identify is also limited to read scope. A valid token uses its own granted scopes and targets; an origin-restricted connection cannot use `approve`. To change settings yourself, use the Settings window, or run `seyal --ctl` in a terminal outside Seyal. Start Seyal from Finder, the Dock or a terminal outside Seyal: a window started from a pane is limited too. Tools an agent starts in a pane, such as an MCP server, must inherit the pane's environment. (Not in release 2026.12.16)

Key bindings in the file are checked too: a `[keys]` entry for an action that approves, administers, or changes settings or access is ignored and listed by `config check` and `config.issues` as not allowed in the config file. (Not in release 2026.12.16)

Not covered: Seyal runs as you, and so do your other programs. A program that deliberately detaches from its pane, another login or system job, malware running as you, and edits to Seyal's own state files are outside this protection. Treat an agent with shell access carefully and review changes to your config file. Details: [What Seyal protects](/configure/security/) and [Agents and configuration](/agents/configuration/).
