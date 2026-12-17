---
title: Settings reference
description: Find configuration keys and inspect the values your runtime uses.
---

## Inspect your settings

Run `seyal --ctl settings.list` to inspect runtime values and `seyal --ctl config print` to inspect the configuration. Add `--changed` to the latter command to focus on settings changed from defaults. The [example TOML](https://github.com/seyal-org/seyal/blob/v2026.12.16/docs/config.example.toml) lists the settings supported by the repository version.

Rows marked **Not in release 2026.12.16** are not in the release. They are on the development branch.

| Area | Key | Use |
| --- | --- | --- |
| Text | `term.font_size` | Set the terminal's font size. |
| Terminal theme | `term.theme` | Choose `auto`, `dark`, `light`, or `shell`. Default is `auto`. |
| App appearance | `ui.appearance` | Choose `system`, `light`, or `dark`. Default is `system`. |
| App palettes | `ui.light_palette`, `ui.dark_palette` | Choose `light` or `sand` for light appearance and `graphite` or `aurora` for dark appearance. |
| Sidebar view | `ui.sidebar_mode` | Choose `workspaces`, `tabs`, or `panes`. Each level includes its parent rows. Default is `panes`. |
| Sidebar size | `ui.sidebar_width`, `ui.sidebar_padding`, `ui.sidebar_spacing` | Expanded width in cells, horizontal padding, and vertical row gap. Padding and gap use logical points. |
| Workspace colors | `ui.workspace_colors`, `[workspace_colors]` | Set four comma-separated hex colors for the default swatches. Assign a custom hex color under its exact workspace name in the separate table. |
| Pane header | `ui.pane_header`, `ui.show_pane_header` | Choose `minimal` for one line, `compact` for two lines, or `detailed` for three lines. To hide the headers, set visibility to `false`. |
| Pane details | `ui.show_pane_cwd`, `ui.show_process`, `ui.show_process_icon`, `ui.show_pane_status` | Toggle the working directory, process name, process icon, and verified status. |
| Pane signals (Not in release 2026.12.16) | `ui.pane_signals` | `quiet` (default) marks a pane that needs you or failed with a coloured edge and a header tint; `full` adds a ring and GPU-driven motion while the window is visible and focused (off with reduced motion); `classic` shows only the header status. |
| Command palette (Not in release 2026.12.16) | `palette.keep_advanced` | Keep advanced commands visible when you open the command palette again. Default is `false`; "Show advanced" (Tab) is otherwise off each time. |
| Menu-bar icon (Not in release 2026.12.16) | `ui.status_item` | `true` (default) shows the Seyal icon in the macOS menu bar with the agents that need you; `false` removes it. See [Menu bar](/terminal/menu-bar/). |
| Notices (Not in release 2026.12.16) | `ui.toasts` | `important` (default) pops up only errors and questions that need a person; `all` also shows short confirmations that fade away; `off` shows no pop-ups and no sound, and keeps everything in the notification centre with a count. It also silences system notifications. Approvals and questions are never lost: with `off` they do not open by themselves, and you press **Cmd+Shift+A** or open the notification centre from the needs-you mark. |
| Resource limits, config file only (Not in release 2026.12.16) | `term.scrollback_bytes`, `timeline.pane_bytes`, `timeline.total_bytes`, `timeline.snapshot_interval_secs`, `mux.minimum_pane_cells`, `activity.max_items`, `browser.max_instances`, `agents.detect_interval_ms`, `agent.report_ttl_secs`, `agent.wait_max_secs`, `jobs.retention_secs`, `remote.stale_secs`, `term.bell_min_interval_ms` | Size, count and timing limits. Config file only: the settings window does not list them. `settings.get` and `settings.set` still read and change them. |
| Pane spacing | `ui.pane_gap`, `ui.pane_padding` | Set the gap between panes and the padding around terminal text in logical points. |
| Panels | `ui.right_panel` | Pick `auto`, `hidden`, `changes`, or `files`. |
| File browsing | `files.roots` | Control which directories the file panel may browse. |
| Browser | `browser.executable` | Set the Chromium-family browser path or executable name. |
| MCP | `mcp.grant` | Enable the shared local MCP profile. Review [MCP permissions](/reference/mcp/) first. |

## Change keyboard actions

Use the `[keys]` TOML section for keyboard mappings. Enter `"none"` to disable a configurable default. Some fixed window shortcuts have their own handling. Check the effective mapping with **Cmd+?**. Actions that change settings, approvals or access cannot be bound to a key; such a line is reported by `seyalctl config check` as not allowed and ignored.

See [configuration](/configure/configuration/) for editing, validation, reload, and precedence.
