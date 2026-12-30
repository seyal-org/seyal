---
title: Why the window is only a client
description: A background service owns your shells, so closing the window, or upgrading the app, does not have to end the programs running in them.
date: 2026-12-22
updated: 2027-01-01
checked_at: d6d7ae573f51b20cf644ba78edcc16fbfa86bc1a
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

## Updating the app

An app update brings a newer window than the running service. What happens next depends on the channel.

In a **stable** release on macOS, the service keeps running the old version until you restart it. You choose when: finish your work, choose **Quit Seyal and End All Shells**, and open Seyal again. The layout returns with fresh shells (`help/updates.md`). We preferred a plain step you control to an automatic one that can fail at a bad moment.

**Beta** and development builds can also hand the running shells to a new service. The window asks for this only when the old service is too old for it. Otherwise it keeps using the running service, and you restart it when you are ready. The design is in the architecture decision record (`docs/adr/0004-live-handoff.md`):

1. The old service stops accepting work, takes a snapshot of its sessions and starts the new binary with a private socket pair.
2. It passes each terminal's master descriptor to the new service with `SCM_RIGHTS`. The programs keep their process IDs because they never see their controlling terminal change.
3. The new service adopts the descriptors, rebuilds each screen from a replay and takes over the listening socket.
4. A verification step compares the snapshot with the running state: the process IDs are alive and unchanged, and the output generation is not behind.

Handoff has limits (`help/updates.md`). Process IDs and visible screens survive. Full scrollback and mouse mode do not, and output in the instant of the transfer can be lost. Active jobs, pending approvals, drafts and unfinished agent work can delay it. If Seyal cannot transfer every running terminal, it refuses and leaves the old service serving. A failure after the terminals have moved can leave the service unreachable.

## Where to read more

The [update guide](/help/updates/) covers what to do before restarting the service, and [session state](/terminal/session-state/) covers what a window close, a pane close and a service restart each do.
