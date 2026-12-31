# Terminal screenshots

Every image the capture script makes is 3840×2160 (4K UHD), a 1280×720 window rendered at scale 3, except `panels/narrow.png` (a 640×500 window, 1920×1500). The captures in `ux-approval/` are earlier review evidence and are not regenerated. The resolution is chosen so text stays sharp on high-density displays and in website or marketing use. Regenerate them all, including the two website images in `website/public/images/release-0-0-1-beta-6/` (the docs check keeps site images in the folder of the release the site describes), from the repository root:

Sidebar "Agents & processes" before/after evidence: [sidebar-agents/](sidebar-agents/README.md).

Typed `ssh` to a protected host, before/after: [typed-ssh/](typed-ssh/README.md).

```sh
cargo build --release -p seyal-term
docs/screens/capture.sh
```

The script gives the scene runner a private `HOME` with a neutral `seyal$` prompt and `/bin/sh` as the login shell, and clears `SEYAL_CONFIG`, `SEYAL_SOCKET`, `XDG_CONFIG_HOME` and `SEYAL_SNAPSHOT_FONT`, so no account name, machine name, terminal config or font setting from the capturing machine appears. Fonts still come from those installed on the machine. `SEYAL_SHOT_SIZE` and `SEYAL_SHOT_SCALE` override the logical size and scale (the runner caps each side at 4096 pixels). `12-hidpi-scale-2.png` is a 1920×1080 window at a true 2× device scale. A single scene: `target/release/seyal-term --snapshot out.png --size 1280x720 --scale 3 --script docs/screens/scenes.json`.

Scenes that are not committed baselines (run from the repository root, at the same size):

```sh
term=target/release/seyal-term
"$term" --snapshot /tmp/ws.png --size 1280x720 --scale 3 --script docs/screens/workspaces.json   # writes docs/screens/29-workspaces.png
# Settings window pages (write the five snapshots into the current directory)
"$term" --snapshot /tmp/settings.png --size 1180x760 --scale 3 --script docs/screens/settings.json
# Mid-transition frames of a page change (animations on; times are approximate)
"$term" --snapshot /tmp/settings-t.png --size 1190x790 --scale 3 --script docs/screens/settings-transition.json
# Environment labels, a protected pane's paste and broadcast checks (writes docs/screens/connections/).
# SEYAL_SSH names a stand-in ssh that starts a local shell, so no host is contacted.
SEYAL_SSH=/path/to/stand-in-ssh "$term" --snapshot /tmp/env.png --size 1280x720 --scale 2 --script docs/screens/environments.json
# Upload confirmation, the Download form (writes docs/screens/connections/upload-confirm.png, download-palette.png, download-form.png; also run by connections/capture.sh)
SEYAL_SSH=/path/to/stand-in-ssh "$term" --snapshot /tmp/transfer.png --size 1280x720 --scale 3 --script docs/screens/connections/transfer.json
```

Each script uses a fresh in-memory runtime, or one with a state directory when `SEYAL_SNAPSHOT_STATE` names a private directory (for scenes of what Core keeps on disk). Pointer coordinates are logical pixels for the 1280×720 window and are scaled with the viewport. The interaction script checks pane counts and visible views through zoom and restore.

## Golden scenes (visual regression)

`crates/seyal-term/tests/golden.rs` renders seventeen small scenes through the same renderer. At 1×: dark and light empty, busy two panes, ten panes and forty panes, compact 420×280 and large 960×600. At 2×: dark and light empty and dark busy two panes, ten and forty panes (a 640×400 window, 1280×800 pixels), compact (840×560 pixels) and large, capped at 800×500 points (1600×1000 pixels). The 10 and 40 pane scenes hold that many panes in the model (asserted), but a 640×400 window draws only a few of them, so they are stress renders, not evidence of a readable 40-pane window. The test compares them with the baselines in `crates/seyal-term/tests/golden/` within a tolerance. Most baselines were generated on Apple M5 Pro, Metal; the compact scenes were refreshed on Apple M1 after #530. Comparison runs on any hardware adapter, within the same tolerance. A software adapter or no GPU skips the scenes; each skip names the reason and the adapter, and is counted. With `SEYAL_REQUIRE_GOLDEN=1`, any skip fails instead. It is not set in `make check` or CI, because hosted runners may have no GPU.

Two more checks need no baseline. They place their samples from the layout the window reports through the `{"layout": "<file>"}` script step (pane card rects in points, scale, and the colours in force under design system §2 names). On a hardware adapter, the token check confirms that the sidebar's window surface, the card body and the focus ring's hue match their §2 tokens, and that the card edge matches the palette's border colour (not a §2 token), in Porcelain and Graphite, at 1× and 2×. The focus check moves focus between two panes in both directions. Every side of the focused card must change brightness along at least 80% of its straight length, so focus never rests on colour alone; this part runs on any adapter, software ones included. On a hardware adapter it also checks that the ring reaches the 3:1 non-text level against `surface.window` in both finishes (75% accent on Graphite, 85% on Porcelain, #527). `contrast_tests.rs` checks token contrast and that Porcelain and Graphite match the §2 table and their card edge colour. A further check, on any adapter, confirms that the focus halo carries on past the pane grid onto the title bar and the margin below. The committed baselines predate that change (they show the halo cut at the grid edge; the difference is within the comparison tolerance) until they are regenerated on hardware. The committed light baselines also show the earlier 75% Porcelain ring; that difference is within the comparison tolerance too, so they still compare, and they are due for the same regeneration. How to regenerate and review baselines: `crates/seyal-term/tests/golden/README.md`. This is not GPU qualification.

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
| [01 startup](01-startup.png) | Single shell, the sidebar with tabs and agents, and the title bar. |
| [02 ls and colors](02-ls-colors.png) | Real shell output and ANSI colors. |
| [03 split right](03-split-right.png), [04 split down](04-split-down.png) | Tiled pane layouts. |
| [05 palette](05-palette-pane.png), [06 rename](06-parameter-prompt.png) | Filtered action palette, and the inline name editor that Rename Tab opens. |
| [07 approval](07-approval-toast.png) | Approval request while terminal sessions remain visible. |
| [09 tab agent](09-tabs-agent.png), [10 client pane](10-client-pane.png) | Agent state in the sidebar and a pane opened through the client socket. |
| [11 light theme](11-light-theme.png), [12 HiDPI](12-hidpi-scale-2.png) | Light theme with a selected terminal line, and 2× scale. |
| [25 session switcher](25-session-switcher.png), [26 activity sidebar](26-activity-sidebar.png) | Tab switcher (⌘⇧S) with a filter and New Tab, and the Activity panel with blocked, working and finished agents. |
| [40 handover idle](40-handover-idle.png), [41 handover working](41-handover-working.png), [42 handover done](42-handover-done.png) | Two agents side by side (implement, review): both idle, the receiver working, the sender finished. States set with `agent.report`; synthetic repository. |
| [43 approval ask](43-approval-ask.png), [44 approval allowed](44-approval-allowed.png) | An approval for `worktree.create` with its parameters, and the window after it is allowed. Synthetic repository. |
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

Scripts accept key steps written as chords (`"Cmd+Shift+]"`, `"Cmd+Alt+I"`), `Enter`/`Alt+C`/`Escape` while the find bar is open, and mouse steps with `"mods":["cmd"]` (`"mods_after":true` keeps them held for the next step). They run the same commands the window runs for real key and pointer events. `"Cmd+K"` opens the actions menu of the highlighted row while the palette is open.

| Feature | Script | Captures |
|---|---|---|
| Find: match count, current match marked, case toggle | `keys-find.json` | [first](keys/find-1.png), [next](keys/find-2.png), [case on](keys/find-case.png), [closed](keys/find-closed.png) |
| Font zoom (⌘= ⌘0 ⌘-) | `keys-font.json` | [normal](keys/font-0.png), [larger](keys/font-larger.png), [smaller](keys/font-smaller.png) |
| Broadcast badge and typing to every pane | `keys-broadcast.json` | [on](keys/broadcast-on.png), [off](keys/broadcast-off.png) |
| Tab keys, and drag-reorder with insertion bar (tabs in the title bar, `ui.tabs = "titlebar"`) | `keys-tabs.json` | [tab 1](keys/tab-1.png), [next](keys/tab-next.png), [tab 3](keys/tab-3.png), [drag](keys/tab-drag.png), [after](keys/tab-dragged.png) |
| ⌘-hover link underline | `keys-links.json` | [hover](keys/link-hover.png) |
| ⌘-drag a pane: edge preview, swap preview, new-tab preview, result | `keys-move.json` | [edge](keys/move-edge.png), [swap](keys/move-center.png), [new tab](keys/move-newtab.png), [completed move](keys/move-newtab-done.png) |

These are offscreen captures from the real renderer on Apple M5 Pro Metal. Full screen, file drops and the real key-event path are not captured; the key table and gesture rules are unit-tested.

## Code review comments

[`review/capture.sh`](review/capture.sh) scripts the file list, the drag, the comment box, the send sheet, the comment list and the wide view in dark and light on a synthetic repository and a synthetic agent, through the window's own keys, pointer and Core's `review.*` actions. The committed images are at scale 2 (`SEYAL_SHOT_SCALE=2`), software-rendered on Linux: file list ([dark](review/file-list-dark.png), [light](review/file-list-light.png)), open file ([dark](review/file-open-dark.png), [light](review/file-open-light.png)), drag selection ([dark](review/drag-dark.png), [light](review/drag-light.png)), comment box ([dark](review/composer-dark.png), [light](review/composer-light.png)), comments under their lines ([dark](review/comments-dark.png), [light](review/comments-light.png)), send sheet ([dark](review/send-sheet-dark.png), [light](review/send-sheet-light.png)), after the send, with the agent's fix ([dark](review/after-send-dark.png), [light](review/after-send-light.png)), comment list ([dark](review/comment-list-dark.png), [light](review/comment-list-light.png)), wide view comment box ([dark](review/wide-composer-dark.png), [light](review/wide-composer-light.png)), side by side ([dark](review/wide-side-by-side-dark.png), [light](review/wide-side-by-side-light.png)), list in a narrow window ([dark](review/narrow-list-dark.png), [light](review/narrow-list-light.png)), wide view in a narrow window ([dark](review/narrow-wide-dark.png), [light](review/narrow-wide-light.png)). Set `SEYAL_SHOT_OUT` to write them elsewhere. (**Not in release 0.0.1-beta.6**)

## Panels (captures in `panels/`, made by `panels/capture.sh`; behaviour in [../panels.md](../panels.md))

| Feature | Capture |
|---|---|
| Agent tab with its folder and state, and the Changes panel with a coloured diff | [changes-diff](panels/changes-diff.png) |
| File explorer, keyboard selection | [files](panels/files.png) |
| Enter on a changed file: diff in a new pager pane | [diff-pager-pane](panels/diff-pager-pane.png) |
| Bell dropdown: agents that need you, across workspaces | [bell](panels/bell.png) |
| Palette with tabs and agents | [palette-tabs-agents](panels/palette-tabs-agents.png) |
| Light theme; narrow window (no panels) | [light](panels/light.png), [narrow](panels/narrow.png) |

Offscreen captures of a synthetic Git repository at `~/demo`.

## Connections (captures in `connections/`, made by `connections/capture.sh`)

| State | Capture |
|---|---|
| Pane context badges: two panes opened on different contexts, and a tool whose context is unknown | [kubernetes-panes](connections/kubernetes-panes.png) |

Offscreen captures of synthetic `.example` hosts. The badge scene uses a `kubectl` stand-in that prints three synthetic contexts and a copy of `sleep` named `k9s`. No kubeconfig of the capturing machine is read, and no cluster or host is contacted. Quick Connect and the Connections view are captured by `connections/capture-cx.sh` from `connections/cx/*.json`.

## Connections (`connections/cx/`)

Made by `connections/capture-cx.sh [--light] [--size WxH] [name...]`, after `cargo build --release --locked -p seyal-term` (`SEYAL_TERM=<binary>` points it at another build). With no name it runs every `cx/*.json`. Each scene has a private `HOME` and state, an `ssh` stand-in (`SEYAL_SSH`), throwaway keys and a `kubectl` stand-in, so no host or cluster is contacted. The default is 1280×720 at scale 3; the `cx-*` view scenes are 1488×846 at scale 2 (`cx-980` is 980×720, `*-narrow` and `cx-440*` are 440×720, at scale 3). These are offscreen software-renderer captures: they qualify no GPU, macOS presentation or screen reader. A scene writes the PNG that its snapshot step names into `connections/cx/`.

Fifteen of the captures are kept in the repository as a reference, and `cx/before-popover.png` shows what the two surfaces replaced; run the script for the rest. They are software-rendered on Linux, so they show layout and wording, not GPU output.

| Surface | Scripts (`cx/<name>.json` → `cx/<name>.png`) |
|---|---|
| Quick Connect | `qc-first-run`, `qc-empty`, `qc-main`, `qc-address`, `qc-command`, `qc-typed`, `qc-trouble`, `qc-narrow`, `qc-light` |
| Scope pills | `pill-offer`, `pill-ssh`, `pill-filter`, `pill-actions`, `pill-address`, `pill-command`, `pill-nothing`, `pill-keys`, `pill-k8s`, `pill-forward`, `pill-qc`, `pill-light` |
| Connections view | `cx-main`, `cx-empty`, `cx-search`, `cx-multi`, `cx-group-menu`, `cx-more-menu`, `cx-recent`, `cx-light`, `cx-980`, `cx-440`, `cx-440-light` |
| Host panel | `cx-panel`, `cx-panel-menu`, `cx-panel-more-options`, `cx-panel-port-error`, `cx-panel-config-host`, `cx-panel-light`, `cx-panel-440` |
| New Host, test, install key, SSH config | `cx-new-host`, `cx-new-host-more`, `cx-new-host-error`, `cx-new-host-light`, `cx-test-ok`, `cx-test-failed`, `cx-install-key`, `cx-import`, `cx-export` |
| Forwards, keys, activity, agents | `cx-forwards-page`, `cx-forwards-tab`, `cx-forward-new` (also `cx-forward-new-local`, `cx-forward-new-remote`), `cx-forward-port-in-use`, `cx-keys-page`, `cx-keys-walk`, `cx-activity-page`, `cx-agents-page`, `cx-agents-tab`, `cx-pages-light` |
| Kubernetes | `cx-kube`, `cx-kube-pods`, `cx-kube-pod-actions`, `cx-kube-empty`, `cx-kube-light` |
| Pane chip menus | `chip-saved-menu`, `chip-saved-menu-light`, `chip-typed`, `chip-typed-menu` |
| Recovery cards | `rec-no-answer`, `rec-sign-in`, `rec-host-key`, `rec-dropped`, `rec-unknown`, `rec-running` (no card while ssh runs), `rec-full`, `rec-narrow`, `rec-light` |
| Whole flows, and checks that nothing hidden shows | `e2e-first-run`, `e2e-first-run-light`, `e2e-first-run-440`, `e2e-card`, `e2e-card-light`, `e2e-card-440`, `e2e-pill`, `e2e-address`, `e2e-typed-save`, `e2e-fix-port`, `e2e-leak-quick`, `e2e-leak-pill`, `e2e-leak-view`, `e2e-leak-chip`, `e2e-leak-positive` |
| Overlay plumbing | `t0-quick-empty`, `t0-view-empty` |

## Visual findings

- The captures use rounded pane chrome, proportional system text and a single blue accent. Review passes adjusted label spacing, tab attention and hover states, panel contrast and the composition behind overlays. Each 4K PNG is under 500 KB.
- Long labels and activity details ellipsize. Terminal lines still wrap at narrow pane widths.
- Dark, light and 2× offscreen captures and the live light window were checked on Apple M5 Pro Metal. Physical moves between mixed-scale displays and other GPUs remain unverified.
