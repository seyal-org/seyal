# Linux aarch64 compatibility report

- Tested source: `9ce9fe972b6d2f8f13ac45bfd8a759acaebc5090`
- Platform: Linux 6.8.0-147-generic, aarch64
- Toolchain: Rust 1.100.1; libghostty-vt 0.2.2
- Input method: scripted session actions and winit-level IME commits. No OS input method or keyboard layout was exercised.
- Compatibility tests: 46 passed, 0 failed. Targeted Linux tests outside this compatibility run: 69 passed across 8 binaries, zero skips.

| Program | Result / version |
|---|---|
| Vim | Pass, 9.1 |
| Neovim | Pass, 0.9.5 |
| less | Pass, 590 |
| top | Pass, installed |
| htop | Pass, 3.3.0 |
| tmux | Pass, 3.4 |
| Git | Pass, 2.43.0 |
| Bash | Pass, 5.2.21 |
| zsh | Pass, 5.9 |
| fish | Pass, 3.7.0 |
| Claude Code / Codex CLI | Not available; live authenticated sessions not exercised |

The initial test and compatibility wrapper calls failed with `rc=127` due to a relative-path invocation error; corrected retries passed. Cross-UID testing passed 1/1.
