---
title: Settings reference
description: Find configuration keys and inspect the values your runtime uses.
---

## Inspect your settings

Run `seyal --ctl settings.list` to see each setting’s current value, type, description and default. The development response also includes allowed values (`allowed`) and a TOML example (`example`). (**Not in release 2026.12.16**)

Run `seyal --ctl config print` to inspect the configuration. Add `--changed` to omit settings whose source is the built-in default. The [example TOML](https://github.com/seyal-org/seyal/blob/v2026.12.16/docs/config.example.toml) lists the settings supported in release 2026.12.16.

## All settings

Every registry setting is listed once, grouped by topic (the window itself is **Not in release 2026.12.16**). Defaults refer to a fresh installation of the development branch. The marker **Not in release 2026.12.16** identifies newer settings, values or behavior. The window saves every `ui.*` setting and these `term.*` settings to your config file: `font_family`, `font_size`, `font_style`, `font_fallback`, `font_fallbacks`, `font_ligatures`, `line_height`, `theme`, `theme_file`, `theme_mode`, `theme_light`, `theme_dark`, `cursor_style`, `cursor_blink`, `copy_on_release`, `reduced_motion`, `animations`, `focus_follows_pointer` and `bell`. The others are kept in Seyal's app data. Every setting can also be written in the file by hand. See [Customize Seyal](/configure/customize/) for how the pieces fit.

Text values go in quotes, numbers and `true` or `false` do not. `ui.workspace_colors` holds four hex colors separated by commas; a color for one named workspace goes in the separate `[workspace_colors]` table.

### Appearance

| Key | Default | Use |
| --- | --- | --- |
| `ui.appearance` | `"system"` | Follow the system, or always use light or dark. The development Settings window offers **System**, **Light** and **Dark** on Themes. A Light or Dark pin also sets the native window appearance. (**Not in release 2026.12.16**) |
| `ui.font` | `"system"` | The interface font for menus, labels and tabs: `system` (the platform interface face), or family names separated by commas, the first installed one used. (**Not in release 2026.12.16**) |
| `ui.light_palette` | `"light"` | Choose `light` or `sand` for light appearance. The development branch calls its `light` theme Porcelain and also uses the chosen palette in the terminal when `term.theme = "app"` (**Not in release 2026.12.16**). |
| `ui.dark_palette` | `"graphite"` | The theme for dark appearance: `graphite` or `aurora`. It colours the same surfaces as the light palette. |
| `ui.accent` | `""` | Highlight colour. Empty uses the palette accent. On the development branch the accent also draws the focus ring around a pane in a split tab (**Not in release 2026.12.16**). |
| `ui.workspace_colors` | `"#3662e3,#439288,#ca3a31,#883ae1"` | Four workspace swatches. The release uses them in the sidebar, tab stripes and focus outlines. The development branch uses them for workspace orbs in the title bar, its dropdown and workspace rows in the sidebar (**Not in release 2026.12.16**). |
| `ui.status_working` | `"#3662e3"` | Colour for verified agent activity. |
| `ui.status_waiting` | `"#e08a1e"` | Colour for an agent waiting for input or approval. (**Not in release 2026.12.16**) The release default is `"#cc7c2e"`. |
| `ui.status_running` | `"#2fa14a"` | Colour for a running command or a successful finish. (**Not in release 2026.12.16**) The release default is `"#4ca154"`. |
| `ui.status_failed` | `"#d9453b"` | Colour for a verified failure. (**Not in release 2026.12.16**) The release default is `"#ca3a31"`. |
| `ui.status_idle` | `"#97a2b6"` | Colour for a verified idle agent. On the development branch, the dark palettes use brighter defaults. A status colour you set applies in both appearances. (**Not in release 2026.12.16**) |
| `ui.text_size` | `12` | Size of sidebar, tabs and dialogs. Does not change terminal text. |
| `term.font_family` | `"monospace"` | The font used inside every pane. Needs a monospaced font. |
| `term.font_size` | `14` | Size of terminal text. |
| `ui.pane_header` | `"minimal"` | The release palette calls `minimal`, `compact` and `detailed` **Pane Headers: Single Line**, **Pane Headers: Two Lines** and **Pane Headers: Three Lines**. The development branch uses one row in every mode, with **Pane Headers: Folder**, **Pane Headers: Program** and **Pane Headers: Folder and Program** presets. (**Not in release 2026.12.16**) |
| `ui.pane_header_lines` | `1` | Rows in each pane header (1 to 3). `1` keeps the folder or program after the title. `2` moves them to a second row. `3` puts the folder on the second row and the program and status on the third, moving up a row when there is no folder to show. The terminal starts below the last row, and the header buttons stay on the first. Set it in the config file only, for example `pane_header_lines = 2` under `[ui]`. (**Not in release 2026.12.16**) |
| `term.animations` | `true` | Animate panes and popovers. |
| `term.reduced_motion` | `false` | Turn interface animations off. Seyal also honors the system’s reduced-motion preference and disables animations when macOS Increase Contrast is on at startup. |

### Terminal

| Key | Default | Use |
| --- | --- | --- |
| `term.theme` | `"app"` | Which colours the terminal uses: `app` (the theme for the current appearance, so the whole app matches). To keep a different terminal palette on purpose: `terminal_config` (your terminal config's theme, else the system appearance), `porcelain`, `sand`, `graphite` or `aurora` (that theme's terminal colours always), or `shell` (the terminal engine's defaults). `auto`, `dark` and `light`, which older versions wrote, mean `app`. While an override is active, **Settings > Themes** offers **Use theme colours**. (**Not in release 2026.12.16**) In the release the default is `"auto"`, which follows your terminal config or system appearance. |
| `term.font_style` | `"normal"` | Normal or italic terminal text. |
| `term.font_ligatures` | `false` | Join characters such as -> into one symbol when the font supports it. |
| `term.line_height` | `100` | Row height as a percentage of the font's own. |
| `term.cursor_style` | `"block"` | Default text cursor shape. On the development branch, changes reach existing panes unless the program has chosen its own cursor; that choice stays until the program resets it. Unfocused panes draw an outline when the program’s cursor is visible. (**Not in release 2026.12.16** applies to live changes and the unfocused cursor.) |
| `term.cursor_blink` | `true` | Default text cursor blink. On the development branch, changes reach existing panes unless the program has chosen its own cursor; that choice stays until the program resets it. (**Not in release 2026.12.16**) |
| `term.copy_on_release` | `false` | Copy the selection to the clipboard as soon as you release the pointer, after a drag, a double click or a triple click. |
| `term.paste_warning` | `"unsafe"` | Ask before pasting several lines or control characters when bracketed paste is off. `never` skips the prompt. |
| `terminal.click_to_move_cursor` | `true` | A plain click on the shell's command line moves the text cursor there. |
| `terminal.shell_integration` | `true` | Let zsh, bash and fish report prompts and command results. Needed for command status. |
| `terminal.pane_env` | `"TERM_PROGRAM=ghostty"` | (**Not in release 2026.12.16**) Variables (`NAME=value`, comma separated) every new pane starts with, unless the pane sets its own. The default (`TERM_PROGRAM=ghostty`) tells agents that go by `TERM_PROGRAM` to use their image support, which some enable only for terminals they know by name. Remove it to turn that off. Each agent profile that is active also adds its own variables to every new pane (the bundled Claude profile adds `CLAUDE_CODE_FORCE_TERMINAL_IMAGES=1` so Claude Code shows image previews); an entry here with the same name wins. Empty adds nothing from this setting. Applies to panes started afterwards. |
| `terminal.image_paste` | `"auto"` | In release 2026.12.16, `auto` inserts the saved image’s file path when both image and text are on the clipboard. Development `auto` pastes nonempty text first and uses the image path when there is no text. (**Not in release 2026.12.16** applies to the text preference.) `path` prefers the image path. `ctrl_v` bypasses image-path pasting. |
| `shell.program` | `""` | Program to start in new panes. Empty uses your login shell. |

### Workspaces & tabs

| Key | Default | Use |
| --- | --- | --- |
| `ui.sidebar` | `"expanded"` | Show the sidebar in full, as a rail (`collapsed`, called Rail in Settings), or hide it. When visible, the development sidebar includes **Agents**. The rail shows tab tiles when `ui.tabs = "sidebar"`. (**Not in release 2026.12.16**) |
| `ui.project_markers` | `".git,.hg,.jj,.svn"` | Names that mark the top folder of a project, separated by commas. A tab you have not renamed is named after the project its terminal is in, so `cd docs` inside `my-app` keeps the tab called `my-app`. Without a marker the tab uses the folder name. **Not in release 2026.12.16.** |
| `ui.remote_programs` | `"ssh,mosh,et,telnet,kubectl"` | Programs that, running in front of a pane's shell, mark the pane as working on another machine or cluster. Separate names with commas. The match is by name only, so Seyal reports a likely remote pane with medium confidence, not a certain one: a command such as `kubectl get pods` is listed by default but runs on this machine. Add launchers of your own. **Not in release 2026.12.16.** |
| `ui.tabs` | `"sidebar"` | Where the active workspace's tabs are listed: in the sidebar or in the title bar (`titlebar`). In **Tab placement**, **Sidebar** and **Rail** set both `ui.tabs` and `ui.sidebar`. **Title bar** sets only `ui.tabs`. A visible sidebar then shows just **Agents**. **Not in release 2026.12.16.** |
| `ui.sidebar_mode` | `"panes"` | What the full sidebar lists: the active workspace’s tabs (`tabs`), those tabs with any multi-pane tab expandable (`panes`), or every workspace with its tabs nested under it (`workspaces`). **Sidebar depth** appears in Settings when `ui.tabs = "sidebar"`. In that placement the rail lists the active workspace’s tab tiles. (**Not in release 2026.12.16**) In the release the modes are workspaces only, workspaces and tabs, or workspaces, tabs and panes. |
| `ui.sidebar_width` | `41` | Width of the expanded sidebar, in steps of about 6 points (41 is about 256 points). Resize by dragging the sidebar edge. Double-clicking the sidebar edge to reset its width is **Not in release 2026.12.16**. The 41-cell default is also **Not in release 2026.12.16**; the release default is 32. |
| `ui.sidebar_padding` | `14` | Space at the sides of the sidebar rows. (**Not in release 2026.12.16**) The release default is `7`. |
| `ui.sidebar_spacing` | `2` | Space between sidebar rows. (**Not in release 2026.12.16**) The release default is `7`. |
| `ui.agents_height` | `224` | Height of **Agents** when tabs are in the full sidebar. Drag its divider to change it. (**Not in release 2026.12.16**) |
| `ui.agents_collapsed` | `false` | Fold **Agents** to its header when tabs are in the full sidebar. (**Not in release 2026.12.16**) |
| `ui.shortcut_hints` | `true` | Hold **Cmd** on macOS or **Ctrl+Shift** elsewhere to show badges for visible tabs 1–9 of the active workspace, workspaces with quick slots, and selected toolbar controls. (**Not in release 2026.12.16**) |
| `ui.shortcut_hints_delay_ms` | `450` | Milliseconds to hold **Cmd** on macOS or **Ctrl+Shift** elsewhere before the badges appear. (**Not in release 2026.12.16**) |
| `ui.tab_hover_delay_ms` | `600` | How long to rest on a sidebar tab row or title-bar tab in the active workspace before a card shows up to six pane names, plus **+N more** for additional panes, in milliseconds. It uses each pane’s custom name, then its folder basename, then **Terminal**. (**Not in release 2026.12.16**) |
| `ui.right_panel` | `"hidden"` | Changes shows the focused pane’s changed files and diff. Files shows its folder. The release defaults to `auto`, which shows the panel when the focused pane has an agent or repository changes. The development branch defaults to `hidden` and adds Activity for agents and background work across the runtime, including jobs without a pane. (**Not in release 2026.12.16** applies to Activity and the new default.) |
| `ui.right_panel_width` | `310` | Width of the right panel in points. Drag its left edge to change it. **Not in release 2026.12.16.** |
| `ui.show_pane_header` | `true` | Show each pane's header and its controls. |
| `ui.show_pane_cwd` | `true` | Show the working directory in pane details. |
| `ui.show_process` | `true` | Show the name of the program running in a pane. |
| `ui.show_process_icon` | `true` | Show the program glyph on sidebar rows, the rail, title-bar tabs and pane headers. In the release, process icons default to off. The glyph tiles and the new default are **Not in release 2026.12.16**. |
| `ui.process_icons_context` | `true` | A shell at its prompt takes the tile of the project it is in (Rust, Node, Python, Go, Ruby, Java, container, cloud or git), found from marker files in its folder or the ones above it. The subtitle stays the folder and the program. (**Not in release 2026.12.16**) |
| `ui.process_icons` | `""` | Extra process-icon entries separated by semicolons: a glyph (`shell git branch rust ssh build agent arch chevrons steps brackets pillars zigzag diamond legs test logs folder bench node remote vm python go ruby java k8s editor db monitor cloud container run`, or a monogram such as `monogram-cx` with one or two ASCII letters), a `#RRGGBB` colour and program names, for example `branch #ef6a3a jj; test #2fa36b mytests`. `@marker FILE glyph` lines choose a shell's tile from files in its folder and `@launcher NAME [WORD...]` lines name programs that run another, such as `uv run`. The built-in agent kinds (`claude`, `codex`, `copilot`, `opencode`, `gemini`, `amp`, `droid`, `pi`, `antigravity`) each have a distinct monogram; add a line to give a kind another glyph or hue, and a kind in no line gets the common agent glyph. Yours come before the shipped list; a program in no entry gets a run glyph in a hue taken from its name. (**Not in release 2026.12.16**) |
| `ui.show_pane_status` | `true` | Show each pane's verified agent status in its header (**Show status in pane headers** in Settings). |
| `ui.pane_padding` | `18` | Space between a pane's side edges and its text. The bottom keeps 4 less. (**Not in release 2026.12.16**) The release default is `10`. |
| `ui.pane_gap` | `10` | Space between split panes. (**Not in release 2026.12.16**) The release default is `2`. |
| `ui.border_width` | `1` | Thickness of pane and sidebar borders. |
| `ui.corner_radius` | `5` | Roundness of selections and controls. |
| `ui.pane_radius` | `14` | Roundness of pane corners. (**Not in release 2026.12.16**) The release default is `0`. |
| `ui.window_inset` | `5` | Margin around the panes so rounded window corners do not clip them. 0 turns it off. (Not in release 2026.12.16) |
| `mux.last_tab_behavior` | `"keep_empty"` | Keep an empty workspace, or end its session. |
| `mux.close_on_exit` | `"clean"` | Closes a pane when its program exits, for example when you type `exit` at the shell prompt: after any exit (`always`), only after exit code 0 (`clean`), or never (`never`). The last pane closes its tab, and the last tab closes the window. The session ends with the pane, so there is no undo. A workspace whose last pane exits closes too, when another workspace remains. Only a default shell closes this way: agent panes and commands started with their own program (for example `seyalctl run`) stay open. (**Not in release 2026.12.16**) The release default is `always`. |
| `mux.undo_close_secs` | `10` | Seconds to keep a closed pane’s session for [undo](/terminal/session-state/) when its tab is still open and unchanged. `0` ends it immediately. |
| `mux.zoom_focus` | `"unzoom"` | What focusing another pane does while one is zoomed. |
| `mux.cwd_inherit` | `"source"` | Where a new split or tab starts: your shell's default, or the folder of the pane it came from. |
| `layout.autobalance` | `true` | Share space equally after a split, close or move, in every tab (**Keep panes balanced** in Settings; a tab can differ). |
| `confirm.pane` | `true` | In release 2026.12.16, controls the close card when it finds no agent or foreground program. In development, controls confirmation when the pane has running work, including background commands hidden from Activity by `activity.ignore`. A pending request from an agent in the pane or a close that removes the workspace still prompts. (**Not in release 2026.12.16** applies to the development close rules.) |
| `confirm.tab` | `true` | Controls whether to ask before closing a tab when the card finds no agent or foreground program. Background work alone does not force confirmation. |
| `confirm.workspace` | `true` | Controls whether to ask before closing a workspace when the card finds no agent or foreground program. Background work alone does not force confirmation. |
| `quit.behavior` | `"ask"` | Controls window close and **Cmd+Q**. With `ask`, idle shells let the service stay running quietly; running work prompts, including background commands hidden from Activity by `activity.ignore`. Use `keep` to skip the dialog even with active work. `stop` still asks if a request is pending or an agent is working, blocked or has unknown state. (**Not in release 2026.12.16** applies to this setting.) The macOS app menu’s **Quit** item exits the app and keeps the background service running in both versions. |
| `term.focus_follows_pointer` | `false` | Focus the pane under the pointer when it moves. |

### Agents & attention

| Key | Default | Use |
| --- | --- | --- |
| `ui.status_item` | `true` | On macOS, an icon in the menu bar lists the agents and notices and brings the window back. It shows a count when something needs you. (Not in release 2026.12.16) |
| `ui.pane_signals` | `"quiet"` | How a pane shows that an agent needs you or failed. Classic: header status only. Quiet: also marks the pane. Full: adds a ring that pulses three times when a pane starts needing you, then holds still. (Not in release 2026.12.16) |
| `agents.autodetect` | `true` | Notice agents you start in a pane by the program's name. |
| `agents.auto_tab_cap` | `4` | New agents split the pane until the tab holds this many, then open a tab. 0 never opens one for that reason. |
| `agents.auto_scheme` | `"longest_side"` | Split the longer side of the focused pane, or follow the tab's own scheme. |
| `agents.cross_workspace` | `true` | Allow hand-offs to an explicit working folder outside the sender's recorded run folders. Agent requests need your approval for the exact folder, kind, task text and selected context. |
| `agents.max_parallel_turns` | `4` | Most tasks one orchestrating agent may have running at once. More needs your approval. |
| `agents.approval_rules` | `""` | Rules that answer an approval prompt of an agent started below another one, without asking you. A JSON list such as `[{"rule":"my-rule","digest":"…","decision":"approve"}]`. It applies only to a prompt rule whose author marked it `auto` and anchored to the last screen line; `agent.blocked` shows the rule id and its digest. Everything else asks you. Only you can change it; a change in the config file is held until you approve it. |
| `agents.command_path` | `""` | Folders searched first for the program of an agent you start. Seyal also uses this app's folders and the ones your login shell reports. Separate them with commas. |
| `agents.spawn_max_children` | `4` | Most panes a tool inside a pane may start below it. More needs your approval. |
| `agents.spawn_max_depth` | `2` | Deepest spawn tree a tool may create. Deeper needs your approval. |
| `agent.draft_wait_secs` | `120` | Text queued for an agent waits while you have an unsent draft in its input. After this long the task shows it is waiting for you; nothing is typed meanwhile. |
| `agent.task_wait_secs` | `600` | How long a task or handover waits for its agent to take the text, and the longest one `agent.await` call. A call can set its own. When it runs out the task shows it timed out; work already started is not stopped. |
| `agent.human_grace_secs` | `3` | Automation waits this long after you last typed. |
| `budget.run_tokens` | `0` | Token budget (input plus output) for one run. 0 is no budget, the default. Usage an agent does not report is not counted. (Not in release 2026.12.16) |
| `budget.run_enforce` | `"warn"` | When the run budget is reached: `warn`, `ask` before the next start, or `stop` the next start. Running work is never ended. (Not in release 2026.12.16) |
| `budget.team_tokens` | `0` | Token budget (input plus output) for one team. 0 is no budget, the default. Usage an agent does not report is not counted. (Not in release 2026.12.16) |
| `budget.team_enforce` | `"warn"` | When the team budget is reached: `warn`, `ask` before the next start, or `stop` the next start. Running work is never ended. (Not in release 2026.12.16) |
| `budget.day_tokens` | `0` | Token budget (input plus output) for one day. 0 is no budget, the default. Usage an agent does not report is not counted. (Not in release 2026.12.16) |
| `budget.day_enforce` | `"warn"` | When the day budget is reached: `warn`, `ask` before the next start, or `stop` the next start. Running work is never ended. (Not in release 2026.12.16) |
| `integrations.auto_register` | `true` | Attempt to register Seyal’s tool server with installed agent tools at startup. The development branch uses every installed CLI whose active profile declares MCP registration and requires `mcp.grant` to be on. See the [agent support matrix](https://github.com/seyal-org/seyal/blob/main/docs/agent-matrix.md). (**Not in release 2026.12.16**) |
| `integrations.auto_register_status` | `"Not run"` | The outcome Seyal recorded for the latest automatic registration. |

### Notifications

| Key | Default | Use |
| --- | --- | --- |
| `notify.channel` | `"in_app"` | Core labels alerts `in_app` or `system`, or suppresses them with `off`. On the development branch, Term shows `in_app` alerts in the window and uses `system` for desktop notifications. On macOS, `in_app` also sends a desktop notification for approvals, questions, and failures when no window is attached. `outer` is no longer accepted: the window never delivered it, so a config that sets it reports an invalid choice. (**Not in release 2026.12.16** applies to Term’s routing, the macOS fallback, and the removal of `outer`.) |
| `notify.position` | `"top_right"` | Preferred corner carried in Core’s alert data. The development desktop places in-app pop-ups at the bottom right of the workspace. (**Not in release 2026.12.16** applies to these pop-ups.) |
| `notify.delay_ms` | `0` | Delay in milliseconds carried in Core’s alert data. The development background service sends eligible system alerts immediately at zero. With a positive delay, it waits and sends only if the alert is still unread. In-app pop-ups and system alerts from an embedded runtime have no such wait. (**Not in release 2026.12.16** applies to desktop delivery.) |
| `notify.sound_done` | `"chime"` | Sound name in Core’s completion alerts. The development branch also includes it in failure and finished-turn alerts and passes it to the system notifier when set. (**Not in release 2026.12.16**) |
| `notify.sound_request` | `"ping"` | Sound name in Core’s alerts about blocked agents or pending approvals. The development desktop requests it for system notifications when set. (**Not in release 2026.12.16**) |
| `notify.subagents` | `"suppress"` | Whether Core creates separate alerts for sub-agents. |
| `ui.toasts` | `"important"` | Important shows errors, agents that need you or fail, and brief feedback. All adds finished-agent pop-ups. Off hides these pop-ups and prevents the background service from scheduling further agent notifications. Already scheduled notifications can still arrive. An agent that needs input and an approval card still appear. Requests remain in the inbox. (**Not in release 2026.12.16**) |
| `ui.attention_snooze_minutes` | `60` | How long **Snooze** hides a pane's failed, exited or finished status, in minutes (1 to 1440). Set it in the config file only, for example `attention_snooze_minutes = 15` under `[ui]`. The status comes back quietly when the time is up, and at once if the pane shows a new outcome. (**Not in release 2026.12.16**) |
| `term.bell` | `"visual"` | How a bell from a program is announced: its BEL, or (**Not in release 2026.12.16**) an OSC 9 or OSC 777 notification. |

### Packs

| Key | Default | Use |
| --- | --- | --- |
| `packs.review` | `"on"` | `on` or `off` for the Review (work items, receipts, artifacts, verification, review comments, shipping, worktrees, checkpoints, git helpers) feature group. Off refuses its actions, keeps its data, and cannot be set while another group that is on needs it. Only you can change it: a program needs your approval. (Not in release 2026.12.16) |
| `packs.remote` | `"on"` | `on` or `off` for the Remote (saved hosts, remote execution and files, port forwards, compose, services) feature group. Off refuses its actions, keeps its data, and cannot be set while another group that is on needs it. Only you can change it: a program needs your approval. (Not in release 2026.12.16) |
| `packs.plugins` | `"on"` | `on` or `off` for the Plugins (plugins, marketplace, skills, bridges, compatibility verbs, blocks, views and plugin actions) feature group. Off refuses its actions, keeps its data, and cannot be set while another group that is on needs it. Only you can change it: a program needs your approval. (Not in release 2026.12.16) |
| `packs.teamwork` | `"on"` | `on` or `off` for the Teamwork (delegation, handover, results, mail, fan-out, dispatch, tasks, threads, context) feature group. Off refuses its actions, keeps its data, and cannot be set while another group that is on needs it. Confirming off suspends active task coordination; workers keep running and old prompts are not resent when enabled again. Only you can change it: a program needs your approval. (Not in release 2026.12.16) |
| `packs.automation` | `"on"` | `on` or `off` for the Automation (jobs, schedules, scripts, tapes, captures, background work, flows, isolation, tools, job secrets) feature group. Off refuses its actions, keeps its data, and cannot be set while another group that is on needs it. Only you can change it: a program needs your approval. (Not in release 2026.12.16) |
| `packs.browser` | `"on"` | `on` or `off` for the Browser (the agent browser) feature group. Off refuses its actions, keeps its data, and cannot be set while another group that is on needs it. Only you can change it: a program needs your approval. (Not in release 2026.12.16) |

### Privacy & recording

| Key | Default | Use |
| --- | --- | --- |
| `timeline.snapshots` | `false` | Keep masked pictures of pane screens in memory so you and agents can look back. They are never written to disk and are gone after a restart. Only you can change it: a program needs your approval. (Not in release 2026.12.16) |
| `timeline.states` | `true` | Remember each pane's working, needs you, failed, done and idle changes. No screen content. Only you can change it: a program needs your approval. (Not in release 2026.12.16) |
| `timeline.scope` | `"agents"` | Record panes that have an agent, or every pane. Only you can change it: a program needs your approval. (Not in release 2026.12.16) |
| `timeline.max_age_mins` | `60` | Older state changes and screens are deleted automatically. Only you can change it: a program needs your approval. (Not in release 2026.12.16) |
| `update.last_check_status` | `""` | The UTC date recorded for the latest automatic update check. |
| `update.auto_check` | `false` | Once a day at startup, check the release address for a newer Seyal. Direct changes with `settings.set` require the `approve` scope. The development branch holds configuration-file changes for approval. (**Not in release 2026.12.16** applies to file approval.) |
| `mcp.grant` | `true` | Allow local MCP adapters without a token to use the shared profile. Release 2026.12.16 defaults to off. On the development branch, fresh installs default to on and existing installations keep their approved choice. Change it under **Settings > Agents > Integrate with installed agents**. Changes made through the config file require your approval. (**Not in release 2026.12.16**) Scoped tokens have their own grants. |
| `clipboard.remote_write` | `false` | Allow clipboard writes that come from a remote host or any program in a terminal (OSC 52), up to 1 MiB, all or nothing. While it is off, a program's request changes nothing and Seyal says it was blocked. Reading the clipboard is never possible from a terminal program. |

### Keyboard

| Key | Default | Use |
| --- | --- | --- |
| `keys.prefix` | `"ctrl+b"` | Chord that starts a key sequence. Separate several with commas. Release 2026.12.16 supplies defaults for each prefix. On the development branch, search the palette for and choose the prefix preset under **Keyboard Shortcut Style…**. It replaces the previous preset and installs sequences for the first prefix. Add explicit bindings for additional prefixes. (**Not in release 2026.12.16** applies to the preset.) |
| `keys.sequence_timeout_ms` | `900` | How long a started sequence waits for its next key. |
| `keys.repeat_ms` | `600` | How long a repeatable binding stays armed after it ran. 0 never repeats. |
| `palette.favorites` | `""` | Commands listed first under **Favorites** when the palette opens with nothing typed. Press **Ctrl+D** on a palette row to add or remove it, or list action IDs here separated by commas (at most 20). An ID that no longer exists is skipped. (Not in release 2026.12.16) |
| `palette.favorite_key` | `"ctrl+d"` | The key that adds the selected palette row to Favorites or removes it. Write one chord with `ctrl`, `alt` or `cmd`, modifiers in the order `ctrl`, `alt`, `shift`, `cmd`, for example `"ctrl+shift+f"`. A palette shortcut on the same key is reported under **Keyboard Shortcuts…** and on **Settings › Shortcuts**. (Not in release 2026.12.16) |
| `palette.actions_key` | `""` | The key that opens the actions menu of the highlighted row in the palette and its lists. Empty means **Cmd+K** on macOS and **Ctrl+K** elsewhere. Write one chord with `ctrl`, `alt` or `cmd`, modifiers in the order `ctrl`, `alt`, `shift`, `cmd`, for example `"ctrl+shift+k"`. It is never used in a terminal pane. (Not in release 2026.12.16) |

**Scope words.** A table in the configuration file, `[palette.scopes.<id>]` with a `words` list, sets the words that narrow Quick Connect and the palette to one kind of thing. The scopes and their shipped words are `ssh` (`ssh`, `host`), `kubernetes` (`k8s`, `kube`, `kubectl`) and `forward` (`forward`, `fwd`). A list replaces that scope's words: up to 8 words of 1 to 24 lower-case letters, digits or `-`. `words = []` switches them off. A word belongs to the first scope that has it. See [Connecting machines](/terminal/connecting-machines/#words-that-narrow-the-list-ssh-k8s-forward). (**Not in release 2026.12.16**)

### Advanced

| Key | Default | Use |
| --- | --- | --- |
| `mux.column_presets` | `"0.33,0.5,0.66,1.0"` | The widths, from 0.2 to 1.0 of the tab, that the cycle-columns command steps through. Separate them with commas. |
| `workspace.name_adjectives` | `"quiet,brisk,amber,gentle,lucid,mellow,nimble,patient,rugged,silver,steady,sunny,swift,tidy,velvet,wild,woolly,bright,calm,clever,cosy,crisp,dapper,eager,fresh,golden,hardy,hazy,humble,jolly,keen,lively,mossy,narrow,open,plucky,proud,rosy,sandy,serene"` | Adjectives (comma separated) for generated workspace names such as `quiet-harbor`. A `workspace.create` without a name, from any client, picks one adjective and one noun and never repeats a name in use (**Not in release 2026.12.16**) |
| `workspace.name_nouns` | `"harbor,meadow,lantern,orchard,summit,willow,anchor,beacon,canyon,compass,delta,ember,fjord,glacier,grove,hollow,island,juniper,kettle,lagoon,marsh,nest,oasis,pebble,quarry,ridge,river,sparrow,thicket,tundra,valley,wharf,workshop,yard,atlas,bridge,cabin,dune,forge,garden"` | Nouns (comma separated) for generated workspace names. An empty list falls back to the default (**Not in release 2026.12.16**) |
| `mux.drop_preview_delay_ms` | `150` | How long a dragged pane rests over a spot before Seyal shows where it would land. Typical: 150 ms. |
| `ui.sidebar_row` | `"{name}  {state}"` | What each row of the `sidebar.rows` action says, for other clients. Seyal's own sidebar does not use it, and Settings does not list it. On agent rows, `{host}` shows the session's host label, `local` for a known local session, or `unknown` when the endpoint is unknown. (**Not in release 2026.12.16**) |
| `term.title_template` | `"{title}"` | What a pane's title says. Use {title}, {cwd}, {cwd_base}, {session}, {workspace}, {tab} and {host} where you want those details. |
| `term.font_fallback` | `""` | One more font to try for characters the terminal font lacks. |
| `term.font_fallbacks` | `"JetBrains Mono,SF Mono,Menlo"` | Fonts to try, in order, when the terminal font is missing or lacks a character. Separate them with commas. |
| `term.theme_file` | `""` | Path to a colour theme file in a format Seyal can import. |
| `term.theme_mode` | `"fixed"` | `auto` chooses a terminal theme from `term.theme_light` or `term.theme_dark` as the appearance changes. On the development branch their default names, `light` and `dark`, let the normal theme selection continue (**Not in release 2026.12.16**). |
| `term.theme_light` | `"light"` | The theme used when the appearance is light and the theme follows it. A built-in or saved theme name. |
| `term.theme_dark` | `"dark"` | The theme used when the appearance is dark and the theme follows it. A built-in or saved theme name. |
| `agents.wrappers` | `""` | Programs, such as a launcher script, that start an agent for you, so Seyal still recognises it. Added to the built-in list. Separate them with commas. |
| `agent.hook_post_tool` | `false` | Install the hook profile’s opt-in events. The default event runs after each tool call so an answered approval clears promptly. Reinstall the kind’s hooks after changing this setting with `seyal --ctl hook install <kind> --yes`. (Not in release 2026.12.16) |
| `activity.ignore` | `""` | Filter terminal programs by name. Separate names with commas. In release 2026.12.16, the activity list filters background programs. Development filters foreground and background programs in **Activity**. In the inbox’s **Working** group, the filter applies to agent-associated background processes. Quit and pane-close confirmations still account for hidden background work. (**Not in release 2026.12.16** applies to those development views.) |
| `activity.show_args` | `false` | Show a background program's whole command line, with passwords masked, instead of only its name. |
| `browser.executable` | `""` | The Chromium-based browser agents drive: a program name or a full path. Empty finds one for you. |
| `browser.headed` | `false` | Open agent browsers as visible windows. Off runs them without a window. |
| `browser.allowed_schemes` | `"http,https,about,data"` | The kinds of address it may load, such as http and https. Add file to allow local files. Separate them with commas. |
| `browser.extra_args` | `""` | Extra options for the agent browser, separated by spaces. For example, a proxy or a window size. |
| `mcp.profile` | `"curated"` | Offer agents a short curated set of Seyal's actions, or every action. |
| `mcp.tools_allow` | `""` | Actions to add to the short list, separated by commas. |
| `mcp.tools_deny` | `""` | Tools to hide from agents, separated by commas. |
| `update.release_source` | `""` | HTTPS endpoint for manual and automatic window update checks. It must return JSON with a valid calendar version in `tag_name`. Empty uses the project’s GitHub releases. Pass a `source` argument to [override the CLI check](/help/updates/). Direct changes with `settings.set` require the `approve` scope. The development branch holds configuration-file changes for approval. (**Not in release 2026.12.16** applies to file approval.) |
| `core.restore` | `"on"` | When Seyal's background service starts, recreate the saved layout with fresh shells. |
| `core.restore_card` | `true` | After a restart, ask once whether to start each program that can be resumed. Nothing starts unless you choose it. |
| `core.max_sessions` | `256` | Most terminal sessions held at once, from 1 to 1024. A new one past it is refused as busy. |
| `core.max_connections` | `128` | Most client connections held at once, from 1 to 1024. A new one past it is refused as busy. |
| `core.max_waiting` | `96` | Most requests that wait for an event, a screen change or a timeout at once, from 1 to 512. One past it is refused as busy. |

### Connections

Environment labels and protected targets. See [Environment labels](/terminal/connecting-machines/#environment-labels-and-protected-targets). **Not in release 2026.12.16.**

| Key | Default | Use |
| --- | --- | --- |
| `connections.revoke_close_panes` | `false` | When you revoke an agent's grant (or it ends), also close the saved-host, ssh and Kubernetes panes it opened. Off keeps them, because you may be working in one; the port forwards it opened always close. **Not in release 2026.12.16.** |
| `connections.protection` | `true` | **Settings > General > Connections > Protect production targets.** On: a paste of several lines, broadcast input and turning broadcast on reach a protected pane only after you confirm, and an agent needs a grant that includes protected targets. Typing is never intercepted. Off turns every protection off; the labels still show. **Not in release 2026.12.16.** |
| `connections.remember_typed` | `true` | **Settings > General > Connections > Remember hosts I type.** On: an `ssh` you typed, or a host you opened by address, that stays for 30 seconds is remembered on this computer (user, host, port, jump host and the paths of a key or config file). Off records nothing and hides what was remembered; it deletes nothing. **Not in release 2026.12.16.** |

### Kubernetes

These settings are not shown in the Settings window. See [Kubernetes contexts](/terminal/connecting-machines/#kubernetes-contexts). **Not in release 2026.12.16.**

| Key | Default | Use |
| --- | --- | --- |
| `kube.kubectl_path` | `"kubectl"` | The kubectl Seyal runs. A name found on PATH, or a full path. To list your contexts it runs `kubectl config view`, which reads local files and never contacts a cluster. It contacts a cluster only when you, or an agent you granted, ask for pods or open a pod pane. **Not in release 2026.12.16.** |
| `kube.kubeconfig` | `""` | Kubeconfig files to read, separated by `:` as in `KUBECONFIG`. `~/` means your home folder. Empty uses `KUBECONFIG` from Seyal's environment, else `~/.kube/config`. **Not in release 2026.12.16.** |
| `kube.tools` | `"kubectl,k9s,helm,oc"` | Programs whose context Seyal reads from their environment when one is running in a pane. Separate names with commas. Add the cluster tools you use. **Not in release 2026.12.16.** |
| `kube.context_env` | `""` | Environment variables that name the context in your setup, separated by commas. Seyal checks them before the kubeconfig's current context. Empty: none. **Not in release 2026.12.16.** |
| `kube.exec_shell` | `"sh"` | The command a pod shell pane runs when none is given, split on spaces. `sh` exists in almost every image; use `bash` where you prefer it. **Not in release 2026.12.16.** |
### SSH keys

These settings are not shown in the Settings window. See [SSH keys](/terminal/connecting-machines/#ssh-keys). **Not in release 2026.12.16.**

| Key | Default | Use |
| --- | --- | --- |
| `remote.ssh_key_dir` | `"~/.ssh"` | The folder Seyal lists SSH keys from: each `.pub` file with its private key beside it. `~/` means your home folder. Seyal never opens the private key. **Not in release 2026.12.16.** |
| `remote.ssh_keygen_path` | `"ssh-keygen"` | The ssh-keygen Seyal runs to describe your keys and, in a pane, to create one. A name found on PATH, or a full path. **Not in release 2026.12.16.** |
| `remote.ssh_copy_id_path` | `"ssh-copy-id"` | The ssh-copy-id Seyal runs in a pane to install a public key on a saved host, after showing you the command. A name found on PATH, or a full path. Without it, a short `sh` command through `ssh` is used. **Not in release 2026.12.16.** |
| `remote.ssh_add_path` | `"ssh-add"` | The ssh-add Seyal runs to list your agent's keys and, in a pane, to add one. A name found on PATH, or a full path. **Not in release 2026.12.16.** |

### Limits

Set these limits in the config file. The development Settings window exposes some, including timeline limits under Advanced. (**Not in release 2026.12.16**) See [Customize](/configure/customize/#what-only-the-config-file-can-do).

| Key | Default | Use |
| --- | --- | --- |
| `activity.min_age_secs` | `2` | Minimum runtime for a foreground program to appear in **Activity**. Background programs skip this age check. (**Not in release 2026.12.16**) |
| `activity.max_items` | `100` | The most agents and background programs listed at once. Typical: 100. |
| `runs.enabled` | `true` | Save bounded run metadata in the private service state directory. Turn off to keep new run history in memory. Changing this setting requires approval. |
| `runs.save_text` | `false` | Save up to 500 characters of a prompt or reported reply after redaction. Does not retain terminal screen or transcript text. Changing this setting requires approval. |
| `runs.git_evidence` | `false` | Keep private Git refs and snapshots for verified checkouts. This may retain uncommitted files until pruning. Changing this setting requires approval. |
| `runs.max_age_days` | `30` | Offer unpinned ended runs older than this many days for pruning. Accepts 1 to 3,650. Changing this setting requires approval. |
| `runs.max_records` | `256` | Target number of recent run records after pruning. Live and pinned runs count and stay protected. Accepts 1 to 2,048. Changing this setting requires approval. |
| `runs.max_bytes` | `33554432` | Run metadata byte limit used by pruning, excluding Git objects. Live and pinned runs stay protected. Accepts 65,536 to 1,073,741,824. Changing this setting requires approval. |
| `runs.quiet_secs` | `900` | Flag a working run after this many seconds without activity. The run keeps going. Accepts 30 to 86,400. |
| `agent.report_ttl_secs` | `120` | How long what an agent reports about itself outranks what Seyal sees. Typical: 120 seconds. |
| `agent.settle_ms` | `1500` | A recognised idle prompt counts as idle after the screen has stopped changing for this long. Unrecognised output stays unknown. (Not in release 2026.12.16) |
| `agent.wait_max_secs` | `900` | If an agent asks for approval or asks a question and nothing reports an answer, Seyal stops showing it as waiting after this long. Typical: 15 minutes. (Not in release 2026.12.16) |
| `agents.detect_interval_ms` | `1000` | How often Seyal checks for newly started agents. 0 turns automatic detection off. Typical: 1000 ms. |
| `browser.max_instances` | `4` | How many agent browsers may be open together. Typical: 4. |
| `jobs.retention_secs` | `3600` | How long a finished job and its log are kept. A job can set its own time. Typical: 1 hour. |
| `state.backup_days` | `90` | Seyal leaves older copies beside its saved files (for example after an upgrade or when a damaged file is set aside). They are removed after this many days, checked at start and every hour. 0 keeps them for ever. Your saved files are never removed, and Delete my data still removes the copies at once. Once a copy is gone, rolling that file back to it is no longer possible. (Not in release 2026.12.16) |
| `env.refused_names` | `""` | Variable names a workspace or pane may not set, in addition to the names Seyal always refuses (such as `PATH`, `SEYAL_` names and loader variables). Separate names with commas; end a name with `*` to refuse every name starting with it. It can only add to Seyal's list. An entry that is not a variable name is reported by the config check. (Not in release 2026.12.16) |
| `mux.minimum_pane_cells` | `8` | A pane cannot be resized below this many columns and rows. Typical: 8. |
| `remote.activity_max_bytes` | `4194304` | Largest size of the local record of what ran on other machines. The oldest entries go first. Typical: 4 MB. (Not in release 2026.12.16) |
| `remote.transfer_max_bytes` | `4294967296` | The largest file one upload or download may move. A larger file is refused before anything is sent. Typical: 4 GB. (Not in release 2026.12.16) |
| `remote.activity_max_days` | `90` | Days the local record of what ran on other machines keeps an entry. Typical: 90 days. (Not in release 2026.12.16) |
| `remote.ssh_config_path` | `""` | The OpenSSH config file that **Save Hosts from SSH Config…** reads; Quick Connect lists its aliases without running `ssh`. Empty uses `~/.ssh/config`. Hosts imported from another file connect with `ssh -F <file>`. (Not in release 2026.12.16) |
| `remote.stale_secs` | `60` | A remote host not heard from for this long is shown as stale. Typical: 60 seconds. |
| `term.bell_min_interval_ms` | `1000` | A session announces its bell at most this often. Typical: 1000 ms. |
| `term.scrollback_bytes` | `10000000` | How much earlier output each pane keeps so you can scroll back. When it is full, the oldest lines are dropped. Typical: about 10 MB. |
| `timeline.pane_bytes` | `4194304` | The most memory one pane's saved history may use. At the limit, that pane's oldest saved screens are dropped first. Typical: 4 MiB. Only you can change it: a program needs your approval. (Not in release 2026.12.16) |
| `timeline.snapshot_interval_secs` | `10` | While a pane's screen keeps changing, Seyal saves it at most this often. Typical: 10 seconds. Only you can change it: a program needs your approval. (Not in release 2026.12.16) |
| `timeline.total_bytes` | `33554432` | The most memory saved history may use across every pane together. At the limit, the oldest saved screens go first, then older state changes; each pane keeps its latest. Typical: 32 MiB. Only you can change it: a program needs your approval. (Not in release 2026.12.16) |

## Change keyboard actions

Use the `[keys]` TOML section for keyboard mappings. Enter `"none"` to disable a configurable default. Some fixed window shortcuts have their own handling. Check the effective mapping with **Cmd+?**.

On the development branch, `[keys]` refuses bindings for actions that approve, administer, or change settings or access. `seyal --ctl config check` reports these entries as not allowed. (**Not in release 2026.12.16**)

See [configuration](/configure/configuration/) for editing, validation, reload, and precedence.
