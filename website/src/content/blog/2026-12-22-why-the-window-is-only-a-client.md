---
title: Close the window, keep your work running
description: In Seyal your shells do not live in the window. Close it, come back later, and your build is still going.
date: 2026-12-22
updated: 2027-01-01
checked_at: d6d7ae573f51b20cf644ba78edcc16fbfa86bc1a
author: Seyal maintainers
tags:
  - guides
sources:
  - docs/service.md
  - docs/recovery.md
  - website/src/content/docs/help/updates.md
  - website/src/content/docs/terminal/session-state.md
draft: false
---

You start a long build. You close the wrong window. In most terminals, the build is gone.

In Seyal it keeps going. The window only shows your shells. They run in the background, so closing the window is like turning off a screen, not the computer behind it.

## What that means for you

**Close the window when you like.** Open Seyal again and you are in the same shells, with the same programs running and the same output on screen.

**A window problem is not a work problem.** If the window ever crashes, your shells carry on. Open it again and continue.

**Undo a closed pane.** Closed the wrong one? Press **Cmd+Shift+T** within ten seconds to get it back.

**Your layout comes back.** After a restart of your Mac, your tabs, splits and folders return. The programs that were running have ended, so you start those again.

## You choose what quitting does

By default Seyal asks when something is still running: keep it going in the background, or stop it. If you always want the same answer, set it once in **Settings**.

When you want everything to end, open the command palette with **Cmd+Shift+P** and choose **Quit Seyal and End All Shells**.

## When you update Seyal

After an update, your shells keep running on the old version until you restart Seyal's background part. You pick the moment. Finish your work, choose **Quit Seyal and End All Shells**, and open Seyal again. Your layout returns with fresh shells.

## Good to know

Shells that run in the background use memory and battery like any other program. Stop what you no longer need with **Quit Seyal and End All Shells**.

Read more in [session state and restore](/terminal/session-state/), or [install Seyal](/start/install/) and try it: start something slow, close the window, and open it again.
