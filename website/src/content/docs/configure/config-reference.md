---
title: Settings reference
description: Find configuration keys and inspect the values your runtime uses.
---

## Inspect your settings

Run `seyal --ctl settings.list` to inspect runtime values and `seyal --ctl config print` to inspect the configuration. Add `--changed` to the latter command to focus on settings changed from defaults. The [example TOML](https://github.com/seyal-org/seyal/blob/v2026.12.16/docs/config.example.toml) lists the settings supported by the repository version.

## All settings

Every setting is listed once, grouped by the area the Settings window puts it in (the window itself is **Not in release 2026.12.16**). Defaults are what a fresh install uses. A row marked **Not in release 2026.12.16** is on the development branch only. Settings that start with `ui.` and the font, theme and cursor settings are saved to your config file by the window; every setting can also be written in the file. See [Customize Seyal](/configure/customize/) for how the pieces fit.

Text values go in quotes, numbers and `true` or `false` do not. `ui.workspace_colors` holds four hex colors separated by commas; a color for one named workspace goes in the separate `[workspace_colors]` table.

### Appearance

| Key | Default | Use |
| --- | --- | --- |
| `ui.appearance` | `"system"` | Follow the system, or always use light or dark chrome. The terminal palette is chosen separately. |
| `ui.light_palette` | `"light"` | Colours for the sidebar, tabs and pane headers in light appearance. |
| `ui.dark_palette` | `"graphite"` | Colours for the sidebar, tabs and pane headers in dark appearance. |
| `ui.accent` | `""` | Highlight colour for selection and focus. Empty uses the palette's own accent. |
| `ui.workspace_colors` | `"#3662e3,#439288,#ca3a31,#883ae1"` | Used on tab stripes, focus outlines and the sidebar only. Status colours never use these. |
| `ui.status_working` | `"#3662e3"` | Colour for verified agent activity. |
| `ui.status_waiting` | `"#cc7c2e"` | Colour for an agent waiting for input or approval. |
| `ui.status_running` | `"#4ca154"` | Colour for a running command or a successful finish. |
| `ui.status_failed` | `"#ca3a31"` | Colour for a verified failure. |
| `ui.status_idle` | `"#97a2b6"` | Colour for a verified idle agent. |
| `ui.text_size` | `12` | Size of sidebar, tabs and dialogs. Does not change terminal text. |
| `term.font_family` | `"monospace"` | The font used inside every pane. Needs a monospaced font. |
| `term.font_size` | `14` | Size of terminal text. |
| `ui.pane_header` | `"minimal"` | How much each pane header shows. |
| `term.animations` | `true` | Animate panes and popovers. |
| `term.reduced_motion` | `false` | Turn animations off. Seyal also follows the system setting. |

### Terminal

| Key | Default | Use |
| --- | --- | --- |
| `term.theme` | `"auto"` | Which colours the terminal uses, independent of the window appearance. |
| `term.font_style` | `"normal"` | Normal or italic terminal text. |
| `term.font_ligatures` | `false` | Join characters such as -> into one symbol when the font supports it. |
| `term.line_height` | `100` | Row height as a percentage of the font's own. |
| `term.cursor_style` | `"block"` | Shape of the text cursor. |
| `term.cursor_blink` | `true` | Blink the text cursor. |
| `term.copy_on_release` | `false` | Copy the selection to the clipboard as soon as you release the pointer. |
| `term.paste_warning` | `"unsafe"` | Ask before pasting several lines or control characters. |
| `terminal.click_to_move_cursor` | `true` | A plain click on the shell's command line moves the text cursor there. |
| `terminal.shell_integration` | `true` | Let zsh, bash and fish report prompts and command results. Needed for command status. |
| `terminal.image_paste` | `"auto"` | How an image on the clipboard is pasted into a pane. |
| `shell.program` | `""` | Program to start in new panes. Empty uses your login shell. |

### Workspaces & tabs

| Key | Default | Use |
| --- | --- | --- |
| `ui.sidebar` | `"expanded"` | Show the workspace sidebar in full, as icons, or hide it. |
| `ui.sidebar_mode` | `"panes"` | What the sidebar lists under each workspace. |
| `ui.sidebar_width` | `32` | Width of the expanded sidebar. |
| `ui.sidebar_padding` | `7` | Space at the sides of the sidebar rows. |
| `ui.sidebar_spacing` | `7` | Space between sidebar rows. |
| `ui.right_panel` | `"auto"` | Changed files and diff, or the folder, for the focused pane. Auto shows it while the pane has an agent or its repository has changes. |
| `ui.show_pane_header` | `true` | Show each pane's header and its controls. |
| `ui.show_pane_cwd` | `true` | Show the working directory in pane details. |
| `ui.show_process` | `true` | Show the name of the program running in a pane. |
| `ui.show_process_icon` | `false` | Show an icon beside the program name. |
| `ui.show_pane_status` | `true` | Show verified agent status in pane headers. |
| `ui.pane_padding` | `10` | Space between a pane's edge and its text. |
| `ui.pane_gap` | `2` | Space between split panes. |
| `ui.border_width` | `1` | Thickness of pane and sidebar borders. |
| `ui.corner_radius` | `5` | Roundness of selections and controls. |
| `ui.pane_radius` | `0` | Roundness of pane corners. |
| `ui.window_inset` | `5` | Margin around the panes so rounded window corners do not clip them. 0 turns it off. (Not in release 2026.12.16) |
| `mux.last_tab_behavior` | `"keep_empty"` | Keep an empty workspace, or end its session. |
| `mux.undo_close_secs` | `10` | How long a closed pane's session is kept so you can reopen it. |
| `mux.zoom_focus` | `"unzoom"` | What focusing another pane does while one is zoomed. |
| `mux.cwd_inherit` | `"source"` | Where a new split or tab starts: your shell's default, or the folder of the pane it came from. |
| `layout.autobalance` | `true` | Share space equally after a split, close or move. |
| `confirm.pane` | `true` | Ask before closing a pane that is running a program. An idle pane closes at once and can be reopened for a while. |
| `confirm.tab` | `true` | Ask before closing an idle tab. |
| `confirm.workspace` | `true` | Ask before closing an idle workspace. |
| `quit.behavior` | `"ask"` | What closing the window or quitting does while programs or agents are running. Ask lists them first. Stop everything still asks while an agent is working or needs you. (Not in release 2026.12.16) |
| `ui.swipe` | `"sidebar"` | What a horizontal swipe does. |
| `ui.pinch_zoom` | `false` | Pinch gestures change the terminal font size. |
| `term.focus_follows_pointer` | `false` | Focus the pane under the pointer when it moves. |

### Agents & attention

| Key | Default | Use |
| --- | --- | --- |
| `ui.pane_signals` | `"quiet"` | How a pane shows that an agent needs you or failed. Classic: header status only. Quiet: also marks the pane. Full: adds a ring and motion while the window is focused. (Not in release 2026.12.16) |
| `agents.autodetect` | `true` | Notice agents you start in a pane by the program's name. |
| `agents.auto_tab_cap` | `4` | New agents split the pane until the tab holds this many, then open a tab. 0 never opens one for that reason. |
| `agents.auto_scheme` | `"longest_side"` | Split the longer side of the focused pane, or follow the tab's own scheme. |
| `agents.spawn_max_children` | `4` | Most panes a tool inside a pane may start below it. More needs your approval. |
| `agents.spawn_max_depth` | `2` | Deepest spawn tree a tool may create. Deeper needs your approval. |
| `agent.human_grace_secs` | `3` | Automation waits this long after you last typed. |
| `integrations.auto_register` | `true` | On start, register Seyal's tool server with the agent command-line tools you have installed. |
| `integrations.auto_register_status` | `"Not run"` | What the latest automatic registration with the agent command-line tools reported. A record, not a preference. Seyal writes it; you cannot set it. |

### Notifications

| Key | Default | Use |
| --- | --- | --- |
| `notify.channel` | `"in_app"` | For agents that finished or need you. |
| `notify.position` | `"top_right"` | Corner where in-app alerts appear. |
| `notify.delay_ms` | `0` | Wait before showing an alert. It is dropped if you saw the pane meanwhile. |
| `notify.sound_done` | `"chime"` | Sound name. Empty is silent. |
| `notify.sound_request` | `"ping"` | Sound name. Empty is silent. |
| `notify.subagents` | `"suppress"` | Whether sub-agents raise their own alerts. |
| `term.bell` | `"visual"` | How a bell from a program is announced. |

### Privacy & recording

| Key | Default | Use |
| --- | --- | --- |
| `timeline.snapshots` | `false` | Keep masked pictures of pane screens in memory so you and agents can look back. They are never written to disk and are gone after a restart. Only you can change it: a program needs your approval. (Not in release 2026.12.16) |
| `timeline.states` | `true` | Remember each pane's working, needs you, failed, done and idle changes. No screen content. Only you can change it: a program needs your approval. (Not in release 2026.12.16) |
| `timeline.scope` | `"agents"` | Record panes that have an agent, or every pane. Only you can change it: a program needs your approval. (Not in release 2026.12.16) |
| `timeline.max_age_mins` | `60` | Older state changes and screens are deleted automatically. Only you can change it: a program needs your approval. (Not in release 2026.12.16) |
| `update.last_check_status` | `""` | Date of the latest automatic update check. A record, not a preference. Seyal writes it; you cannot set it. |
| `update.auto_check` | `false` | Once a day, ask the release address whether a newer Seyal exists. It sends nothing else. Only you can change it: a program needs your approval. |
| `mcp.grant` | `false` | Allow the tool server to offer agents Seyal's actions. Off, agents cannot drive Seyal. Only you can change it: a program needs your approval. |
| `clipboard.remote_write` | `false` | Allow clipboard writes that come from a remote host. |

### Keyboard

| Key | Default | Use |
| --- | --- | --- |
| `keys.prefix` | `"ctrl+b"` | Chord that starts a key sequence. Separate several with commas. |
| `keys.sequence_timeout_ms` | `900` | How long a started sequence waits for its next key. |
| `keys.repeat_ms` | `600` | How long a repeatable binding stays armed after it ran. 0 never repeats. |
| `palette.keep_advanced` | `false` | Keep advanced commands in the command palette when you open it again. (Not in release 2026.12.16) |

### Advanced

| Key | Default | Use |
| --- | --- | --- |
| `activity.ignore` | `""` | Program names (comma-separated or JSON array) the sidebar's background list leaves out, e.g. helper processes an agent starts. |
| `activity.max_items` | `100` | Most agents and most background items activity.state reports. |
| `activity.show_args` | `false` | Show a background process's full command line (credentials masked) instead of only its program name. |
| `agent.hook_post_tool` | `false` | Install an agent hook that runs after every tool call, so an answered approval ends at once (one process per tool call; any finished tool ends a pending approval; reinstall hooks after changing it) (Not in release 2026.12.16) |
| `agent.report_ttl_secs` | `120` | How long a reported agent state overrides observation. |
| `agent.wait_max_secs` | `900` | The longest a reported approval or question keeps an agent blocked when no hook reports it answered. (Not in release 2026.12.16) |
| `agents.detect_interval_ms` | `1000` | How often the supervisor checks for auto-detectable agents; 0 disables detection. |
| `agents.wrappers` | `""` | Wrapper process names (comma-separated or JSON array) to merge with manifest defaults for automatic agent detection. |
| `browser.allowed_schemes` | `"http,https,about,data"` | URL schemes the agent browser may load (comma separated); add file to allow local files. |
| `browser.executable` | `""` | Browser the agent browser runs: a program name on PATH or a full path to any Chromium-family browser. Empty finds one. |
| `browser.extra_args` | `""` | Extra command-line flags for the agent browser (space separated), e.g. a proxy or window size. |
| `browser.headed` | `false` | Open agent browsers as visible windows by default (browser.open headed:true does it for one) |
| `browser.max_instances` | `4` | Most agent browsers open at once. |
| `core.restore` | `"on"` | Recreate the saved layout with new shells when the daemon starts. |
| `jobs.retention_secs` | `3600` | How long a finished job and its log are kept (a job may override) |
| `mcp.profile` | `"curated"` | Tools the MCP server offers agents: a short curated set, or every action. |
| `mcp.tools_allow` | `""` | Extra action names (comma separated) to expose as MCP tools in the curated profile. |
| `mcp.tools_deny` | `""` | MCP tool names (comma separated) to hide from agents. |
| `mux.column_presets` | `"0.33,0.5,0.66,1.0"` | Widths (0.2 to 1.0 of the tab, comma separated) that layout.columns.cycle steps through. |
| `mux.drop_preview_delay_ms` | `150` | How long a dragged pane hovers over a target before its drop preview shows. |
| `mux.minimum_pane_cells` | `8` | Minimum width and height for pane resize operations. |
| `remote.stale_secs` | `60` | A remote host not heard from for this long is reported stale. |
| `term.bell_min_interval_ms` | `1000` | Minimum gap between bell announcements per session. |
| `term.font_fallback` | `""` | Additional font family preference. |
| `term.font_fallbacks` | `"JetBrains Mono,SF Mono,Menlo"` | Comma-separated font family fallback chain when primary font is unavailable. |
| `term.scrollback_bytes` | `10000000` | Scrollback limit per pane in bytes. |
| `term.theme_dark` | `"dark"` | Theme (built-in or saved name) for a dark appearance in auto mode. |
| `term.theme_file` | `""` | Path to a terminal colour theme in any format accepted by theme.import. |
| `term.theme_light` | `"light"` | Theme (built-in or saved name) for a light appearance in auto mode. |
| `term.theme_mode` | `"fixed"` | Fixed uses term.theme; auto follows the appearance a client reports. |
| `term.title_template` | `"{title}"` | Pane title text with {title}, {cwd}, {cwd_base}, {session}, {workspace}, {tab} and {host}. |
| `timeline.pane_bytes` | `4194304` | Most memory one pane's timeline may use in bytes, counting the last screen it holds (estimated) and its state segments; the oldest snapshots go first. Only you can change it: a program needs your approval. (Not in release 2026.12.16) |
| `timeline.snapshot_interval_secs` | `10` | Fewest seconds between two interval snapshots of one pane. Only you can change it: a program needs your approval. (Not in release 2026.12.16) |
| `timeline.total_bytes` | `33554432` | Most memory all timelines together may use in bytes, counted the same way; the oldest snapshots go first, then held screens, then old segments (each pane keeps one) Only you can change it: a program needs your approval. (Not in release 2026.12.16) |
| `ui.sidebar_row` | `"{name}  {state}"` | Sidebar row text with {name}, {state}, {tabs}, {kind} and {host}. |
| `ui.toasts` | `"important"` | Pop-up notices: important shows only errors and questions that need a person, all also shows short confirmations, off shows none and keeps everything in the notification centre with a count. (Not in release 2026.12.16) |
| `update.release_source` | `""` | Https address of the latest-release document the update check reads. Empty uses the project's GitHub releases. Only you can change it: a program needs your approval. |

## Change keyboard actions

Use the `[keys]` TOML section for keyboard mappings. Enter `"none"` to disable a configurable default. Some fixed window shortcuts have their own handling. Check the effective mapping with **Cmd+?**. Actions that change settings, approvals or access cannot be bound to a key; such a line is reported by `seyalctl config check` as not allowed and ignored.

See [configuration](/configure/configuration/) for editing, validation, reload, and precedence.
