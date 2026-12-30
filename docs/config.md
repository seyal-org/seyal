# Config file, themes and agent hooks

New here? [Customize Seyal](https://seyal-org.github.io/seyal/configure/customize/) is the plain-language map, and
[configuration for agents](configuration-for-agents.md) is the short guide for programs that read or change settings.

**File**: `$SEYAL_CONFIG` (an absolute path), else `$XDG_CONFIG_HOME/seyal/config.toml`, else `~/.config/seyal/config.toml`
(TOML, `version = 1`, at most 64 KiB). Every setting is one entry of
`settings::DEFS` (`[term] font_size = 14`). See the defaults for [release 2026.12.16](https://github.com/seyal-org/seyal/blob/v2026.12.16/docs/config.example.toml)
or the [development branch](config.example.toml), whose example includes keys marked **Not in release 2026.12.16** below.
`seyal-term --ctl config init` writes the example for your build without overwriting an existing file.
A bad entry is reported with its line and omitted from the parsed values. Reload resets a previously applied ordinary
setting if its new value is invalid or its entry is removed. On the development branch, consent settings retain their approved values pending approval. (**Not in release 2026.12.16**)
A TOML syntax error leaves the last good settings active. The runtime polls the file every 2 s and applies it when it changes.
Choose `config.reload` in the release palette, leave the optional path blank, and press **Enter** to reload the active file. The development command **Reload Configuration File** runs at once (**Not in release 2026.12.16**). Shared changes made with
`settings.set` persist in app data. Overrides sent with a `client` ID last only for the running service. Release 2026.12.16
applies valid file values on startup and reload. On the development branch, file changes to consent settings follow
the approval flow below. (**Not in release 2026.12.16**)
No action opens the file in an editor: `config.path` prints where it is.

The Settings window has eleven pages (General, Interface, Themes, Terminal, Workspaces, Shortcuts, Agents, Browser, Notifications, Privacy, Advanced). Advanced > **Configuration file only** has copyable TOML for settings such as `term.title_template`. (**Not in release 2026.12.16**)

The **portable** settings (`portable: true` in `settings.get`: every `ui.*` setting and the 19 `term.*`
settings `font_family`, `font_size`, `font_style`, `font_fallback`, `font_fallbacks`, `font_ligatures`, `line_height`, `theme`,
`theme_file`, `theme_mode`, `theme_light`, `theme_dark`, `cursor_style`, `cursor_blink`, `copy_on_release`, `reduced_motion`,
`animations`, `focus_follows_pointer` and `bell`) can be saved to the config file with
`settings.set {config:true}` and the `approve` scope, or through the development Settings window. (**Not in release 2026.12.16** applies to the Settings window.)
Every other setting is saved in the app data (`settings.json` in the state directory, which no
file action can read or write) and can still be set in the file. `[keys]`, `[actions."id"]` and `[workspace_colors]`
are file tables, not registry settings. Stored elsewhere and never in this file: layout, sessions, tokens, saved themes,
redaction patterns (`privacy.config`), work records and history.

**Consent settings.** On the development branch, the sixteen consent keys (`mcp.grant`, `update.auto_check`, `update.release_source`, `timeline.*`, `packs.*`) keep the last approved value when the file asks for another. Core raises a request and lists the change in `config.issues`. The `config.check` action previews it under `held`, and the `config check` command line prints the setting, the file value, the value kept and the state, without counting it as a problem. Answer in the window or with `request.answer`. A decline is remembered until the file asks for a different value. Core asks again at most once per 10 minutes per key. See the [upgrade notes](upgrade.md) for values previously set only in the file. (**Not in release 2026.12.16**)

On the development branch, removing a previously applied consent key from the file requests its default if that differs from the approved value. A shared `settings.reset` that includes `mcp.grant` directly approves its default and enables shared MCP access. (**Not in release 2026.12.16**) In release 2026.12.16, the same reset turns off shared access and can immediately stop tracked work under that grant. Use a single-key reset for an unrelated preference.

Filter `settings.list` by `query` or by the key's first part with `section` (`ui`, `term`). Use `settings.get {key}` for one setting.
On the development branch, `offset` and `limit` page the list. A page shorter than `limit` is the last.
Pass `presentation:true` to either action to get the window section, label, help, control kind, option labels, unit, group, `consent`, `readonly` and `file_only` from `settings_meta.rs`. The full list with presentation data fits one reply. (**Not in release 2026.12.16** applies to pagination and `presentation`.)

**Config file only.** These settings suit direct edits in both versions: `update.release_source`, `ui.sidebar_row`, `term.title_template`, `mux.column_presets`, `term.font_fallback`, `agents.wrappers`, `activity.ignore`, `mcp.tools_allow`, `mcp.tools_deny`, `browser.extra_args`, `browser.allowed_schemes`, `term.theme_mode`, `term.theme_light` and `term.theme_dark`. The development branch adds `ui.process_icons`, `ui.project_markers`, `ui.remote_programs`, `workspace.name_adjectives`, `workspace.name_nouns`, `palette.favorites` and `remote.ssh_config_path`. Its Settings window shows these `file_only:true` entries under Advanced > **Configuration file only** with a **Copy TOML** button, except `ui.sidebar_row`. (**Not in release 2026.12.16** applies to the seven added keys and the Settings window.) The development branch also lists `state.backup_days` and `env.refused_names` there.

The development Settings window also omits settings marked `presentation.hidden`, including `activity.min_age_secs` and several spacing and timing controls. (**Not in release 2026.12.16** applies to the Settings window and `activity.min_age_secs`.) Set them in the config file or with `settings.set`. Core also provides clients with `section_summary`, `section_cluster`, `card` and `choices_from` for discovered shells, sounds and browsers.

`seyal-term --ctl config init | check | print [--changed] | path | reload` (`check` exits 1 on problems; init/check/path
work with no app running). Actions: `config.init/check/print/path/issues/reload`. Term shows the first problem as a note.

Window appearance and terminal theme palette commands, sidebar resizing, and edits to portable visual
settings in the Settings window save to the active TOML file. Back up or Stow that file. If it is a
symlink, Seyal edits the destination and keeps the link. A CLI caller can opt in with
`settings.set {key, value, config:true}` for a portable key. Use `settings.reset {key, config:true}`
to remove a single portable key from the file. Both file edits require the `approve` scope.
The `settings.get` response exposes `portable`. An active legacy `config.conf` remains readable. Move its settings to `config.toml` to
save appearance from the window.

```toml
version = 1

[ui]
appearance = "system"
sidebar_mode = "tabs"
sidebar_spacing = 7
pane_header = "minimal"
show_pane_header = true
pane_gap = 2

[workspace_colors]
Development = "#439288"
```

The colour entry matches the exact workspace name on each machine. Right-click a workspace and choose
**Change Color…** in release 2026.12.16. The development menu offers swatches and **Custom Color…**. (**Not in release 2026.12.16** applies to those menu options.) In the colour field, clear the value and apply to reset it. A colour set only in local
layout state through the API takes priority until you change that workspace's colour in the window.

**Keys**: `[keys] split_right = "cmd+d"`, or `"none"` to switch the name's core default off. A name is an action id or one
of the short names listed in the example file. Sequences use spaces (`"ctrl+b d"`). Release 2026.12.16 supplies defaults for each configured prefix. On the development branch, search the palette for and choose the prefix preset under **Keyboard Shortcut Style…**. It replaces any previous preset and installs sequences for the first prefix. Add explicit bindings for additional prefixes you still use. (**Not in release 2026.12.16** applies to the preset.) The file’s bindings and runtime overrides take precedence over defaults.
Term's fixed leader shortcuts (docs/term-keys.md) are outside the registry, so `"none"` cannot disable them. On the development branch, `[keys]` refuses bindings for actions that hold `approve` or `admin`, or change settings, approvals or access. Both `config check` and `config.issues` report the entry as not allowed. The `keys.bind`, `keys.unbind`, `keys.reset` and `keys.preset` actions refuse any token. (**Not in release 2026.12.16**)

**Command names.** The following palette customizations are **Not in release 2026.12.16**. The palette shows customer titles and descriptions that Core ships as data
(`crates/seyal-core/src/action_catalogue.toml`: title, one-line description, group, visibility `primary`,
`advanced` or `automation`). An action the catalogue does not list is never shown in the palette; it stays available to the CLI and MCP, where its title is generated from its id
(`pane.split_auto` reads "Split auto pane") and its visibility is `advanced` (`automation` for read-only and input
actions). Override any field, or add keywords, per action id; a bad value is ignored and the default stays. An action that approves, answers or administers keeps its shipped title and description:

```toml
[actions."pane.split"]
title = "Slice Pane"
keywords = ["carve"]
[actions."pane.close"]
visibility = "advanced"
```

`popular = true` in the catalogue marks the commands the empty palette suggests. With nothing typed the palette lists the open tabs of every workspace above them. The empty palette lists only
primary commands (agent-to-agent orchestration such as `agent.handover` is advanced; **New Agent Task…** is a main command). An action with no catalogue entry, such as `agent.start_preset`, is never listed; an `[actions."id"]` entry in config.toml changes how a listed action looks but does not add one to the palette; typing finds advanced catalogue commands too, after the primary ones, under **Advanced**. There is no advanced switch, and Tab only opens the choices of a command that is a single choice. The setting `palette.keep_advanced` is gone; an old config file that still sets it loads without a problem and the value is ignored. (**Not in release 2026.12.16**)
Parameter arguments carry a `kind` (`pane`, `tab`, `workspace`, `session`, `agent`, `folder`) so a client can offer a picker; the
action decides what `from`, `to`, `parent` and `target` refer to. An `[actions."id"]` entry may also set the form hints a
client uses: `form` (`run` runs at once, `ask` always asks), `fields` (optional parameters to ask), `require` (parameters
to ask even when the current pane could fill them), `preset` (values filled in) and `variants` (extra rows such as
"Split Pane Down", each with a `title`, `description` and `preset`). On the development branch, `actions.search` takes
`brief:true` for shorter rows and `offset` for pagination. (**Not in release 2026.12.16**)

`actions.list` and `actions.search` return this as an additive `presentation` object (the row's `id` stays the
automation name scripts use). `actions.search` also returns `shortcuts` from the live key table, `unavailable_code` with a reason
(`not_granted`, `needs_scope`, `outside_targets`, `needs_context`, `nothing_to_reopen`, `only_one_tab`, `only_one_pane`) and accepts
`visibility` to filter by an array of visibility levels. `available` is for the caller that asks: an action its grant refuses is
`false` with `not_granted`, `needs_scope` or `outside_targets`. (**Not in release 2026.12.16**)

**Theme**: one theme colours the whole app. `ui.light_palette` (`light`, shown as Porcelain, or `sand`) is the theme for light
appearance and `ui.dark_palette` (`graphite` or `aurora`) the theme for dark appearance; the one for the appearance in force
colours the chrome, the pane cards and the terminal's text, cursor, selection and ANSI colours together. That is
`term.theme = "app"` (the development default; **Not in release 2026.12.16**). In release 2026.12.16,
`term.theme` defaults to `"auto"`, which follows your terminal config or system appearance and accepts `auto`, `dark`,
`light` and `shell`. The file can override the terminal palette on purpose: `terminal_config` follows
Ghostty's config (`theme = light:X,dark:Y`, theme files, colour lines), else the system appearance (macOS `defaults`, GNOME
`gsettings`); `porcelain`, `sand`, `graphite` and `aurora` pin that theme's terminal colours; `shell` uses the terminal
engine's defaults. `auto`, `dark` and `light` are what older Settings windows wrote as a separate terminal-colours choice:
they are read as `app`, so a file an older window wrote follows the theme (so do `term.theme_mode = "auto"` with the default
names `light` and `dark`). `theme.apply` with one of those older names still pins what it asked for. While an override is
in force, Settings › Themes says so and offers **Use theme colours**; `theme.resolve` reports `override: true`. An interface
font set in the file with `ui.font` is shown under Settings › Terminal with **Use system font**. (**Not in release 2026.12.16** applies to the interface font setting and the Settings window.) Term reports the operating system appearance and reacts to changes, including while a Light or Dark pin is in force. Core applies a Light or Dark `ui.appearance` pin to the app theme. Set `term.theme_file` to a theme file
in any format accepted by `theme.import`. Default ANSI palettes are tested for 4.5:1 contrast on the default background.

Ghostty-format colour files support RGB foreground, background and cursor, named colours, all 256 palette indices,
and `palette-generate` / `palette-harmonious` through the pinned terminal engine. Explicit palette entries
take precedence over generated ones. Cursor colours that depend on the cell and other UI-specific options are
outside the terminal colour import. [Ghostty colour option reference](https://ghostty.org/docs/config/reference#palette)

**Appearance**: `ui.appearance` is `system` (default), `light` or `dark`. On the development branch, Settings > Themes offers
**System**, **Light** and **Dark**. System follows the operating system. Light or Dark pins that side, including the native
window appearance, until you choose System again. (**Not in release 2026.12.16** applies to the Settings control.) Settings shows
one theme for each appearance and marks the one in use. Use `ui.accent`,
`ui.workspace_colors` and the `ui.status_*` keys to override the supplied colours.
On the development branch, the workspace colour appears on the orb in the title bar, in its dropdown and on workspace rows in the sidebar. (**Not in release 2026.12.16**)
See [workspace navigation](panels.md) for labels, status colours and rename shortcuts.
`ui.pane_header` selects `minimal`, `compact` or `detailed`. The release palette calls them **Pane Headers: Single Line**,
**Pane Headers: Two Lines** and **Pane Headers: Three Lines**. On the development branch, each has one row, with the
palette presets **Pane Headers: Folder**, **Pane Headers: Program** and **Pane Headers: Folder and Program**. The detail after the title elides first. (**Not in release 2026.12.16**)
Use **Show Pane Headers** or **Hide Pane Headers** to set `ui.show_pane_header`.
Use `ui.show_pane_cwd`, `ui.show_process`,
`ui.show_pane_status` and `ui.show_process_icon` for directory, foreground executable, agent status,
and the process tile.
**Not in release 2026.12.16.** The command palette has **Pane Signals: Quiet**, **Pane Signals: Full** and **Pane Signals: Classic**. `ui.pane_signals` is `quiet`
(default), `full` or `classic`. Quiet marks a pane that needs you or failed with a state-coloured edge
(the header takes no tint), and a thin static top line on an unfocused pane while an agent works; the focused pane
shows its accent focus ring instead. Classic shows only the header status. Full adds a
soft ring just inside the edge of those panes. While the window is visible and focused, the ring pulses three times when a pane starts needing you, then holds still. A light moves along a working pane’s top line. The motion runs on the GPU at about 30 frames a
second, for at most four panes at once (others show the same marks standing still), and draws no frames when
no pane is in those states. It is off, leaving the static marks, when `term.reduced_motion` or
`term.animations = false` applies, when the OS asks for reduced motion, or in high contrast. Either way the
header status has a glyph and a word, with the word dropped in narrow panes. In a split tab the focused
pane has an accent ring around its card. (**Not in release 2026.12.16** applies to pane signals and the focus ring.)
`ui.status_item` (default `true`, macOS) shows the Seyal icon in the menu bar. It lists agents and notices and shows the **Needs you** count for blocked agents, pending requests and uncleared problems. The icon goes away when the window closes, even if the service stays running. (**Not in release 2026.12.16**)
In release 2026.12.16, the bell opens an eligible pending request or lists waiting and finished agents. The service sends a system notification when an agent becomes blocked or finishes, unless its pane is active in a focused window. This happens regardless of `notify.channel`.

On the development branch, the bell in the title bar opens the inbox (Cmd+Shift+B, Ctrl+Shift+B elsewhere, or Notifications > Show
Notifications). It has four groups: Needs you (requests with Review and Reject, agents waiting with Show, problems
with Clear), Working (agents marked as working and agent-associated background processes), Failed (agents that failed), and Done (unread finished-turn alerts and agents that finished). Core raises a finished-turn alert on a Working-to-Idle transition when the idle state was reported or the preceding work lasted at least three seconds. The inbox lists an eligible unread turn alert only while its agent remains idle. Seeing or clearing the alert removes it from Done. For other terminal programs and running jobs, use **Activity**. The Needs you head hints the jump key. A list longer than the window scrolls by whole entries (wheel, or the
keys), and an empty inbox says "You're all caught up". The bell's count is the size of Needs you. Up and Down walk the entries, Left, Right and Tab the buttons of the one
selected, Enter presses the focused button and Esc closes it. Review opens the request's card, where all of the
request is shown and Allow is answered. Reject answers no at once. The visible sidebar keeps an
**Agents** section. With tabs in the title bar, that section fills the sidebar. (**Not in release 2026.12.16**)

**Not in release 2026.12.16.** `ui.toasts` controls pop-up notices. `important` (default) shows errors, agents
that begin to wait and agents that fail; short feedback for something you just did (the key that finds nothing
waiting, a copy, a font size) shows briefly, repeats merge into one with a count, and none of it is kept in the inbox
or counted on the bell. `all` also shows a toast when an agent finishes a turn or exits (it fades after about ten
seconds). `off` hides these pop-ups and prevents the background service from scheduling further agent notifications. Already scheduled notifications can still arrive. An agent that needs input and an approval card still appear. The inbox remains available.
An agent toast reads `workspace > tab` then the message, and has **Jump**, which goes to that toast's own agent
(its tab and workspace come to the front), and **Later**, which closes it; a waiting toast also closes by itself
once the agent no longer waits. Error pop-ups have no timer. Toasts are announced to assistive technology and stack
above the pane-close dialog and below other overlays. With toasts off, approvals and
questions show as the needs-you mark and in the inbox, and open only when asked for.
On the development branch, Core suppresses an agent’s alerts when a focused window shows its tab, even if a different pane has keyboard focus. Core also checks channel, sub-agent policy, mute and repeated state. The development window shows
`in_app` pop-ups at the bottom right without waiting for `notify.delay_ms`. The background service sends eligible
`system` notifications immediately when the delay is zero. After a positive delay, it sends only if the alert is still unread.
A window with its own runtime sends system alerts immediately. The system notification requests the sound name from alert data when one is set. Waiting agents
appear under Needs you. An agent that fails or exits appears under Done; a finished-turn entry appears only while its alert is unread and its agent remains idle. Core raises that alert on a Working-to-Idle transition when the idle state was reported (for example from its Stop hook) or the preceding work lasted at least three seconds. The jump key (Cmd+J, Ctrl+Shift+J elsewhere) goes to the next agent that
waits or the next pane with a pending request. Its feedback when nothing waits is transient. (**Not in release 2026.12.16**)
Agent hooks run `seyalctl` (`$SEYAL_CLI`): the macOS bundle ships it beside the app, and `hooks.install` warns
when no `seyalctl` can be found, because the hooks would then report nothing.
The inbox's popover
animates only when motion is allowed (reduced motion, the animations setting and the system settings all
turn it off) and nothing runs once it has settled.
Use `ui.text_size`, `ui.sidebar_width`, `ui.sidebar_padding`, `ui.sidebar_spacing`, `ui.pane_padding`,
`ui.pane_gap`, `ui.border_width`, `ui.corner_radius` and `ui.pane_radius` to adjust the interface.
On macOS, `ui.window_inset` sets the side margin around rounded window corners. Set it to 0 to turn it off. Full screen uses no inset. (**Not in release 2026.12.16**)
Use `term.font_size` to size the terminal text. A program can suppress its own ANSI colours when
its environment sets `NO_COLOR`. Seyal displays the colours the program emits. `--window-size WIDTHxHEIGHT` starts the window at a specific size
in logical points.

**Colour queries**: OSC 10/11/12/4 are answered by the VT engine from the active theme (bounded, junk ignored). New
sessions get the theme before the program's first byte, plus `COLORFGBG` (vim reads it; vim does not query this terminal).
Limit: `COLORFGBG` is fixed when the session starts.

**Agent browser** ([design](design/agent-browser.md)): `[browser] executable = "/path/to/browser"` (a name on PATH or a full
path to any Chromium-family browser). Empty: `SEYAL_BROWSER`, then the candidates in `seyal_browser::discover::DEFAULT_NAMES`
(on PATH) and `DEFAULT_PATHS` (standard install locations). `headed` (default false), `allowed_schemes` (default
`http,https,about,data`; add `file` for local files), `max_instances` (4), `extra_args` (space separated flags, e.g. a
proxy). Profiles are private and deleted on close; background update/telemetry traffic is switched off.

**Hooks**: `seyal-term --ctl hook install|uninstall claude|codex [--yes]` (`hooks.install/uninstall`, scope admin) edits
`~/.claude/settings.json` / `~/.codex/hooks.json`. Without `--yes` it prints the diff only. First edit keeps
`<file>.before-seyal`; idempotent; uninstall removes only entries ending in `# seyal-hook`. Hooks run
`$SEYAL_CLI agent report <state>` (prompt submit) or `$SEYAL_CLI agent hook <kind> <event>` (notifications, permission requests, stop: the hook JSON on stdin says why the agent waits, see [agent waiting](agent-waiting.md)); `seyalctl agent report <working|idle|blocked|done>` exists and a pane's shell gets `SEYAL_CLI` when `seyalctl` is found. Installing again upgrades an older install.
The Codex event names are unverified against a live Codex.

`timeline.states` (default on), `timeline.snapshots` (default off), `timeline.scope`, `timeline.snapshot_interval_secs`, `timeline.pane_bytes`, `timeline.total_bytes` and `timeline.max_age_mins` control the in-memory [pane timeline](timeline.md). Screen snapshots are opt-in. (**Not in release 2026.12.16**)

**Update check** (`[update]`). Seyal sends no telemetry. The check is one plain `GET` of the latest-release document, with
no identifier beyond the User-Agent `seyal-update-check`, a 10 s limit and a 256 KiB cap, over https only. The release palette entry is **update: check for updates**. On the development branch it is **Check for Updates**. (**Not in release 2026.12.16** applies to the new label.) `update.release_source` sets the address for manual and automatic window checks. An empty value uses the project’s GitHub latest-release endpoint. If you set `update.auto_check = true` (default `false`), the window checks at most once a day at startup. `update.last_check_status` holds the UTC date in the settings store.

`seyal-term --ctl update.latest` uses the built-in GitHub address unless you supply a `source` argument. Replace the placeholder URL in `seyal-term --ctl update.latest '{"source":"https://example.com/releases/latest"}'` with an HTTPS endpoint that returns JSON with a valid calendar version in `tag_name`, such as `v2026.12.16`. The command prints the reply and exits 2 on failure. The notice says to run
`brew upgrade --cask seyal`: Homebrew stays the installer, nothing is downloaded or installed. A newer release stays on the
banner line; "up to date" and failures (offline, timeout, rate limit, bad answer) are a short toast for a manual check and
silent for the automatic one. A build without a release version (a development build) is never told to upgrade. The check
lives in `seyal-term`, so Core and `seyalctl` have no release check of their own. Core's one download is `agent.manifest_load` with a url, which runs `curl` on request; see [what Seyal sends](network-and-data.md). Linux builds link the system OpenSSL for it.

## Every setting

One row per entry of the development settings registry, grouped as the Settings window groups them, with the defaults
in the [development example](config.example.toml). A setting saved to the *config file* is
`portable`. Other settings are saved in app data. Release 2026.12.16 requires the `approve` scope for direct `settings.set`
calls on `mcp.grant`, `update.auto_check` and `update.release_source`. The development branch adds `timeline.*`, checks
that scope for consent resets and holds configuration-file changes to consent settings for approval. (**Not in release 2026.12.16**)
See [consent hardening](design/consent-hardening.md), [security](security.md) and [upgrade](upgrade.md).
`tests/config_docs.rs` checks this table and the website reference against the registry defaults.

### Appearance

| Key | Default | Saved by the Settings window to | What it does |
| --- | --- | --- | --- |
| `ui.appearance` | `"system"` | config file | Application appearance: system follows the operating system, or always light or dark. Chooses which of ui.light_palette and ui.dark_palette is in force. Settings > Themes offers System, Light and Dark. A Light or Dark pin also sets the native window appearance. (**Not in release 2026.12.16** applies to the Settings control.) |
| `ui.font` | `"system"` | config file | The interface font for menus, labels and tabs: `system` (the platform interface face), or family names separated by commas; the first installed one is used, then the platform default. Changes apply live. On macOS `system` is the system's variable face, drawn at the optical size of each text (its point size, at least the face's smallest cut), so small text uses the open text cut and large headings the display cut; the other platforms use the first installed of their usual faces, then the platform sans-serif. (**Not in release 2026.12.16**) |
| `ui.light_palette` | `"light"` | config file | The theme for light appearance: the window chrome, pane cards and the terminal colours (unless term.theme says otherwise) |
| `ui.dark_palette` | `"graphite"` | config file | The theme for dark appearance: the window chrome, pane cards and the terminal colours (unless term.theme says otherwise) |
| `ui.accent` | `""` | config file | Application accent override (#RRGGBB), or empty for the palette default |
| `ui.workspace_colors` | `"#3662e3,#439288,#ca3a31,#883ae1"` | config file | Four workspace swatches in order, repeated across additional workspaces |
| `ui.status_working` | `"#3662e3"` | config file | Colour for verified agent activity |
| `ui.status_waiting` | `"#e08a1e"` | config file | Colour for verified input or approval requests. (**Not in release 2026.12.16**) The release default is `"#cc7c2e"`. |
| `ui.status_running` | `"#2fa14a"` | config file | Colour for a running command or successful completion. (**Not in release 2026.12.16**) The release default is `"#4ca154"`. |
| `ui.status_failed` | `"#d9453b"` | config file | Colour for a verified failure. (**Not in release 2026.12.16**) The release default is `"#ca3a31"`. |
| `ui.status_idle` | `"#97a2b6"` | config file | Colour for verified idle state. The five status colours are defaults for the light finishes; until you set one, the dark finishes use a brighter default that reads on dark surfaces. A colour you set applies to both, and chip words are darkened or lightened as needed to stay readable. (**Not in release 2026.12.16**) |
| `ui.text_size` | `12` | config file | Text size of interface text (sidebar, tabs, popovers) in points |
| `term.font_family` | `"monospace"` | config file | Font family for the terminal |
| `term.font_size` | `14` | config file | Font size in points |
| `ui.pane_header` | `"minimal"` | config file | Release presets are **Pane Headers: Single Line**, **Pane Headers: Two Lines** and **Pane Headers: Three Lines**. Development presets use one row and show the folder (`minimal`), program (`compact`) or both (`detailed`) after the title. (**Not in release 2026.12.16**) |
| `ui.pane_header_lines` | `1` | config file | Rows in each pane header (1 to 3). `1` keeps the folder or program after the title. `2` moves them to a second row. `3` puts the folder on the second row and the program and status on the third, moving up a row when there is no folder to show. The terminal starts below the last row and the header buttons stay on the first. Config file only, for example `pane_header_lines = 2` under `[ui]`. (**Not in release 2026.12.16**) |
| `term.animations` | `true` | config file | Enable pane and popover animations |
| `term.reduced_motion` | `false` | config file | Disable animations. Seyal also honors system reduced motion and disables animations when macOS Increase Contrast is on at startup. |

### Terminal

| Key | Default | Saved by the Settings window to | What it does |
| --- | --- | --- | --- |
| `term.theme` | `"app"` | config file | **Not in release 2026.12.16:** the development default is app, which uses the theme chosen for the current appearance (ui.light_palette or ui.dark_palette), so the whole app matches. In release 2026.12.16 the default is `"auto"`, which follows your terminal config or system appearance; its choices are `auto`, `dark`, `light` and `shell`. To override on the development branch: terminal_config follows your terminal config file's theme, else the system light or dark appearance; porcelain, sand, graphite or aurora pins that theme's terminal colours; shell applies no palette of ours. auto, dark and light are values older versions of Seyal wrote and now mean app |
| `term.font_style` | `"normal"` | config file | Terminal font style |
| `term.font_ligatures` | `false` | config file | Enable standard and contextual font ligatures |
| `term.line_height` | `100` | config file | Line height as a percentage of the font default |
| `term.cursor_style` | `"block"` | config file | Default cursor shape. On the development branch, changing it reapplies the default in existing panes. An unfocused pane draws an outline if the program’s cursor is visible. (**Not in release 2026.12.16** applies to live changes and the unfocused cursor.) |
| `term.cursor_blink` | `true` | config file | Blink the cursor |
| `term.copy_on_release` | `false` | config file | Copy the selection to the clipboard when the pointer is released (a drag, a double click or a triple click) |
| `term.paste_warning` | `"unsafe"` | app data | Ask before pasting multiline or control-character text when bracketed paste is off. `never` skips the prompt |
| `terminal.click_to_move_cursor` | `true` | app data | A plain click on the shell's command line moves its text cursor there (needs the shell integration's prompt marks; never when a program asked for the mouse) |
| `terminal.shell_integration` | `true` | app data | Make the login shell (zsh, bash, fish) report prompts, command status and its directory; applies to shells started afterwards, never to an explicit program |
| `terminal.pane_env` | `"TERM_PROGRAM=ghostty"` | app data | Variables (`NAME=value`, comma separated) every new pane starts with unless the pane sets its own; malformed entries and names on the safety floor are ignored: `SEYAL_*`, `LD_*`, `DYLD_*`, `PATH`, `HOME`, `SHELL`, `TERM` and shell or runtime start-up variables such as `ZDOTDIR`, `BASH_ENV`, `PROMPT_COMMAND`, `NODE_OPTIONS` and `GIT_SSH_COMMAND` (`childenv::REFUSED_ENV_NAMES`). A workspace's saved `env` follows the same floor. The default (`TERM_PROGRAM=ghostty`) tells agents that go by `TERM_PROGRAM` to use their image support, which some enable only for terminals they know by name. Each active agent profile adds its own variables to every new pane (`[launch] pane_env`; the bundled `claude` profile adds `CLAUDE_CODE_FORCE_TERMINAL_IMAGES=1`, so Claude Code shows inline image previews), because a person can type an agent's name in any shell; an entry here with the same name wins, for example `CLAUDE_CODE_FORCE_TERMINAL_IMAGES=0`. Empty adds nothing from this setting; applies to panes started afterwards. (**Not in release 2026.12.16**: the profile variables, and the default no longer naming `CLAUDE_CODE_FORCE_TERMINAL_IMAGES`) |
| `terminal.image_paste` | `"auto"` | app data | In release 2026.12.16, `auto` inserts the image file path when the clipboard contains both image and text. Development `auto` pastes nonempty text first and uses the image path when there is no text. (**Not in release 2026.12.16** applies to the text preference.) `path` prefers the image path. `ctrl_v` bypasses image-path pasting |
| `shell.program` | `""` | app data | Shell to start (empty: login shell) |

### Workspaces & tabs

| Key | Default | Saved by the Settings window to | What it does |
| --- | --- | --- | --- |
| `ui.sidebar` | `"expanded"` | config file | Hide the sidebar, show the rail (`collapsed`, about 80 pt), or show full rows (`expanded`). It lists agents when visible. The rail shows tab tiles when `ui.tabs = "sidebar"`. Cmd+\ switches between full and rail. Drag the edge below about 210 pt to switch to rail, or out to switch back. (**Not in release 2026.12.16** applies to the rail and Agents.) |
| `ui.project_markers` | `".git,.hg,.jj,.svn"` | config file | File or folder names (comma separated, each one name, never a path; at most 16) that mark the top of a project. A tab nobody renamed is named after the nearest folder at or above its focused pane's directory that holds one; none found, the pane's own folder. Core finds it for local panes only and never counts the home folder or anything above it. (**Not in release 2026.12.16**) |
| `ui.remote_programs` | `"ssh,mosh,et,telnet,kubectl"` | config file | Program names (comma separated or a JSON array; matched by name, any path) that mark a pane as working on another machine or cluster when one runs in front of its shell. `panel.state` reports it in the row's `identity`: `connection` is `remote` with `connection_basis` `program_name` and `confidence` `medium`. A program outside the list stays `local` with `medium` confidence; a pane whose process was not read (`processes:false`) is `unknown`; a pane opened with `remote.session` is `remote` with `high` confidence. Add launchers of your own. (**Not in release 2026.12.16**) |
| `ui.tabs` | `"sidebar"` | config file | Where the active workspace's tabs are listed (in **Tab placement**, **Sidebar** and **Rail** set `ui.tabs` and `ui.sidebar`, while **Title bar** sets only `ui.tabs`): in the sidebar, or as capsules in a tray in the title bar (`titlebar`). With `titlebar` the sidebar stays and shows only the Agents section, at full height; tabs also move to the title bar whenever the sidebar is hidden or the window is too narrow for it. No row of tabs sits under the title bar in either case. (**Not in release 2026.12.16**) |
| `ui.sidebar_mode` | `"panes"` | config file | The full sidebar lists the active workspace’s tabs (`tabs`), those tabs with any multi-pane tab expandable (`panes`), or every workspace with its tabs nested under it (`workspaces`). The rail shows the active workspace’s tab tiles when `ui.tabs = "sidebar"`. **Sidebar depth** is available in Settings with that placement. (**Not in release 2026.12.16** applies to development sidebar modes and placement.) |
| `ui.sidebar_width` | `41` | config file | **Not in release 2026.12.16:** the development default is 41 cells (about 256 pt); release default is 32. Sidebar width is measured in cells, one cell is 174/28 pt. Double-clicking the sidebar’s edge to reset its width is also development-only. |
| `ui.sidebar_padding` | `14` | config file | Horizontal sidebar padding in logical points. (**Not in release 2026.12.16**) The release default is `7`. |
| `ui.sidebar_spacing` | `2` | config file | Space between sidebar tab rows in logical points. (**Not in release 2026.12.16**) The release default is `7`. |
| `ui.agents_height` | `224` | config file | Height in points of Agents (0 to 4000) when tabs are in the full sidebar. Drag the divider to change it within the room available. (**Not in release 2026.12.16**) |
| `ui.agents_collapsed` | `false` | config file | Fold Agents to its header when tabs are in the full sidebar. Click the header to fold or open it. (**Not in release 2026.12.16**) |
| `ui.shortcut_hints` | `true` | config file | Hold Cmd on macOS or Ctrl+Shift elsewhere to show badges for visible tabs 1–9 of the active workspace, workspaces with quick slots, and selected toolbar controls. Another key, a click or leaving the window hides them. (**Not in release 2026.12.16**) |
| `ui.shortcut_hints_delay_ms` | `450` | config file | Milliseconds to hold Cmd on macOS or Ctrl+Shift elsewhere before the badges appear (150 to 2000). (**Not in release 2026.12.16**) |
| `ui.tab_hover_delay_ms` | `600` | config file | How long the pointer rests on a sidebar tab row or a title-bar tab before a card shows up to six pane names from the active workspace tab, in milliseconds (150 to 2000). It shows **+N more** for additional panes. It uses each pane’s custom name, else the folder basename, else **Terminal**, and shows the program and status when available and enabled. Leaving or clicking dismisses it. (**Not in release 2026.12.16**) |
| `ui.right_panel` | `"hidden"` | config file | Changes shows the focused pane's changed files and diff. Files shows its folder. The release defaults to `auto`, which shows the panel when the focused pane has an agent or repository changes. The development branch defaults to `hidden` and adds Activity for agents and background work across the runtime, including jobs without a pane. (**Not in release 2026.12.16** applies to Activity and the new default.) |
| `ui.right_panel_width` | `310` | config file | Right panel width in logical points (240 to 640, and at most half the window). Drag the panel's left edge to change it; double-click the edge to return to this width. (**Not in release 2026.12.16**) |
| `ui.show_pane_header` | `true` | config file | Show the pane header and its controls |
| `ui.show_pane_cwd` | `true` | config file | Show the working directory in pane details |
| `ui.show_process` | `true` | config file | Show the active process name |
| `ui.show_process_icon` | `true` | config file | Show a process tile on sidebar rows, the rail, title-bar tabs and pane headers: a rounded glossy square with a white glyph (git, folder, build, test, logs, bench, agent, shell prompt and a few more) in a hue. The glyph and hue come from the process-icon manifest below. Off shows the neutral shell tile everywhere. In the release, process icons default to off. The glyph tiles and the new default are **Not in release 2026.12.16**. |
| `ui.process_icons_context` | `true` | config file | A shell at its prompt takes its tile from the project its folder is in (`Cargo.toml`, `package.json`, `.git` and so on: the manifest's `@marker` lines) instead of the plain shell tile. The subtitle stays the folder and the program, such as `~/code/api · zsh`. The folder is read off the UI thread, at most 8 folders up and never above the repository root or your home folder. (**Not in release 2026.12.16**) |
| `ui.process_icons` | `""` | config file | Extra process-icon entries, separated by semicolons, in the form `glyph #RRGGBB program program…`; `@marker FILE glyph` and `@launcher NAME [WORD…]` lines work too. They come before the shipped list and win over it. A name with a plus joins a program and its subcommand: `test #2fa36b cargo+test go+test npm+test` gives `cargo test`, `go test` and `npm test` the test tile (a flask) and shows that whole name beside the tab or pane instead of just `cargo`. Options and a toolchain such as `+nightly` between them are skipped. Shipped: `cargo test`, `cargo nextest`, `go test`, `npm`, `pnpm`, `yarn`, `bun` and `deno test`, `dotnet test`, `mvn test`, `gradle test`, and the programs `pytest jest vitest nextest tox rspec mocha phpunit ctest playwright cypress`. Glyphs: `shell git branch rust ssh build agent test logs folder bench node remote vm python go ruby java k8s editor db monitor cloud container run`; an unknown glyph draws the shell prompt. (**Not in release 2026.12.16**) |
| `ui.show_pane_status` | `true` | config file | Show verified pane status |
| `ui.pane_padding` | `18` | config file | Padding between a pane's side edges and its terminal text in logical points. The bottom edge keeps 4 less (14 at the default), and under a header the text starts 4 below it. (**Not in release 2026.12.16**) The release default is `10`. |
| `ui.pane_gap` | `10` | config file | Spacing between split panes, and half of it around the pane grid, in logical points. (**Not in release 2026.12.16**) The release default is `2`. |
| `ui.border_width` | `1` | config file | Pane and navigator border width in logical points |
| `ui.corner_radius` | `5` | config file | Selection and control corner radius in logical points |
| `ui.pane_radius` | `14` | config file | Pane corner radius in logical points. (**Not in release 2026.12.16**) The release default is `0`. |
| `ui.window_inset` | `5` | config file | Margin between the pane grid and the window's side edges in logical points, so rounded window corners do not clip a pane on macOS (0 turns it off; full screen has none). (**Not in release 2026.12.16**) |
| `mux.last_tab_behavior` | `"keep_empty"` | app data | Behavior when the last tab closes |
| `mux.close_on_exit` | `"clean"` | app data | Closes a pane when its program exits: after any exit (`always`), only after exit code 0 (`clean`), or never (`never`). The last pane closes its tab, and the last tab closes the window. The pane's session ends with it, so there is no undo. A workspace whose last pane exits closes too, when another workspace remains. Only a default shell closes this way: agent panes and commands started with their own program (for example `seyal run`) stay open |
| `mux.undo_close_secs` | `10` | app data | Seconds to retain closed pane sessions for undo when their tab still exists and its layout can be restored. `0` ends the session immediately |
| `mux.zoom_focus` | `"unzoom"` | app data | Focusing another pane while one is zoomed: unzoom, move the zoom to it, or keep the zoom and only record the focus |
| `mux.cwd_inherit` | `"source"` | app data | Where a new split or tab starts: the shell's default, or the directory the source pane reports |
| `layout.autobalance` | `true` | app data | After a split, close, move or rotate, share each row and column equally; off keeps the ratios as dragged |
| `confirm.pane` | `true` | app data | In release 2026.12.16, controls the close card when it finds no agent or foreground program. In development, controls confirmation when the pane has running work, including background commands hidden from Activity by `activity.ignore`. A pending request from an agent in the pane or a close that removes the workspace still prompts. (**Not in release 2026.12.16** applies to the development close rules.) |
| `confirm.tab` | `true` | app data | Controls whether to ask before closing a tab when the card finds no agent or foreground program. Background work alone does not force confirmation. |
| `confirm.workspace` | `true` | app data | Controls whether to ask before closing a workspace when the card finds no agent or foreground program. Background work alone does not force confirmation. |
| `quit.behavior` | `"ask"` | app data | Controls window close and Cmd+Q. With `ask`, both leave idle shells running and ask when work is running, including background processes hidden by `activity.ignore`. If running state cannot be read, Seyal asks for explicit stop confirmation. Use `keep` to always leave the service running. `stop` still asks if a request is pending or an agent is working, blocked or has unknown state. (**Not in release 2026.12.16** applies to this setting.) The macOS app menu’s Quit item exits the app and keeps the background service running in both versions. |
| `term.focus_follows_pointer` | `false` | config file | Focus the pane under the pointer when it moves |

### Agents & attention

| Key | Default | Saved by the Settings window to | What it does |
| --- | --- | --- | --- |
| `ui.status_item` | `true` | config file | Show the macOS menu-bar icon with agents, notices and the Needs you count. (**Not in release 2026.12.16**) |
| `ui.pane_signals` | `"quiet"` | config file | Pane state signals: classic shows only the header status, quiet also marks panes that need you or failed, full adds a ring and motion while the window is visible and focused. (**Not in release 2026.12.16**) |
| `agents.autodetect` | `true` | app data | Automatically create agent records when processes matching the manifest appear in a pane |
| `agents.auto_tab_cap` | `4` | app data | Agents started with placement auto split the pane until the tab holds this many panes, then open a new tab (0: never open one for that reason) |
| `agents.auto_scheme` | `"longest_side"` | app data | Where an auto-placed agent splits: the longer side of the focused pane (a grid), or the tab's own insertion scheme |
| `agents.max_parallel_turns` | `4` | app data | Most tasks one orchestrating agent tree may have running at once; more needs a person's approval |
| `agents.approval_rules` | `""` | app data | JSON list of rules that answer a child agent's approval prompt without asking: {"rule": the screen rule that recognised the prompt, "digest": that rule's digest, "kind"?, "root"?, "decision": "approve"|"deny"}. It applies only to a rule its author marked auto and anchored; an approving rule must name the rule and its digest (agent.blocked shows both). Only a person (scope approve) can change it, in the window or in the config file after approving the held change |
| `agents.cross_workspace` | `true` | app data | Allow handoffs outside the sender’s run folders. An agent needs approval for the exact destination, profile, task and selected context. |
| `agents.command_path` | `""` | app data | Directories (comma-separated or JSON array of absolute paths) searched first for an agent's program, before this app's PATH and the PATH your login shell reports |
| `agents.spawn_max_children` | `4` | app data | Most panes, sessions and agents a tool inside a pane may start below it; more needs a person's approval |
| `agents.spawn_max_depth` | `2` | app data | Deepest spawn tree a tool inside a pane may create; deeper needs a person's approval |
| `agent.draft_wait_secs` | `120` | app data | How long a person's unsent draft in an agent's input holds queued text before the task shows `waiting_for_person` (nothing is typed meanwhile) |
| `agent.task_wait_secs` | `600` | app data | How long a task or handover waits for its agent to take the text, and the longest one `agent.await` call; a call can set its own (`delivery_timeout_secs`, `timeout_ms`). On expiry the task reads `timed_out` (delivery `timed_out`); work already started is not stopped |
| `agent.human_grace_secs` | `3` | app data | Automation waits this long after a person last typed |
| `budget.run_tokens` | `0` | app data | Token budget (input plus output, reported or estimated figures only) for one run; 0 is no budget, the default. Usage an agent does not report is not counted and cannot be enforced. (**Not in release 2026.12.16**) |
| `budget.run_enforce` | `"warn"` | app data | What happens when the run token budget is reached: `warn` (an event), `ask` (the next start asks first) or `stop` (the next start is refused and says why). Running work is never ended. (**Not in release 2026.12.16**) |
| `budget.team_tokens` | `0` | app data | Token budget (input plus output, reported or estimated figures only) for one team; 0 is no budget, the default. Usage an agent does not report is not counted and cannot be enforced. (**Not in release 2026.12.16**) |
| `budget.team_enforce` | `"warn"` | app data | What happens when the team token budget is reached: `warn` (an event), `ask` (the next start asks first) or `stop` (the next start is refused and says why). Running work is never ended. (**Not in release 2026.12.16**) |
| `budget.day_tokens` | `0` | app data | Token budget (input plus output, reported or estimated figures only) for one day; 0 is no budget, the default. Usage an agent does not report is not counted and cannot be enforced. (**Not in release 2026.12.16**) |
| `budget.day_enforce` | `"warn"` | app data | What happens when the day token budget is reached: `warn` (an event), `ask` (the next start asks first) or `stop` (the next start is refused and says why). Running work is never ended. (**Not in release 2026.12.16**) |
| `integrations.auto_register` | `true` | app data | At startup, attempt to register Seyal’s MCP server with the installed agent CLIs whose profile declares an MCP registration. The development branch also requires `mcp.grant` to be on. (**Not in release 2026.12.16**) |
| `integrations.auto_register_status` | `"Not run"` | Seyal writes it | Latest automatic MCP registration result (read only) |

### Notifications

| Key | Default | Saved by the Settings window to | What it does |
| --- | --- | --- | --- |
| `notify.channel` | `"in_app"` | app data | Core labels alerts `in_app` or `system`, or suppresses them with `off`. `outer` was never delivered by the window and is no longer accepted: a config that sets it reports an invalid choice. Development Term uses `in_app` and `system` for desktop delivery. (**Not in release 2026.12.16** applies to Term’s routing.) |
| `notify.position` | `"top_right"` | app data | Preferred corner in Core’s alert data. Development Term places in-app pop-ups at the bottom right. (**Not in release 2026.12.16** applies to these pop-ups.) |
| `notify.delay_ms` | `0` | app data | Milliseconds in Core’s alert data. The development background service sends eligible system alerts immediately at zero. After a positive delay, it sends only if the alert is still unread. In-app pop-ups and embedded system notifications have no such delay. (**Not in release 2026.12.16** applies to desktop delivery.) |
| `notify.sound_done` | `"chime"` | app data | Sound name in Core’s completion alerts. Development Core also includes it in failure and finished-turn alerts and development Term passes it to the system notifier when set. (**Not in release 2026.12.16**) |
| `notify.sound_request` | `"ping"` | app data | Sound name in Core’s blocked-agent or approval alerts. Development Term passes it to the system notifier when set. (**Not in release 2026.12.16**) |
| `notify.subagents` | `"suppress"` | app data | Whether Core creates separate alerts for sub-agents |
| `ui.toasts` | `"important"` | config file | Important shows errors, agents that need you or fail, and brief feedback. All adds finished-agent pop-ups. Off hides these pop-ups and prevents the background service from scheduling further agent notifications. Already scheduled notifications can still arrive. An agent that needs input and an approval card still appear. (**Not in release 2026.12.16**) |
| `ui.attention_snooze_minutes` | `60` | config file | How long **Snooze** hides a pane's failed, exited or finished status, in minutes (1 to 1440). Config file only, for example `attention_snooze_minutes = 15` under `[ui]`. The status comes back quietly, with no new pop-up, when the time is up, and at once if the pane shows a new outcome. (**Not in release 2026.12.16**) |
| `term.bell` | `"visual"` | config file | How a bell is announced (a program's BEL or its OSC 9 / OSC 777 notification); none suppresses session.bell events |

### Packs

| Key | Default | Saved by the Settings window to | What it does |
| --- | --- | --- | --- |
| `packs.review` | `"on"` | app data | `on` or `off`: the Review (work items, receipts, artifacts, verification, review comments, shipping, worktrees, checkpoints, git helpers) pack. Off refuses every action of the pack with code `disabled` (detail `pack_off`), keeps its data, and is refused while another pack that is on requires it (needs consent: a person must change it; a config-file change is held for approval). `packs.list` shows the state. (**Not in release 2026.12.16**) |
| `packs.remote` | `"on"` | app data | `on` or `off`: the Remote (saved hosts, remote execution and files, port forwards, compose, services) pack. Off refuses every action of the pack with code `disabled` (detail `pack_off`), keeps its data, and is refused while another pack that is on requires it (needs consent: a person must change it; a config-file change is held for approval). `packs.list` shows the state. (**Not in release 2026.12.16**) |
| `packs.plugins` | `"on"` | app data | `on` or `off`: the Plugins (plugins, marketplace, skills, bridges, compatibility verbs, blocks, views and plugin actions) pack. Off refuses every action of the pack with code `disabled` (detail `pack_off`), keeps its data, and is refused while another pack that is on requires it (needs consent: a person must change it; a config-file change is held for approval). `packs.list` shows the state. (**Not in release 2026.12.16**) |
| `packs.teamwork` | `"on"` | app data | `on` or `off`: the Teamwork (delegation, handover, results, mail, fan-out, dispatch, tasks, threads, context) pack. Off refuses every action of the pack with code `disabled` (detail `pack_off`), keeps its data, and is refused while another pack that is on requires it (needs consent: a person must change it; a config-file change is held for approval). `packs.list` shows the state. (**Not in release 2026.12.16**) |
| `packs.automation` | `"on"` | app data | `on` or `off`: the Automation (jobs, schedules, scripts, tapes, captures, background work, flows, isolation, tools, job secrets) pack. Off refuses every action of the pack with code `disabled` (detail `pack_off`), keeps its data, and is refused while another pack that is on requires it (needs consent: a person must change it; a config-file change is held for approval). `packs.list` shows the state. (**Not in release 2026.12.16**) |
| `packs.browser` | `"on"` | app data | `on` or `off`: the Browser (the agent browser) pack. Off refuses every action of the pack with code `disabled` (detail `pack_off`), keeps its data, and is refused while another pack that is on requires it (needs consent: a person must change it; a config-file change is held for approval). `packs.list` shows the state. (**Not in release 2026.12.16**) |

An administrator can lock a pack off, `mcp.grant` off or `update.auto_check` off with a root-owned device policy file; a locked key reads as its locked value, `settings.set` refuses with code `locked`, and `policy.status` shows why. See [device policy](design/device-policy.md). (**Not in release 2026.12.16**)

### Privacy & recording

| Key | Default | Saved by the Settings window to | What it does |
| --- | --- | --- | --- |
| `timeline.snapshots` | `false` | app data | Opt in: also keep masked screen snapshots in memory (never on disk, empty after a restart) for pane.snapshot_at, readable by any caller allowed to read the pane for as long as timeline.max_age_mins; taken at state changes, at exit and at most every snapshot_interval_secs while the screen changes (needs consent: a person must change it). (**Not in release 2026.12.16**) |
| `timeline.states` | `true` | app data | Record each pane's state changes (working, needs you, failed, done, idle, background with an agent's reported wait, unknown when the header shows none) in memory for pane.timeline; no screen content, nothing is written to disk (needs consent: a person must change it). (**Not in release 2026.12.16**) |
| `timeline.scope` | `"agents"` | app data | Which panes the timeline records: those with an agent, or every pane (needs consent: a person must change it). (**Not in release 2026.12.16**) |
| `timeline.max_age_mins` | `60` | app data | Minutes a state segment or snapshot is kept (needs consent: a person must change it). (**Not in release 2026.12.16**) |
| `update.last_check_status` | `""` | Seyal writes it | UTC date (YYYY.MM.DD) of the latest automatic update check; it keeps the check to once a day (a record, not a preference) (read only) |
| `update.auto_check` | `false` | app data | At most once a day at startup, check the release address for a newer Seyal. Direct changes with `settings.set` require the `approve` scope. The development branch holds configuration-file changes for approval. (**Not in release 2026.12.16** applies to file approval.) |
| `mcp.grant` | `true` | app data | Let an untokened local MCP adapter use the shared profile. Release 2026.12.16 defaults to off. On the development branch, fresh installs default to on and existing installs keep their approved choice. Change it under Settings > Agents > **Integrate with installed agents**. File changes require approval. See [agent integration](design/agent-integration-default.md). (**Not in release 2026.12.16**) |
| `clipboard.remote_write` | `false` | app data | Allow clipboard writes that come from a remote origin: a program's OSC 52 request (over SSH, in a pod or locally), up to 1 MiB, whole or not at all. Off, a program's request is refused and a notice says so |

### Keyboard

| Key | Default | Saved by the Settings window to | What it does |
| --- | --- | --- | --- |
| `keys.prefix` | `"ctrl+b"` | app data | Prefix chords for key sequences, comma separated (at most three aliases) |
| `keys.sequence_timeout_ms` | `900` | app data | How long a started key sequence waits for its next chord before cancelling |
| `keys.repeat_ms` | `600` | app data | How long a repeatable binding stays armed after it ran (0: never) |
| `palette.favorites` | `""` | app data | Commands the palette lists first under **Favorites** when nothing is typed: action ids (a variant as `id#Title`), comma separated, at most 20. An id that no longer exists is skipped. The palette's favorite key and `settings.set` change it; the file can set it too. (**Not in release 2026.12.16**) |
| `palette.favorite_key` | `"ctrl+d"` | app data | Chord that adds the selected palette row to Favorites or takes it out. One chord in normal form (modifiers in the order `ctrl`, `alt`, `shift`, `cmd`) with `ctrl`, `alt` or `cmd`. (**Not in release 2026.12.16**) |
| `palette.actions_key` | `""` | app data | Chord that opens the actions menu of the highlighted row in the palette and its lists. Empty: ⌘K on macOS, Ctrl+K elsewhere. One chord in normal form with `ctrl`, `alt` or `cmd`. Only palette and list keys: a terminal pane keeps the chord. (**Not in release 2026.12.16**) |

**Palette scope words** (`[palette.scopes.<id>]`, a file table). A scope word narrows the palette to one kind of thing. The scopes and their shipped words are `ssh` (`ssh`, `host`), `kubernetes` (`k8s`, `kube`, `kubectl`) and `forward` (`forward`, `fwd`). `words` replaces one scope's list: up to 8 words of 1 to 24 lower-case letters, digits or `-` (capitals are read as lower case); `words = []` switches the scope's words off. A word belongs to the first scope that has it, in that order. A mistake is reported by `config check`, and the action `palette.scopes` lists the words in force. (**Not in release 2026.12.16**)

```toml
[palette.scopes.ssh]
words = ["ssh", "host", "box"]
```

### Advanced

| Key | Default | Saved by the Settings window to | What it does |
| --- | --- | --- | --- |
| `mux.column_presets` | `"0.33,0.5,0.66,1.0"` | app data | Widths (0.2 to 1.0 of the tab, comma separated) that layout.columns.cycle steps through |
| `workspace.name_adjectives` | `"quiet,brisk,amber,gentle,lucid,mellow,nimble,patient,rugged,silver,steady,sunny,swift,tidy,velvet,wild,woolly,bright,calm,clever,cosy,crisp,dapper,eager,fresh,golden,hardy,hazy,humble,jolly,keen,lively,mossy,narrow,open,plucky,proud,rosy,sandy,serene"` | app data | Adjectives (comma separated) for generated workspace names such as `quiet-harbor`. A `workspace.create` without a name, from any client, picks one adjective and one noun and never repeats a name in use. (**Not in release 2026.12.16**) |
| `workspace.name_nouns` | `"harbor,meadow,lantern,orchard,summit,willow,anchor,beacon,canyon,compass,delta,ember,fjord,glacier,grove,hollow,island,juniper,kettle,lagoon,marsh,nest,oasis,pebble,quarry,ridge,river,sparrow,thicket,tundra,valley,wharf,workshop,yard,atlas,bridge,cabin,dune,forge,garden"` | app data | Nouns (comma separated) for generated workspace names. An empty list falls back to the default. (**Not in release 2026.12.16**) |
| `mux.drop_preview_delay_ms` | `150` | app data | How long a dragged pane hovers over a target before its drop preview shows |
| `ui.sidebar_row` | `"{name}  {state}"` | config file | Row text of the `sidebar.rows` action for other clients, with {name}, {state}, {tabs}, {kind} and {host}; Seyal's own sidebar does not use it and the window does not list it |
| `term.title_template` | `"{title}"` | app data | Pane title text with {title}, {cwd}, {cwd_base}, {session}, {workspace}, {tab} and {host} |
| `term.font_fallback` | `""` | config file | Additional font family preference |
| `term.font_fallbacks` | `"JetBrains Mono,SF Mono,Menlo"` | config file | Comma-separated font family fallback chain when primary font is unavailable |
| `term.theme_file` | `""` | config file | Path to a terminal colour theme in any format accepted by theme.import |
| `term.theme_mode` | `"fixed"` | config file | fixed uses term.theme; auto switches between term.theme_light and term.theme_dark as the appearance a client reports changes. Their default names, light and dark, mean the app theme for that appearance |
| `term.theme_light` | `"light"` | config file | Theme (built-in or saved name) for a light appearance in auto mode |
| `term.theme_dark` | `"dark"` | config file | Theme (built-in or saved name) for a dark appearance in auto mode |
| `agents.wrappers` | `""` | app data | Wrapper process names (comma-separated or JSON array) to merge with manifest defaults for automatic agent detection |
| `agent.hook_post_tool` | `false` | app data | Install an agent hook that runs after every tool call, so an answered approval ends at once (one process per tool call; any finished tool ends a pending approval; reinstall hooks after changing it). (**Not in release 2026.12.16**) |
| `activity.ignore` | `""` | app data | Filter terminal programs by name with a comma-separated string. Release 2026.12.16 filters background programs from the activity list. Development filters foreground and background programs in **Activity**. In the inbox’s **Working** group, the filter applies to agent-associated background processes. Quit and pane-close confirmations still account for hidden background work. (**Not in release 2026.12.16** applies to those development views.) |
| `activity.show_args` | `false` | app data | Show a background process's full command line (credentials masked) instead of only its program name |
| `browser.executable` | `""` | app data | Browser the agent browser runs: a program name on PATH or a full path to any Chromium-family browser. Empty finds one (see docs/config.md) |
| `browser.headed` | `false` | app data | Open agent browsers as visible windows by default (browser.open headed:true does it for one) |
| `browser.allowed_schemes` | `"http,https,about,data"` | app data | URL schemes the agent browser may load (comma separated); add file to allow local files |
| `browser.extra_args` | `""` | app data | Extra command-line flags for the agent browser (space separated), e.g. a proxy or window size |
| `mcp.profile` | `"curated"` | app data | Tools the MCP server offers agents: a short curated set, or every action |
| `mcp.tools_allow` | `""` | app data | Extra action names (comma separated) to expose as MCP tools in the curated profile |
| `mcp.tools_deny` | `""` | app data | MCP tool names (comma separated) to hide from agents |
| `update.release_source` | `""` | app data | HTTPS address for manual and automatic window update checks. Empty uses the project’s GitHub releases. For a CLI override, pass `source` to `update.latest`. Direct changes with `settings.set` require the `approve` scope. The development branch holds configuration-file changes for approval. (**Not in release 2026.12.16** applies to file approval.) |
| `core.restore` | `"on"` | app data | Recreate the saved layout with new shells when the daemon starts |
| `core.restore_card` | `true` | app data | After a restart, ask once whether to start each program that can be resumed (nothing starts unless chosen) |
| `core.max_sessions` | `256` | app data | Most terminal sessions held at once (1 to 1024); a new one past it is refused with `busy`. Applies to the next session started |
| `core.max_connections` | `128` | app data | Most client connections held at once, one thread each (1 to 1024); one past it is refused with `busy`. Applies to the next connection |
| `core.max_waiting` | `96` | app data | Most requests served at once that wait for an event, a screen change or a timeout (1 to 512); one past it is refused with `busy`. Applies to new connections |

### Connections

Environment labels and protected targets (CONN-004). Labels themselves are the `[environments.<name>]` tables below. (**Not in release 2026.12.16**)

| Key | Default | Saved by the Settings window to | What it does |
| --- | --- | --- | --- |
| `connections.revoke_close_panes` | `false` | app data | When a grant is revoked or ends, also close the saved-host, ssh and Kubernetes panes it opened. Off keeps them; the forwards the grant opened are always closed (**Not in release 2026.12.16**) |
| `connections.protection` | `true` | app data | The one switch for protected targets (Settings > General > Connections). On: a paste of several lines, broadcast input and turning broadcast on reach a protected pane only after you confirm, and an agent's input or commands there need a grant issued with `protected:true` (`protected_target` otherwise). Ordinary typing is never intercepted. Off turns every protection off; labels still show (**Not in release 2026.12.16**) |
| `connections.remember_typed` | `true` | app data | Settings > General > Connections, "Remember hosts I type". On: when an `ssh` you typed in a local pane, or a host you opened by address, stays in front for 30 seconds, Seyal keeps its user, host, port, jump host and the paths of a key (`-i`) or config (`-F`) file in `typed-hosts.json` on this computer, at most 50. Off records nothing and hides what was remembered (`host.typed_list` returns none); it deletes nothing, so remove entries with `host.typed_remove` (**Not in release 2026.12.16**) |

**Environment labels** (`[environments.<name>]`, a file table like `[workspace_colors]`). Seyal ships `dev`, `staging` and `prod`; only `prod` is protected. A table with a shipped name changes it; any other lowercase name (letters, digits, `-`, `_`, up to 32 characters; at most 16 `[environments.*]` tables) adds one. Fields, all optional: `display` (shown text), `color` (`#RRGGBB`), `protected` (bool), `groups` (saved-host groups, matched without case) and `contexts` (Kubernetes context names, matched exactly). A table with a bad field is left out whole and reported by `config check`. A saved host's own `environment` (`host.add` / `host.edit`) wins over its group; an ssh pane opened on the same destination as a saved host takes that host's label; a pane opened with `kube.open_pane` takes the label listing its context. The pane keeps its label across attach, restart and live handoff. `connections.environments` lists the labels in force. (**Not in release 2026.12.16**)

```toml
[environments.prod]
display = "Production"
groups = ["Production"]
contexts = ["prod-eu"]

[environments.dr]
color = "#225588"
protected = true
```

### Kubernetes

Used by `kube.contexts`, `kube.open_pane` and `kube.pane_context` (see [runtime](runtime.md#kubernetes-contexts)). They are not shown in the Settings window. (**Not in release 2026.12.16**)

| Key | Default | Saved by the Settings window to | What it does |
| --- | --- | --- | --- |
| `kube.kubectl_path` | `"kubectl"` | app data | The kubectl Seyal runs: `kubectl config view` to list contexts (it reads only local files, runs no auth plugin and never calls a cluster), and, only when a person or a granted agent asks, `get pods` and the pod panes of `kube.exec_pane`, `kube.logs_pane` and `kube.port_forward`: a name looked up on PATH or an absolute path (**Not in release 2026.12.16**) |
| `kube.kubeconfig` | `""` | app data | Kubeconfig files to read, separated by `:` like `KUBECONFIG` (`~/` is the home folder). Empty uses `KUBECONFIG` from Seyal's environment, else `~/.kube/config` (**Not in release 2026.12.16**) |
| `kube.tools` | `"kubectl,k9s,helm,oc"` | app data | Program names (comma separated or a JSON array; matched by name) whose context `kube.pane_context` reads from their start environment when one runs in front of a pane's shell. Add the cluster tools you use (**Not in release 2026.12.16**) |
| `kube.context_env` | `""` | app data | Environment variable names (comma separated) that name the context in your setup, checked before the kubeconfig's current context. Empty: none (**Not in release 2026.12.16**) |
| `kube.exec_shell` | `"sh"` | app data | The command `kube.exec_pane` runs in a pod when the caller names none, split on spaces (no shell expands it). The default `sh` exists in almost every image; use `bash` or `/bin/ash` where you prefer (**Not in release 2026.12.16**) |
### SSH keys

Used by `sshkey.list`, `sshkey.generate`, `sshkey.add_to_agent` and `host.install_key` (see [runtime](runtime.md#ssh-keys)). They are not shown in the Settings window. (**Not in release 2026.12.16**)

| Key | Default | Saved by the Settings window to | What it does |
| --- | --- | --- | --- |
| `remote.ssh_key_dir` | `"~/.ssh"` | app data | The folder Seyal lists SSH keys from (`~/` is the home folder): each `*.pub` with its private key beside it. Seyal never opens the private key (**Not in release 2026.12.16**) |
| `remote.ssh_keygen_path` | `"ssh-keygen"` | app data | The ssh-keygen Seyal runs to describe keys and, in a pane, to create one: a name looked up on PATH or an absolute path (**Not in release 2026.12.16**) |
| `remote.ssh_copy_id_path` | `"ssh-copy-id"` | app data | The ssh-copy-id `host.install_key` runs in a pane to install a public key on a saved host: a name looked up on PATH or an absolute path. When it is not found, one documented POSIX sh command through ssh is used (**Not in release 2026.12.16**) |
| `remote.ssh_add_path` | `"ssh-add"` | app data | The ssh-add Seyal runs to list agent keys and, in a pane, to add one: a name looked up on PATH or an absolute path (**Not in release 2026.12.16**) |

### Limits

Set these limits in the config file. Some also appear in Settings, such as the timeline limits under Advanced.

| Key | Default | Saved by the Settings window to | What it does |
| --- | --- | --- | --- |
| `activity.min_age_secs` | `2` | app data | Minimum runtime in seconds (0 to 60) before `activity.state` lists a foreground program. Background programs skip this age check. (**Not in release 2026.12.16**) |
| `activity.max_items` | `100` | app data | Most agents and most background items activity.state reports |
| `runs.enabled` | `true` | app data | Save bounded run metadata in the private service state directory. Turn off to keep new run history in memory. Changing this setting requires approval. |
| `runs.save_text` | `false` | app data | Save up to 500 characters of a prompt or reported reply after redaction. Does not retain terminal screen or transcript text. Changing this setting requires approval. |
| `runs.git_evidence` | `false` | app data | Keep private Git refs and snapshots for verified checkouts. This may retain uncommitted files until pruning. Changing this setting requires approval. |
| `runs.max_age_days` | `30` | app data | Offer unpinned ended runs older than this many days for pruning. Accepts 1 to 3,650. Changing this setting requires approval. |
| `runs.max_records` | `256` | app data | Target number of recent run records after pruning. Live and pinned runs count and stay protected. Accepts 1 to 2,048. Changing this setting requires approval. |
| `runs.max_bytes` | `33554432` | app data | Run metadata byte limit used by pruning, excluding Git objects. Live and pinned runs stay protected. Accepts 65,536 to 1,073,741,824. Changing this setting requires approval. |
| `runs.quiet_secs` | `900` | app data | Flag a working run after this many seconds without activity. The run keeps going. Accepts 30 to 86,400. |
| `agent.report_ttl_secs` | `120` | app data | How long a reported agent state overrides observation |
| `agent.settle_ms` | `1500` | app data | How long a recognised idle prompt must remain still before the agent reads as idle (**Not in release 2026.12.16**) |
| `agent.wait_max_secs` | `900` | app data | The longest a reported approval or question keeps an agent blocked when no hook reports it answered. (**Not in release 2026.12.16**) |
| `agents.detect_interval_ms` | `1000` | app data | How often the supervisor checks for auto-detectable agents; 0 disables detection |
| `browser.max_instances` | `4` | app data | Most agent browsers open at once |
| `jobs.retention_secs` | `3600` | app data | How long a finished job and its log are kept (a job may override) |
| `state.backup_days` | `90` | app data | Days Seyal keeps the older copies it leaves beside its saved files (`.vN.bak`, `.corrupt-*`, `.prev` and `more.json.pre-split`) before removing them, at start and every hour. Range 0 to 3650; 0 keeps them for ever. The saved files themselves are never removed, and `privacy.delete` still removes the copies at once. After a copy expires, `state.rollback` for that file has nothing to restore. (**Not in release 2026.12.16**) |
| `env.refused_names` | `""` | app data | Environment variable names (comma-separated or a JSON array; a trailing `*` means every name starting with it, any case) that a workspace's `env` and `terminal.pane_env` may not set, in addition to the fixed list Seyal always refuses (`SEYAL_*`, `LD_*`, `DYLD_*`, `PATH`, `HOME`, `SHELL`, `TERM` and shell or runtime start-up variables). It can only add: no setting or file removes the fixed list. An entry that is not a variable name is reported by `config.check`. (**Not in release 2026.12.16**) |
| `mux.minimum_pane_cells` | `8` | app data | Minimum width and height for pane resize operations |
| `remote.activity_max_bytes` | `4194304` | app data | Largest size of `remote-activity.jsonl` (64 KiB to 64 MiB); oldest entries dropped first (**Not in release 2026.12.16**) |
| `remote.transfer_max_bytes` | `4294967296` | app data | Largest file one upload or download may move (1 MiB to 4 GiB); a larger file is refused before any byte is sent (**Not in release 2026.12.16**) |
| `remote.activity_max_days` | `90` | app data | Days an entry of `remote-activity.jsonl` is kept (1 to 3650) (**Not in release 2026.12.16**) |
| `remote.ssh_config_path` | `""` | app data | OpenSSH client config that `host.import_ssh_config` reads when no path is given (empty: `~/.ssh/config`). A file other than `~/.ssh/config` is passed to ssh with `-F` when an imported host connects (**Not in release 2026.12.16**) |
| `remote.stale_secs` | `60` | app data | A remote host not heard from for this long is reported stale |
| `term.bell_min_interval_ms` | `1000` | app data | Minimum gap between bell announcements per session |
| `term.scrollback_bytes` | `10000000` | app data | Scrollback limit per pane in bytes |
| `timeline.pane_bytes` | `4194304` | app data | Most memory one pane's timeline may use in bytes, counting the last screen it holds (estimated) and its state segments; the oldest snapshots go first (needs consent: a person must change it). (**Not in release 2026.12.16**) |
| `timeline.snapshot_interval_secs` | `10` | app data | Fewest seconds between two interval snapshots of one pane (needs consent: a person must change it). (**Not in release 2026.12.16**) |
| `timeline.total_bytes` | `33554432` | app data | Most memory all timelines together may use in bytes, counted the same way; the oldest snapshots go first, then held screens, then old segments (each pane keeps one) (needs consent: a person must change it). (**Not in release 2026.12.16**) |

## Process icons

**Not in release 2026.12.16.** The manifest and settings below are for the development branch.

The tile in front of a tab or pane says what runs in it. The shipped default in `crates/seyal-term/src/process_icons.txt` defines one entry per line with a glyph, a `#RRGGBB` colour and bare program names in lower case. `ui.process_icons` adds entries in the same format separated by `;`, and Seyal checks those entries first. An unrecognized program gets a run glyph with one of eight colours selected by its name. Names can share a colour. Lines starting with `@` describe other tile types.

- `@kind glyph #RRGGBB` sets the tile of something that is not a program: `notice`, `problem`, `action`, `host` and the file status hues `file-m`, `file-a`, `file-d`.
- `@marker FILE glyph` gives a shell at its prompt the tile of its project (`ui.process_icons_context`). Seyal looks in the shell's folder, then each folder above it, up to the repository root or your home folder (never into it), for a file named `FILE` (`*.tf` matches an ending) and uses the nearest hit; earlier lines win inside one folder. The tile takes the hue of the entries for that glyph. Shipped: `Cargo.toml` Rust, `package.json` Node, `pyproject.toml` `requirements.txt` `setup.py` Python, `go.mod` Go, `Gemfile` Ruby, `pom.xml` `build.gradle` Java, `Dockerfile` `compose.yaml` container, `*.tf` cloud, `.git` git; anywhere else the shell tile. Answers are cached per folder and refreshed in the background; nothing is read while drawing.
- A program name written `program+subcommand` (for example `cargo+test`) matches that program run with that subcommand: the tile is the entry's and the sidebar names the pair, `cargo test`. It is data like every other entry, so `ui.process_icons = "test #2fa36b make+check"` adds one.
- `@launcher NAME [WORD…]` names a program that runs another, so the tile is the one of the program it runs: `uv run`, `uvx`, `npx`, `bunx`, `pnpm dlx`, `poetry run`, `bundle exec`, `sudo`, `env`, `time`, `nohup` and `watch` are shipped. Options, `VAR=value` words and bare numbers in between are skipped; the command is the next word. Core gives the window the executable basename and the first few argument words as `process_argv` in `panel.state` for a foreground tool, whether a pane starts it directly or a shell runs it. These words are masked and limited to eight words of 64 characters. For a tool launched directly, the words are available only to the person’s own client. Identified agents use their kind’s tile. The window uses these words only to match the process tile. The subtitle shows the program Core names, for example `uv`.

- Agent kinds. Agent rows and their panes use the agent kind’s tile. A tab uses its focused pane’s tile. The built-in agent kinds have distinct monograms and colours. Git and Rust use their project logomarks. Node, Python, Go, Ruby and Java use pictograms. SSH, SFTP, SCP and Mosh use a key glyph. Use `monogram-` followed by one or two ASCII letters to define a lettered mark. Add an entry in `ui.process_icons` to change a mark or colour, for example `monogram-py #3f7fbf mypy`. An unrecognized agent kind uses the common agent glyph. An unrecognized program uses the run glyph.

Example: `ui.process_icons = "branch #ef6a3a jj; test #2fa36b mytests; @notice bell #7c8496; @marker Makefile build; @launcher doas"`.
