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

Initialization preserves an existing file. The running service checks for changes. To apply them immediately in release 2026.12.16, choose `config.reload` in the palette, leave the optional path blank, and press **Enter** to reload the active file. The development label is **Reload Configuration File** (**Not in release 2026.12.16**).

Run `config check` for the affected field or line. A TOML syntax error keeps the last good configuration active. A bad value can reset a previously applied setting on reload. Changes to consent settings in the file, including a reset, need approval (**Not in release 2026.12.16**). See [validation and reload](/configure/customize/#how-changes-apply).

## Change the theme

Press **Cmd+Shift+P** on macOS or **Ctrl+Shift+P** on Linux and type the command you want. On macOS, **Seyal > Settings…** in the menu bar opens the Settings sheet. The palette entry **Settings…** opens it on every platform. (**Not in release 2026.12.16**)

| To change | Search the palette for |
| --- | --- |
| App appearance | **Settings > Themes > Appearance** (**Not in release 2026.12.16**), or **Appearance: System**, **Appearance: Light**, or **Appearance: Dark** |
| Theme | **Palette: Light**, **Palette: Sand**, **Palette: Graphite**, or **Palette: Aurora** |
| Terminal colors in release 2026.12.16 | **Terminal Theme: Follow System and Config**, **Terminal Theme: Light**, **Terminal Theme: Dark**, or **Terminal Theme: Shell Defaults** |
| Terminal colors back to the app theme | **Terminal Colours: Match the App Theme** (**Not in release 2026.12.16**) |

Light and Sand are the themes for light appearance. Graphite and Aurora are the themes for dark appearance. In release 2026.12.16, terminal colors default to your terminal config or system appearance.

**Not in release 2026.12.16.** The default terminal palette follows the app theme, and the Themes page calls the light theme **Porcelain**. **Settings > Themes > Appearance** chooses **System**, **Light** or **Dark**. System follows the operating system. Light or Dark pins that side, including the native window appearance. Terminal colour overrides still follow later operating-system changes. Set `term.theme` to use a different terminal palette. **Settings > Themes** offers **Use theme colours** while an override is active. See the [settings reference](/configure/config-reference/).

## Keep your Mac awake

(Not in release 2026.12.16.) On macOS, choose **Keep Mac Awake** in the action palette, turn on the switch, and submit to prevent idle sleep while the service runs. It starts off whenever the service starts. Reopening the window against the same service keeps the current hold. It uses the battery like any awake Mac, so turn it off on battery when you do not need it. The display can still sleep, and closing the lid still sleeps a laptop. On other platforms the CLI reports that the hold is unsupported.

| Command | Availability |
| --- | --- |
| `seyal --ctl power.keep_awake '{"on":true}'` | **Not in release 2026.12.16** |
| `seyal --ctl power.status` | **Not in release 2026.12.16** |

`on` is required (`true` or `false`). An agent connected through MCP cannot turn it on: the call is refused. You turn it on yourself, from the menu, the palette or the command line.

## Back up and share preferences

Palette preferences, sidebar width, and workspace colors save to the active TOML file, including when the path is a symlink. Keep that file in your dotfiles repository or copy the sections you want to share. For a GNU Stow package named `seyal`, store the file as `seyal/.config/seyal/config.toml` within the dotfiles repository and run this command from its root.

```sh
stow --target="$HOME" seyal
```

The example below sets a dark app with the Aurora palette, a larger terminal font, and a color for each workspace named **Infrastructure**. With `sidebar_mode = "workspaces"`, release 2026.12.16 lists workspaces only. The development branch nests their tabs underneath (**Not in release 2026.12.16**).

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

Add the keys to any existing tables with those names. To share the same automatic swatches, include `ui.workspace_colors`. Run `seyal --ctl settings.list` to see the values in use, and press **Cmd+?** to inspect effective shortcuts.

See the [settings reference](/configure/config-reference/) for keys, [workspace navigation](/terminal/layout/#switch-the-sidebar-view) for layout controls, and [agent integrations](/agents/integrations/) for agent setup.
