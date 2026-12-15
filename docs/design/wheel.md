# Wheel input routing

The session engine owns the terminal modes and the viewport. Seeing an alternate screen is insufficient to decide whether the wheel should send arrows. The engine will handle Shift as a local scroll override, then try its existing mouse encoder when tracking is enabled, then use cursor keys only when the alternate screen and DEC mode 1007 are both active. Remaining input scrolls the viewport. Alternate screens have no saved history, so local scrolling there can leave the viewport unchanged.

Routing in the window from cached screen flags would duplicate mode logic and race with PTY output. Passing the pointer cell and modifiers with the existing wheel action lets Core choose using current modes, and the mouse encoder retains the application's selected encoding and button semantics. The action still accepts line-only calls. The window accumulates signed fractions of a row within the same destination and modifier state. It uses physical cell height for pixel deltas, preserves momentum supplied by the window system, and uses the OS-adjusted sign once when converting to viewport coordinates.

Before the change, a private `seyald` with a real shell PTY ran `stty raw -echo` and set 1049, 1000, and 1006. The program printed `READY` and hex-dumped the input. `seyalctl session.wheel` with `lines=-1` delivered `1b 5b 41` (Up), despite SGR mouse tracking being active.

A Python `pty.fork()` recorder ran Claude Code 2.1.332 in a trusted empty directory with a private home and `TERM=xterm-256color`. Its classic prompt emitted none of the six queried modes. With `CLAUDE_CODE_NO_FLICKER=1`, the fullscreen prompt emitted the following in order.

```text
ESC[?1049h  ESC[?1000h  ESC[?1002h  ESC[?1003h  ESC[?1006h
```

The fullscreen capture contained no DECSET or DECRST 1007. Mouse reporting therefore takes priority over the emulator's alternate-scroll mode for this program.

CORE-009 verification passed in the engine tests, the real PTY fixture, and the terminal snapshot pointer harness on an Apple M5 Pro integrated GPU. In a separate read-only run, Claude Code resumed a local fixture transcript with 80 numbered rows in fullscreen inside `seyal-term --snapshot`. The live pane showed rows 062–080 before input and 024–041 after a 15-line upward pointer wheel event. The harness asserted that row 041 became visible and row 080 left the viewport.

For DEC mode 1016, the encoder uses the current physical cell size and reports the center of the pointer cell. The action transports cells, so it has no position within a cell. This keeps the action unchanged while giving pixel-reporting programs coordinates in pixels. The same encoder still reports cell coordinates in SGR 1006 and legacy mode. A headless session without cell-size information uses one pixel per cell.
