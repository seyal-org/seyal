---
title: Plugins
description: Inspect, stage, and activate local Seyal plugins.
---

## Inspect what is installed

Run `seyal --ctl plugin.list`. Use `seyal --ctl actions.list` to inspect the plugin actions and scopes available in your version.

## Review before activation

Plugins can run local code under your user account. Review the source, permissions, and revision before use. The runtime distinguishes staging a plugin (`plugin.stage`) from activating it (`plugin.activate`). Review the staged plugin and approve its request before activating it. To discover plugins from a pinned local index, see [Marketplace](/configure/marketplace/).

## Resolve a changed revision

Seyal records a plugin's revision and content digest. If the plugin has changed, it can report `revision_changed` or `integrity_failed`. Review the changes before linking it again. Use the [CLI action catalog](/reference/cli/) to find the operation and arguments for your installed version.
