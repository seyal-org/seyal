---
title: Update Seyal
description: Upgrade your installed app and prepare for runtime changes.
---

## Check for a newer release

Run `seyal --ctl update.latest`, or press **Cmd+Shift+P** and search for **update: check for updates**. It sends one request to the GitHub latest-release address and prints whether a newer release exists. It never downloads or installs anything. The notice always suggests the Homebrew command, even if you installed from an archive; for an archive install, download the new archive instead. You can point the check at another address with `update.release_source`. To check once a day when Seyal starts, set `update.auto_check` to `true`; it is off by default.

## Homebrew

```sh
brew upgrade --cask seyal-org/tap/seyal
```

## Manual archive

Download the matching Apple Silicon archive from [Seyal releases](https://github.com/seyal-org/seyal/releases). Verify it before replacing the existing app.

## Before restarting the service

Save your work and review [session restore behavior](/terminal/session-state/). Replacing the window app and restarting the service have different consequences for running shells. Token compatibility can also change between releases. Check the [upgrade notes](https://github.com/seyal-org/seyal/blob/v2026.12.16/docs/upgrade.md) for changes that affect your version.

**Not in release 2026.12.16:** Policy revision 11 uses `profile/<host_id>` in a token's `hosts` allowlist for a saved SSH profile. A scoped `remote.open_session` for that profile also needs its unprefixed SSH destination, such as `me@example.com`. Reissue the grant with both entries, for example `"hosts": ["profile/h1", "me@example.com"]`.
