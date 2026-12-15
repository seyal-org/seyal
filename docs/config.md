# Config file, themes and agent hooks

**File**: `$SEYAL_CONFIG`, else `~/.config/seyal/config.toml` (TOML, `version = 1`). Every setting is one entry of
`settings::DEFS` (`[term] font_size = 14`); documented defaults: [config.example.toml](config.example.toml)
(`seyal-term --ctl config init` writes it, never overwriting). Precedence: default < file < runtime `settings.set`.
A bad entry is reported (line, field, message) and its default stays; a syntax error applies nothing and keeps the
last good settings. The runtime polls the file every 2 s; "Reload configuration" in the palette (`config.reload`) is explicit.

`seyal-term --ctl config init | check | print [--changed] | path | reload` (`check` exits 1 on problems; init/check/path
work with no app running). Actions: `config.init/check/print/path/issues/reload`. Term shows the first problem as a note.

**Keys**: `[keys] split_right = "cmd+d"`, or `"none"` to switch the name's core default off. A name is an action id or one
of the short names listed in the example file. Sequences use spaces (`"ctrl+b d"`). Precedence: default < file < `keys.bind`.
Limit: Term's fixed leader shortcuts (docs/term-keys.md) are not in the registry, so `"none"` cannot disable them.

**Theme**: `term.theme = "auto"` (default) follows Ghostty's config (`theme = light:X,dark:Y`, theme files, colour lines),
else the system appearance (macOS `defaults`, GNOME `gsettings`); Term reports its window appearance and reacts to changes.
`dark`/`light` are built in; `shell` applies no palette of ours. `term.theme_file` overrides. Default ANSI palettes are
tested for 4.5:1 contrast on the default background.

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
`$SEYAL_CLI agent report <state>`; `seyalctl agent report <working|idle|blocked|done>` exists and a pane's shell gets `SEYAL_CLI` when `seyalctl` is found.
The Codex event names are unverified against a live Codex.
