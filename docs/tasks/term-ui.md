# Task: seyal-term multi-pane UI, actions palette, animations (M03/M04 client side) — owner: codex, worktree worktrees/term-ui, branch term-ui
You own crates/seyal-term/ only. Read AGENTS.md, docs/adr/0001-renderer.md, docs/adr/0002-agent-native-api.md.
Current: seyal-term renders ONE Session in-process (seyal_core::session). Change it to be a client of the action
registry: hold `Arc<seyal_core::runtime::Runtime>` (in-process for now) and do everything via `rt.call("<action>", json)`
(see `crates/seyal-core/src/runtime.rs` ACTIONS; `seyalctl skill` prints the list); render sessions via `rt.session(id)`.
Never reach into Core internals; no UI-only behavior — every UI command must be a registry action call.
1. Startup: create workspace+tab (tab.create) or restore from `layout.get` (structure only; start fresh shells for
   restored panes via the actions). Render ALL panes of the active tab from `layout.get` rects (tiled), floating panes
   on top, minimized floats hidden, zoomed pane fills. Pane borders/gaps; focused-pane highlight; per-pane cell grid size
   from its rect -> `session.resize`.
2. Keyboard: a leader/prefix-free scheme using Cmd on macOS / Ctrl+Shift on Linux: split right/down, close pane,
   focus left/right/up/down, zoom, float/dock, new tab, next/prev tab, new workspace. Mouse click focuses pane;
   drag selection per pane. Keys always go to the focused pane unmodified otherwise.
3. Command palette popover (Cmd/Ctrl+Shift+P): fuzzy-search ALL registry actions (name+description), run with
   params prompt for required fields (simple text inputs), results shown briefly. Also a request overlay: poll
   `attention.list`/`request.list`; show pending approvals as a popover answerable with Y/N via `request.answer`.
   Popover/palette are drawn by our own renderer (rects+glyph atlas), no widget toolkit.
4. Animations: GPU-interpolated pane rect transitions (split/close/zoom/float), popover fade/slide ~120-180 ms, eased.
   Active only while animating (idle = zero frames). Respect settings `term.reduced_motion` / `term.animations`
   (read via `settings.get`) and the OS reduce-motion preference. Never delay PTY draining or key input.
5. Honor settings term.font_size/term.cursor_*; reload on `settings.changed` events.
6. Keep `--bench` working and honest. Tests for layout->pixel rect math, key->action mapping, palette filtering,
   animation timeline (pure functions). Do not name other products in code/comments/strings.
Commit small. Final note <= 15 lines: what works, what doesn't, bench numbers still ok.
