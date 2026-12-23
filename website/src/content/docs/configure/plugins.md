---
title: Plugins
description: Inspect, stage, and activate local Seyal plugins.
---

## Inspect what is installed

Run `seyal --ctl plugin.list`. Use `seyal --ctl actions.list` to inspect the plugin actions and scopes available in your version.

## Review before activation

Plugins can run local code under your user account. Review the source, permissions, and revision before use. The runtime distinguishes staging a plugin (`plugin.stage`) from activating it (`plugin.activate`). Review the staged plugin and approve its request before activating it. **Not in release 2026.12.16:** up to 64 plugins can be staged at once. Staging another returns `busy` and creates no request; remove a plugin with `plugin.remove` first. Staging a new revision of a plugin that is already staged replaces it. To discover plugins from a pinned local index, see [Marketplace](/configure/marketplace/).

## Resolve a changed revision

Seyal records a plugin's revision and content digest. If the plugin has changed, it can report `revision_changed` or `integrity_failed`. Review the changes before linking it again. Use the [CLI action catalog](/reference/cli/) to find the operation and arguments for your installed version.

## The plugin manifest

A plugin is a folder with a `plugin.json`. Its fields are published as a JSON Schema (`plugin-manifest.schema.json`, shipped with Seyal Core). Fields Seyal does not know are ignored, so a newer manifest still loads; a known field with the wrong type is refused. Two fields are reserved: `kind` (only `command` today, which is also what a manifest without it means) and `schema_version` (only `1`). A manifest that names another kind or a newer version is refused with `incompatible` and nothing is half-read. **Not in release 2026.12.16.**

### Startup commands

A plugin can list `startup` commands (`{"argv": [...], "timeout_ms": ...}`). Seyal runs them in order each time the plugin is activated, after you approved the plugin, never when Seyal starts and never when the Plugins pack is off. Each command is shown on the approval card exactly as it will run. A command that fails is recorded in `plugin.logs` and does not stop the others or the activation. **Not in release 2026.12.16.**

### Link handlers

A plugin can map a link pattern to one of Seyal's actions (`link_handlers`: `pattern`, `action`, optional `params`, where `{url}` in a parameter is replaced by the link). A handler is data: Seyal runs no plugin code to resolve it. `seyal --ctl plugin.resolve_link '{"url": "https://..."}'` lists the handlers of your active plugins that match, as the action and parameters to call; you call the action yourself with your own permissions. A handler that names an action you may not call is listed as `refused`. Handlers appear on the approval card. **Not in release 2026.12.16.**
