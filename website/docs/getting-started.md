# Get started

The packaged desktop release targets Apple Silicon Macs. Linux verification covers the headless runtime and terminal compatibility tests. The Linux desktop window, Intel Macs, and Windows are outside the verified desktop release.

## Install and launch

On an Apple Silicon Mac with Homebrew, use the Seyal cask once it is available in the project tap.

```sh
brew install --cask seyal-org/tap/seyal
open -a Seyal
```

If the tap is unavailable, check the [project releases](https://github.com/seyal-org/seyal/releases) for an Apple Silicon app archive. Extract it, move `Seyal.app` to Applications, and open it from Finder. If macOS blocks the ad-hoc signed app, verify its source and checksum against the release before following the macOS prompt in **System Settings → Privacy & Security**.

## Verify your first terminal

1. At the prompt, run `printf 'Seyal is ready\n'`. The text should appear in the pane.
2. Press **Cmd+D** to split right. Click the second pane and run `pwd`.
3. In either pane, run `export SEYAL_QUICKSTART=ready`. Close the window using its red close button and reopen Seyal. Return to that pane and run `printf '%s\n' "$SEYAL_QUICKSTART"`. Seeing `ready` confirms you returned to the same live shell.

**Cmd+W** asks to close the pane and can end its shell. Use the window close button when you want to leave the shell running.

## Verify the CLI

With the app running, open a shell and run:

```sh
seyal --ctl actions.list
```

The Homebrew cask adds the `seyal` command. For a manually installed app, use `/Applications/Seyal.app/Contents/MacOS/seyal-term` in its place.

Next, [organize your terminal](terminal.md) or [connect an MCP client](mcp.md).
