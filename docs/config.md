# Config file, themes and agent hooks

**File**: `$SEYAL_CONFIG`, else `~/.config/seyal/config.toml` (TOML, `version = 1`). Every setting is one entry of
`settings::DEFS` (`[term] font_size = 14`); documented defaults: [config.example.toml](config.example.toml)
(`seyal-term --ctl config init` writes it, never overwriting). Precedence: default < file < runtime `settings.set`.
A bad entry is reported (line, field, message) and its default stays; a syntax error applies nothing and keeps the
last good settings. The runtime polls the file every 2 s; "Reload configuration" in the palette (`config.reload`) is explicit.

**Consent settings are not applied from the file alone.** The ten consent keys (`mcp.grant`, `update.auto_check`, `update.release_source`, `timeline.*`) keep the value a person last approved. When the file asks for another, Core holds the change, raises an approval request ("The config file changes ... Apply this change?") and lists it in `config.issues` and `config check` as held for approval; answer it in the window or with `request.answer`. A no is remembered until the file value changes again (a different value then asks at most once per 10 minutes). The approved values come from the settings store (never the file); see [upgrade](upgrade.md) for a value only the file had set. Every other setting applies as before. [design](design/consent-hardening.md)

`settings.get` and `settings.list` rows carry a `presentation` object when asked with `presentation:true` (section, label, help,
control kind, option labels, unit, group, `consent`, `readonly` for records the program writes, `file_only`). The whole presented list is about 75 KB and fits one reply; `offset` and `limit` take a page if wanted (no total or cursor: a page shorter than `limit` is the last). The `section` filter matches the key's first part (`ui`, `term`), while `presentation.section` is the window's section; free-text `query` matches labels and help, and colour/color alike. These come from `settings_meta.rs`, so any client draws the same
settings window. A setting with no entry there appears in Advanced with its registry description as help.

**Config file only.** Resource limits a person rarely tunes carry `file_only:true` in `presentation`, and the settings window does not list them (nor find them by search). They remain ordinary settings: `settings.get/set`, the tool server, `config.example.toml` and the config file all still use the same keys. In the file: `term.scrollback_bytes`, `timeline.pane_bytes`, `timeline.total_bytes`, `timeline.snapshot_interval_secs`, `mux.minimum_pane_cells`, `activity.max_items`, `browser.max_instances`, `agents.detect_interval_ms`, `agent.report_ttl_secs`, `agent.wait_max_secs`, `jobs.retention_secs`, `remote.stale_secs` and `term.bell_min_interval_ms` (config file only).

`seyal-term --ctl config init | check | print [--changed] | path | reload` (`check` exits 1 on problems; init/check/path
work with no app running). Actions: `config.init/check/print/path/issues/reload`. Term shows the first problem as a note.

Window appearance and terminal theme palette commands, sidebar resizing, and edits to portable visual
settings in the Settings palette save to the active TOML file. Back up or Stow that file. If it is a
symlink, Seyal edits the destination and keeps the link. CLI and MCP clients can opt in with
`settings.set {key, value, config:true}` for a portable key. The `settings.get` response exposes
`portable`. An active legacy `config.conf` remains readable. Move its settings to `config.toml` to
save appearance from the window.

```toml
version = 1

[ui]
appearance = "system"
sidebar_mode = "workspaces"
sidebar_spacing = 7
pane_header = "minimal"
show_pane_header = true
pane_gap = 2

[workspace_colors]
Development = "#439288"
```

The colour entry matches the exact workspace name on each machine. Right-click a workspace and choose
**Change Color…** to save the entry. Clear the field and apply to reset it. A colour set only in local
layout state through the API takes priority until you change that workspace's colour in the window.

**Keys**: `[keys] split_right = "cmd+d"`, or `"none"` to switch the name's core default off. A name is an action id or one
of the short names listed in the example file. Sequences use spaces (`"ctrl+b d"`). Precedence: default < file < `keys.bind`.
Limit: Term's fixed leader shortcuts (docs/term-keys.md) are not in the registry, so `"none"` cannot disable them. An action that holds `approve` or `admin`, or that changes settings, approvals or access (`settings.set`, `core.stop`, ...), is reported in `config.issues` as not allowed in the config file and ignored; `keys.bind`, `keys.unbind`, `keys.reset` and `keys.preset` refuse any token.

**Command names**: the palette shows customer titles and descriptions that Core ships as data
(`crates/seyal-core/src/action_catalogue.toml`: title, one-line description, group, visibility `primary`,
`advanced` or `automation`). An action the catalogue does not list gets a verb-first title generated from its id
(`pane.split_auto` reads "Split auto pane") and `advanced` visibility (`automation` for read-only and input
actions). Override any field, or add keywords, per action id; a bad value is ignored and the default stays:

```toml
[actions."pane.split"]
title = "Slice Pane"
keywords = ["carve"]
[actions."pane.close"]
visibility = "advanced"
```

`popular = true` in the catalogue marks the commands the empty palette suggests. The palette starts without advanced
commands (agent-to-agent orchestration such as `agent.start` and `agent.handover` is advanced); "Show advanced" (Tab) lists them and turns off when the palette closes unless `palette.keep_advanced` is true.
Parameter arguments carry a `kind` (`pane`, `tab`, `workspace`, `session`, `agent`, `folder`) so a client can offer a picker; the
action decides what `from`, `to`, `parent` and `target` refer to. An `[actions."id"]` entry may also set the form hints a
client uses: `form` (`run` runs at once, `ask` always asks), `fields` (optional parameters to ask), `require` (parameters
to ask even when the current pane could fill them), `preset` (values filled in) and `variants` (extra rows such as
"Split Pane Down", each with a `title`, `description` and `preset`). `actions.search` takes `brief: true` for rows
without `args`, `params` and the long technical text (the full row comes from the same search by id), and `offset` to page.

`actions.list` and `actions.search` return this as an additive `presentation` object (the row's `id` stays the
automation name scripts use). `actions.search` also returns `shortcuts` from the live key table, `unavailable_code` with a reason
(`needs_scope`, `needs_context`, `nothing_to_reopen`, `only_one_tab`, `only_one_pane`) and accepts
`visibility: [..]` to filter.

**Theme**: `term.theme = "auto"` (default) follows Ghostty's config (`theme = light:X,dark:Y`, theme files, colour lines),
else the system appearance (macOS `defaults`, GNOME `gsettings`); Term reports its window appearance and reacts to changes.
`dark` and `light` are built in. `shell` uses the terminal engine's defaults. Set `term.theme_file` to a theme file
in any format accepted by `theme.import`. Default ANSI palettes are tested for 4.5:1 contrast on the default background.

Ghostty-format colour files support RGB foreground, background and cursor, named colours, all 256 palette indices,
and `palette-generate` / `palette-harmonious` through the pinned libghostty-vt 0.2.2 API. Explicit palette entries
take precedence over generated ones. Cursor colours that depend on the cell and other UI-specific options are
outside the terminal colour import. [Ghostty colour option reference](https://ghostty.org/docs/config/reference#palette)

**Appearance** is independent of the terminal palette. Set `ui.appearance` to `system`, `light` or `dark`.
`ui.light_palette` selects Light or Sand. `ui.dark_palette` selects Graphite or Aurora. Use `ui.accent`,
`ui.workspace_colors` and the `ui.status_*` keys to override the supplied colours.
Right-click a workspace and choose **Change Color…** to set an individual workspace swatch.
See [workspace navigation](panels.md) for labels, status colours and rename shortcuts.
`ui.pane_header` selects `minimal`, `compact` or `detailed`. The command palette calls these
**Pane Headers: Single Line**, **Pane Headers: Two Lines** and **Pane Headers: Three Lines**.
Use **Show Pane Headers** or **Hide Pane Headers** to set `ui.show_pane_header`.
Use `ui.show_pane_cwd`, `ui.show_process`,
`ui.show_pane_status` and `ui.show_process_icon` for directory, foreground executable, agent status,
and process icon visibility.
The command palette has **Pane Signals: Quiet**, **Full** and **Classic**. `ui.pane_signals` is `quiet`
(default), `full` or `classic`. Quiet marks a pane that needs you or failed with a state-coloured edge and
header tint, and a static top line while an agent works. Classic shows only the header status. Full adds a
soft ring just inside the edge of those panes. While the window is visible and focused, the halo of a pane that needs you
pulses and a light moves along a working pane's top line. The motion runs on the GPU at about 30 frames a
second, for at most four panes at once (others show the same marks standing still), and draws no frames when
no pane is in those states. It is off, leaving the static marks, when `term.reduced_motion` or
`term.animations = false` applies, when the OS asks for reduced motion, or in high contrast. Either way the
header status is a ring with a glyph (a dot for working, a solid disc for running) and the status word,
which is dropped in very small panes, so no state is colour alone, and the focused pane has a brighter neutral
outline of the same single width.
`ui.status_item` (default `true`, macOS) shows the Seyal icon in the menu bar: the agents that need you with a
count, the agents with their workspace and state, the newest notices and the notification centre's actions, Keep
Mac Awake, New Workspace, Open Seyal, Settings and Quit. It is redrawn only when its content changes (from the
state events the window already receives; there is no timer) and lives in the window's process, so it is gone
once the window has closed. Agent, workspace and notice text passes `text_safe` before it reaches the menu.
`ui.toasts` controls pop-up notices: `important` (default) pops up only errors and questions that need a
person, `all` also shows short confirmations that fade after a few seconds, and `off` shows no pop-up, takes no
focus and makes no sound, keeping every notice in the notification centre with a count. Errors and questions
stay until dismissed and are announced to assistive technology. With toasts off, approvals and
questions show as the needs-you mark and in the notification centre, and open only when asked for.
Use `ui.text_size`, `ui.sidebar_width`, `ui.sidebar_padding`, `ui.sidebar_spacing`, `ui.pane_padding`,
`ui.pane_gap`, `ui.window_inset` (macOS: side margin so the rounded window corners do not clip a pane; 0 turns it off, full screen has none), `ui.border_width`, `ui.corner_radius` and `ui.pane_radius` to adjust the interface.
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

`timeline.states` (default on), `timeline.snapshots` (default off), `timeline.scope`, `timeline.snapshot_interval_secs`, `timeline.pane_bytes`, `timeline.total_bytes` and `timeline.max_age_mins` control the in-memory [pane timeline](timeline.md); screen snapshots are opt-in.

**Update check** (`[update]`). Seyal sends no telemetry. The check is one plain `GET` of the latest-release document, with
no identifier beyond the User-Agent `seyal-update-check`, a 10 s limit and a 256 KiB cap, over https only. It runs only
when you ask (palette: *update: check for updates*, or `seyal-term --ctl update.latest ['{"source":"https://…"}']`, which
prints the reply and exits 2 on failure) or, once you set `update.auto_check = true` (default `false`), at most once a day
on start (`update.last_check_status` holds the UTC date; it lives in the settings store, not in `config.toml`). `update.release_source`
replaces the default `https://api.github.com/repos/seyal-org/seyal/releases/latest`; the `--ctl` form takes its source from
its own argument, since it starts no runtime. The notice shows only a tag that parsed as a calendar date, and says to run
`brew upgrade --cask seyal`: Homebrew stays the installer, nothing is downloaded or installed. A newer release stays on the
banner line; "up to date" and failures (offline, timeout, rate limit, bad answer) are a short toast for a manual check and
silent for the automatic one. A build without a release version (a development build) is never told to upgrade. The check
lives in `seyal-term`, so Core and `seyalctl` still make no network calls. Linux builds link the system OpenSSL for it.
