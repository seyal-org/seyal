---
title: Customize Seyal
description: What you can change in the Settings window, what only the config file can do, and how to check, reload and reset it.
---

Seyal has two ways to change how it looks and behaves. The **Settings window** has the options most people want, with search, plain labels and an undo. The **config file** is a single text file that can change everything, including things the window cannot. Both change the same settings, so you can mix them.

Rows and steps marked **Not in release 2026.12.16** are on the development branch only.

## The Settings window (Not in release 2026.12.16)

Choose **Seyal > Settings…** in the app menu, or open the palette (**Cmd+Shift+P** on macOS, **Ctrl+Shift+P** on Linux) and choose **Settings…**. Changes apply at once. Under each setting the window says where it is saved:

| The window says | Meaning |
| --- | --- |
| Saved to your config file | The setting is written into your config file, so it follows the file if you back it up. This is true of looks, fonts, themes and the cursor. |
| Saved in Seyal's app data, not your config file | The setting is kept by Seyal and is not in your file. You can still put it in the file yourself. |
| This session only | The window could not write the file this time. |

The window groups settings as Appearance, Terminal, Workspaces & tabs, Agents & attention, Notifications, Privacy & recording, Keyboard and Advanced. The [settings reference](/configure/config-reference/) lists every setting, its default and what it does.

## What only the config file can do

The window cannot do these. Each is a table in the file.

| Area | In the file | What it does |
| --- | --- | --- |
| Keys | `[keys]` | Bind a shortcut to any action, switch a default off with `"none"`, or set key sequences such as `"ctrl+b d"`. Use **Cmd+?** to check the result. |
| Command palette | `[actions."pane.split"]` | Rename a command, hide or show it, add search words, and set how its form asks for details. |
| Workspace colors | `[workspace_colors]` | Give a workspace a color by its exact name. Right-click a workspace and choose **Change Color…** to write it for you. |
| Appearance, fonts, themes | `[ui]`, `[term]` | Everything in the window, plus exact values such as `ui.status_working` colors, `term.theme_file` and the font fallback list. |
| Agents and the agent browser | `[agents]`, `[agent]`, `[browser]`, `[mcp]` | How agents are found, how many panes a tool may open, which browser and URL schemes agents may use, which tools the MCP server offers. |
| Notifications | `[notify]` | Where alerts show, their sound and position, and whether sub-agents raise their own. |
| Privacy and recording | `[timeline]`, `[update]`, `[clipboard]` | What Seyal remembers about panes (in memory only), whether it checks for updates, and clipboard writes from remote hosts. |
| Terminal behavior | `[terminal]`, `[term]`, `[shell]` | Shell integration, paste handling, scrollback, bell, the shell program. |
| Workspaces and layout | `[mux]`, `[layout]`, `[confirm]`, `[quit]` | Confirmation questions, undo time, zoom and split behavior, quitting. |
| Limits | `[term]`, `[timeline]`, `[mux]`, `[activity]`, `[browser]`, `[agents]` | Memory and counts. See the next section. |

Each table name is also the first part of the setting names in the [settings reference](/configure/config-reference/): `confirm.pane` is `pane` in the `[confirm]` table.

## Limits are set in the file

Limits on memory and counts are meant to be set once and forgotten, so they belong in the file rather than in the window. Each has a safe default; change one only when you have a reason. Sizes are in bytes (10 MB is `10000000`), times in seconds or milliseconds as the name says.

| Setting | What it limits | At the limit | Default |
| --- | --- | --- | --- |
| `term.scrollback_bytes` | Earlier output each pane keeps for scrolling back | The oldest lines are dropped | 10 MB |
| `timeline.pane_bytes` | Memory for one pane's saved history (**Not in release 2026.12.16**) | That pane's oldest saved screens go first | 4 MB |
| `timeline.total_bytes` | Memory for saved history across all panes (**Not in release 2026.12.16**) | The oldest screens go first, then older state changes; each pane keeps its latest | 32 MB |
| `timeline.snapshot_interval_secs` | Shortest time between two saved screens of one pane (**Not in release 2026.12.16**) | A changing screen is saved at most this often | 10 seconds |
| `activity.max_items` | Agents and background programs listed at once | Seyal reports no more than this | 100 |
| `browser.max_instances` | Agent browsers open together | A new one is refused until one closes | 4 |
| `agents.spawn_max_children` | Panes a tool inside a pane may start below it | More needs your approval | 4 |
| `agents.spawn_max_depth` | How deep a tool inside a pane may nest what it starts | Deeper needs your approval | 2 |
| `mux.minimum_pane_cells` | Smallest width and height a resize may give a pane | A resize does not go below it | 8 cells |

The `timeline.` limits also need your own decision: see [Agents and configuration](/agents/configuration/).

## Why the file is TOML

The config file is data, not a program. A person or an agent can read it, check it and change it without running anything, so nothing in it can surprise you when it loads. Every entry is a typed setting with a range or a list of choices, so Seyal can say exactly which line is wrong and keep the rest. A few settings need your consent, and a data file can carry that rule where a script could not. One format serves people and agents alike. Behavior that needs logic is meant to live in declarative manifests and hooks, not in this file.

## Where the file is

The file is `~/.config/seyal/config.toml`. If `XDG_CONFIG_HOME` is set, it is under that folder instead, and `SEYAL_CONFIG` (an absolute path) overrides both. Ask Seyal where it is:

```sh
seyal --ctl config path
```

There is no command that opens the file in an editor. Open the path it prints in your own editor. To create a starter file that lists every setting commented out at its default, run `seyal --ctl config init`. It never overwrites an existing file. If the file is a symlink into your dotfiles, Seyal edits the real file and keeps the link.

Keep the file under 64 KiB. Start it with `version = 1`.

## How changes apply

Nothing needs a restart. Seyal checks the file every couple of seconds and applies it when it changes. To apply it at once, run the **Reload Configuration File** command in the palette (**Not in release 2026.12.16**; the action `config.reload` is in the release), or:

```sh
seyal --ctl config reload
```

A mistake never stops Seyal. A wrong value or unknown name is reported with its line, and that one setting keeps its default while the rest apply. A syntax error applies nothing and the last good settings stay active.

Order of precedence, lowest first: built-in default, the file, then a change made while Seyal runs (the Settings window or `settings.set`). A change made while running stays until the file changes again. When it does, every setting the file lists is applied again, so remove a setting from the file if you want to keep changing it in the window.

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

`term.theme = "auto"` (the default) follows the theme in your existing Ghostty config when you have one, and otherwise the system light or dark appearance. `term.font_family` set to `"monospace"` does the same for fonts. The command `seyal --ctl font.resolve` shows which font and size are in use and where each came from. Set `term.theme_file` to a color file, or run `seyal --ctl theme.import` to turn one into a named theme (saved themes live in Seyal's app data, not the file).

## What is never in the file

The file holds preferences only. Your layout, sessions, saved themes, access tokens, redaction patterns, history and the settings Seyal keeps in its app data are stored separately in the state folder, and no action lets a program read or write those files directly. A few settings are a person's choice and can never be turned on by an agent: `mcp.grant`, `update.auto_check`, `update.release_source` and the `timeline.` settings (**Not in release 2026.12.16**). See [Agents and configuration](/agents/configuration/).
