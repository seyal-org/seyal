---
title: Why the window is only a client
description: A background service owns your shells, so closing the window, or upgrading the app, does not have to end the programs running in them.
date: 2026-12-22
checked_at: 9bdcb38be8d00e23980389336aa9deb68f428226
author: Seyal maintainers
tags:
  - engineering
sources:
  - docs/service.md
  - docs/recovery.md
  - docs/adr/0004-live-handoff.md
  - website/src/content/docs/help/updates.md
draft: false
---

Seyal splits its work in two so that closing the window does not have to end the programs running in it. This post explains the split, what survives each kind of restart, and what does not. Each statement names the repository file it comes from, and the "Checked against" line above names the repository commit whose documents were read for this post.

## Two roles in one binary

`seyal-term` is one binary with two roles (`docs/service.md`).

- The **service** is the headless runtime. It owns the shells, serves the per-user socket that `seyalctl`, `seyal-mcp` and `--ctl` also use, restores the saved layout at start, saves it as it changes, and keeps running with no window. It detaches from the terminal that launched it.
- The **window** finds the service for its session name, starts it if it is absent, and attaches as a client. Closing or crashing the window changes nothing in the service.

A window that finds its service gone restarts it when it crashed (a stale socket is left behind) and exits when the service was stopped on purpose (`docs/service.md`). There is one service per session name: it takes an exclusive lock on the socket's lock file before the stale-socket check, so a second service exits (`docs/service.md`).

## What survives, and what the evidence is

The service document records one live check, run with an isolated socket and state directory, a real window and a GPU. A window created panes and ran `sleep 300` plus 3,000 lines of output. Killing the window left both shells running, and reopening it showed the same panes and scrollback. Killing the service while the window was open restarted it and restored titles, split sizes and working directories, with fresh shells (`docs/service.md`). That is one recorded check, not a statement about every program.

Fresh shells matter. When the service itself restarts, the programs that were running in it end. Seyal restores the layout and working directories and says so (`docs/adr/0004-live-handoff.md`, Context). The customer guide to this behaviour is [session state and restore](/terminal/session-state/).

Saving the layout is done carefully. One writer serves every state file: it writes a private temporary file, flushes it, renames it over the target and flushes the directory, so a crash leaves either the old file or the new one whole (`docs/recovery.md`). A truncated or malformed file is set aside under a `.corrupt-` name and never overwritten, and Seyal never deletes those files (`docs/recovery.md`).

## Upgrading without ending shells

An app update brings a newer window than the running service. Rather than end the shells, a new window checks the service's `workspace.create` schema. If the service still requires a name, the window asks it to hand off to the current executable on the same socket (`docs/service.md`).

The design, from the architecture decision record (`docs/adr/0004-live-handoff.md`):

1. The old service stops accepting work, takes a snapshot of its sessions and starts the new binary with a private socket pair.
2. It passes each terminal's master descriptor to the new service with `SCM_RIGHTS`. The programs keep their process IDs because they never see their controlling terminal change.
3. The new service adopts the descriptors, rebuilds each screen from a replay and takes over the listening socket. The old service exits only after the new one answers `core.hello`.
4. A verification step compares the snapshot with the running state: the process IDs are alive and unchanged, and the output generation is not behind. The design reports nothing as continuous without that evidence.

As implemented, a failed step, a protocol mismatch or a running job leaves the old service serving (`docs/adr/0004-live-handoff.md`, Status). The window then does not open. It reports the reason on stderr, or in an alert when the app is launched from Finder or the Dock. The app never stops a service on its own, so nothing is cold-stopped automatically (`docs/service.md`, `help/updates.md`). A cold restart, `core.stop {restart:true}`, stays a separate, labelled fallback that a person chooses (`docs/adr/0004-live-handoff.md`).

## What it does not carry

Handoff is bounded, and the documents say where (`docs/adr/0004-live-handoff.md`, `docs/service.md`, `help/updates.md`):

- Live process IDs and visible screens survive. Scrollback, terminal modes and the host label of remote sessions do not. Output in the instant before the old service exits can be lost.
- Handoff is refused while jobs or saved-host SSH panes are active.
- Services from releases 2026.12.16 and 2026.12.17 also refuse it when they have no live terminals.
- Mixed-version live handoff is unavailable for the token store after its move to schema 2.

Handoff is on the development branch only. It is **Not in release 2026.12.16**, and no public release is available today (`help/updates.md`). The ADR cites tests named `live_handoff_*` in `tests/fr_c.rs` that check the same process ID, the same screen and a new service answering input. This post did not run them again.

## Where to read more

The [update guide](/help/updates/) covers what to do before restarting the service, and [session state](/terminal/session-state/) covers what a window close, a pane close and a service restart each do.
