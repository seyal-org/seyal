# Seyal design system

Status: approved direction (owner, 2026-12-18). Implemented on main as of 2026-12-22: the Porcelain and Graphite finishes with semantic tokens (checked by `contrast_tests.rs`), type, spacing, radii and the smaller chrome icons (#412, #437), with golden scene captures in `crates/seyal-term/tests/golden/`, rendered-pixel token checks and a per-side greyscale focus check (#142). The pane focus ring is 75% accent on Graphite and 85% on Porcelain, so that it reaches the 3:1 non-text level against `surface.window` in both (#527, 2026-12-30). Still open: Glass finishes (§10) and the Increase Contrast token set, each marked where it appears. Targets (§9) was superseded on 2026-12-25 by the Connections view and Quick Connect (§9); maintainer visual sign-off for #142 is pending. The palette's default commands and every decision card, with their safe defaults and keys, are listed in [palette entries and decision surfaces](palette-and-decisions.md) (#145). This document is the target for the desktop chrome. Where it changes a rule in [approved workspace UI](approved-workspace-ui.md), the decisions are listed in that document's "Design system decisions (2026-12-18)" section. Everything not listed there still applies.

The settings `ui.tabs`, `ui.shortcut_hints_delay_ms` and `ui.tab_hover_delay_ms` are for the development branch. (**Not in release 2026.12.16**)

Seyal stays terminal-first. The chrome is calm, tactile and quick, with soft depth, rounded capsules and motion that explains a change, and the terminal keeps the largest share of the window. The design adds no product features: every control below is an entry point to an existing typed action. The exception was Targets (§9), superseded on 2026-12-25 by surfaces built on typed actions (§9).

## 1. Principles

1. **The terminal is the content.** Chrome recedes. Panes are the brightest, flattest surfaces, and chrome sits one step back.
2. **One raised thing per group.** A selected tab, menu row or segment is a raised capsule (the *lens*). Everything else in the group sits flat on the tray.
3. **Identity, state and focus are separate signals.**
   - Workspace colour is identity (orb and tint).
   - Status is semantic: a dot, chip or edge, always with a text or label equivalent.
   - Keyboard focus is the accent ring.
   - None of them reuses another's colour role.
4. **Motion explains, then stops.** Animate only the indicator that moves, never terminal content. Idle draws zero frames.
5. **Everything is data.** Process icons, finishes, names and key bindings come from documented defaults that the user can extend or override.
6. **One human-facing option, full control in config.** The Settings window asks only for the important, relevant choices. Each one changes the whole app consistently (a theme colours the chrome, the pane cards and the terminal text together), and the best defaults are picked for everything else. Every finer setting stays available in the TOML config. A setting that is expert tuning is marked `hidden` in the presentation metadata (it stays settable, searchable by key and documented), and a setting that only matters beside another carries `applies_when`.
7. **Agents can understand every key without reading the code.** Use `settings.list`, `config.print` and the configuration reference. On the development branch, setting rows include allowed values and a TOML example. Pass `"presentation":true` to `settings.list` for the window metadata. (**Not in release 2026.12.16** applies to those added fields and the `presentation` argument.) A new setting is not done until `description`, `allowed` and `example` read correctly for it.

## 2. Finishes (semantic tokens)

A finish is a complete token set. The finish for the appearance in force also colours the terminal (`term.theme = "app"`); a terminal palette differs only when the config file says so on purpose, and Settings then shows it with a way back. The existing Light, Graphite, Sand and Aurora palettes remain selectable. Porcelain and Graphite are the default light and dark finishes. Glass and Glass Dark are planned and need window translucency (§10).

| Token | Role | Porcelain | Graphite |
|---|---|---|---|
| `surface.window` | window and sidebar | `#f1f1f4` | `#17181b` |
| `surface.card` | pane card | `#ffffff` | `#1d1e22` |
| `surface.raised` | lens, selected capsule, button | `#ffffff` | gradient `#34353b` → `#2b2c31` |
| `surface.tray` | groove behind capsules | black 4.5 % | white 5 % |
| `surface.hover` | row hover | black 4 % | white 4.5 % |
| `surface.field` | text fields | black 5 % | white 7 % |
| `surface.menu` | popovers, menus | white 90 % | `#26272c` at 92 % |
| `line` | hairlines, including the lower edge of the title bar | black 7 % | white 7 % |
| `text.primary` / `secondary` / `tertiary` | | `#1c1c1f` / `#6a6a72` / `#a6a6ae` | `#ececf0` / `#a8a9b1` / `#5f6068` |
| `text.secondary` on a tray fill | the groove or capsule tray under a label (sidebar subtitles, unselected segments, the overflow tile, the jump field) | `#5e5e66` | same as `text.secondary` |
| `accent` | focus ring, selection check, switch track | `#2f6bff` | `#4b82ff` |
| `accent.fill` | primary button, menu lens, selected row, behind white text | `accent` darkened (same hue and saturation) only as far as white at 100 % and white at 94 % keep 4.5:1; the keycap plate on it is a black 16 % veil; Porcelain default about `#0a50fb` | about `#0651fb` |
| `accent.text` | links and plain buttons on menus and dialogs | `accent`, moved until 4.5:1 | `accent` lifted to about `#7396ff` |
| `danger.fill` | destructive button and lens, behind white text | `#c8392f` | `#c8392f` |
| `danger.text` | destructive words and marks | `#d9453b` moved until 4.5:1 | `#ff857a` |
| `status.*` (dot, ring, edge, chip tint) | working, needs you, running or done, failed, idle | `#3662e3`, `#e08a1e`, `#2fa14a`, `#d9453b`, `#97a2b6` | `#82a6ff`, `#ffb246`, `#5fd07a`, `#ff857a`, `#a8b1c4` |
| `status.ink.*` (chip words) | the word on the chip tint | `#2a4fc4`, `#85500a`, `#1d6b2f`, `#a82019`, `#566073` | the dot colour |

Each status has one colour per finish and every surface (sidebar, rail, pane header, quit table, palette, Activity, inbox, toasts) reads it from the same place; the dot keeps the brighter colour and only the chip's word takes the ink. A colour the person sets in `ui.status_*` replaces both finishes' dots, and the word is moved toward black or white until it reads at 4.5:1 on its tint. The needs-you wash under a row is 5 % of the status colour.

**Elevation** has three tiers. Each tier combines a hairline ring, a soft offset shadow and, on dark finishes, a 1 pt inner top highlight.

| Tier | Used by | Porcelain | Graphite |
|---|---|---|---|
| 1 card | panes | ring black 6 %; 0 1 3 black 4 % | ring white 7 %; 0 2 10 black 35 % |
| 2 raised | lens, capsules, buttons | ring black 7 %; 0 1 2 black 7 %; 0 3 10 black 5 % | ring white 8 %; inner top white 7 %; 0 2 8 black 45 % |
| 3 floating | menus, popovers, toasts, sheets | ring black 10 %; 0 12 40 black 16 %; 0 2 6 black 6 % | ring white 10 %; 0 16 48 black 60 % |

The contrast rule: primary and secondary text meet WCAG AA (4.5:1) on `surface.window` and `surface.card`. White text on any accent or destructive fill (button, lens, selected row, keycap on a filled row) reads at 4.5:1 at the lightest point of the fill's gradient. `src/contrast_tests.rs` asserts every text-on-fill pair in both finishes and in Sand and Aurora.

**Tertiary rule (owner decision, "readable grey").** Text that carries information uses `text.secondary`: the pane-header path, palette row subtitles and descriptions, section captions, the sidebar's Agents and Processes captions and counts, "N more", nested pane process names, the "Jump to anything" label, quit-table column headers, and the Keymap and footer counts. `text.tertiary` is only for repeated hints: a chord beside an already labelled item, placeholders, footer key legends, and decorative glyphs.

Increase Contrast: the client reads the macOS preference and uses it to turn animation off, but no high-contrast token set exists yet, so the opaque tokens and doubled hairlines promised here are not built. When they are, tertiary must map to secondary under it.

## 3. Type, spacing, radii

- **Font:** the system UI font, with the user's terminal font in panes. UI weights are 400, 500 and 600; 500 is new and needs renderer support (§10).

| Role | Size / weight |
|---|---|
| Workspace name, sheet titles | 13 pt / 600 |
| Row title, menu item | 13 pt / 500 |
| Body, buttons | 12.5 pt / 500 |
| Section header, pane title | 12 pt / 600 |
| Subtitle (path · process), chips | 11 pt / 400; chips 10.5 pt / 600 |

- **Spacing:** a 2 pt base with steps 2, 4, 6, 8, 10, 12, 14, 18.
- **Defaults:**
  - pane gap 10 pt
  - card header 42 pt, with 14 pt leading padding
  - terminal inset 18 pt horizontal and 14 pt bottom
  - title bar 54 pt
  - sidebar row 46 pt
  - menu row 34–40 pt
- **Radii:**
  - card 14
  - lens and sidebar row 11
  - title-bar capsule 15 (tray) / 11 (tab)
  - popover 16
  - menu row and button 9–10
  - process tile: 10 (32 pt), 9 (28 pt), 8 (26 pt), 6 (20 pt and 18 pt), 5 (16 pt)
  - chip 9
- `ui.pane_radius`, `ui.pane_gap` and `ui.border_width` stay user settings, with the defaults above.

## 4. Process tiles

A tile is a rounded square: a two-stop gradient of the process colour, a top gloss and a white 13 pt glyph. A status dot sits at the bottom-right corner, ringed in `surface.window`.

The mapping from executable to glyph and colour is a **manifest**. Seyal ships a documented default, the user can extend or override it in config, and unknown executables get a neutral terminal tile. `ui.show_process_icon` defaults to `true`.

Sizes:
- 32 pt in dialogs
- 28 pt in the rail
- 26 pt in the inbox, toasts (including the undo toast) and empty states
- 20 pt on two-line menu rows and quit tiles
- 18 pt in sidebar rows, pane headers, one-line menus, hover cards and settings navigation
- 16 pt for nested pane rows, title-bar capsules, activity tiles and file tiles
- 18 pt title-bar workspace orb, matching the sidebar row tile
- Line icons and menu glyphs are drawn at their previous sizes, then scaled 0.9 about the centre. The same transform scales stroke width, so a 1.5 pt chevron draws at 1.35 pt. Hit targets stay on the control sizes.

## 5. Components

Each component lists its states: default, hover, selected, keyboard focus, disabled, busy, failure, and narrow or overflow.

- **Workspace button** (title bar): orb in the workspace colour, name, host subtitle, a pip with the waiting count of *other* workspaces, and a chevron. It opens the workspace dropdown.
- **Jump to anything** (title bar): 190 x 32 pt, radius 11, `tray` fill (`hover` under the pointer), a 13 pt search glyph, 12.5 pt text and the palette chord at the right (11 pt), all in `text-3`. It sits 8 pt before the bell and opens the command palette (the same open-palette action as the shortcut). It hides when the bar lacks room beside the workspace button, and title-bar tabs keep their room before it does; it takes no hold-⌘ badge because it shows its chord.
- **Workspace dropdown:**
  - "Filter or create…" field
  - rows grouped by host, each with a check for current, orb, name, waiting pip and ⌥⌘1–9
  - "Create ‘query’"
  - New Workspace ⇧⌘N (generated adjective-noun name, from the configurable word lists)
  - Arrow keys and Enter; right-click gives the existing workspace context menu.
- **Tabs:** one list with three placements (§7).
  - **Sidebar row:** tile, name, `path · process`, status chip. The active tab's panes are nested below it.
  - **Agent row:** agent tile, task name, state glyph, and available workspace, branch and directory. A hover card gives the title, written state, agent, workspace, tab, pane and location. The row itself opens that pane.
  - **Rail item:** tile, short label, status dot.
  - **Title-bar capsule:** tile and name inside a tray.
  - The selected item is shown by the lens in every placement.
- **Pane card:** header with tile, name, location chip, status chip and the existing four controls (split right, split down, zoom, close). The controls show on hover and focus. The focused pane has the accent ring: a 1.5 pt line at 75 % accent (85 % on light finishes), a 14 % halo band and a soft glow outside it. The plain card edge is a 0.5 pt hairline ring (half of `ui.border_width`). A pane that needs you or failed takes the status colour on its edge, with no header tint. An unfocused working pane shows a 1 pt top line inside its corners; the focused pane hides it. A production target adds a 3 pt red leading edge and a "production" chip (§9).
- **Chips:** `Needs input`, `Approval`, `Running`, `Failed` (text plus dot, never colour alone). Location chips: host, or Kubernetes context · namespace.
- **Bell and inbox:** a title-bar bell with a count of items that need you.
  - The inbox popover has four groups: **Needs you** (Review / Reject / Show), **Working**, **Failed**, and **Done** (with age). The sidebar has no Agents section; the inbox replaces it, and the bell count equals the Needs-you entries.
  - An approval is allowed only on the full request card (the 500 ms rule), so the inbox button is **Review**, which opens that card; **Reject** answers no inline.
  - ⌘J jumps to the next waiting agent; ⇧⌘A opens approvals; ⌘⇧B opens the inbox.
- **Toast:** bottom-right, tier 3. A toast that needs you is sticky, with a glyph tile, title, `workspace › tab · message`, Jump ⌘J and Later; information toasts time out. Toast duration, position and kinds are settings.
- **Right panel:** one panel with a segmented control for Changes ⇧⌘G, Files ⇧⌘O and Activity ⌘⌥0, and a close button. It is resizable.
- **Connections:** a host chip in the sidebar footer opens the Connections view (§9). *(Owner decision 2026-12-25. Superseded text: "a host chip in the sidebar footer opens a popover", with the three items below.)* (**Not in release 2026.12.16**)
  - *Superseded:* Live and saved hosts, each with Focus (open) or Open Pane (saved).
  - *Superseded:* Add Host…, which runs the existing `host.add`.
  - *Superseded:* Open SSH Pane Here….
- **Menus, palette, dialogs, sheets:** tier 3 cards with the accent menu lens on the selected or hovered row, keyboard hints right-aligned, destructive confirmations as alert dialogs with Cancel focused, and Settings as a sheet (⌘,).
- **Hold-⌘ hints:** holding ⌘ for `ui.shortcut_hints_delay_ms` shows key badges on actionable chrome. Any other input cancels them. Placement: a title-bar control or tab carries its badge at its top right corner (rising above the glyph, never over it; the workspace button 14 pt out), a sidebar row on its tile (the left, where a badge covers no title, subtitle or chip; the right edge is where chips sit), a rail tile at its top right corner; a badge that would touch the bell's count pip hangs below its own button; badges stay inside the window and never overlap each other or a pip.

## 6. Motion

| Token | Duration | Curve | Use |
|---|---|---|---|
| `fast` | 160 ms | ease-out | hover, opacity, chip changes |
| `mid` | 300 ms | spring (slight overshoot) | lens slide, sidebar ↔ rail, panel open |
| `pop` | 240 ms | spring | menu and popover entry (scale from 0.96 plus fade) |
| `slow` | 450 ms | ease-out | toast progress, first-run reveals |
| `swap` | 260 ms | ease-out | incoming cards after a tab or workspace switch (rise 5 pt plus fade) |

The sidebar selection lens glides between rows (`mid`, spring), and the sidebar and right panel widths ease over `mid` while the panes beside them snap to the final layout (the panels are drawn at the eased width). Also built: selection lenses for title-bar tabs, segments and menu, palette and dropdown rows glide (`mid` spring; the menu lens 150 ms); popovers scale from 95% about their top-left while they fade; the undo toast slides 14 pt in over 500 ms and 8 pt out over 200 ms on Dismiss; the workspace chevron turns over as the dropdown opens; a workspace switch slides the old tabs out and the new ones in over `swap` (260 ms); side panels cut their content to the easing width and fade with it; a new pane grows from 97% and fades in over 420 ms (`born`); the sidebar content fades in over `fast` when it changes between the list and the rail; a needs-you ring pulses three times, never continuously; pane header controls fade and slide in on hover (160 ms); the title-bar tab tray drops in (`tin`, 350 ms); tooltips rise in (`tipin`, 140 ms); an inbox entry slides out (200 ms); buttons scale to 96% while pressed; popovers leave in 120 ms (`popout`). Every motion in this table is built.

Snapshot scripts accept `{"advance_ms": N}`: the next capture shows every running animation N ms after it started, deterministically.

Rules:
- Layout snaps immediately; the PTY resize uses the final rect. Only the lens and the ring interpolate toward the new rect, on their own layer, so text never animates.
- No frames while idle. Every tween ends with one final frame at rest.
- Motion is allowed only when `term.animations` is on, `term.reduced_motion` is off, and the OS reduce-motion and increase-contrast settings are off. Otherwise every transition is instant and pulses become static.
- The expanded sidebar's agent glyphs use the same GPU clock. Activity bars and the background clock sweep while their work continues. The approval ring, input bubble, failure cross, completion check, pause bars and question mark pulse on entry and settle after 2.5 seconds. At most eight visible agent icons animate in a focused window.
- Input and PTY I/O are never delayed by animation.

## 7. Layout and placement

| Setting | Values | Default |
|---|---|---|
| `ui.tabs` | `sidebar`, `titlebar` | `sidebar` |
| `ui.sidebar` | `expanded`, `collapsed` (the rail, shown as Rail), `hidden` | `expanded` |
| `ui.sidebar_width` | 12–80 cells of 174/28 pt (about 75–497 pt); dragging below the rail threshold collapses to the rail, and double-clicking the edge resets the width | 41 cells (about 256 pt) |
| `ui.tab_hover_delay_ms` | delay before the tab preview card | 600 |
| `ui.sidebar_mode` | `tabs` (Tabs only), `panes` (Tabs and panes), `workspaces` (Workspaces & tabs); a tile control, shown while `ui.tabs = sidebar` | `panes` |

- Settings has one **Tab placement** control, Sidebar, Rail or Title bar, that writes `ui.tabs` and `ui.sidebar` together; it has no live preview.
- Settings rows put the control beside the text in one fixed 176 pt control column, right-aligned (sliders put their value at the same right edge), so every such row has the same text column; only a control wider than the column (chips, tiles, a long segmented control) goes under its text. Durations read in words ("1 hour").
- With `ui.tabs = titlebar` and the sidebar hidden, tabs are title-bar capsules. ⌘\ switches between the full sidebar and the rail; ⌥⌘\ hides or shows it.
- Workspaces live in the title-bar dropdown, and the sidebar lists the active workspace's tabs. At the `workspaces` depth the sidebar also lists every workspace as a 32 pt group header (orb in the tab tiles' column, 13 pt / 600 name, needs-you pip or a 7 pt state dot, tab count in `text.secondary`, chevron), with its tabs nested 12 pt in below it as full tab rows and no panes; groups are set 8 pt apart, the active one is open, and the dropdown stays. Headers do not slide on a workspace switch, and the chevron does not animate.
- Narrow windows: the terminal keeps 320 pt. Panels shrink to their minimums, then the full sidebar becomes the rail, then the panel asked for last wins and the other steps aside (settings are kept).
- Existing shortcuts are unchanged: ⌘T, ⌘W, ⌘1–9, ⌥⌘1–9, ⌘D, ⇧⌘D, ⇧⌘P, ⌘J, ⌘,.

## 8. Surface map

| Need | Surface | Existing action |
|---|---|---|
| Agent needs you | tile dot, sidebar chip, pane edge and chip, workspace pip, sticky toast | `agent.list`, `attention.jump` |
| All agents and notifications | bell inbox | approvals, `agent.focus` |
| Background work, review | right panel › Activity | activity view |
| Git changes, files | right panel › Changes, Files | `changes.get`, `diff.view`, `files.list` |
| SSH and remote runtimes | dropdown host groups, Quick Connect, Connections view, pane location chip (**Not in release 2026.12.16** applies to Quick Connect and the view) | `host.*`, `remote.*`, `connections.show` |
| Clusters and hosts | Quick Connect (`k8s` pill), Connections › Kubernetes, pane context chip (**Not in release 2026.12.16**) | `kube.*` |
| Cloud accounts | none yet | not built |
| Everything else | Jump / palette ⇧⌘P | action registry |

## 9. Connections surfaces (owner decision 2026-12-25; built, not in release 2026.12.16)

On 25 December 2026 the owner decided:

- **Connections**, a view over the panes (⌥⇧⌘K; Ctrl+Alt+Shift+K elsewhere), replaces the planned Targets sidebar view.
- **Quick Connect**, a centred card (⇧⌘K; Ctrl+Shift+K), replaces the Connections popover.
- **New Host** opens inside Connections.
- The **right panel** stays as approved: Changes, Files, Activity.

Both surfaces are entry points to typed actions. Core's `connections.show` asks the window to show either one (a person only). Neither contacts a machine by being opened or searched. (**Not in release 2026.12.16**)

Logical measurements as built (points):

| Part | Measurement |
|---|---|
| Quick Connect card | 600 wide, centred, hung 74 from the top (higher in short windows), 16 margins in narrow windows; rows 48, field 40 |
| Connections view | the pane area inset 8; the sidebar and title bar stay; header 54 (50 narrow) |
| Rail | 182, shown from 1100 wide |
| Host panel | 404 beside the list (at most 44 % of the space left when the rail is a menu); the list keeps at least 360; rows 44 (48 narrow) |
| Breakpoints | view under 1100: the rail becomes a menu; under 640: one thing at a time, the panel slides over the list (200 ms, instant with reduced motion). While the view is open, the app sidebar is its rail under a 1100 window and hidden under 640 |

States: Quick Connect has first run (SSH config hosts, or the empty card), sections, search, typed address or pasted command, scope pills and hosts in trouble. The view has its pages (hosts, Kubernetes, Forwards, SSH Keys, Activity, Agent Access), empty and no-match, multi-selection, the host panel's four tabs, New Host, the Test Connection and Install Key cards, and the SSH config pages. A pane whose saved-host `ssh` failed carries a recovery card. Destructive or widening steps use a confirmation card with the safe button focused ([palette entries and decision surfaces](palette-and-decisions.md)). (**Not in release 2026.12.16**)

Not built (no part of the above): cloud accounts, a grid or run on many hosts, asking about a host, shared group settings, a known-hosts list and sharing.

### History: Targets (superseded by the decision above)

The text below is the direction approved before 25 December 2026. It was never built and is kept as history.

Requirements: EXP-001, EXP-006, EXP-007, EXP-009 and EXP-010 in [role-based terminal experience](../product/role-based-terminal-experience.md); issues #146 and #162. Targets is a sidebar view next to Tabs that lists, read-only, the user's kubeconfig contexts, OpenSSH config hosts and cloud CLI profiles.

- **Grouping and filters:** Pinned, then environment groups (Production, Staging, Development, defined in config). Filters for Kubernetes, Hosts and Cloud, plus search.
- **Each row shows** an open-pane count and an expired-login marker.
- **Actions:** open in a new tab or split; a details card (namespace, server, auth helper, login state, Focus Open Pane, Pin, Make Workspace Default); multi-select to open in a grid or broadcast.
- **Per-pane context without exporting:** a pane opened from a target starts with its own private `KUBECONFIG`, or the matching cloud profile variable. The pane's context chip changes the namespace or cluster for that pane only, and the next command uses it. The user's own config files and other panes are never modified.
- **Authority:**
  - Discovery never runs auth plugins.
  - Login runs the user's own helper in a visible pane.
  - Seyal stores no secrets and never accepts host keys on the user's behalf.
  - The production marking is a reminder, not authorization.
- **Prerequisite:** a design note for authority and recovery, before implementation.

## 10. Renderer capabilities required

The current renderer has SDF rounded rectangles, per-layer opacity, a single blur-falloff shadow, two UI weights and smoothstep easing. The design needs these in order:

1. linear gradient fill, plus an inner top highlight, on rounded rects
2. shadows with offset, spread and colour, up to two layers per shape
3. a medium (500) UI weight
4. cubic and spring easing curves in the tween set
5. a separate indicator layer for the lens and ring
6. (Glass only) window translucency with a system material behind opaque pane cards

Each item ships with unit tests, a deterministic scene and a frame-time comparison on the dense-workload fixture.

## 11. Verification

For every change implementing this document:
- Capture native scenes ([screens](../screens/README.md)) in Porcelain and Graphite at 1x and 2x, single pane and multi-split, all three tab placements, and with the inbox, dropdown, right panel and a toast open. Capture before and after with the same fixture.
- Check the keyboard-only path, VoiceOver labels and the reduced-motion and increase-contrast variants.
- Confirm idle redraws return to zero after every transition.
- Do not claim hardware or accessibility qualification without that evidence.


## Orb gradient

The workspace orb is drawn by a radial-gradient shape (`UiShape::radial`, shader kind 7): centre at 34 % / 28 % of the box, stops white specular 0-8 %, colour lightened 45 % at 26 %, the colour at 62 %, the colour darkened 30 % at 100 % (farthest corner), plus a 20 % inset shade along the bottom edge and a 0 1 1 drop shadow. Measured at 2x against the approved mockup: peak luminance 251 (mockup 254) at (-0.11 d, -0.20 d), luminance range 173 (171). `the_workspace_orb_is_a_radial_sphere_with_a_specular_spot_on_gpu` pins peak >= 240 and range >= 130.

## Icon strokes

Diagonal icon strokes (chevrons, close, the search handle) are single round-capped segment instances (`UiShape::stroke`, shader kind 8), not chains of dots, so a stroke is the same width on every row. Line icons are then scaled 0.9 about their centre, including stroke width. Bars and frames set `UiShape::snap`, which rounds their edges to whole device pixels. Thin strokes get the same dark-colour coverage lift as text, since blending in linear light would otherwise lighten them.

## Title-bar tab overflow

When the tabs in the title bar do not fit, the wheel or trackpad over the tray (either axis) scrolls the strip by whole tabs, 36 pt of travel per tab, never past either end. The strip follows the active tab again as soon as another tab becomes active. The sidebar's own scroll offset is kept when tab placement changes.

## Tab switch

Switching tabs or workspaces makes the new tab's cards rise 5 pt into place while fading in, over `motion::SWAP` (260 ms, ease-out; the mockup's `swap`). Content moving on the pane transform gets an opacity equal to the swap progress: the cell and card shaders read a swap flag in the view uniform, so there is no extra attribute, pass or texture and frame time is unchanged. It asks for frames only while it runs and is instant under reduced motion.
