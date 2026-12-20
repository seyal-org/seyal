# Accessibility (SEC-014)

Status: **partially implemented, not qualified.** No screen-reader, zoom or contrast testing has been done by a person or tool on real assistive technology (the test machine's screen was locked; no VoiceOver/NVDA/Orca run). Nothing below claims otherwise.

## Core side (headless, `seyal-core`)
- **Text first:** every state a client shows is available as text through actions: `session.read`/`session.screen` (visible text), `agent.*` (state plus its source: reported vs observed), `inbox.list`, `request.list`, `job.get`, `attention.list`. No result is only an image or a colour.
- **Non-colour state:** states are words (`blocked`, `done`, `working`, `failed`, `unknown`), never colour-only.
- **Stable ids:** sessions `sN`, requests `rN`, jobs `jN`, hosts `hN`, tasks `tN`, plans `pN`; panes and tabs keep their id for life. Ids are monotonic counters and are not reused while a state file lives. A client should key accessibility nodes on them (a screen reader's focus survives re-layout).
- **Structured views (`view.*`)** are plain data (`json`, `table`, `diff`, `artifact`); control characters are replaced, so they are safe to read aloud or render as text.
- **Events** (`events.poll`) allow live-region announcements without scraping the screen.

## Verified / unverified
| Item | Status | Evidence |
|---|---|---|
| Text output of screen, agents, inbox, requests | verified (unit/integration tests) | `tests/daemon.rs`, `tests/work.rs` |
| Ids stable within a state file | verified by tests of persistence; reuse across a state wipe not claimed | `tests/state.rs` |
| Views validated, control characters removed | verified | `tests/final.rs`, `views.rs` tests |
| Keyboard-only use of every client feature | partial: bindings in `docs/term-keys.md`; not audited feature by feature | |
| AccessKit tree in `seyal-term` (window, tabs, pane text and state, panels, palette, approval, confirm; program text escaped) | implemented, tree-building unit tests only | `cargo test -p seyal-term` |
| Screen reader (VoiceOver, NVDA, Orca) reading the client | **unverified** | none |
| Zoom / font scaling at large sizes | **unverified** (font size is a setting) | none |
| Contrast / high-contrast mode | **unverified** (client reads the macOS increase-contrast preference) | none |
| Reduced motion | setting honoured by the renderer; not visually verified | |
| Live-region announcements for errors, approvals, questions and risky pastes. On the development branch, `ui.toasts = off` hides pop-ups and prevents automatic request cards. Risky-paste prompts and manually opened request cards still announce. (**Not in release 2026.12.16** applies to the setting.) | implemented, **unverified** with a real reader | |
