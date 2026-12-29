---
title: "Install Seyal"
description: "Install, verify, update, and remove the Apple Silicon desktop app."
---

The [public beta](https://github.com/seyal-org/seyal/releases/tag/v0.0.1-beta.3) is an early test release for Apple Silicon macOS. It is not signed with an Apple Developer ID or notarized, so macOS blocks it on first launch; read the release notes before installing. There is no stable release yet. The former v2026.12.16 download has been withdrawn. See [release status](/help/release-status/) for evidence and current limits.

## Check your Mac

```sh
uname -m
```

The result must be `arm64`. If it prints `x86_64`, there is no supported desktop build for your Mac yet. In a terminal running under Rosetta, `uname -m` can print `x86_64` on an Apple Silicon Mac, so check **About This Mac** if you aren’t sure.

## Download and install

The published beta includes an app-only ZIP and `SHA256SUMS` on its [release page](https://github.com/seyal-org/seyal/releases/tag/v0.0.1-beta.3). Download both, verify the archive, then extract `Seyal.app` and move it to `/Applications`.

```sh
cd ~/Downloads
shasum -a 256 -c SHA256SUMS
```

The checksum file must be in the same directory as the ZIP. It reports `OK` when the downloaded archive matches the published checksum. The withdrawn v2026.12.16 archive had SHA-256 `f2685f61499d6aa223e1fd45fbd638283223fd5c81a8d36be7b4db405a2d5437`; this historical value does not provide a download.

:::caution[A checksum is not notarization or provenance]
A matching checksum shows that your download is the same file as the one published on the release page. It does not show who built the file or that it was built from reviewed source. Public signing, notarization, and provenance are tracked in [issue #26](https://github.com/seyal-org/seyal/issues/26); check the release notes for each release’s verification details.
:::

## Homebrew

Beta and stable releases have separate casks; there is no stable release yet. Alpha is distributed only as a contributor-only draft ZIP.

Beta:

```sh
brew install --cask seyal-org/tap/seyal@beta
```

The stable cask has no published release yet.

## Run channels side by side

**Development branch.** Builds with channel isolation use the same logo in three colors
and have independent background services, settings and layouts.

| Channel | macOS app | Command | App bundle identifier |
| --- | --- | --- | --- |
| Production | Seyal (green) | `seyal` | `dev.seyal.term` |
| Beta | Seyal Beta (blue) | `seyal-beta` | `dev.seyal.term.beta` |
| Dev | Seyal Dev (amber) | `seyal-dev` | `dev.seyal.term.dev` |

For local testing on macOS, run `make run` from the source checkout for Dev. Use
`make run CHANNEL=beta` to build and launch Beta, or `make run CHANNEL=release` for a
local production build. These commands use the selected channel’s paths unless you
configure explicit overrides.
Use the installed stable app for daily work once it is available.
For a manual install of an isolated beta, extract `Seyal Beta.app` and move it to
`/Applications`. The bundled command is `"/Applications/Seyal Beta.app/Contents/MacOS/seyal-term"`.

Earlier betas installed as `Seyal.app` and used the production paths. Check the app name
inside the ZIP. Save work in the old beta before upgrading. An isolated Beta starts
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

Seyal opens one window with a shell. For an isolated beta installed through Homebrew, run `seyal-beta --ctl actions.list`. For the currently documented beta, run:

```sh
seyal --ctl actions.list
```

The original beta cask adds the `seyal` command. For a ZIP install, run `/Applications/Seyal.app/Contents/MacOS/seyal-term --ctl actions.list`. A long JSON list confirms that the command-line tool can reach the running service. To check the installed version:

```sh
defaults read /Applications/Seyal.app/Contents/Info CFBundleShortVersionString
```

:::caution
In release 2026.12.16, help and version flags on `seyal` open a window. Use the command above to check the installed release and `seyal --ctl help` to list actions. `seyal --ctl --version` reports the CLI package version and `core.info` reports the running service’s package version.
:::

On the development branch, `seyal --version` prints the installed release and `seyal --help` lists launch modes. Both exit with status 0 without opening a window. Unrecognized top-level arguments print a usage error and exit with status 2. (**Not in release 2026.12.16**)

## Update

See [Update Seyal](/help/updates/).

## Roll back

Rolling back means reinstalling an earlier archive from the [releases page](https://github.com/seyal-org/seyal/releases). The Homebrew tap carries only the current version. First run `seyal-beta --stop-all` for an isolated Beta, or `seyal --stop-all` for production or an earlier beta, to stop the background service and **end all your shells**.

If a state file uses a schema newer than the older build supports, Seyal leaves it at its original path and freezes that store. Changes to the frozen store cannot persist. Corrupt files may be set aside. See [storage troubleshooting](/help/troubleshooting/).

If the rollback changes the policy revision, reissue affected tokens and recreate their scheduled work. See [Update Seyal](/help/updates/#before-restarting-the-service).

## Uninstall

Save your work first, then run the channel’s `--stop-all` command from the rollback instructions to stop its background service. This **ends all your shells**. With Homebrew, run `brew uninstall --cask seyal-org/tap/seyal` for stable or `brew uninstall --cask seyal-org/tap/seyal@beta` for beta. For a manual install, delete that channel’s app from Applications. Your settings and state stay on disk until you remove them. See [local data](/help/support/#local-data-and-privacy) for their locations.

Next: [Quick start](/start/quick-start/) or [platform support](/help/platforms/).
