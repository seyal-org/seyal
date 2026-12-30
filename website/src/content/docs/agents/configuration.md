---
title: Agents and configuration
description: How an agent reads Seyal's settings, checks a config file and changes it safely.
---

This page is for agents and the people who write them. It shows how to find out what can be configured, how to change it, and what an agent must leave to a person. For the human view, see [Customize Seyal](/configure/customize/). A shorter version in plain Markdown for agent instructions is [configuration for agents](https://github.com/seyal-org/seyal/blob/main/docs/configuration-for-agents.md).

The examples use `seyal --ctl`. With the separate headless runtime use `seyalctl`; the output is the same. The outputs below were captured from a headless runtime started with an empty private home and state, so paths show that test's folder.

The [agent support matrix](https://github.com/seyal-org/seyal/blob/main/docs/agent-matrix.md) lists verified agent integrations. An active profile can add variables to new panes with `launch.pane_env`. A value from `terminal.pane_env` takes precedence over one from an agent profile. (**Not in release 2026.12.16**)

## Learn what can be configured

Ask the running Seyal, never a remembered list. Settings differ between versions.

1. Find a setting by words with `settings.list` and `query`.

   ```sh
   seyal --ctl settings.list '{"query":"cursor"}'
   ```

   Each row has `key`, `value`, `default`, `type`, `portable`, `source` and `description`. On the development branch, pass `"limit":3` to get at most three rows, and use `offset` to page through the rest. (**Not in release 2026.12.16**)

2. Ask for the presentation to learn the label, the control and whether a person must decide (**Not in release 2026.12.16**):

   | Command | Availability |
   | --- | --- |
   | `seyal --ctl settings.get '{"key":"term.cursor_style","presentation":true}'` | **Not in release 2026.12.16** |

   `presentation` holds `label` ("Cursor shape"), `control` (`segmented`), `section`, `help`, `consent` and `readonly`.

3. For the exact shape of an action, use `api.schema` with the action name. It returns the inputs, the scope the caller needs and whether the action changes anything. The result is always listed as `json`: its fields are not declared, so check that a field is there before you use it.

   ```sh
   seyal --ctl api.schema '{"action":"config.validate"}'
   ```

   The run reported scope `read`, inputs `text` and `path`, and `mutating: false`. `api.schema` describes actions, not setting values: valid values for a setting are in its row's `type` (a number range or the list of choices).

4. To find an action by what it does, use `actions.search` with a `query`. `brief:true` returns short rows without the long technical text (**Not in release 2026.12.16**). Each row says whether you can run it: `available` is `false`, with `unavailable_reason`, when your grant refuses the action; add `available:true` to list only the ones you can run. (The check against your grant is **Not in release 2026.12.16**.)

A row with `portable:true` can be saved to the config file with `"config":true` and the `approve` scope. On the development branch, the Settings window also saves portable settings there when it can write the file. Other settings save in app data. (**Not in release 2026.12.16** applies to the Settings window.) Any setting can be written in the config file by hand.

## Change a setting at run time

```sh
seyal --ctl settings.set '{"key":"term.cursor_style","value":"bar"}'
```

An invalid value is refused with `invalid_params` and exit 2. An unknown key returns `not_found` and exit 5. To save a portable setting in the config file as well as changing it at runtime, add `"config":true`. The file write requires the `approve` scope. It keeps comments and order, replaces the file atomically, and keeps a symlink in place.

Use a [single-key reset](/configure/customize/#reset) for one preference. Add `"config":true` to remove a single portable setting’s file entry. This requires the `approve` scope. A reset of multiple settings requires `"confirm":true`. In release 2026.12.16, a shared reset that includes `mcp.grant` turns off access and can immediately stop its tracked work. On the development branch, a shared CLI reset that includes `mcp.grant` enables shared MCP access, including on upgraded installations that kept it off. (**Not in release 2026.12.16**)

## Edit the config file safely

The MCP profile can read settings and configuration, validate text and read key bindings, but its actions cannot change them. In a run with the profile granted, `settings.get` and `config.validate` worked and these were refused:

```text
settings.set -> denied: settings.set is not among the actions this grant allows
config.reload -> denied: config.reload is not among the actions this grant allows
```

When you edit the file yourself, follow this order:

1. Run `seyal --ctl config path`. This recipe applies to a path ending in `.toml`. If it points to a legacy `.conf` file, keep the old file and translate the settings you want to keep into a new TOML file at the [configured TOML location](/configure/customize/#where-the-file-is). If you set `SEYAL_CONFIG` to the legacy path, point it to the TOML file when you next start the service.
2. If the TOML path is a symlink, resolve it to the target. Read the current file and change only the lines you mean to.
3. Prepare the whole new text of the file.
4. Validate the new text without applying it. Pass it as `text`; this works on a fresh install:

   ```sh
   seyal --ctl config.validate '{"text":"version = 1\n\n[term]\ncursor_style = \"bar\"\nfont_size = 16\n"}'
   ```

   The run returned `"ok":true` and the parsed values with their line numbers. A bad value returns `"ok":false` with the field, line and message. Validating with `path` requires a folder allowed in `files.roots`. Use `text` when no roots are configured.
5. Write the validated text to a temporary file in the target’s directory, preserve the existing file permissions, and rename it over the target. The symlink stays in place. Seyal applies it within a couple of seconds, or at once with `seyal --ctl config reload`.
6. Confirm with `seyal --ctl config.origin '{"key":"term.cursor_style"}'`. The run returned `"from":"config"` with the file and line. `seyal --ctl config print --changed` omits settings whose source is the built-in default. When a runtime setting overrides the loaded file value, `config.origin` reports `"from":"settings"` and `config print` reports `runtime`. (**Not in release 2026.12.16** applies to runtime origin reporting.)

Keep the file valid TOML starting with `version = 1` and at most 64 KiB. A syntax error keeps the last good settings active. An invalid value is reported and skipped. If the file had previously applied that ordinary setting, reload resets it to its default. On the development branch, `config.issues` lists consent changes held for approval. The `config.validate` and `config.check` actions preview them under `held`. The `config check` CLI command prints them without failing, and reports protected bindings that the file cannot set. (**Not in release 2026.12.16**)

## What an agent must not decide alone

In release 2026.12.16, `settings.set` requires the `approve` scope for `mcp.grant`, `update.auto_check`, and `update.release_source`. Reload applies valid file values for those keys. The development branch also checks that scope for resets of consent settings and adds the `timeline.*` settings. (**Not in release 2026.12.16**) Agent profiles and issued tokens lack that scope. Ask the person and show the exact change.

**Not in release 2026.12.16:** a consent setting is not applied from the config file alone. When the file asks for a different value, Seyal keeps the approved one, raises an approval request, and lists the change in `config.issues` as held for approval. A real run reported `"held":"approval"` with the message `held for approval: the config file sets “Screen history” to on; the current value stays until it is approved (request r1)`; after a "no" the same entry read `"held":"declined"`, and after an approval of another key (`timeline.states`) the value changed. Only a caller holding `approve` can answer it; agents and tokens never hold it. A remembered "no" is not asked again for the same file content, and a changed value asks again after a 10-minute pause per key (kept in memory, so after a service restart one change asks at once). Do not write these settings into the file hoping they apply: they will wait for the person.

Without a valid token, a process identified as running inside a pane gets read and input scope, restricted to its own session and pane. A process identified inside a managed job gets read scope only. If Core cannot identify a process while panes or jobs exist, it also gets read scope only. A valid token uses its own granted scopes and targets; an origin-restricted connection cannot use `approve`. A tool you start in a pane, such as an MCP server, uses the inherited pane token and service route. The route selects the owning service in both default and named sessions. If that service cannot be reached, reopen your connection to the pane before retrying. A person who wants to change settings runs `seyal --ctl` (or `seyalctl` with the headless runtime) from a terminal outside Seyal, or uses the Settings window. Any token is refused for `keys.*` writes, and a `[keys]` entry naming an action that approves, administers or changes settings, approvals or access is ignored and listed in `config.issues` as not allowed in the config file. (Not in release 2026.12.16)

Not covered, because Seyal runs as the user: a program that deliberately detaches from its pane, another login or system job, malware running as the user, and edits to Seyal's own state files. People should treat an agent with shell access carefully, give agents the narrowed MCP profile, and review the diff of their config file. See [What Seyal protects](/configure/security/).

Seyal's own stores in the state folder (settings, layout, tokens, key bindings, saved themes) are off limits to file actions. Use the typed actions instead: `settings.set`, `keys.bind`, `theme.apply`.

## Key bindings, themes and the palette

- `[keys]` in the file binds or switches off shortcuts by action id. `keys.list` and `keys.doctor` show the effective map and conflicts; `keys.bind` changes it at run time.
- `theme.list` shows the built-in and saved themes, `font.resolve` the font in use and where it came from.
- `[actions."pane.split"]` tables change how a command appears in the palette: `title`, `description`, `group`, `visibility`, `keywords`, `popular`, and the form hints `form`, `fields`, `require`, `preset` and `variants`. The whole table is **Not in release 2026.12.16**. `actions.search` returns the result as `presentation`.

## If something fails

Exit status 2 is invalid parameters, 4 permission denied, 5 not found. `config check` exits 1 when the file has problems; a change held for approval alone exits 0 (**Not in release 2026.12.16**). After any failed write, read the state back (`config print`) before trying again.
