# Task: seyal-term performance (M01 gates) — owner: codex, worktree worktrees/term-perf, branch term-perf
You own crates/seyal-term/. Core may only be changed if you prove a core bottleneck (then keep the change tiny and say so).
Measured now (`target/release/seyal-term --bench`, M5 Pro Metal): 200x60 full-redraw CPU 75 ms (target < 4 ms),
pty throughput 2.45 MiB/s (core Session alone does ~78 MiB/s; engine feed 453 MiB/s; macOS pty read ceiling ~88 MiB/s),
startup 325 ms (target < 150 ms).
1. Profile first (samply/Instruments or timing spans). Report where 75 ms goes.
2. Likely fix for frame cost: replace glyphon per-cell text areas with our own pipeline per docs/adr/0001-renderer.md:
   instanced cell quads (bg + glyph atlas UV + fg), glyph atlas filled lazily via cosmic-text/swash rasterization,
   one draw call, rows re-uploaded only when damaged. Keep wide cells, emoji, styles, cursor, selection working.
3. Throughput: find why the bench measures 2.45 MiB/s when Session alone is ~78; fix the cause (UI-thread coupling,
   per-event sync, frame pacing). Rendering must never throttle PTY draining.
4. Bench output must stay honest; add idle CPU% and RSS lines. Tests for atlas/damage/instance building.
Commit small. Final note <= 15 lines with before/after numbers.
