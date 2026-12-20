---
title: Update Seyal
description: Upgrade your installed app and prepare for runtime changes.
---

## Check for a newer release

Run `seyal --ctl update.latest`, or press **Cmd+Shift+P** and search for **update: check for updates** in release 2026.12.16. The development palette calls it **Check for Updates**. (**Not in release 2026.12.16** applies to the new label.) The check sends one request to the GitHub latest-release address and reports whether a newer release exists. It never downloads or installs anything. The notice suggests the Homebrew command. For an archive install, download the new archive. Set `update.release_source` to check another address, or set `update.auto_check` to `true` to check once a day at startup.

## Homebrew

```sh
brew upgrade --cask seyal-org/tap/seyal
```

## Manual archive

Download the matching Apple Silicon archive from [Seyal releases](https://github.com/seyal-org/seyal/releases). Verify it before replacing the existing app.

## Before restarting the service

Save your work and review [session restore behavior](/terminal/session-state/). Replacing the window app and restarting the service have different consequences for running shells. Token compatibility can also change between releases. Check the [upgrade notes](https://github.com/seyal-org/seyal/blob/v2026.12.16/docs/upgrade.md) for changes that affect your version.
