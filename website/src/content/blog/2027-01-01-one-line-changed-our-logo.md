---
title: One line changed our logo
description: The old Seyal logo was a terminal prompt, like many others. We kept the prompt, added one line, and it became an S.
date: 2027-01-01
checked_at: d6d7ae573f51b20cf644ba78edcc16fbfa86bc1a
author: Seyal maintainers
tags:
  - design
sources:
  - docs/brand/README.md
  - scripts/make-icon.py
draft: false
---

Our first logo was a prompt and a cursor: `>_`. It told you what Seyal is. It did not tell you which one. Put it in a row of terminal icons and you would have to look twice to find it.

We did not want to throw it away. The prompt is where all the work in a terminal begins, and that is still what Seyal is about. So we asked a smaller question: how little can we change to make it ours?

## One line

The answer was one stroke.

![The old logo, a green prompt and cursor, next to the new one, where a white line on top turns the same prompt into the letter S](/images/blog/logo-change.png)

A prompt is a zigzag with two strokes. An S drawn with straight lines has three. Add a line on top, leaning back towards the prompt, and the prompt becomes the lower part of an S.

We made that line white and left the prompt green. You can read the mark both ways: first the S, then the prompt that was there all along. The strokes are thicker than before, so the shape holds up at small sizes.

## The cursor stays

The cursor is still there, at the end of the S. We like what it says. Seyal (செயல்) is the Tamil word for action. A cursor is a terminal waiting for you to act.

## One mark, three colors

You can run the stable app and the beta side by side, so you need to tell them apart in the Dock. The shape is the same and the prompt changes color: green for Seyal, blue for Seyal Beta, and amber for development builds.

The whole mark is drawn by a short script in our repository, with no font and no outside artwork. If you need the logo for an article or a talk, the files are in the [brand folder](https://github.com/seyal-org/seyal/tree/main/docs/brand).
