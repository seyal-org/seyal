# Prompt recordings

Raw bytes that a terminal receives from a real shell with a real prompt, for offline tests of
how Seyal draws over a prompt. Only output that the shells and prompts generated is stored: no
third-party source. Files are named `<prompt>-<size>.vt` (`80x24` and `50x12`), 36 files, about
83 KB in total, each under 5 KB.

| Prompt | Shell | Variants |
| --- | --- | --- |
| `zsh-plain-*` | zsh 5.9 (macOS `/bin/zsh`) | `one` line, `two` lines, `right` (RPROMPT) |
| `bash-plain-*` | bash 3.2.57 (macOS `/bin/bash`) | `one`, `two`, `right` (cursor save, jump to the right edge, restore; bash has no right prompt) |
| `p10k-*` | zsh, Powerlevel10k v1.21.0 | `one`, `two`, `right` (status segment), `transient` (right plus transient prompt: the old prompt is redrawn short after Return) |
| `starship-zsh-*` | zsh, Starship v1.28.1 | `one`, `two`, `right` (`right_format`) |
| `starship-bash-*` | bash, Starship v1.28.1 | `one`, `two` |
| `ohmyzsh-*` | zsh, Oh My Zsh | `one` (theme robbyrussell), `two` (frontcube), `right` (wezm: the directory on the right) |

Each recording is the same session: the first prompt, then `echo hi`, `seq 1 60` (long output),
`false` (fails), a command of two lines (`echo one \` then `two`), `echo` of 150 characters (longer
than either width), then `exit`. The shell starts as Seyal starts it: zsh as a login shell with
`ZDOTDIR` and `SEYAL_USER_ZDOTDIR`, bash with `--rcfile`, using Seyal's own scripts copied from
`crates/seyal-core/src/shell/` (the same files `shell_integ.rs` embeds), so prompt marks
(OSC 133 A, B, C, D) and the directory (OSC 7) are in the bytes.

## Exact versions

- Powerlevel10k `v1.21.0`, commit `50a35cc8d9f1488d18fb8aea6cddcfc31189cc9f`
  (github.com/romkatv/powerlevel10k). Its git status helper is turned off, so nothing else is downloaded.
- Oh My Zsh commit `632ed7fc4db05c69070e0aae261a16c0401ce89a` (github.com/ohmyzsh/ohmyzsh; the
  project publishes no tags). Auto-update is off.
- Starship `v1.28.1` (commit `0403b337f33fd8c73a4528ff58fb1f2b2ebaa02b`), the official release
  binary, checked against its published `.sha256` file (github.com/starship/starship).

## Make them again

    scripts/prompt-kit.sh all      # fetch (pinned, checked), then record here
    scripts/prompt-kit.sh verify   # record twice elsewhere: same bytes, no personal data, each file under 64 KiB

Everything happens in `target/prompt-kit` (not in git). Every shell runs with an empty environment
plus a fixed list (see the script), with `HOME`, `ZDOTDIR` and all `XDG_*` folders in that folder.
The real dotfiles are never read. Nothing is installed; no download is run as an installer.
It takes about 3 minutes and needs network only for `fetch`. The build of Seyal is not needed.

Stable bytes come from configuration: the user is `person` (literal prompts, Starship
`env_var`, a fixed Oh My Zsh window title), the host `localhost` (`HOST`, `HOSTNAME`), no clock or
duration segment, no version control segment (git is kept out by `GIT_CEILING_DIRECTORIES`), a
fixed `HOME`. The recorder answers a cursor position query if one is sent (none was). The one
change to the bytes: the throwaway home path, which only appears in Seyal's directory report
(OSC 7, never drawn), is replaced by `/work`, so the folder reads `/work/shop`. The prompts draw
it as `~/shop`.

## Not covered

- fish: not installed here, so "not tested: fish".
- bash with Starship on the right side (Starship has no right prompt for bash); Powerlevel10k and
  Oh My Zsh under bash (zsh only).
- Git, Python, Node, Kubernetes and time segments, the Powerlevel10k instant prompt, its
  configuration wizard, other themes, other versions, other bash versions (macOS bash 3.2 has no
  `PS0`, so the bash files have no mark C).
- Live resizing, a real font (glyphs are the bytes a Nerd Font prompt sends, not drawn here),
  mouse, and input methods.
- Apple-specific files under `/etc` run as for any user of this Mac and may differ elsewhere.

Each zsh file has six prompt-start marks (A) and six prompt-end marks (B). Powerlevel10k
previously had one B per recording. Its four variants at both sizes gained five B marks each,
including the transient variant. The other 28 recordings are byte-identical. The bash files
have A, B and D.
