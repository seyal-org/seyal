# Terminal compatibility (F14)

How to run: `scripts/compat-matrix.sh > docs/compat-results-<platform>.md` (hermetic, prints environment, versions and results).

Linux (the run recorded in [compat-results-linux.md](compat-results-linux.md); Docker on the Mac, image `rust:latest` = Debian aarch64, from the repository root; first run builds for several minutes):

```sh
docker run --rm -v "$PWD":/w:ro -e COMPAT_COMMIT="$(git rev-parse HEAD)" rust:latest sh -ec '
apt-get update -qq >/dev/null && DEBIAN_FRONTEND=noninteractive apt-get install -y -qq vim neovim less zsh tmux htop fish procps git pkg-config fonts-noto-color-emoji mesa-vulkan-drivers libvulkan1 libxkbcommon-dev libwayland-dev libx11-dev libxcb1-dev libasound2-dev libdbus-1-dev >/dev/null 2>&1
mkdir /s && cd /w && tar --exclude=./target --exclude=./worktrees --exclude=./.tools --exclude=./.git -cf - . | tar -xf - -C /s
cd /s && export CARGO_TARGET_DIR=/tmp/t
sh crates/seyal-core/scripts/with-zig.sh sh -c "cd /s && scripts/compat-matrix.sh"' > docs/compat-results-linux.md
```

Tests: `crates/seyal-core/tests/compat.rs`, `compat_pty.rs` (byte-exact input and replies), `compat_screen.rs` (cells, malformed input, OSC policy), `compat_apps.rs` (real programs; a missing program is recorded as `not-available`, never a pass), `crates/seyal-term/src/app/compat_tests.rs` (IME commit, accessibility tree). Older fixtures: `terminal_fixtures.rs`, `finish_core.rs`, `shell_integration.rs`, `osc_query.rs`, engine tests in `engine/vt/tests.rs`.

Results: [macOS arm64](compat-results-macos.md) (7 programs pass, 3 not-available: htop, tmux, fish); [Linux aarch64, Debian container on the same Mac](compat-results-linux.md) (all 10 pass). Engine: libghostty-vt 0.2.2. Input is scripted (actions and winit-level commits); no OS input method, dead-key or layout was exercised.

## Matrix (what is asserted)

| Area | Assertion | Test |
| --- | --- | --- |
| Keys, text | exact bytes for text, UTF-8, Tab, Enter, Esc, Ctrl-letter, arrows, Home, Delete, PageDown, F5; DECCKM arrows | `compat_pty` |
| Alt keys | one behaviour on every platform, decided in the engine: Alt plus a character is ESC then the character (Shift applied; a shifted symbol as the window typed it, so Alt+Shift+1 from a script is ESC 1: the layout is unknown), ESC then the control code with Ctrl (Shift ignored, as in xterm), the character alone after `CSI ? 1036 l`; text a Mac composed (Option-b typing a symbol) is sent as typed unless option-as-alt is on; kitty flag 1 gives `CSI 97;3u`, modifyOtherKeys 2 gives `CSI 27;3;97~`. `session.send_key` takes an optional `text` (what the keyboard typed), which the window sends with Alt | `compat_pty`, `engine::vt::tests`, `seyal-term` `compat_tests` |
| Paste | bracketed wrap, end marker in the text neutralised (ESC becomes a space), over 300 KB multi-line exact, over 1 MiB refused, plain paste turns newline into CR and waits for confirmation | `compat_pty` |
| EOF, exit | Ctrl-D flushes then ends a line reader (exit 0); raw mode gets byte 0x04; exit code and signal reported; input to an exited session is accepted silently | `compat_pty` |
| Replies | DA1, DA2, DSR 5/6, DECRQM, kitty keyboard flags, XTVERSION exact; window size reports (CSI 14 t text area pixels, 16 t cell pixels, 18 t text area cells) answer from the real grid and cell size, and get no reply until the window has reported a cell size; CSI 19 t gets no reply | `compat_pty`, `engine::vt::tests` |
| Modes | 2004, 1000, 1049 reports; focus (1004) only when asked; X10, SGR 1002 and 1003 mouse bytes; kitty keyboard push and pop with `CSI u` encodings | `compat_pty` |
| Resize | SIGWINCH and `stty size` exact for four sizes; 0x0 ignored, a zero dimension clamps to 1 | `compat_pty` |
| Alt screen | 1049 restores text and cursor; vim, nvim, less, top, tmux, htop use and restore it | `compat_pty`, `compat_apps` |
| Unicode | widths and cursor for 19 sequence kinds (combining, wide, emoji, ZWJ, flags, VS15/16, keycap, Hangul jamo, ZWSP, Indic, Arabic); wrap of a wide cell; spacer cells; IME commits arrive once in order (core and window) | `compat_screen`, `compat_pty`, `seyal-term` |
| Malformed input | 12 hostile streams (bad UTF-8, truncated CSI, 3000-parameter CSI, 1 MiB OSC, unterminated OSC/DCS, 2 MiB APC, huge link, C1/NUL, repeated save, region storms, absurd cursor positions): session alive, text after renders, title bounded, no recorded fault | `compat_screen` |
| Notifications | `OSC 9;<text>` and `OSC 777;notify;<title>;<body>` ring the bell exactly as BEL does (same `term.bell` setting, rate limit and `session.bell` event); the text is not kept or shown. ConEmu's `OSC 9;<n>` commands (progress `9;4`, directory `9;9`) and other `OSC 777` reports do nothing | `engine::marks`, `engine::vt` tests, `compat_screen` |
| Policy | OSC 52: off by default (denied event), only valid base64 written (exact list asserted: valid payload and marker; invalid base64, empty, primary selection and the over-limit payload write nothing); a tmux-style passthrough OSC 52 is an ordinary OSC 52 under the same policy, never above 1 MiB, read (`?`) never answered; OSC 8: http, https, file valid, javascript/data/vbscript flagged invalid, control bytes removed; OSC 7: local and `localhost` accepted, other hosts and control or non-file URLs ignored | `compat_screen`, `finish_core` |
| Unsupported, safe fallback | sixel, OSC 1337 inline image, XTGETTCAP, CSI 19 t (screen size): ignored, no reply to the program, no clipboard write, text continues (a tmux passthrough is not unwrapped; see the Policy row) | `compat_screen`, `compat_pty` |
| Images | Kitty graphics and PTY pixel dimensions for inline graphics; absurd claimed image dimensions refused, session unaffected | `compat_pty`, `compat_screen`, `engine::vt::tests` |
| Programs | nvim and vim: bracketed paste exact, resize, mouse click to cell, exit 0. less: search, resize redraw, quit. git: colour in a diff. top, tmux, htop: launch, resize, exit. bash, zsh, fish: prompt, command, `stty size` after resize, Ctrl-C, Ctrl-D | `compat_apps` |
| Accessibility | every control in the tree has a role and a text name, pointer controls have a shortcut, zoom state and agent state are text, selection is a flag, announcements are a polite live region; tabs are a tab list (selected flag, agent state, click action to activate); a pane states its title, tab, focus, zoom and agent in words; text from programs and hosts reaches the tree with control, bidirectional and zero-width characters shown as `<U+XXXX>` | `seyal-term` `compat_tests`, `accessibility_tests` |

### Image previews in agent tools

Seyal draws Kitty graphics, including images a program prints as Unicode placeholder cells (the form Claude Code uses). Claude Code decides whether to send an image from the terminal name in its reply to XTVERSION and knows no terminal called Seyal, so panes start with `CLAUDE_CODE_FORCE_TERMINAL_IMAGES=1`, its own switch for this (setting `terminal.pane_env`: comma or newline separated `NAME=value`, so a value cannot contain a comma; entries that are malformed or named `SEYAL_*` are dropped silently; a variable the request or workspace environment sets wins; an empty setting adds none; it applies to panes started afterwards, and a `SHELL` there does not change which shell starts). A `tmux` server started in a Seyal pane keeps the variable, so Claude Code run later in it from a terminal without image support still sends images. Measured with Claude Code 2.1.352: the image is sent when XTVERSION names a terminal on its list (Ghostty is one), or with that switch, and not for `libghostty` or `seyal`. `TERM_PROGRAM` made no difference to it.

Codex CLI 0.177.4 picks its image renderer and its notification method from `TERM_PROGRAM` alone and has no switch for either, so panes also start with `TERM_PROGRAM=ghostty` (no `TERM_PROGRAM_VERSION`). Seyal draws what Codex then uses: Kitty graphics, including virtual (placeholder) placements, and OSC 9 notifications, which ring the bell. Codex also assumes some other Ghostty behaviour that Seyal does not have: no live theme updates (mode 2031 is ignored, so Codex keeps the palette it read at start) and no key-release reports. Codex 0.179.0 was run live in a pane: a pasted image showed as a thumbnail above its composer, and with `tui.notification_condition = "always"` its OSC 9 notification rang the bell. Its default condition notifies only while it thinks the terminal is unfocused, which did not happen in the run, so set that option to be told when a turn ends. Every other program in the pane sees `TERM_PROGRAM=ghostty` too; a program that picks features by that name gets what Seyal has (Kitty graphics, OSC 8 links, bracketed paste, Kitty keyboard) but not Ghostty-only ones. Remove `TERM_PROGRAM=ghostty` from `terminal.pane_env` (or set your own value) to turn this off. Seyal reports PTY pixel dimensions for applications that use them to size images. Not run: a live Codex session (needs an account).

## Not verified or known gaps

- Open items for the final pass: #33 (this list), #32 and #148 (screen reader and input matrix, `docs/qualification-input-matrix.md`).
- **Claude Code 2.1.332 and Codex 0.177.4**: installed, versions recorded, no live session (needs accounts; no paid services). The criterion for prompt, approval, resize and exit evidence is open and depends on F10 for the final pass.
- **Linux x86_64, macOS x86_64, Windows**: not run; native Linux hardware not run (container only). Real GPU rendering, OS input methods, dead keys, keyboard layouts and bidi shaping (the grid keeps logical order): not run.
- **Screen reader**: not run (#32 stays open for the pass; runbook in `docs/accessibility.md`). The tree structure is tested headless, including click actions and shortcuts on the Attention Allow, Deny and Not now buttons; what VoiceOver, NVDA and Orca actually announce is not.
- No user setting turns option-as-alt on yet: the engine switch exists and is tested, but nothing in the window sets it (so Option-b on a Mac types its symbol; #169). The scripting recorder ignores Alt (pre-existing).
- CSI 19 t (screen size in cells) is not answered (safe, but a program that probes it waits for nothing). CSI 14/16/18 t are answered once the window has reported a cell size.
- ssh to loopback: not repeated; `live_ssh` covers it.
- **bash is not a login shell in a pane** (the default shell on most Linux machines): shell integration starts `bash --rcfile <integration> -i` because bash ignores `--rcfile` in login mode. The integration script sources `/etc/profile` and the first of `~/.bash_profile`, `~/.bash_login`, `~/.profile`, so login startup runs, but `shopt login_shell` is off, `logout` refuses (use `exit`), `~/.bash_logout` does not run and `$0` has no leading dash. zsh and fish start as login shells. With the setting `terminal.shell_integration` off, bash starts as a login shell without integration.
- After F10 re-run: `scripts/compat-matrix.sh` on both platforms, the agent sessions above and the screen-reader pass.
