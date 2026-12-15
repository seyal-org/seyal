---
title: Update Seyal
description: Upgrade your installed app and prepare for runtime changes.
---

## Homebrew

```sh
brew upgrade --cask seyal-org/tap/seyal
```

## Manual archive

Download the matching Apple Silicon archive from [Seyal releases](https://github.com/seyal-org/seyal/releases). Verify it before replacing the existing app.

## Before restarting the service

Save your work and review [session restore behavior](/terminal/session-state/). Replacing the window app and restarting the service have different consequences for running shells. Token compatibility can also change between releases. Check the [upgrade notes](https://github.com/seyal-org/seyal/blob/main/docs/upgrade.md) for changes that affect your version.
