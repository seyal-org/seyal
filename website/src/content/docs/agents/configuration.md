---
title: Agents and configuration
description: How an agent reads Seyal's settings, checks a config file and changes it safely.
---

This page is for agents and the people who write them. It shows how to find out what can be configured, how to change it, and what an agent must leave to a person. For the human view, see [Customize Seyal](/configure/customize/). A shorter version in plain Markdown for agent instructions is [configuration for agents](https://github.com/seyal-org/seyal/blob/main/docs/configuration-for-agents.md).

The examples use `seyal --ctl`. With the separate headless runtime use `seyalctl`; the output is the same. The outputs below were captured from a headless runtime started with an empty private home and state, so paths show that test's folder.

## Learn what can be configured

Ask the running Seyal, never a remembered list. Settings differ between versions.

1. Find a setting by words: `settings.list` takes `query` and `limit`.

   ```sh
   seyal --ctl settings.list '{"query":"cursor","limit":3}'
   ```

   Each row has `key`, `value`, `default`, `type`, `portable`, `source` and `description`. From the run, the first three rows were `terminal.click_to_move_cursor` (a bool, not portable), `term.cursor_style` (`{"choice":["block","bar","underline"]}`, portable) and `term.cursor_blink` (a bool, portable).

2. Ask for the presentation to learn the label, the control and whether a person must decide (**Not in release 2026.12.16**):

   ```sh
   seyal --ctl settings.get '{"key":"term.cursor_style","presentation":true}'
   ```

   `presentation` holds `label` ("Cursor shape"), `control` (`segmented`), `section`, `help`, `consent` and `readonly`.

3. For the exact shape of an action, use `api.schema` with the action name. It returns the inputs, the scope the caller needs and whether the action changes anything. The result is always listed as `json`: its fields are not declared, so check that a field is there before you use it.

   ```sh
   seyal --ctl api.schema '{"action":"config.validate"}'
   ```

   The run reported scope `read`, inputs `text` and `path`, and `mutating: false`. `api.schema` describes actions, not setting values: valid values for a setting are in its row's `type` (a number range or the list of choices).

4. To find an action by what it does, use `actions.search` with a `query`. `brief:true` returns short rows without the long technical text (**Not in release 2026.12.16**). Each row says whether you can run it: `available` is `false`, with `unavailable_reason`, when your grant refuses the action; add `available:true` to list only the ones you can run. (The check against your grant is **Not in release 2026.12.16**.)

A row's `portable` tells you where the Settings window and `"config":true` save a change: `true` means into the config file, `false` means into Seyal's app data. Any setting can be written in the config file by hand.

## Change a setting at run time

```sh
seyal --ctl settings.set '{"key":"term.cursor_style","value":"bar"}'
```

The value is checked against the setting's type. A wrong value is refused with `invalid_params` and exit 2, for example `term.font_size must be an integer in 6..=72`. An unknown key is `not_found` with exit 5. A setting changed this way is not written to the file. To also save a portable setting in the config file, add `"config":true`; the call refuses non-portable settings. Writing the file keeps comments and order, replaces it atomically and keeps a symlink in place. `settings.reset` with a `key` undoes a change (add `"config":true` to remove it from the file); resetting a whole section or everything needs `"confirm":true`.

## Edit the config file safely

The MCP profile can read settings and configuration, validate text and read key bindings, but its actions cannot change them. In a run with the profile granted, `settings.get` and `config.validate` worked and these were refused:

```text
settings.set -> denied: settings.set is not among the actions this grant allows
config.reload -> denied: config.reload is not among the actions this grant allows
```

When you edit the file yourself, follow this order:

1. Get the path: `seyal --ctl config path`.
2. Read the current file and change only the lines you mean to.
3. Prepare the whole new text of the file.
4. Validate the new text without applying it. Pass it as `text`; this works on a fresh install:

   ```sh
   seyal --ctl config.validate '{"text":"version = 1\n\n[term]\ncursor_style = \"bar\"\nfont_size = 16\n"}'
   ```

   The run answered `{"errors":[],"held":[],"keys":[],"ok":true,"source":"<text>","values":{"term.cursor_style":{"line":4,"value":"bar"},"term.font_size":{"line":5,"value":16}},"workspace_colors":{}}`. A bad value answers `"ok":false` with the field, line and message, for example `term.cursor_style must be one of ["block", "bar", "underline"]` on line 3. Validating a file by `{"path":...}` only works for folders listed in the `files.roots` setting, which is empty by default, so use `text` unless you have set it.
5. Write the text to a new file in the same folder whose name ends in `.toml` (for example `config-new.toml`), then rename it over the real one (`mv`), which replaces it in one step. Seyal applies it within a couple of seconds, or at once with `seyal --ctl config reload`. A consent setting (see below) is not applied this way.
6. Confirm: `seyal --ctl config.origin '{"key":"term.cursor_style"}'` answered `"from":"config"` with the file and line, and `seyal --ctl config print --changed` lists what differs from the defaults.

Keep the file valid TOML starting with `version = 1` and under 64 KiB. A syntax error applies nothing. `config.issues` also lists consent changes held for approval (and the `held` field of `config.validate` and `config.check`), and `config check` on the command line prints them (**Not in release 2026.12.16**); `config check` on the command line and `config.issues` list key entries that are not allowed in the file. An entry with a bad value is skipped and reported by `config.issues`; that setting keeps the value it has now. If you change a file a person edits, do not remove their comments or settings you did not mean to change.

## What an agent must not decide alone

These settings are a person's choice: `mcp.grant`, `update.auto_check`, `update.release_source` and every `timeline.` setting. Changing one through an action needs the `approve` scope, which no agent profile or token has, and so does saving anything with `"config":true`. Ask the person, and show the exact line you want to change.

**Not in release 2026.12.16:** a consent setting is not applied from the config file alone. When the file asks for a different value, Seyal keeps the approved one, raises an approval request, and lists the change in `config.issues` as held for approval. A real run reported `"held":"approval"` with the message `held for approval: the config file sets “Screen history” to on; the current value stays until it is approved (request r1)`; after a "no" the same entry read `"held":"declined"`, and after an approval of another key (`timeline.states`) the value changed. Only a caller holding `approve` can answer it; agents and tokens never hold it. A remembered "no" is not asked again for the same file content, and a changed value asks again after a 10-minute pause per key (kept in memory, so after a service restart one change asks at once). Do not write these settings into the file hoping they apply: they will wait for the person.

Programs started inside a Seyal pane or managed job without a valid token are limited to reading and typing in their own pane. A pane's own token keeps its own scopes. A tool you start in a pane, such as an MCP server, must inherit the pane's environment (`SEYAL_PANE_TOKEN`); it finds the socket itself. A person who wants to change settings runs `seyal --ctl` (or `seyalctl` with the headless runtime) from a terminal outside Seyal, or uses the Settings window. Any token is refused for `keys.*` writes, and a `[keys]` entry naming an action that approves, administers or changes settings, approvals or access is ignored and listed in `config.issues` as not allowed in the config file. (Not in release 2026.12.16)

Not covered, because Seyal runs as the user: a program that deliberately detaches from its pane, another login or system job, malware running as the user, and edits to Seyal's own state files. People should treat an agent with shell access carefully, give agents the narrowed MCP profile, and review the diff of their config file. See [What Seyal protects](/configure/security/).

Seyal's own stores in the state folder (settings, layout, tokens, key bindings, saved themes) are off limits to file actions. Use the typed actions instead: `settings.set`, `keys.bind`, `theme.apply`.

## Key bindings, themes and the palette

- `[keys]` in the file binds or switches off shortcuts by action id. `keys.list` and `keys.doctor` show the effective map and conflicts; `keys.bind` changes it at run time.
- `theme.list` shows the built-in and saved themes, `font.resolve` the font in use and where it came from.
- `[actions."pane.split"]` tables change how a command appears in the palette: `title`, `description`, `group`, `visibility`, `keywords`, `popular`, and the form hints `form`, `fields`, `require`, `preset` and `variants`. The whole table is **Not in release 2026.12.16**. `actions.search` returns the result as `presentation`.

## If something fails

Exit status 2 is invalid parameters, 4 permission denied, 5 not found. `config check` exits 1 when the file has problems; a change held for approval alone exits 0 (**Not in release 2026.12.16**). After any failed write, read the state back (`config print`) before trying again.
