# macOS compatibility report

- Tested source: `9ce9fe972b6d2f8f13ac45bfd8a759acaebc5090`
- Qualification host: Apple M5 Pro, Metal, macOS 27.2.1; 15 cores, 24 GiB RAM
- Compatibility collector: Darwin 27.2.0 arm64; Rust 1.100.1; libghostty-vt 0.2.2
- Input method: scripted session actions and winit-level IME commits. No OS input method or keyboard layout was exercised.
- Compatibility tests: 46 passed, 0 failed; the final group filtered out 187 unrelated tests.

| Program | Result / version |
|---|---|
| Vim | Pass, 9.1 |
| Neovim | Pass, 0.12.7 |
| less | Pass, 668 |
| top | Pass, installed |
| htop | Pass, 3.5.3 |
| tmux | Pass, 3.8a |
| Git | Pass, 2.56.1 |
| Bash | Pass, 5.3.20 |
| zsh | Pass, 5.9 |
| fish | Not available; not exercised |
| Claude Code / Codex CLI | Not run live; authentication required |
