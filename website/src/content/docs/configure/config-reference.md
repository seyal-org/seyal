---
title: Settings reference
description: Find configuration keys and inspect the values your runtime uses.
---

## Inspect your settings

Run `seyal --ctl settings.list` to inspect runtime values and `seyal --ctl config print` to inspect the configuration. Add `--changed` to the latter command to focus on settings changed from defaults. The [example TOML](https://github.com/seyal-org/seyal/blob/main/docs/config.example.toml) lists the settings supported by the repository version.

| Area | Key | Use |
| --- | --- | --- |
| Text | `term.font_size` | Set the terminal's font size. |
| Theme | `term.theme` | Choose `auto`, `dark`, `light`, or `shell`. |
| Panels | `ui.right_panel` | Pick `auto`, `hidden`, `changes`, or `files`. |
| File browsing | `files.roots` | Control which directories the file panel may browse. |
| Browser | `browser.executable` | Set the Chromium-family browser path or executable name. |
| MCP | `mcp.grant` | Enable the shared local MCP profile. Review [MCP permissions](/reference/mcp/) first. |

## Change keyboard actions

Use the `[keys]` TOML section for keyboard mappings. Enter `"none"` to disable a configurable default. Some fixed window shortcuts have their own handling. Check the effective mapping with **Cmd+?**.

See [configuration](/configure/configuration/) for editing, validation, reload, and precedence.
