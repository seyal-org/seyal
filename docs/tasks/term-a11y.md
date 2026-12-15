# Task: seyal-term accessibility + throughput (M11) — owner: codex, worktree worktrees/term-a11y, branch term-a11y
You own crates/seyal-term/. Read AGENTS.md.
1. Accessibility: integrate AccessKit (accesskit_winit) so screen readers get: a window node, one terminal node per pane
   with the visible text rows (as text-run children, cursor as text selection), focus following the focused pane,
   the command palette (input + result list, selected item) and approval overlay (label + buttons Y/N) as proper roles,
   live-region announcements for new output in the focused pane (throttled) and agent state changes. Keyboard-only use of
   every feature must work (document the bindings in docs/term-keys.md, <= 40 lines). High-contrast: honor a setting
   `term.high_contrast` is NOT in Core yet — instead read the macOS increase-contrast preference and skip alpha effects.
   Pure tests for the tree-building function.
2. Throughput: Term reaches ~25 MiB/s on `yes | head -c 200000000` while core Session alone reaches ~78 MiB/s (see
   `cargo test --release -p seyal-core output_throughput -- --ignored --nocapture`). Find and fix what couples rendering
   or UI-thread work to PTY draining (Session already coalesces). Target >= 60 MiB/s in --bench with frames still smooth.
   Keep --bench honest; report before/after.
3. Do not change seyal-core except to add tiny accessors you can justify. No other products' names in code.
Commit small. Final note <= 12 lines.
