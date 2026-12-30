# Accessibility (SEC-014)

Status: **partially implemented, not qualified.** No screen-reader, zoom or contrast testing has been done by a person or tool on real assistive technology (the test machine's screen was locked; no VoiceOver/NVDA/Orca run). Nothing below claims otherwise.

## Core side (headless, `seyal-core`)
- **Text first:** every state a client shows is available as text through actions: `session.read`/`session.screen` (visible text), `agent.*` (state plus its source: reported vs observed), `inbox.list`, `request.list`, `job.get`, `attention.list`. No result is only an image or a colour.
- **Non-colour state:** states are words (`blocked`, `done`, `working`, `failed`, `unknown`), never colour-only.
- **Stable ids:** sessions `sN`, requests `rN`, jobs `jN`, hosts `hN`, tasks `tN`, plans `pN`; panes and tabs keep their id for life. Ids are monotonic counters and are not reused while a state file lives. A client should key accessibility nodes on them (a screen reader's focus survives re-layout).
- **Structured views (`view.*`)** are plain data (`json`, `table`, `diff`, `artifact`); control characters are replaced, so they are safe to read aloud or render as text.
- **Events** (`events.poll`) allow live-region announcements without scraping the screen.

## Connections surfaces (**Not in release 2026.12.16**)

Quick Connect, the Connections view (rail, list, host panel and each page), scope pills, New Host, the Test Connection and Install Key cards, the SSH config pages, the pane chip menus and the recovery cards give the AccessKit tree a name with its state for each row and control. Nothing typed into them reaches a pane. State is in words, never colour alone: a protected host says `protected`, a host in trouble says why. The keys are in `docs/term-keys.md`. (**Not in release 2026.12.16**)

Examples of what a node says (**Not in release 2026.12.16**):

- A host: `orders-db, Production, prod, protected, 2 panes open, 1 forward, favorite` (in Quick Connect the word of what Return does follows).
- A host in trouble: `gpu-box, Lab, dev, likely no answer`.
- A scope pill's field: `SSH, filter. Find a host, or type an address. 12 hosts.`
- A recovery card, announced when first seen: `gpu-box likely did not answer. Retry, button.`
- A finished test is announced, for example `Test passed.` or `Test failed at sign-in.`
- A narrow window slides the host panel without motion when reduced motion is on.

Status: the tree is checked by unit tests (`crates/seyal-term/src/cx/*_tests.rs`). No screen reader has read these surfaces, so they are **unverified** with VoiceOver, NVDA or Orca. (**Not in release 2026.12.16**)

## Text fields in forms (**Not in release 2026.12.16**)

The focused text field of a form has one text run per line, each with its character lengths, and a text selection (caret and anchor). A text of more than 4096 bytes, or one that is read out with escaped characters, has its value only. Soft-wrapped lines are not separate runs, and no run has bounds. Tested on the node data; not yet heard with a screen reader.

The diff comment box and the send sheet's message are multi-line text inputs. While one has the keys it has the accessibility focus, with the same text runs, caret and selection; in the side panel and the wide view. (**Not in release 0.0.1-beta.6**)

## Verified / unverified
| Item | Status | Evidence |
|---|---|---|
| Text output of screen, agents, inbox, requests | verified (unit/integration tests) | `tests/daemon.rs`, `tests/work.rs` |
| Inbox Snooze and Clear, and the pane menu's Clear, Snooze and Show Status Again, as named accessibility rows | verified (unit tests) | `app/panel_tests.rs`, `app/ui_tests.rs` |
| Ids stable within a state file | verified by tests of persistence; reuse across a state wipe not claimed | `tests/state.rs` |
| Views validated, control characters removed | verified | `tests/final.rs`, `views.rs` tests |
| Keyboard-only use of every client feature | partial: bindings in `docs/term-keys.md`; every overlay's controls are named and the reader focus is inside it (tested); not audited by a person | `accessibility_tests.rs`, `docs/qualification-input-matrix.md` |
| AccessKit tree in `seyal-term` (window, tabs, pane text and state, panels, palette, approval, confirm; program text escaped) | implemented, tree-building unit tests only | `cargo test -p seyal-term` |
| Screen reader (VoiceOver, NVDA, Orca) reading the client | **unverified** | none |
| Zoom / font scaling at large sizes | **unverified** (font size is a setting) | none |
| Contrast / high-contrast mode | **unverified** (client reads the macOS increase-contrast preference) | none |
| Reduced motion | setting honoured by the renderer; not visually verified | |
| Live-region announcements for errors, approvals, questions and risky pastes. On the development branch, `ui.toasts = off` hides pop-ups and prevents automatic request cards. Risky-paste prompts and manually opened request cards still announce. (**Not in release 2026.12.16** applies to the setting.) | implemented, **unverified** with a real reader | |

## VoiceOver runbook (for a person at a Mac; not yet run)

Use a throwaway Seyal instance (private `HOME`, `SEYAL_STATE_DIR` and `SEYAL_SOCKET`), not your running app. Turn VoiceOver on with Cmd+F5, then record the result, macOS version and commit in `docs/qualification-input-matrix.md`.

| Step | Expect VoiceOver to announce |
|---|---|
| Move to the tab strip | A tab list; each tab by name, "selected" on the current one, and the agent state in words |
| Move into a pane | The pane's title, its tab, whether it has focus, zoom state, and the agent state if any |
| Press Cmd+Shift+P | The palette as a list; each action with its description, shortcut, and a reason when unavailable |
| Trigger an approval request | An alert dialog "Approval needed" with the request text; Allow (Y), Deny (N) and Not now (Escape) as buttons that VoiceOver can press |
| Expand and restore a pane | The control named "Expand pane", then "Restore split view" |
| Run a command that prints | New output as a polite announcement, without repeating the whole screen |
| Close a tab with a running agent | A confirmation dialog; Cancel is focused first |

Pass only if every row is announced as described and operable without the pointer. Anything else is a bug: file an issue with the row and what was heard.
