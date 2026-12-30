---
title: "Install Seyal"
description: "Install, verify, update, and remove the Apple Silicon desktop app."
---

Seyal runs on Apple Silicon Macs. Current releases are signed with an Apple Developer ID and notarized by Apple.

There are two channels. **Stable** installs as Seyal and is the one for daily work. **Beta** installs as Seyal Beta, gets changes earlier, and can sit beside stable. The [releases page](https://github.com/seyal-org/seyal/releases) lists what is published in each channel. See [release status](/help/release-status/) for what has been verified and the current limits.

## Check your Mac

```sh
uname -m
```

The result must be `arm64`. If it prints `x86_64`, there is no supported desktop build for your Mac yet. In a terminal running under Rosetta, `uname -m` can print `x86_64` on an Apple Silicon Mac, so check **About This Mac** if you aren’t sure.

## Install with Homebrew

Stable:

```sh
brew install --cask seyal-org/tap/seyal
```

Beta:

```sh
brew install --cask seyal-org/tap/seyal@beta
```

If Homebrew cannot find the stable cask, or installs an older version than the releases page shows, run `brew update` and try again. If the stable cask is still missing, no stable release has been published yet. Use the beta.

## Install from a ZIP

Every release has an app-only ZIP and `SHA256SUMS` on its [release page](https://github.com/seyal-org/seyal/releases). The [download page](https://seyal.sh/download/) links to the newest ones. Download both into the same folder and check the archive:

```sh
cd ~/Downloads
shasum -a 256 -c SHA256SUMS
```

It reports `OK` when the archive matches the published checksum. Extract the app and move it to `/Applications`. The ZIP contains `Seyal.app` (stable) or `Seyal Beta.app` (beta).

For [v0.0.1-beta.6](https://github.com/seyal-org/seyal/releases/tag/v0.0.1-beta.6), the archive’s SHA-256 is `a768b7923e4b2d5b459501711df5e42aa4a92080181659b3e62b1d7f05d5154e`.

:::caution[A checksum is not notarization or provenance]
A matching checksum shows that your download is the same file as the one on the release page. It does not show who built it. macOS checks the signature and notarization when you first open the app. To check which workflow and commit produced the file, [verify the build provenance](https://github.com/seyal-org/seyal/blob/main/docs/homebrew.md#verify-public-release-evidence). If macOS refuses to open the app, delete it, download it again from the release page, and [report it](/help/support/) if that does not help.
:::

## Run channels side by side

Each channel uses the same logo in its own color and has its own background service,
settings and layout.

| Channel | macOS app | Command | App bundle identifier |
| --- | --- | --- | --- |
| Production | Seyal (green) | `seyal` | `dev.seyal.term` |
| Beta | Seyal Beta (blue) | `seyal-beta` | `dev.seyal.term.beta` |
| Dev | Seyal Dev (amber) | `seyal-dev` | `dev.seyal.term.dev` |

For local testing on macOS, run `make run` from the source checkout for Dev. Use
`make run CHANNEL=beta` to build and launch Beta, or `make run CHANNEL=release` for a
local production build. These commands use the selected channel’s paths unless you
configure explicit overrides.
For a manual install of the beta, extract `Seyal Beta.app` and move it to
`/Applications`. The bundled command is `"/Applications/Seyal Beta.app/Contents/MacOS/seyal-term"`.

Betas before v0.0.1-beta.6 installed as `Seyal.app` and used the production paths. Save work
in the old beta before upgrading. Seyal Beta starts
with its own layout and settings. Existing shells, settings and saved data stay with
the old service and its paths. To reuse preferences, copy `~/.config/seyal/config.toml`
to `~/.config/seyal-beta/config.toml` if the Beta config does not already exist.
If an earlier beta was installed with Homebrew, upgrade that beta cask before installing
stable so the old cask no longer manages the shared app path. Use a separate path per
channel for any custom socket, state directory or configuration override. To control a
channel’s service, use its CLI from outside Seyal or from a pane in that same channel.
An explicit socket must reach a service that identifies itself as part of the same channel.
Earlier services that do not identify their channel can still be reached through the default
socket paths. A channel also refuses another channel’s managed configuration directory and
state directories marked for that channel. Seyal’s saved checkpoints, worktree records,
and pasted-image files use separate channel paths. Resumable file copies use
`.seyal-part` in Production, `.seyal-beta-part` in Beta, and `.seyal-dev-part` in Dev
beside the target file. You can still open the same project files or use the system
clipboard in any channel.

## Confirm it works

Seyal opens one window with a shell. In that window, or in any terminal, run:

```sh
seyal --version
seyal --ctl actions.list
```

The first command prints the installed release. The second prints a long JSON list, which confirms that the command-line tool can reach the running service. For the beta, type `seyal-beta` instead of `seyal`, here and in the other guides.

Homebrew adds the command. For a ZIP install, use the full path: `/Applications/Seyal.app/Contents/MacOS/seyal-term --version`. `seyal --help` lists the launch options, and an unknown option prints a usage error and exits with status 2.

## Update

See [Update Seyal](/help/updates/).

## Roll back

Rolling back means reinstalling an earlier archive from the [releases page](https://github.com/seyal-org/seyal/releases). The Homebrew tap carries only the current version. The first three betas were not notarized, so macOS blocks them. First run `seyal-beta --stop-all` for the beta, or `seyal --stop-all` for stable, to stop the background service and **end all your shells**.

If a state file uses a schema newer than the older build supports, Seyal leaves it at its original path and freezes that store. Changes to the frozen store cannot persist. Corrupt files may be set aside. See [storage troubleshooting](/help/troubleshooting/).

If the rollback changes the policy revision, reissue affected tokens and recreate their scheduled work. See [Update Seyal](/help/updates/#before-restarting-the-service).

## Uninstall

Save your work first, then run the channel’s `--stop-all` command from the rollback instructions to stop its background service. This **ends all your shells**. With Homebrew, run `brew uninstall --cask seyal-org/tap/seyal` for stable or `brew uninstall --cask seyal-org/tap/seyal@beta` for beta. For a manual install, delete that channel’s app from Applications. Your settings and state stay on disk until you remove them. See [local data](/help/support/#local-data-and-privacy) for their locations.

Next: [Quick start](/start/quick-start/) or [platform support](/help/platforms/).
