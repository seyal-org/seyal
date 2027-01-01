---
title: Update Seyal
description: Upgrade your installed app and prepare for runtime changes.
---

## Check for a newer release

Press **Cmd+Shift+P** and choose **Check for Updates**. The window asks GitHub for the project’s latest release and tells you if it is newer than yours. The check does not see betas: GitHub’s latest release is always a stable one. If you use the beta, look at the [releases page](https://github.com/seyal-org/seyal/releases) or let Homebrew check.

`update.release_source` changes the address, including for automatic checks when `update.auto_check = true`.

Seyal makes no background network calls except this check. It runs only when you ask for it, or once a day at startup if you turn on `update.auto_check` (off by default). It is one HTTPS GET of the latest-release document, with the User-Agent `seyal-update-check` and no other identifier; nothing else is sent.

The CLI command `seyal --ctl update.latest` uses the built-in GitHub address by default. To use a different source, replace the placeholder URL below with an HTTPS endpoint that returns JSON with a `tag_name` containing a stable or beta tag such as `v0.1.0`.

```sh
seyal --ctl update.latest '{"source":"https://example.com/releases/latest"}'
```

The check never downloads or installs anything.

## Homebrew

Stable:

```sh
brew update
brew upgrade --cask seyal-org/tap/seyal
```

Beta:

```sh
brew update
brew upgrade --cask seyal-org/tap/seyal@beta
```

`brew update` matters: Homebrew refreshes its release list only about once a day, so without it you can get the previous version.

## Direct download

Download the matching Apple Silicon ZIP from [Seyal releases](https://github.com/seyal-org/seyal/releases), verify it against `SHA256SUMS`, then replace the matching channel’s app. See [side-by-side installation](/start/install/#run-channels-side-by-side) if you are moving from an earlier beta that used the production identity.

## Before restarting the service

Save your work and review [session restore behavior](/terminal/session-state/). Replacing the window app and restarting the service have different consequences for running shells.

After you update a stable release on macOS, restart the service yourself to use the new version. A compatible service keeps running until you stop it. Save or finish work, choose **Quit Seyal and End All Shells** from the command palette, confirm, and relaunch Seyal. The saved layout reopens with fresh shells. The old shell processes and jobs end when the service stops. If an older service prevents the window from opening, the startup alert leaves it running and gives a command scoped to that service. See [session restore behavior](/terminal/session-state/).

In beta and development builds, the window requests an automatic compatibility handoff only if its startup check finds that the running service still requires a name in `workspace.create`. Both services must support version 5 of the live handoff protocol and belong to the same channel. A version or channel mismatch leaves the current service running. Plan a cold restart when upgrading from version 4 or earlier.

On a compatible handoff, eligible local terminals keep their process IDs and visible screens and bracketed-paste mode. Seyal preserves history clearances so cleared text stays cleared. Eligible idle agents keep their Seyal identity and pane credentials. Revoking a grant still stops a local terminal that the grant started. Full scrollback and adopted child exit status do not transfer. Output can be lost during the transfer.

**Not in release 1.0.0.** A handoff also keeps the other ways the program asked for keys and the mouse, and the text and background colours it set. Panes without colours of their own use the terminal theme in force. A line wrapped on the screen still copies as one line.

When both builds support verification, the successful `handoff.live` reply includes `verification` for the successor's check of process IDs and output generations. Use `handoff.verify` with a previous snapshot to compare the visible screens as well.

Active jobs, pending approvals, drafts, unsupported terminals and unfinished orchestration work can delay a live handoff. A preflight refusal keeps the existing terminals running. The service also refuses the handoff if it cannot transfer a running terminal. Live handoff also requires the successor to verify and preserve the grant that started an eligible local terminal. If both services support socket rollback and the successor fails before terminal ownership changes hands, the original service can return to its public socket. A failure after ownership transfers can leave the service unreachable. If the window reports a handoff failure, check which service replies before restarting. Stop a service manually only when ending its shells is acceptable.

**Not in release 1.0.0.** A live handoff with an enrolled shell requires both builds to support shell report transfer. The shell can keep reporting to the successor. Results can carry over when the update can replay their terminal rows. Scrollback outside the replay can be lost. Shells opened with the release 1.0.0 integration keep their existing prompt marks and need a new pane to report command results.

An upgrade can change the policy revision. When it does, reissue tokens from the older policy revision and recreate schedules and subscriptions tied to them. The service refuses tokens from an older policy revision and stops work stored under them.

**Not in release 1.0.0.** The service policy revision (`POLICY_REVISION`) is 34 with Recently Closed, edit history, and typed layout moves. Release 1.0.0 uses revision 30. After restarting into the new service, reissue earlier grants and recreate any schedules or subscriptions that used them.

Protected targets are on by default, and only `prod` is protected. An agent that must send input to, or run commands on, a pane or saved host labelled `prod` needs a grant issued with `"protected":true`; without it the call is refused with `protected_target`. Nothing is labelled until you label a saved host, group or Kubernetes context. See [Environment labels](/terminal/connecting-machines/#environment-labels-and-protected-targets).

Older pane credentials do not have a runtime ownership marker. Seyal preserves unmarked records for inspection and refuses one that exactly matches the former pane credential shape, since that exact shape could also have been a user grant. Restart the pane session to issue a marked replacement. Ordinary user grants are preserved even when they use a `pane-session:` subject.

Key bindings and your own redaction patterns are saved in a versioned format. An older build reads the new key-binding file as empty and replaces it the next time a binding is saved. It cannot read the new privacy file, so it runs without your redaction patterns and replaces the file the next time they are changed. Before going back to an older build, run `state.rollback {"store":"keys"}` and `state.rollback {"store":"privacy"}`. This restores the files from before the upgrade and discards bindings and patterns added since.

The token store uses schema 3 to preserve pane-credential ownership. Older builds freeze this file without rewriting it. Do not use `state.rollback {"store":"tokens"}` or restore the old backup over `tokens.json`. For a cold downgrade, keep the current file intact, use a separate state copy with the older build, and reissue the grants needed there; mixed-version live handoff is unavailable for this store.

If you downgrade to a build that cannot read a newer saved-host format, the host list can be empty. Seyal leaves the newer store in place so you can see the saved hosts again when you return to a compatible build.
