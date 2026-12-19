---
title: "Configuration"
description: "Change Seyal’s appearance, edit its TOML file, and carry settings between machines."
---

New to configuration? Start with [Customize Seyal](/configure/customize/). Seyal reads `~/.config/seyal/config.toml` by default. Set `SEYAL_CONFIG` to use another file. Check the active path, initialize a file, and validate your settings with these commands.

```sh
seyal --ctl config path
seyal --ctl config init
seyal --ctl config check
```

Initialization preserves an existing file. The running service checks for changes. You can also choose **Reload configuration** in the action palette. A TOML syntax error keeps the last good configuration active. Run `config check` for the affected field or line. A few settings only you can change, such as the timeline settings, are held for your approval when the file changes them: see [What Seyal protects](/configure/security/).

## Change the theme

Press **Cmd+Shift+P** on macOS or **Ctrl+Shift+P** on Linux and type the command you want. On macOS, **Seyal > Settings…** in the menu bar opens the same preferences; the palette entry **Settings…** does so on every platform.

| To change | Search the palette for |
| --- | --- |
| App appearance | **Appearance: System**, **Appearance: Light**, or **Appearance: Dark** |
| Theme | **Palette: Light**, **Palette: Sand**, **Palette: Graphite**, or **Palette: Aurora** |
| Terminal colors back on the theme | **Terminal Colours: Match the App Theme** |

One theme colors the whole app: the sidebar, tabs, pane cards and the colors inside the terminal. Light (Porcelain) and Sand are the themes for light appearance; Graphite and Aurora are the themes for dark appearance. To keep different terminal colors on purpose, set `term.theme` in the config file (see the [settings reference](/configure/config-reference/)); Settings › Themes then says so and offers **Use theme colours**.

## Keep your Mac awake

(Not in release 2026.12.16.) Choose **Keep Mac Awake** in the action palette to stop the Mac from sleeping when idle while long jobs and agents run. It only holds while Seyal's service runs and is off every time Seyal starts. It uses the battery like any awake Mac, so turn it off on battery when you do not need it. The display can still sleep, and closing the lid still sleeps a laptop. It works on macOS only; elsewhere the command reports that it is not supported.

```sh
seyal --ctl power.keep_awake '{"on":true}'
seyal --ctl power.status
```

`on` is required (`true` or `false`). An agent connected through MCP cannot turn it on: the call is refused. You turn it on yourself, from the menu, the palette or the command line.

## Back up and share preferences

Palette preferences, sidebar width, and workspace colors save to the active TOML file, including when the path is a symlink. Keep that file in your dotfiles repository or copy the sections you want to share. For a GNU Stow package named `seyal`, store the file as `seyal/.config/seyal/config.toml` within the dotfiles repository and run this command from its root.

```sh
stow --target="$HOME" seyal
```

The example below sets a dark app with the Aurora palette, a sidebar that lists every workspace with its tabs, and a separate terminal theme. Its named color applies to each workspace called **Infrastructure**.

```toml
version = 1

[ui]
appearance = "dark"
dark_palette = "aurora"
sidebar_mode = "workspaces"
pane_header = "minimal"
pane_gap = 2

[term]
font_size = 15

[keys]
split_right = "cmd+d"

[workspace_colors]
Infrastructure = "#439288"
```

Add the keys to any existing tables with those names. To share the same automatic swatches, include `ui.workspace_colors`. The active values can come from the built-in defaults, the file, or a runtime setting. Run `seyal --ctl settings.list` to see the values in use, and press **Cmd+?** to inspect effective shortcuts and conflicts.

See the [settings reference](/configure/config-reference/) for keys, [workspace navigation](/terminal/layout/#switch-the-sidebar-view) for layout controls, and [agent integrations](/agents/integrations/) for agent setup.
