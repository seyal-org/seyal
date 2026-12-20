---
title: "Install Seyal"
description: "Install, verify, update, and remove the Apple Silicon desktop app."
---

Seyal 2026.12.16 runs on **Apple Silicon Macs**. It is an early build for testers, not a public release: it is ad-hoc signed, not signed with a developer identity, and **not notarized**, so macOS is expected to block it when it is downloaded through a browser or Homebrew. Notarized, verifiable releases are tracked as a public-release blocker in [issue #26](https://github.com/seyal-org/seyal/issues/26). See [release status](/help/release-status/) for the full limits.

## Check your Mac

```sh
uname -m
```

The result must be `arm64`. If it prints `x86_64`, there is no supported desktop build for your Mac yet. In a terminal running under Rosetta, `uname -m` can print `x86_64` on an Apple Silicon Mac, so check **About This Mac** if you aren’t sure.

## Option 1: Homebrew

```sh
brew install --cask seyal-org/tap/seyal
open -a Seyal
```

The cask checks the archive checksum for you and adds a `seyal` command. **A Homebrew install was not tested for this release**, and the same limits apply: the build is not notarized, and a checksum does not establish who built it.

## Option 2: Download the archive

1. Download `Seyal-2026.12.16-darwin-arm64.app.zip` from the [release page](https://github.com/seyal-org/seyal/releases/tag/v2026.12.16).
2. Check its SHA-256 against the value published for this release. The command prints `OK` when they match:

   ```sh
   cd ~/Downloads
   echo "f2685f61499d6aa223e1fd45fbd638283223fd5c81a8d36be7b4db405a2d5437  Seyal-2026.12.16-darwin-arm64.app.zip" | shasum -a 256 -c
   ```

3. Unzip it and move `Seyal.app` to Applications.

:::caution[A checksum is not notarization or provenance]
A matching checksum shows that your download is the same file as the one published on the release page. It does not show who built the file or that it was built from reviewed source, because the release has no developer signature, notarization, or build attestation yet. If you need those assurances, wait for a release that has them.
:::

Because the app is not notarized, this release does not pass macOS's normal launch check, and that check was not tested on a downloaded copy. Seyal doesn’t document ways to turn off macOS launch protections. Expect a downloaded copy not to open. Until a notarized release exists ([#26](https://github.com/seyal-org/seyal/issues/26)), this build is for testers who already understand that limit, not a general installation.

The `seyal` command is only added by Homebrew. For a manual install, use `/Applications/Seyal.app/Contents/MacOS/seyal-term` wherever this documentation says `seyal`, or add your own alias.

## Confirm it works

Seyal opens one window with a shell. Then, in any terminal:

```sh
seyal --ctl actions.list
```

A long JSON list of actions confirms the command-line tool can reach the running service. To check the installed version:

```sh
defaults read /Applications/Seyal.app/Contents/Info CFBundleShortVersionString
```

:::caution
`seyal` itself has no `--version` or `--help` option, and an unknown option opens a new window instead of printing an error. `seyal --ctl help` lists the command-line actions. `seyal --ctl --version` and `core.info` report the command-line tool’s own package version (`0.1.0`), not the app release, so use the command above to check which release is installed.
:::

Start-up time depends on your Mac and your shell startup files. No start-up measurement is published for this release.

## Update

See [Update Seyal](/help/updates/).

## Roll back

Rolling back means reinstalling an earlier archive from the [releases page](https://github.com/seyal-org/seyal/releases). The Homebrew tap carries only the current version. First run `seyal --stop-all` to stop the background service and **end all your shells**.

If a state file uses a schema newer than the older build supports, Seyal leaves it at its original path and freezes that store. Changes to the frozen store cannot persist. Corrupt files may be set aside. See [storage troubleshooting](/help/troubleshooting/).

If the rollback changes the policy revision, reissue affected tokens and recreate their scheduled work. See [Update Seyal](/help/updates/#before-restarting-the-service).

## Uninstall

Save your work first, then run `seyal --stop-all` to stop the background service. This **ends all your shells**. With Homebrew, run `brew uninstall --cask seyal-org/tap/seyal`. For a manual install, delete `Seyal.app` from Applications. Your settings and state stay on disk until you remove them. See [local data](/help/support/#local-data-and-privacy) for their locations.

Next: [Quick start](/start/quick-start/) or [platform support](/help/platforms/).
