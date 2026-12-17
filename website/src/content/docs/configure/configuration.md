---
title: "Configuration"
description: "Change Seyal’s appearance, edit its TOML file, and carry settings between machines."
---

Seyal reads `~/.config/seyal/config.toml` by default. Set `SEYAL_CONFIG` to use another file. Check the active path, initialize a file, and validate your settings with these commands.

```sh
seyal --ctl config path
seyal --ctl config init
seyal --ctl config check
```

Initialization preserves an existing file. The running service checks for changes. You can also choose **Reload configuration** in the action palette. A TOML syntax error keeps the last good configuration active. Run `config check` for the affected field or line. A few settings only you can change, such as the timeline settings, are held for your approval when the file changes them: see [What Seyal protects](/configure/security/).

## Change the theme

Press **Cmd+Shift+P** on macOS or **Ctrl+Shift+P** on Linux and type the command you want. The settings gear opens the same preferences.

| To change | Search the palette for |
| --- | --- |
| App appearance | **Appearance: System**, **Appearance: Light**, or **Appearance: Dark** |
| App palette | **Palette: Light**, **Palette: Sand**, **Palette: Graphite**, or **Palette: Aurora** |
| Terminal colors | **Terminal Theme: Follow System and Config**, **Terminal Theme: Light**, **Terminal Theme: Dark**, or **Terminal Theme: Shell Defaults** |

The app palette colors the sidebar, tabs, and pane headers. Light and Sand are available in light appearance. Graphite and Aurora are available in dark appearance. The terminal theme controls the colors used inside the terminal, independently of the app palette.

## Back up and share preferences

Palette preferences, sidebar width, and workspace colors save to the active TOML file, including when the path is a symlink. Keep that file in your dotfiles repository or copy the sections you want to share. For a GNU Stow package named `seyal`, store the file as `seyal/.config/seyal/config.toml` within the dotfiles repository and run this command from its root.

```sh
stow --target="$HOME" seyal
```

The example below sets a dark app with the Aurora palette, workspaces-only navigation, and a separate terminal theme. Its named color applies to each workspace called **Infrastructure**.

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
theme = "auto"

[keys]
split_right = "cmd+d"

[workspace_colors]
Infrastructure = "#439288"
```

Add the keys to any existing tables with those names. To share the same automatic swatches, include `ui.workspace_colors`. The active values can come from the built-in defaults, the file, or a runtime setting. Run `seyal --ctl settings.list` to see the values in use, and press **Cmd+?** to inspect effective shortcuts and conflicts.

See the [settings reference](/configure/config-reference/) for keys, [workspace navigation](/terminal/layout/#switch-the-sidebar-view) for layout controls, and [agent integrations](/agents/integrations/) for agent setup.
