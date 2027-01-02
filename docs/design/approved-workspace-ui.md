# Approved workspace UI

## Design system decisions (2026-12-18)

The settings `ui.tabs`, `ui.window_inset`, `ui.right_panel_width` and `ui.tab_hover_delay_ms` below are available as settings.

The owner approved the [design system](design-system.md) as the target for desktop chrome. Until each part ships, the implemented rules below stay authoritative for current behaviour. When a part ships, these decisions replace the conflicting rules:

1. **Navigation.** Workspaces move to a title-bar workspace dropdown, and the sidebar lists the active workspace's tabs (with the active tab's panes nested). This replaces the three navigator modes. Tabs can also sit in the title bar (`ui.tabs`), and the sidebar can be expanded, a rail, or hidden (`ui.sidebar`), and is resizable. With an expanded sidebar holding the tabs, the panes start 8 pt from the top edge. The controls are in the sidebar's top strip, where empty space drags the window. Search, Bell and Right panel use icons with names and key hints. With tabs in the title bar, the sidebar contains Agents and Connections. The rail and title bar retain their configured placements.
2. **Panes are rounded cards** separated by a gap (defaults: 14 pt radius, 10 pt gap; half the gap also surrounds the grid). This replaces the 2026-12-16 square-pane decision. `ui.window_inset` remains for panes that touch the window edge. *Shipped.*
3. **Workspace colour** is shown as the workspace orb and tint in the dropdown and title bar. It no longer appears as the tab stripe.
4. **Focus** is the accent ring (line plus soft halo) instead of the brighter neutral outline and the inner neutral line. It is drawn around the card when a tab has more than one pane or the focused pane has an agent, glides to the newly focused card (spring, 300 ms) and snaps when motion is off. Status colours on pane edges are unchanged. *Shipped.*
5. **Process icons** are on by default (`ui.show_process_icon = true`), drawn as tiles from a user-extendable manifest.
6. **Right panel** is one card (radius 14, card elevation, 10 pt from the panes) with a full-width Changes / Files / Activity segment, a close button and a hairline. Activity lists agents and background work and replaces the older activity column and its overlay (⌘⌥0 opens it). The panel is closed until opened (`ui.right_panel = hidden`; `auto` stays a choice) and its width is `ui.right_panel_width`, set by dragging its left edge. *Shipped (PR 7).*
7. **New settings:** `ui.tabs`, a `rail` value for `ui.sidebar`, and `ui.tab_hover_delay_ms`, alongside the existing motion and shortcut-hint settings.

Added by the owner on 25 December 2026:

8. **Connections** is a tab of the window (⌥⇧⌘K), not a layer over the panes, and replaces the planned Targets sidebar view. A page where you stay and work is a tab; a quick choice opens beside what was clicked; esc closes lists and cards, never a tab. New Host opens inside it. The Connections row at the foot of the sidebar opens the Connections **list** (below, item 9), whose last row, Manage Connections, opens the tab. The tab is in the list of tabs (left, top, rail), counts for ⌘1 to ⌘9, is not in Core's layout, and closes with ⌘W; there is no Done button.
9. **Quick Connect** (⇧⌘K) replaces the Connections popover. It is one list: it hangs beside the Connections row of the sidebar (above it, 440 wide, at most 520 high, scrolls inside, the panes are not dimmed), to the right of the rail's tile, and in the middle of the window (600 wide, dimmed) only when the sidebar is hidden or the window is very low. Rows: find or type an address; Open now and Recent, each server with its prod or staging label and, under it, its open panes when more than one; New Connection… and Manage Connections ("opens a tab") at the foot; keys ⏎ go there, ⌘⏎ new tab, ⌥⏎ split. Nothing is edited in it. The right panel stays as approved (Changes, Files, Activity).

Measurements and states: [design system §9](design-system.md#9-connections-surfaces-owner-decision-2026-12-25-built).

Porcelain and Graphite become the default light and dark finishes. The four palettes below remain selectable.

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
| Pane background | `#ffffff` | `#1d1e22` | `#fffcf6` | `#131c27` |
| Primary text | `#364153` | `#dee4ee` | `#4f463c` | `#d9e4ee` |
| Border and split | `#e1e2e5` | `#373a41` | `#e5e1da` | `#313a45` |
| Selection | `#dee7f8` | `#38455d` | `#e7dac5` | `#2c474c` |
| Accent | `#3662e3` | `#8aa9f9` | `#a85923` | `#68d1bf` |

Image 3 also samples a light window bar of `#eaedf2`, workspace heading surface of `#f8fafc`, sidebar of `#f2f4f8`, focused pane header of `#e9f0fe`, unfocused pane header of `#f5f7fa`, and secondary text of `#677389`. Image 5 uses `#f2f4f8` for the tree, `#dee7f8` for the selected pane, `#0d0d0d` for tree labels and `#5d5d5d` for secondary lines. Image 1 uses separate workspace and pane selection fills, `#e2e9f6` and `#d8e3fa`.

- Default workspace swatches in reference order are blue `#3662e3`, teal `#439288`, red `#ca3a31`, purple `#883ae1`. Use the same swatch in every mode and use its colour for the active tab stripe (inactive tabs show it dimmed) and the tint of the sidebar folder icon (open when the workspace is expanded, closed when collapsed). Owner decision (pane signals): pane borders no longer carry the workspace colour. Owner decision (2026-12-16, one light weight everywhere): every pane edge, focused or not, uses the one border width. The focus accent outlines the pane receiving keyboard input. A pane that needs you or failed can show its state colour on its edge. Owner decision (2026-12-16): panes stay square, and on macOS the grid keeps `ui.window_inset` (default 5 pt) from the window's side edges where no panel sits, so rounded window corners do not clip a pane; the tab bar background still spans the full width. Owner decision (2026-12-16): closing a pane closes its workspace when every tab of the workspace is empty and another workspace remains (`close_empty_workspace` on `pane.close`). A workspace context-menu override is portable by exact workspace name in the TOML config.
- Verified status defaults are working blue `#3662e3`, awaiting input or approval amber `#e08a1e`, running or successful green `#2fa14a`, failure red `#d9453b`, idle grey `#97a2b6`. Unknown has no activity dot. Keep the status column right-aligned and use the existing terminal and workspace glyph vocabulary.
- Expose System, Light and Dark appearance, palette selection, accent, workspace and status colours, UI and terminal font sizes, sidebar width, padding, spacing, border width and radii. Terminal palette selection remains independent of chrome appearance and updates live. Match compatible terminal theme files against the pinned terminal library and verify indexed and default colours end to end.
- Use one compact left navigator. Workspaces-only shows workspace rows, tabs mode adds tab rows, and panes mode adds pane rows nested under their tab. Default to panes mode with the active workspace and active tab expanded. Clicking a workspace row, or a tab row in panes mode, selects it and opens its branch; clicking the selected row folds it and again opens it, and the keyboard goes to the terminal pane the row selects (owner decision, 2026-12-16). The chevron toggles alone. Keep counts at the trailing edge and preserve scroll access to every visible row.
- Use the workspaces-only title, swatch, trailing count, and active background in every navigator mode. Put the disclosure chevron at the leading edge of every expandable row, before its icon, at one offset per nesting level; counts and state dots stay trailing (owner decision, 2026-12-16, replacing the earlier trailing placement). Use a 34 pt default tree row with a 7 pt gap and a slim focus marker on the pane row. In workspaces-only mode, show the directory, branch and verified agent status when available. Reserve the blue background for the workspace row.
- Keep the existing tab strip controls and shortcuts. Keep the terminal icon and pane name before the existing split right, split below, maximize/restore and close cluster. Terminal bounds, independent scrollback and resize hit targets remain owned by the existing split layout.

## Names, process information and density

Workspace, tab and pane context menus and configurable keyboard shortcuts open the existing rename interaction for the respective resource. Persist custom names through the existing layout state. An unnamed tab uses the focused pane’s agent title or known connection destination, then its project or folder. Keep tab labels on one line. In the tree, an unnamed pane uses its directory as the primary label, with the foreground executable on the second line. Header titles use the directory name and keep the full path available as metadata.

Header rows come from `ui.pane_header_lines` (TOML only, 1 to 3, default 1). `ui.pane_header` still chooses what the detail shows: the folder, the program or both.

| Header rows | First line | Second line | Third line |
| --- | --- | --- | --- |
| 1 (default) | Terminal icon, pane name, detail (working directory, process or both), status, existing controls | | |
| 2 | Terminal icon, pane name, status, existing controls | Detail (working directory, process or both) | |
| 3 | Terminal icon, pane name, existing controls | Working directory | Active process and verified status |

Each row sits one row height (16 pt) below the one before, the first row's centre included. The header keeps the height its row count gives, so panes side by side stay level. When a row has nothing to show (for example no directory to show), the rows below move up, so no blank row sits between the title and the text under it. The status follows the last text, or takes the second row alone.

Expose working directory, process label, process icon and status visibility. Show status and dots for agents with verified lifecycle signals. Keep ordinary shell status out of the navigation and header. The one exception is a pane with no agent whose shell stated a failed command or whose program ended. It already carries a colour mark (the failed command's bar or the exit notice), so its header chip puts that outcome in words, such as **Failed (exit 2)** or **Exited**. Running and idle shells get no chip. The directory remains available through the pane tooltip. Elide long metadata before it reaches controls. Retain complete labels in accessibility text and rename fields.

Use the runtime's existing shell integration, OSC and agent signals where available. Add generic foreground process inspection only for information those signals cannot provide. A process name identifies an executable. Running commands, completion, failure, agent working, waiting for input and approval require their respective evidence. Remote information is available only through the remote runtime or its shell integration. A local SSH process alone identifies the local transport. Scope monitoring to changes and bounded background sampling, independent of PTY output and the frame loop.

## Acceptance evidence

- Capture the running native app in isolated state. Compare the matching content crop with the reference side by side. Check surface colours, label sizes and weights, row heights and insets, indentation, icon and status positions, selection, pane outlines and control bounds. Capture again after corrections.
- Capture Light and Graphite, a single pane and a multi-split layout, all three tree modes, and all three header densities. Exercise collapsed and expanded branches and a 10-tab, 40-pane workload with reachable navigation and controls.
- Exercise simultaneous real agent, Node, Python, file-watcher, build, SSH and ordinary shell sessions. Verify process transitions, independent rename and restart persistence, live theme switches, and unchanged split, zoom, close, keyboard and scrolling behavior.
- Run the regression and hardware rendering measurements with the exact tested revision. Report skips, missing evidence and material visual differences for maintainer approval.

## Proposed: review view and Changes panel (awaiting owner approval)

Not yet approved. **Not in release 0.0.1-beta.6.** The Changes panel shows one thing at a time: the changed files under folder headings, or one file (‹ All files, position, previous/next, Expand, name and folder) with its diff. Comments show in full under their lines as cards; new and edited comments are written in a box under the lines. The footer counts the comments and has a primary **Send N…** that opens a small sheet (agent, message, Cancel, Send). The wide review is a tab named Review (one for each project, the project and its files under the name in the list), a card (radius 14, card elevation) covering the panes and the right panel, right of the sidebar, with no close button of its own, with a 40 pt header (title, All changes / New since I sent, Unified / Side by side, Send N comments, close), a file list, the same diff rows and a 30 pt footer. It reuses the existing tokens, segmented control, buttons, text editor and confirmation card. Captures: `docs/screens/review/capture.sh`.

## Window, Agents and attention

The tabs represent terminals and destinations. They carry one trailing mark for the most important state inside, in the same position for sidebar and title-bar tabs. The raised grey tab is the open one. The focus accent outlines the pane receiving keystrokes and outlines and fills its agent row. Title-bar tabs that do not fit are available through **N more** or **⋯** in a compact window.

Agents stays in the visible sidebar in every tab placement. A request takes the lead agent’s row, with completion progress and task segments from its own retained assignments. The card lists each shown task with its worker and state. A sidebar with no agents shows one folded heading. A row is at most 44 pt tall and uses two lines for the task and the agent. The trailing state mark has a spoken name. The card beside the row gives the time in that state, the agent, Asked, Now, Then, Where and a reported question. Keyboard navigation reaches the same card. A waiting pane describes what comes next and offers **Start Now** when Core can advance that exact task.

The Bell is the attention inbox. It opens under its button. The badge and heading count pending requests across tabs, unmatched input waits, unwoken mail and open errors. Approvals open the existing request card. The pane is where the conversation happens. Changes owns file changes and their attribution. Activity owns a selected agent's history, background work and ended runs. Connections owns hosts, clusters, grants and connection activity.
