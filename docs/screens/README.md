# Terminal screenshots

Generate the captures from the repository root:

```sh
cargo build --release -p seyal-term
term=target/release/seyal-term
"$term" --snapshot docs/screens/01-startup.png --size 1080x675 --script docs/screens/scenes.json
"$term" --snapshot docs/screens/13-divider-before.png --size 1080x675 --script docs/screens/interactions.json
"$term" --snapshot docs/screens/25-session-switcher.png --size 1080x675 --script docs/screens/session-switcher.json
"$term" --snapshot docs/screens/26-activity-sidebar.png --size 1080x675 --script docs/screens/activity.json
"$term" --snapshot docs/screens/29-workspaces.png --size 1080x675 --script docs/screens/workspaces.json
"$term" --snapshot docs/screens/11-light-theme.png --size 1080x675 --script docs/screens/light-theme.json
"$term" --snapshot docs/screens/12-hidpi-scale-2.png --size 1080x675 --scale 2 --script docs/screens/hidpi.json
# Settings window pages (write the five snapshots into the current directory; they are not baselines)
"$term" --snapshot settings-final.png --size 1180x760 --script docs/screens/settings.json
# Mid-transition frames of a page change (animations on; times are approximate)
"$term" --snapshot settings-final.png --size 1190x790 --script docs/screens/settings-transition.json
for n in find font broadcast tabs links move; do
  "$term" --snapshot docs/screens/keys/$n-out.png --size 1080x675 --script docs/screens/keys-$n.json
done; rm docs/screens/keys/*-out.png
```

Each script uses a fresh in-memory runtime. Pointer coordinates are logical pixels and are scaled with the viewport. The interaction script checks pane counts and visible views through zoom and restore.

## Capture the live window

Call the running terminal's socket from CLI or the MCP tool `seyal_ui_screenshot`. Use a new absolute path for each capture.

```sh
seyalctl ui.screenshot '{"path":"/tmp/seyal-live.png"}'
```

The PNG contains the last GPU frame submitted for presentation. The response includes its pixel size and the window's current display, position, size, scale, focus and occlusion. `window.display.primary` identifies whether the window is on the primary display. Platform window controls and other OS overlays are outside the GPU texture.

The live light-theme regression test opens a real macOS window from settings in a temporary `SEYAL_STATE_DIR`, then checks the captured chrome, dark terminal text and selection against the light palette.

```sh
cargo test --release -p seyal-term --test mcp_stdio live_window_presents_saved_light_theme_on_primary_display -- --ignored
```

## Main scenes

| Image | Contents |
|---|---|
| [01 startup](01-startup.png) | Single shell and unified title strip. |
| [02 ls and colors](02-ls-colors.png) | Real shell output and ANSI colors. |
| [03 split right](03-split-right.png), [04 split down](04-split-down.png) | Tiled pane layouts. |
| [05 palette](05-palette-pane.png), [06 parameter prompt](06-parameter-prompt.png) | Filtered action palette and text prompt. |
| [07 approval](07-approval-toast.png) | Approval request while terminal sessions remain visible. |
| [09 tab agent](09-tabs-agent.png), [10 client pane](10-client-pane.png) | Agent state in the tab strip and a pane opened through the client socket. |
| [11 light theme](11-light-theme.png), [12 HiDPI](12-hidpi-scale-2.png) | Light theme with a selected terminal line, and 2× scale. |
| [25 session switcher](25-session-switcher.png), [26 activity sidebar](26-activity-sidebar.png) | Host-grouped session picker and activity states with claimed/observed labels. |
| Service reattach and restore | Live window attached to a service: a window killed with `kill -9` and reopened shows the same panes, scrollback and a running `sleep 300`; after the service itself was killed, the layout (titles, split sizes) returns with fresh shells. |

## Pointer and keyboard interactions

| Action | Before | Preview | After |
|---|---|---|---|
| Divider drag and double-click balance | [13](13-divider-before.png) | [14 preview](14-divider-preview.png) | [14 resized](14-divider-resized.png), [14 balanced](14-divider-balanced.png) |
| Header drag to an edge (retile) | [15](15-edge-before.png) | [16](16-edge-preview.png) | [17](17-edge-retiled.png) |
| Header drag to center (swap) | [18](18-center-before.png) | — | [19](19-center-swapped.png) |
| Zoom by header button, double-click, and keyboard | [20](20-zoom-before.png) | — | [21 zoomed](21-zoomed.png), [22 restored](22-zoom-restored-doubleclick.png), [23 key](23-zoom-key.png), [24 restored](24-zoom-restored-key.png), [32 button](32-pane-zoom-button.png), [33 restored](33-pane-zoom-button-restored.png) |
| Split rotation by key | [24](24-zoom-restored-key.png) | — | [27 rotated](27-rotated-split.png) |

## Keys and mouse (captures in `keys/`)

Scripts accept key steps written as chords (`"Cmd+Shift+]"`, `"Cmd+Alt+I"`), `Enter`/`Alt+C`/`Escape` while the find bar is open, and mouse steps with `"mods":["cmd"]` (`"mods_after":true` keeps them held for the next step). They run the same commands the window runs for real key and pointer events.

| Feature | Script | Captures |
|---|---|---|
| Find: match count, current match marked, case toggle | `keys-find.json` | [first](keys/find-1.png), [next](keys/find-2.png), [case on](keys/find-case.png), [closed](keys/find-closed.png) |
| Font zoom (⌘= ⌘0 ⌘-) | `keys-font.json` | [normal](keys/font-0.png), [larger](keys/font-larger.png), [smaller](keys/font-smaller.png) |
| Broadcast badge and typing to every pane | `keys-broadcast.json` | Replay the fixture |
| Tab keys and drag-reorder with insertion bar | `keys-tabs.json` | [tab 1](keys/tab-1.png), [next](keys/tab-next.png), [drag](keys/tab-drag.png), [after](keys/tab-dragged.png) |
| ⌘-hover link underline | `keys-links.json` | [hover](keys/link-hover.png) |
| ⌘-drag a pane: swap preview, new-tab preview, result | `keys-move.json` | [Completed move](keys/move-newtab-done.png) |

The live window could not present frames here (the display is locked), so these are offscreen captures from the real renderer on Apple M5 Pro Metal. Full screen, file drops and the real key-event path are not captured; the key table and gesture rules are unit-tested.

## Panels (captures in `panels/`, regenerate with `panels/capture.sh`; behaviour in [../panels.md](../panels.md))

| Feature | Capture |
|---|---|
| Sidebar rows (folder, branch, agent chip) with changed files and a coloured diff | [changes-diff](panels/changes-diff.png) |
| File explorer, keyboard selection | [files](panels/files.png) |
| Enter on a changed file: diff in a new pager pane | [diff-pager-pane](panels/diff-pager-pane.png) |
| Bell dropdown: agents that need you, across workspaces | [bell](panels/bell.png) |
| Palette with tabs and agents | [palette-tabs-agents](panels/palette-tabs-agents.png) |
| Light theme; narrow window (no panels) | [light](panels/light.png), [narrow](panels/narrow.png) |

Offscreen captures only: the display is locked here, so the live window could not present a frame to `ui.screenshot`.

## Visual findings

- The captures use rounded pane chrome, proportional system text and a single blue accent. Review passes adjusted label spacing, tab attention and hover states, panel contrast and the composition behind overlays. Every PNG is under 200 KB.
- The session switcher groups tabs under the local host. Core does not expose remote host identity on tabs. “Add Remote Host” opens the registered host action.
- Long labels and activity details ellipsize. Terminal lines still wrap at narrow pane widths.
- Dark, light and 2× offscreen captures and the live light window were checked on Apple M5 Pro Metal. Physical moves between mixed-scale displays and other GPUs remain unverified.
