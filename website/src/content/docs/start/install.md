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

## Confirm it works

Seyal opens one window with a shell. After installing the beta, run:

```sh
seyal --ctl actions.list
```

A Homebrew installation adds the `seyal` command. For a ZIP install, run `/Applications/Seyal.app/Contents/MacOS/seyal-term --ctl actions.list`. A long JSON list confirms that the command-line tool can reach the running service. To check the installed version:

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

Rolling back means reinstalling an earlier archive from the [releases page](https://github.com/seyal-org/seyal/releases). The Homebrew tap carries only the current version. First run `seyal --stop-all` to stop the background service and **end all your shells**.

If a state file uses a schema newer than the older build supports, Seyal leaves it at its original path and freezes that store. Changes to the frozen store cannot persist. Corrupt files may be set aside. See [storage troubleshooting](/help/troubleshooting/).

If the rollback changes the policy revision, reissue affected tokens and recreate their scheduled work. See [Update Seyal](/help/updates/#before-restarting-the-service).

## Uninstall

Save your work first, then run `seyal --stop-all` to stop the background service. This **ends all your shells**. With Homebrew, run `brew uninstall --cask seyal-org/tap/seyal` for stable or `brew uninstall --cask seyal-org/tap/seyal@beta` for beta. For a manual install, delete `Seyal.app` from Applications. Your settings and state stay on disk until you remove them. See [local data](/help/support/#local-data-and-privacy) for their locations.

Next: [Quick start](/start/quick-start/) or [platform support](/help/platforms/).
