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

3. For the exact shape of an action, use `api.schema` with the action name. It returns the inputs, the scope the caller needs and whether the action changes anything.

   ```sh
   seyal --ctl api.schema '{"action":"config.validate"}'
   ```

   The run reported scope `read`, inputs `text` and `path`, and `mutating: false`. `api.schema` describes actions, not setting values: valid values for a setting are in its row's `type` (a number range or the list of choices).

4. To find an action by what it does, use `actions.search` with a `query` and `brief:true`.

A row's `portable` tells you where a change is saved: `true` means it can be written to the config file, `false` means Seyal keeps it in its app data.

## Change a setting at run time

```sh
seyal --ctl settings.set '{"key":"term.cursor_style","value":"bar"}'
```

The value is checked against the setting's type. A wrong value is refused with `invalid_params` and exit 2, for example `term.font_size must be an integer in 6..=72`. An unknown key is `not_found` with exit 5. A setting changed this way is not written to the file. To also save a portable setting in the config file, add `"config":true`; the call refuses non-portable settings. Writing the file keeps comments and order, replaces it atomically and keeps a symlink in place. `settings.reset` with a `key` undoes a change (add `"config":true` to remove it from the file); resetting a whole section or everything needs `"confirm":true`.

## Edit the config file safely

Only a person's tools or your own file tools can write whole files: the MCP profile can read settings and configuration, validate text and read key bindings, but it cannot change them. In a run with the profile granted, `settings.get` and `config.validate` worked and these were refused:

```text
settings.set -> denied: settings.set is not among the actions this grant allows
config.reload -> denied: config.reload is not among the actions this grant allows
```

When you edit the file yourself, follow this order:

1. Get the path: `seyal --ctl config path`.
2. Read the current file and change only the lines you mean to.
3. Write the whole new text to a file in the same folder whose name ends in `.toml` (for example `config-new.toml`), not over the real file.
4. Validate that file without applying it:

   ```sh
   seyal --ctl config.validate '{"path":"/path/to/config-new.toml"}'
   ```

   A good file answers `"ok":true,"errors":[]` and lists the values it would set with their line numbers. A bad value answers `"ok":false` with the field, line and message, for example `term.cursor_style must be one of ["block", "bar", "underline"]` on line 3. To check text you have not written yet, pass `{"text":"..."}`.
5. Rename the file over the real one (`mv`), which replaces it in one step. Seyal applies it within a couple of seconds, or at once with `seyal --ctl config reload`.
6. Confirm: `seyal --ctl config.origin '{"key":"term.cursor_style"}'` answered `"from":"config"` with the file and line, and `seyal --ctl config print --changed` lists what differs from the defaults.

Keep the file valid TOML starting with `version = 1` and under 64 KiB. A syntax error applies nothing. An entry with a bad value is skipped and reported by `config.issues`. If you change a file a person edits, do not remove their comments or settings you did not mean to change.

## What an agent must not decide alone

These settings are a person's choice: `mcp.grant`, `update.auto_check`, `update.release_source` and every `timeline.` setting (**Not in release 2026.12.16**). Changing one through an action needs the `approve` scope, which no agent profile or token has, and so does saving anything with `"config":true`. Do not work around this by writing them into the config file: the file is the person's, and a file entry applies without that check. If one seems needed, ask the person and show the exact line. The settings list also marks them: `presentation.consent` is `true` (**Not in release 2026.12.16**).

Also off limits to file actions are Seyal's own stores in the state folder (settings, layout, tokens, key bindings, saved themes). Use the typed actions instead: `settings.set`, `keys.bind`, `theme.apply`.

## Key bindings, themes and the palette

- `[keys]` in the file binds or switches off shortcuts by action id. `keys.list` and `keys.doctor` show the effective map and conflicts; `keys.bind` changes it at run time.
- `theme.list` shows the built-in and saved themes, `font.resolve` the font in use and where it came from.
- `[actions."pane.split"]` tables change how a command appears in the palette: `title`, `description`, `group`, `visibility`, `keywords`, `popular`, and the form hints `form`, `fields`, `require`, `preset` and `variants` (**Not in release 2026.12.16**). `actions.search` returns the result as `presentation`.

## If something fails

Exit status 2 is invalid parameters, 4 permission denied, 5 not found. `config check` exits 1 when the file has problems. After any failed write, read the state back (`config print`) before trying again.
