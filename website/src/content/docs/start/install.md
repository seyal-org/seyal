---
title: "Install Seyal"
description: "Install, verify, and remove the Apple Silicon desktop application."
---

## Install and launch

On an Apple Silicon Mac with Homebrew, use the Seyal cask once it is available in the project tap.

```sh
brew install --cask seyal-org/tap/seyal
open -a Seyal
```

If the tap is unavailable, check the [project releases](https://github.com/seyal-org/seyal/releases) for an Apple Silicon app archive. Extract it, move `Seyal.app` to Applications, and open it from Finder. If macOS blocks the ad-hoc signed app, verify its source and checksum against the release before following the macOS prompt in **System Settings → Privacy & Security**.


## Verify the CLI

After opening Seyal, run `seyal --ctl actions.list`. A list of actions confirms the CLI can reach the running service. For a manually installed app, use `/Applications/Seyal.app/Contents/MacOS/seyal-term` in place of `seyal`.

## Uninstall

Save your work and end the shells you intend to stop before removing the app. For a cask install, run `brew uninstall --cask seyal-org/tap/seyal`. For a manual install, remove `Seyal.app` from Applications. Treat your [configuration and runtime data](/help/support/#local-data-and-privacy) as separate from the application.

See [supported platforms](/help/platforms/) or open the [quick start](/start/quick-start/).
