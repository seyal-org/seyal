# Approved workspace UI

## Reference and scale

Use the five approved attachments together. Image 3 defines the native window proportions. Images 1 and 5 define the expanded tree, with Image 5 supplying the process subtitle. Image 2 supplies the four appearance palettes. Image 4 supplies the exact pane-header controls. The mockup surrounds, captions, arrow below the composition, and example session content belong to the reference presentation.

Measurements below are from the attachment pixels. Convert the window composition to logical points at the assumed 2× reference scale, and compare at the same content size and device scale. The sidebar close-ups are enlarged relative to the window composition. Use their proportions within the window sidebar width. Confirm font identity and optical sizing against live captures.

| Component | Reference measurement | Logical target |
| --- | --- | --- |
| Window content | Image 3, x 70–1536, y 39–938 | 733 × 450 pt at 2× |
| Left sidebar | Image 3, x 70–418 | 174 pt in reference. The follow-up walkthrough uses approximately 199 pt by default to make full directory labels more readable. |
| Title and tab areas | Image 3, y 39–107 and 169–232 | 34 and 31.5 pt. The walkthrough revision places the existing tab row directly below the title bar. |
| Sidebar selection | Image 3, x 84–404, y 173–230 | 7 pt inset, 29 pt high, ~5 pt radius |
| Workspace label / tab label / pane label | Images 1, 3, 5 | System sans, 14 pt semibold / 13 pt / 12 pt at default interface size after follow-up |
| Tree depth and secondary type | Images 1 and 5 | Indent each depth by 8 pt after follow-up. Use 11 pt regular type for directory and process subtitles. |
| Pane tree row | Image 5, selection y 267–376, successive centres ~125 px apart | Two aligned text lines, ~35 pt selection, ~5 pt vertical spacing, ~5 pt radius |
| Pane control cluster | Image 4, four centres about 48 px apart | 24 pt control targets. Reuse the four existing glyphs and visual placement. |
| Pane border | Image 3, y 231–233 and x 417–420 | 1 pt. Accent border for focused pane. |
| Split divider | Image 3, x 975–979 and y 567–572 | ~2 pt visual divider. Preserve the existing resize hit area. |

## Colour and component rules

| Role | Light | Graphite | Sand | Aurora |
| --- | --- | --- | --- | --- |
| Chrome and sidebar | `#eff2f7` | `#242a33` | `#efeae1` | `#1e2b3a` |
| Pane background | `#ffffff` | `#191c22` | `#fffcf6` | `#131c27` |
| Primary text | `#364153` | `#dee4ee` | `#4f463c` | `#d9e4ee` |
| Border and split | `#e1e2e5` | `#373a41` | `#e5e1da` | `#313a45` |
| Selection | `#dee7f8` | `#38455d` | `#e7dac5` | `#2c474c` |
| Accent | `#3662e3` | `#8aa9f9` | `#a85923` | `#68d1bf` |

Image 3 also samples a light window bar of `#eaedf2`, workspace heading surface of `#f8fafc`, sidebar of `#f2f4f8`, focused pane header of `#e9f0fe`, unfocused pane header of `#f5f7fa`, and secondary text of `#677389`. Image 5 uses `#f2f4f8` for the tree, `#dee7f8` for the selected pane, `#0d0d0d` for tree labels and `#5d5d5d` for secondary lines. Image 1 uses separate workspace and pane selection fills, `#e2e9f6` and `#d8e3fa`.

- Default workspace swatches in reference order are blue `#3662e3`, teal `#439288`, red `#ca3a31`, purple `#883ae1`. Use the same swatch in every mode and use its colour for the active tab stripe (inactive tabs show it dimmed) and the tint of the sidebar folder icon (open when the workspace is expanded, closed when collapsed). Owner decision (pane signals): pane borders no longer carry the workspace colour. Owner decision (2026-12-16, one light weight everywhere): every pane edge, focused or not, uses the one border width. The focused pane has a brighter neutral outline, and a pane that needs you or failed takes the status colour on its edge; when that pane is focused it also gets a neutral line of the same width just inside it. Owner decision (2026-12-16): panes are square (superseded 2026-12-18: panes are rounded cards by default, `ui.pane_radius` 10 and `ui.pane_gap` 8, and `0` restores square), and on macOS the grid keeps `ui.window_inset` (default 5 pt) from the window's side edges where no panel sits, so rounded window corners do not clip a pane; the tab bar background still spans the full width. Owner decision (2026-12-16): closing a pane closes its workspace when every tab of the workspace is empty and another workspace remains (`close_empty_workspace` on `pane.close`). A workspace context-menu override is portable by exact workspace name in the TOML config.
- Verified status defaults are working blue `#3662e3`, awaiting input or approval amber `#cc7c2e`, running or successful green `#4ca154`, failure red `#ca3a31`, idle grey `#97a2b6`. Unknown has no activity dot. Keep the status column right-aligned and use the existing terminal and workspace glyph vocabulary.
- Expose System, Light and Dark appearance, palette selection, accent, workspace and status colours, UI and terminal font sizes, sidebar width, padding, spacing, border width and radii. Terminal palette selection remains independent of chrome appearance and updates live. Match compatible terminal theme files against the pinned terminal library and verify indexed and default colours end to end.
- Use one compact left navigator. Workspaces-only shows workspace rows, tabs mode adds tab rows, and panes mode adds pane rows nested under their tab. Default to panes mode with the active workspace and active tab expanded. Clicking a workspace row, or a tab row in panes mode, selects it and opens its branch; clicking the selected row folds it and again opens it, and the keyboard goes to the terminal pane the row selects (owner decision, 2026-12-16). The chevron toggles alone. Keep counts at the trailing edge and preserve scroll access to every visible row.
- Use the workspaces-only title, swatch, trailing count, and active background in every navigator mode. Put the disclosure chevron at the leading edge of every expandable row, before its icon, at one offset per nesting level; counts and state dots stay trailing (owner decision, 2026-12-16, replacing the earlier trailing placement). Use a 34 pt default tree row with a 7 pt gap and a slim focus marker on the pane row. In workspaces-only mode, show the directory, branch and verified agent status when available. Reserve the blue background for the workspace row.
- Keep the existing tab strip controls and shortcuts. Keep the terminal icon and pane name before the existing split right, split below, maximize/restore and close cluster. Terminal bounds, independent scrollback and resize hit targets remain owned by the existing split layout.

## Names, process information and density

Workspace, tab and pane context menus and configurable keyboard shortcuts open the existing rename interaction for the respective resource. Persist custom names through the existing layout state. Unnamed tabs use their workspace ordinal. Keep tab labels on one line. Directory details belong to panes. In the tree, an unnamed pane uses its directory as the primary label, with the foreground executable on the second line. Header titles use the directory name and keep the full path available as metadata.

| Header density | First line | Second line | Third line |
| --- | --- | --- | --- |
| Minimal (default) | Terminal icon, pane name, working directory, process when distinct, existing controls | | |
| Compact | Terminal icon, pane name, existing controls | Working directory and active process | |
| Detailed | Terminal icon, pane name, existing controls | Working directory | Active process and verified status |

Expose working directory, process label, process icon and status visibility. Show status and dots for agents with verified lifecycle signals. Keep ordinary shell status out of the navigation and header. The directory remains available through the pane tooltip. Elide long metadata before it reaches controls. Retain complete labels in accessibility text and rename fields.

Use the runtime's existing shell integration, OSC and agent signals where available. Add generic foreground process inspection only for information those signals cannot provide. A process name identifies an executable. Running commands, completion, failure, agent working, waiting for input and approval require their respective evidence. Remote information is available only through the remote runtime or its shell integration. A local SSH process alone identifies the local transport. Scope monitoring to changes and bounded background sampling, independent of PTY output and the frame loop.

## Acceptance evidence

- Capture the running native app in isolated state. Compare the matching content crop with the reference side by side. Check surface colours, label sizes and weights, row heights and insets, indentation, icon and status positions, selection, pane outlines and control bounds. Capture again after corrections.
- Capture Light and Graphite, a single pane and a multi-split layout, all three tree modes, and all three header densities. Exercise collapsed and expanded branches and a 10-tab, 40-pane workload with reachable navigation and controls.
- Exercise simultaneous real agent, Node, Python, file-watcher, build, SSH and ordinary shell sessions. Verify process transitions, independent rename and restart persistence, live theme switches, and unchanged split, zoom, close, keyboard and scrolling behavior.
- Run the regression and hardware rendering measurements with the exact tested revision. Report skips, missing evidence and material visual differences for maintainer approval.
