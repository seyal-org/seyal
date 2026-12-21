---
title: Update Seyal
description: Upgrade your installed app and prepare for runtime changes.
---

## Check for a newer release

In release 2026.12.16, press **Cmd+Shift+P** and search for **update: check for updates**. The development palette calls it **Check for Updates**. (**Not in release 2026.12.16** applies to the new label.) The window checks the project’s GitHub latest-release address by default. `update.release_source` changes the destination for window checks, including automatic checks when `update.auto_check = true`.

The CLI command `seyal --ctl update.latest` uses the built-in GitHub address by default. To use a different source, replace the placeholder URL below with an HTTPS endpoint that returns JSON with a `tag_name` containing a valid calendar version such as `v2026.12.16`.

```sh
seyal --ctl update.latest '{"source":"https://example.com/releases/latest"}'
```

The check reports whether a newer release exists. Install the update yourself using Homebrew or the archive below.

## Homebrew

```sh
brew upgrade --cask seyal-org/tap/seyal
```

## Manual archive

Download the matching Apple Silicon archive from [Seyal releases](https://github.com/seyal-org/seyal/releases). Verify it before replacing the existing app.

## Before restarting the service

Save your work and review [session restore behavior](/terminal/session-state/). Replacing the window app and restarting the service have different consequences for running shells.

When upgrading from release 2026.12.16 to the development branch, reissue tokens from the older policy revision and recreate schedules and subscriptions tied to them. The service refuses tokens from an older policy revision and stops work stored under them. (**Not in release 2026.12.16** applies to this upgrade.)

Older pane credentials do not have a runtime ownership marker. Seyal preserves unmarked records for inspection and refuses one that exactly matches the former pane credential shape, since that exact shape could also have been a user grant. Restart the pane session to issue a marked replacement. Ordinary user grants are preserved even when they use a `pane-session:` subject.

The token store now uses schema 2 to preserve pane-credential ownership. Older builds freeze this file without rewriting it. Do not use `state.rollback {"store":"tokens"}` or restore the old backup over `tokens.json`. For a cold downgrade, keep the schema 2 file intact, use a separate state copy with the older build, and reissue the grants needed there; mixed-version live handoff is unavailable for this store. (**Not in release 2026.12.16** applies to this change.)
