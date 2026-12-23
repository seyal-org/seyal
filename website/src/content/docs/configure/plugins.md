---
title: Plugins
description: Inspect, stage, and activate local Seyal plugins on your machine.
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

### What a plugin command can see

Every plugin command (an event hook, an action, a pane program) gets `SEYAL_PLUGIN` and `SEYAL_PLUGIN_STATE`, plus these when the information was part of the event or request that started it: `SEYAL_CONTEXT_WORKSPACE`, `SEYAL_CONTEXT_TAB`, `SEYAL_CONTEXT_PANE`, `SEYAL_CONTEXT_AGENT` and `SEYAL_CONTEXT_SELECTION`. Ids are at most 128 characters; a selection is cut at 4096 bytes and has secrets masked. A value that is missing, malformed, too long or looks like a token is left out, never guessed. Seyal does not pass its own sockets or credentials. A pane program receives the pane it opened beside, with its tab and workspace. **Not in release 2026.12.16.**

### Plugin events

Seyal announces a plugin's life on the event stream (and to other plugins' hooks): `plugin.installed`, `plugin.activated`, `plugin.deactivated`, `plugin.removed`, `plugin.updated` and `plugin.approval_needed` (a request is waiting for you), each once per occurrence. **Not in release 2026.12.16.**

### Plugin panes and focus

Opening a plugin's pane (`plugin.pane`) never moves your focus or switches your tab: if you are typing in a pane, you keep typing there. The plugin pane is open beside it; focus it yourself when you want it. Keys typed into the plugin pane go only to the plugin, never to the pane that opened it. **Not in release 2026.12.16.**
